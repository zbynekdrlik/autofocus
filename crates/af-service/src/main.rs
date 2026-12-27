//! The autofocus service on a camera box.

use af_service::api::{Service, Wanted, router};
use af_service::button;
use af_service::eye::Eye;
use af_service::relay::Relay;
use af_service::runner::run;
use af_service::store::Store;
use af_service::tally;
use af_service::tap::{SharedEye, Tap};
use clap::Parser;
use std::cell::RefCell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(version, about = "Keeps a person sharp on a Blackmagic camera")]
struct Args {
    /// Address of the HTTP side.
    #[arg(long, default_value = "0.0.0.0:8797")]
    listen: SocketAddr,
    /// Directory of the settings. It must exist and be writable.
    #[arg(long, default_value = "/var/lib/autofocus")]
    settings: PathBuf,
    /// The shading relay on this box.
    #[arg(long, default_value = "http://127.0.0.1:8771")]
    relay: String,
    /// vswitcher, which knows whose picture is on air.
    #[arg(long, default_value = "http://strih.lan:8780")]
    vswitcher: String,
    /// vcapture's frame tap.
    #[arg(long, default_value = frame_tap::DEFAULT_SOCKET)]
    tap: PathBuf,
}

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let args = Args::parse();

    let store = Store::new(args.settings);
    let wanted = Wanted {
        state: store.state()?,
        config: store.config()?,
    };
    let machine = std::fs::read_to_string(rig_service::MACHINE_FILE)
        .map_err(|e| format!("{}: {e}", rig_service::MACHINE_FILE))?;
    let machine = rig_service::machine_from_json(&machine)?;
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let run_id = format!("{}-{started}", machine.name);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), %args.listen, ?wanted, "starting");
    let service = Service::new(store, machine, run_id, wanted);
    let relay = Relay::new(&args.relay);
    let focal_length = service.focal_length().clone();

    let runtime = tokio::runtime::Handle::current();
    let (looped, lens, zoom) = (service.clone(), relay.clone(), focal_length.clone());
    let faces = service.faces().clone();
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            let _entered = runtime.enter();
            // Made for the first picture: a box where autofocus is off does not pay for it.
            let mut eye: Option<SharedEye> = None;
            run(&looped, lens, || {
                let eye = match &eye {
                    Some(eye) => eye.clone(),
                    None => eye
                        .insert(Rc::new(RefCell::new(Eye::new(faces.clone())?)))
                        .clone(),
                };
                Tap::open(&args.tap, zoom.clone(), eye)
            })
        })?;
    let told = service.clone();
    tokio::spawn(async move { tally::follow(&told, &args.vswitcher).await });
    let switched = service.clone();
    std::thread::Builder::new()
        .name("button".into())
        .spawn(move || button::watch(&switched, &relay, &focal_length))?;

    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    let app = router(service).into_make_service_with_connect_info::<SocketAddr>();
    Ok(axum::serve(listener, app).await?)
}
