//! The whole loop on its own thread: switch, settings, lost frames.

use af_api::Activity;
use af_api::config::Config;
use af_core::controller::Frame;
use af_service::api::{Service, Wanted};
use af_service::engine::Lens;
use af_service::eye::Sight;
use af_service::runner::{Frames, run};
use af_service::store::Store;
use rig_service::{Machine, PowerState};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct World {
    open: AtomicUsize,
    time: AtomicU64,
    no_picture: AtomicBool,
    config: Mutex<Option<Config>>,
}

struct Source(Arc<World>);

impl Source {
    fn open(world: &Arc<World>) -> Self {
        world.open.fetch_add(1, Ordering::SeqCst);
        Self(world.clone())
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Frames for Source {
    fn next(&mut self, config: &Config) -> Result<(u64, Option<Sight>), String> {
        std::thread::sleep(Duration::from_millis(1));
        if self.0.no_picture.load(Ordering::SeqCst) {
            return Err("no picture".into());
        }
        *self.0.config.lock().unwrap() = Some(*config);
        let frame = Frame {
            sharpness: 780.0,
            brightness: 60.0,
            size: None,
            zoom: None,
            zooming: false,
        };
        Ok((
            self.0.time.fetch_add(33, Ordering::SeqCst),
            Some(Sight::Measured(frame)),
        ))
    }
}

struct StillLens;

impl Lens for StillLens {
    fn position(&self) -> Result<f64, String> {
        Ok(0.5)
    }

    fn move_to(&self, _: f64) -> Result<(), String> {
        Ok(())
    }
}

fn until(what: &str, reached: impl Fn() -> bool) {
    let start = Instant::now();
    while !reached() {
        assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_loop_follows_the_operator_and_survives_lost_frames() {
    let dir = std::env::temp_dir().join(format!("af-runner-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let mut wanted = Wanted {
        state: PowerState::Off,
        config: Config::default(),
    };
    let service = Service::new(Store::new(&dir), machine, "run".into(), wanted);
    let world = Arc::new(World::default());
    let (loop_service, loop_world) = (service.clone(), world.clone());
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        run(&loop_service, StillLens, || Ok(Source::open(&loop_world)))
    });
    tokio::task::spawn_blocking(move || {
        let activity = || service.report().activity;
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(world.open.load(Ordering::SeqCst), 0);

        wanted.state = PowerState::On;
        service.want(wanted);
        until("holding", || activity() == Activity::Holding);

        wanted.config.area.x = 100;
        service.want(wanted);
        until("new area", || {
            world
                .config
                .lock()
                .unwrap()
                .is_some_and(|c| c.area.x == 100)
        });

        world.no_picture.store(true, Ordering::SeqCst);
        until("waiting", || {
            service.report().problem.as_deref() == Some("no picture")
        });
        assert_eq!(activity(), Activity::Waiting);
        world.no_picture.store(false, Ordering::SeqCst);
        until("holding again", || activity() == Activity::Holding);

        wanted.state = PowerState::Off;
        service.want(wanted);
        until("off", || activity() == Activity::Off);
        until("source closed", || world.open.load(Ordering::SeqCst) == 0);

        // Somebody has the panels on the screen: it measures, but it stays off.
        service.watch();
        until("measuring", || world.open.load(Ordering::SeqCst) == 1);
        assert_eq!(activity(), Activity::Off);
        until("not watched", || world.open.load(Ordering::SeqCst) == 0);
        assert!(!service.watched());
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
