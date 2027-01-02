//! The whole loop on its own thread: switch, settings, lost frames.

use af_api::Activity;
use af_api::config::Config;
use af_core::controller::{Frame, OnAir};
use af_service::api::{Service, Wanted};
use af_service::engine::Lens;
use af_service::eye::Sight;
use af_service::runner::{self, Frames, run};
use af_service::store::Store;
use af_service::tally::Tally;
use rig_service::{Machine, PowerState};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where a face of this size is sharp at 150 mm.
const SHARP: f64 = 0.888;

#[derive(Default)]
struct World {
    open: AtomicUsize,
    /// How often the lens was read.
    read: AtomicUsize,
    time: AtomicU64,
    no_picture: AtomicBool,
    no_tap: AtomicBool,
    /// The next picture takes long.
    slow: AtomicBool,
    /// The zoom is known, so the face has a size and a percentage.
    sized: AtomicBool,
    pressed: AtomicBool,
    /// Somebody else is taken without the button.
    itself: AtomicBool,
    /// How far the lens is from the sharp place, and how far it was at most.
    away: Mutex<f64>,
    most: Mutex<f64>,
    /// The face shows less detail than it did.
    dull: AtomicBool,
    /// It shows none.
    blank: AtomicBool,
    /// Nobody knows the face of the followed person.
    unknown: AtomicBool,
    /// The button is pressed, and there is nobody else.
    again: AtomicBool,
    /// How often the source heard that nobody who is gone has to be waited for.
    begun: AtomicUsize,
    /// How often it heard that autofocus was switched off.
    ended: AtomicUsize,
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
    fn another_person(&mut self) -> bool {
        self.0.pressed.load(Ordering::SeqCst)
    }

    fn another_by_itself(&mut self) -> bool {
        self.0.itself.load(Ordering::SeqCst)
    }

    fn is_unknown(&self) -> bool {
        self.0.unknown.load(Ordering::SeqCst)
    }

    fn look_again(&mut self) -> bool {
        self.0.again.swap(false, Ordering::SeqCst)
    }

    fn next(&mut self, config: &Config) -> Result<(u64, Option<Sight>), String> {
        std::thread::sleep(Duration::from_millis(1));
        if self.0.no_picture.load(Ordering::SeqCst) {
            return Err("no picture".into());
        }
        if self.0.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
        }
        *self.0.config.lock().unwrap() = Some(*config);
        let sized = self.0.sized.load(Ordering::SeqCst);
        let away = *self.0.away.lock().unwrap();
        let frame = Frame {
            sharpness: if sized {
                let detail = if self.0.blank.load(Ordering::SeqCst) {
                    0.0
                } else if self.0.dull.load(Ordering::SeqCst) {
                    15.0
                } else {
                    20.0
                };
                detail / (1.0 + (away / 0.015).powi(2))
            } else {
                780.0
            },
            brightness: 60.0,
            size: sized.then_some(1.3),
            zoom: sized.then_some(150.0),
            zooming: false,
            across: 0.0,
        };
        Ok((
            self.0.time.fetch_add(33, Ordering::SeqCst),
            Some(Sight::Measured(frame)),
        ))
    }
}

struct Stand(Arc<World>);

impl runner::Source for Stand {
    type Frames = Source;

    fn open(&mut self) -> Result<Source, String> {
        if self.0.no_tap.load(Ordering::SeqCst) {
            return Err("no tap".into());
        }
        Ok(Source::open(&self.0))
    }

    fn switched(&mut self, on: bool) {
        let heard = if on { &self.0.begun } else { &self.0.ended };
        heard.fetch_add(1, Ordering::SeqCst);
    }
}

/// It moves only while the face has a size.
struct Focus(Arc<World>);

impl Lens for Focus {
    fn position(&self) -> Result<f64, String> {
        self.0.read.fetch_add(1, Ordering::SeqCst);
        Ok(SHARP + *self.0.away.lock().unwrap())
    }

    fn move_to(&self, to: f64) -> Result<(), String> {
        if self.0.sized.load(Ordering::SeqCst) {
            *self.0.away.lock().unwrap() = to - SHARP;
            let mut most = self.0.most.lock().unwrap();
            *most = most.max((to - SHARP).abs());
        }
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
        let lens = Focus(loop_world.clone());
        run(&loop_service, lens, Stand(loop_world))
    });
    tokio::task::spawn_blocking(move || {
        let activity = || service.report().activity;
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(world.open.load(Ordering::SeqCst), 0);

        wanted.state = PowerState::On;
        service.want(wanted);
        until("holding", || activity() == Activity::Holding);
        // The source was opened after the switch and has to hear of it too: it may know somebody
        // from before.
        let begun = || world.begun.load(Ordering::SeqCst);
        assert_eq!(begun(), 1);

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
        assert_eq!(begun(), 1, "a break is no new beginning");

        // As long as the button chooses somebody else, nobody knows what a hundred percent is.
        world.sized.store(true, Ordering::SeqCst);
        until("a percentage", || service.report().quality.is_some());
        world.pressed.store(true, Ordering::SeqCst);
        until("another person", || service.report().quality.is_none());
        world.pressed.store(false, Ordering::SeqCst);
        until("a percentage again", || service.report().quality.is_some());
        world.itself.store(true, Ordering::SeqCst);
        until("another by itself", || service.report().quality.is_none());
        world.itself.store(false, Ordering::SeqCst);
        world.sized.store(false, Ordering::SeqCst);
        until("holding without a size", || activity() == Activity::Holding);

        wanted.state = PowerState::Off;
        service.want(wanted);
        until("off", || activity() == Activity::Off);
        until("source closed", || world.open.load(Ordering::SeqCst) == 0);
        assert_eq!(begun(), 1);
        let ended = world.ended.load(Ordering::SeqCst);
        assert_eq!(ended, 1, "nobody's face is remembered while it is off");

        // Somebody has the panels on the screen: it measures, but it stays off.
        service.watch();
        until("measuring", || world.open.load(Ordering::SeqCst) == 1);
        assert_eq!(activity(), Activity::Off);
        until("not watched", || world.open.load(Ordering::SeqCst) == 0);
        assert!(!service.watched());

        // Shading needs only the faces (#17): the lens has nothing to do with them.
        world.sized.store(true, Ordering::SeqCst);
        let before = world.read.load(Ordering::SeqCst);
        service.watch_faces();
        until("finding faces", || world.open.load(Ordering::SeqCst) == 1);
        let time = world.time.load(Ordering::SeqCst);
        until("a second of pictures", || {
            world.time.load(Ordering::SeqCst) > time + 1000
        });
        assert_eq!(world.read.load(Ordering::SeqCst), before);
        service.watch();
        until("the lens is read for the panels", || {
            world.read.load(Ordering::SeqCst) > before
        });
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn who_sees_the_camera_reaches_the_lens() {
    // A little soft: the lens looks beside, but not while everybody sees it.
    let dir = std::env::temp_dir().join(format!("af-runner-on-air-{}", std::process::id()));
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let wanted = Wanted {
        state: PowerState::On,
        config: Config::default(),
    };
    let mut most = Vec::new();
    for on_air in [OnAir::No, OnAir::Program] {
        // Nothing is saved.
        let service = Service::new(Store::new(&dir), machine.clone(), "run".into(), wanted);
        service.set_tally(Tally {
            on_air,
            ..Tally::default()
        });
        let world = Arc::new(World::default());
        world.sized.store(true, Ordering::SeqCst);
        let loop_world = world.clone();
        let runtime = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let _entered = runtime.enter();
            let lens = Focus(loop_world.clone());
            run(&service, lens, Stand(loop_world))
        });
        let watched = tokio::task::spawn_blocking(move || {
            let pictures = |ms| {
                let from = world.time.load(Ordering::SeqCst);
                until("pictures", || world.time.load(Ordering::SeqCst) > from + ms);
            };
            pictures(8000);
            world.dull.store(true, Ordering::SeqCst);
            *world.most.lock().unwrap() = 0.0;
            pictures(8000);
            *world.most.lock().unwrap() / 0.015
        });
        most.push(watched.await.unwrap());
    }
    assert!(most[0] > 0.5 && most[1] <= 0.5, "{most:?} widths");
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_to_measure_only_the_button_starts_a_search() {
    let dir = std::env::temp_dir().join(format!("af-runner-again-{}", std::process::id()));
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let wanted = Wanted {
        state: PowerState::On,
        config: Config::default(),
    };
    // Nothing is saved.
    let service = Service::new(Store::new(&dir), machine, "run".into(), wanted);
    service.set_tally(Tally {
        on_air: OnAir::Program,
        ..Tally::default()
    });
    let world = Arc::new(World::default());
    world.sized.store(true, Ordering::SeqCst);
    let loop_world = world.clone();
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        let lens = Focus(loop_world.clone());
        run(&service, lens, Stand(loop_world))
    });
    let watched = tokio::task::spawn_blocking(move || {
        let went = |ms| {
            *world.most.lock().unwrap() = 0.0;
            let from = world.time.load(Ordering::SeqCst);
            until("pictures", || world.time.load(Ordering::SeqCst) > from + ms);
            *world.most.lock().unwrap() / 0.015
        };
        went(8000);
        world.blank.store(true, Ordering::SeqCst);
        let first = went(9000);
        let rest = went(20_000);
        world.again.store(true, Ordering::SeqCst);
        [first, rest, went(9000)]
    });
    let [first, rest, again] = watched.await.unwrap();
    assert!(
        first < 0.5 && rest < 0.5 && again > 2.0,
        "{first:.2}, {rest:.2}, {again:.2} widths"
    );
}

/// Third review of 27.12.2026: the source was told only while it was open, so the face stayed known
/// after autofocus had been switched off.
#[tokio::test(flavor = "multi_thread")]
async fn switched_off_while_no_picture_comes_nobody_is_remembered() {
    let dir = std::env::temp_dir().join(format!("af-runner-off-{}", std::process::id()));
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let mut wanted = Wanted {
        state: PowerState::On,
        config: Config::default(),
    };
    // Nothing is saved.
    let service = Service::new(Store::new(&dir), machine, "run".into(), wanted);
    let world = Arc::new(World::default());
    let (loop_service, loop_world) = (service.clone(), world.clone());
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        let lens = Focus(loop_world.clone());
        run(&loop_service, lens, Stand(loop_world))
    });
    tokio::task::spawn_blocking(move || {
        until("pictures", || world.time.load(Ordering::SeqCst) > 500);
        world.no_tap.store(true, Ordering::SeqCst);
        world.no_picture.store(true, Ordering::SeqCst);
        until("source closed", || world.open.load(Ordering::SeqCst) == 0);
        wanted.state = PowerState::Off;
        service.want(wanted);
        until("told", || world.ended.load(Ordering::SeqCst) == 1);
    })
    .await
    .unwrap();
}

/// Fourth review of 27.12.2026: off and on again while the loop waits for a picture. Nobody heard of it,
/// and the face stayed known.
#[tokio::test(flavor = "multi_thread")]
async fn switched_off_and_on_at_once_everybody_hears_of_both() {
    let dir = std::env::temp_dir().join(format!("af-runner-twice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let wanted = Wanted {
        state: PowerState::On,
        config: Config::default(),
    };
    let service = Service::new(Store::new(&dir), machine, "run".into(), wanted);
    let world = Arc::new(World::default());
    let (loop_service, loop_world) = (service.clone(), world.clone());
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        let lens = Focus(loop_world.clone());
        run(&loop_service, lens, Stand(loop_world))
    });
    tokio::task::spawn_blocking(move || {
        until("pictures", || world.time.load(Ordering::SeqCst) > 500);
        assert_eq!(world.begun.load(Ordering::SeqCst), 1);
        world.slow.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        service.switch(PowerState::Off, "test").unwrap();
        service.switch(PowerState::On, "test").unwrap();
        until("told", || world.ended.load(Ordering::SeqCst) == 1);
        until("told again", || world.begun.load(Ordering::SeqCst) == 2);

        assert!(!service.report().unknown);
        world.unknown.store(true, Ordering::SeqCst);
        until("nobody knows them", || service.report().unknown);
        service.switch(PowerState::Off, "test").unwrap();
        until("not while it is off", || !service.report().unknown);
        service.switch(PowerState::On, "test").unwrap();
        until("on again", || service.report().unknown);
        world.unknown.store(false, Ordering::SeqCst);
        until("known", || !service.report().unknown);
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_recording_has_every_picture_while_it_is_on_and_stays_when_it_is_off() {
    let dir = std::env::temp_dir().join(format!("af-runner-recording-{}", std::process::id()));
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    let mut wanted = Wanted {
        state: PowerState::On,
        config: Config::default(),
    };
    // Nothing is saved.
    let service = Service::new(Store::new(&dir), machine, "run".into(), wanted);
    let world = Arc::new(World::default());
    world.sized.store(true, Ordering::SeqCst);
    let (loop_service, loop_world) = (service.clone(), world.clone());
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _entered = runtime.enter();
        let lens = Focus(loop_world.clone());
        run(&loop_service, lens, Stand(loop_world))
    });
    let read = tokio::task::spawn_blocking(move || {
        let read = || -> serde_json::Value {
            let piece = service.recorder().since(0);
            let json = piece.json("run", af_core::lens::Lens::default(), (0, 0));
            serde_json::from_str(&json).unwrap()
        };
        let pictures = |ms| {
            let from = world.time.load(Ordering::SeqCst);
            until("pictures", || world.time.load(Ordering::SeqCst) > from + ms);
        };
        pictures(6000);
        world.again.store(true, Ordering::SeqCst);
        pictures(3000);
        wanted.state = PowerState::Off;
        service.want(wanted);
        until("closed", || world.open.load(Ordering::SeqCst) == 0);
        let recorded = read();
        // The panels are on a screen, so it still measures.
        service.watch();
        until("measuring", || world.open.load(Ordering::SeqCst) == 1);
        pictures(3000);
        assert_eq!(read(), recorded);
        (recorded, world.time.load(Ordering::SeqCst))
    });
    let (recorded, _) = read.await.unwrap();
    let rows = recorded["rows"].as_array().unwrap();
    assert!(rows.len() > 270, "{}", rows.len());
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row[0], 33 * i as u64, "every picture once");
    }
    let last = rows.last().unwrap();
    assert!((last[1].as_f64().unwrap() - SHARP).abs() < 0.01, "{last}");
    assert!(
        (last[14].as_f64().unwrap() - 20.0).abs() < 1.0,
        "expected: {last}"
    );
    let events = recorded["events"].as_array().unwrap();
    let what: Vec<_> = events.iter().map(|e| e["what"].as_str().unwrap()).collect();
    assert_eq!((what[0], *what.last().unwrap()), ("on", "off"), "{what:?}");
    for wanted in ["searchBegins", "searchEnds", "hfrSamePerson"] {
        assert!(what.contains(&wanted), "{wanted}: {what:?}");
    }
}
