//! The real service with a simulated lens and picture, for the page and its tests.
//!
//! `cargo run -p af-service --features ui --example simulated -- <listen> <settings dir> \
//! [<companion> <fohmixer> <key file>]`
//! The subject walks forth and back, once in 20 seconds. The face is known after 6 seconds, and after 3
//! the operator is told that it is not.

use af_api::config::Config;
use af_core::controller::{Frame, OnAir};
use af_service::api::{Service, Wanted, router};
use af_service::companion;
use af_service::engine::Lens;
use af_service::eye::Sight;
use af_service::fohmixer::{self, Hub};
use af_service::runner::{Frames, run};
use af_service::store::Store;
use af_service::tally::Tally;
use rig_service::Machine;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const START: f64 = 0.87;

#[derive(Clone)]
struct Stage {
    began: Instant,
    opened: Instant,
    focus: Arc<Mutex<f64>>,
}

impl Lens for Stage {
    fn position(&self) -> Result<f64, String> {
        Ok(*self.focus.lock().expect("no thread panics"))
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        *self.focus.lock().expect("no thread panics") = focus;
        Ok(())
    }
}

impl Frames for Stage {
    fn is_unknown(&self) -> bool {
        (3..6).contains(&self.opened.elapsed().as_secs())
    }

    fn next(&mut self, _: &Config) -> Result<(u64, Option<Sight>), String> {
        std::thread::sleep(Duration::from_millis(33));
        let t = self.began.elapsed();
        let subject = START + 0.02 * (t.as_secs_f64() * std::f64::consts::TAU / 20.0).sin();
        let away = (self.position()? - subject) / 0.0129;
        let frame = Frame {
            sharpness: 780.0 / (1.0 + away * away),
            brightness: 60.0,
            size: None,
            zoom: None,
            zooming: false,
            across: 0.0,
        };
        Ok((t.as_millis() as u64, Some(Sight::Measured(frame))))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(listen), Some(dir)) = (args.next(), args.next()) else {
        return Err(
            "usage: simulated <listen> <settings dir> [<companion> <fohmixer> <key file>]".into(),
        );
    };
    let store = Store::new(dir);
    let wanted = Wanted {
        state: store.state()?,
        config: store.config()?,
    };
    let machine = Machine {
        name: "simulated".into(),
        addresses: vec![],
    };
    let service = Service::new(store, machine, "simulated".into(), wanted);
    service.set_tally(Tally {
        on_air: OnAir::Preview,
        ..Tally::default()
    });
    if let (Some(from), Some(base), Some(key)) = (args.next(), args.next(), args.next()) {
        let (told, key) = (service.clone(), key.into());
        tokio::spawn(async move { companion::follow(&told, &from).await });
        let told = service.clone();
        tokio::spawn(async move { fohmixer::follow(&told, &Hub { base, key }).await });
    }
    let stage = Stage {
        began: Instant::now(),
        opened: Instant::now(),
        focus: Arc::new(Mutex::new(START)),
    };
    let (looped, runtime) = (service.clone(), tokio::runtime::Handle::current());
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        run(&looped, stage.clone(), || {
            let opened = Instant::now();
            Ok(Stage {
                opened,
                ..stage.clone()
            })
        })
    });
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    println!("simulated autofocus on http://{listen}");
    let app = router(service).into_make_service_with_connect_info::<SocketAddr>();
    Ok(axum::serve(listener, app).await?)
}
