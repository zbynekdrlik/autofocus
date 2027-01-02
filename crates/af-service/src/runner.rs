//! The loop that feeds the engine with frames and follows what the operator wants.

use crate::api::{Service, Wanted};
use crate::engine::{Engine, Lens};
use crate::eye::{Person, Sight};
use crate::recorder::{Event, Writer};
use af_api::Report;
use af_api::config::Config;
use rig_service::PowerState;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where frames come from. Dropped while autofocus is off and nobody watches the panels or the faces.
pub trait Frames {
    /// Wait for the next frame and measure it as `config` says. Returns its capture time in
    /// milliseconds, monotonic, and what was seen. An error (also no frame for a while) closes the source.
    fn next(&mut self, config: &Config) -> Result<(u64, Option<Sight>), String>;

    /// Whether the button chose another person since the last call.
    fn another_person(&mut self) -> bool {
        false
    }

    /// Whether another person was taken without the button since the last call.
    fn another_by_itself(&mut self) -> bool {
        false
    }

    /// Whether the button was pressed since the last call and there is nobody else.
    fn look_again(&mut self) -> bool {
        false
    }

    /// What does not work although pictures come, for the status.
    fn problem(&self) -> Option<String> {
        None
    }

    /// Whether the followed person is seen for long and still not known by the face.
    fn is_unknown(&self) -> bool {
        false
    }

    /// More about the followed person in the last picture, for the recording.
    fn person(&self) -> Person {
        Person::default()
    }

    /// How long the closer looks at faces since the last call took.
    fn looked(&mut self) -> Vec<Duration> {
        Vec::new()
    }
}

/// The camera, also while no picture comes.
pub trait Source {
    type Frames: Frames;

    fn open(&mut self) -> Result<Self::Frames, String>;

    /// Autofocus was switched. On: somebody who is not seen then is not waited for any more. Off:
    /// nobody's face is remembered. A break in the pictures is no reason for either.
    fn switched(&mut self, _on: bool) {}
}

impl<F: Frames, O: FnMut() -> Result<F, String>> Source for O {
    type Frames = F;

    fn open(&mut self) -> Result<F, String> {
        self()
    }
}

/// Sharpness changes with every frame; nobody reads it that fast.
const REPORT_EVERY: Duration = Duration::from_millis(200);
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// While it is off: how often to see whether somebody watches the panels or the faces.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// Run on a thread of its own, entered into the tokio runtime.
pub fn run<S: Source>(service: &Arc<Service>, lens: impl Lens, mut camera: S) -> Infallible {
    let runtime = tokio::runtime::Handle::current();
    let mut wanted = service.wanted();
    let mut now = *wanted.borrow_and_update();
    let mut engine = Engine::new(lens, now.config.controller());
    engine.set_on(now.state == PowerState::On);
    let clock = || frame_tap::monotonic_ns() / 1_000_000;
    let mut record = Writer::new(service.recorder().clone());
    let mut frames: Option<S::Frames> = None;
    if now.state == PowerState::On {
        record.switched(clock(), true);
        camera.switched(true);
    }
    let (mut was_measured, mut was_unknown) = (false, false);
    let mut times_off = service.times_off();
    let mut shown: Option<(Instant, Report)> = None;
    loop {
        record.flush();
        let is_on = now.state == PowerState::On && now.config.follow_face;
        let unknown = is_on && frames.as_ref().is_some_and(Frames::is_unknown);
        if std::mem::replace(&mut was_unknown, unknown) != unknown {
            if unknown {
                tracing::warn!("the followed person is still not known by the face");
            } else {
                tracing::info!("nobody is followed without being known by the face any more");
            }
        }
        let report = Report {
            unknown,
            ..engine.report()
        };
        let due = shown.as_ref().is_none_or(|(at, old)| {
            at.elapsed() >= REPORT_EVERY
                || (old.activity, old.unknown, &old.problem)
                    != (report.activity, report.unknown, &report.problem)
        });
        engine.set_on_air(service.on_air());
        service.allow_choice();
        if due {
            service.publish(report.clone());
            shown = Some((Instant::now(), report));
        }

        // While it is off the picture is measured only for somebody who watches the panels or the faces.
        let measured = now.state == PowerState::On || service.watched();
        if !measured && was_measured {
            engine.unwatch();
        }
        was_measured = measured;
        if !measured && !service.faces_watched() {
            if frames.take().is_some() {
                tracing::info!("nobody watches the panels or the faces, the frames are let go");
                service.publish(engine.report());
            }
            let wait = async { tokio::time::timeout(LOOK_EVERY, wanted.changed()).await };
            match runtime.block_on(wait) {
                Ok(Ok(())) => wanted.mark_changed(),
                // The sender lives in `service`.
                Ok(Err(_)) | Err(_) => continue,
            }
        }
        if wanted.has_changed().unwrap_or(false) {
            let new = *wanted.borrow_and_update();
            let before = std::mem::replace(&mut times_off, service.times_off());
            if before != times_off && now.state == PowerState::On && new.state == PowerState::On {
                // Off and on again while it waited for a picture: the operator starts anew.
                now.state = PowerState::Off;
                engine.set_on(false);
                record.switched(clock(), false);
                camera.switched(false);
            }
            follow(&mut engine, now, new);
            if now.state != new.state {
                record.switched(clock(), new.state == PowerState::On);
                camera.switched(new.state == PowerState::On);
                service.note("recogniser", None);
            }
            now = new;
            continue;
        }

        let result = match &mut frames {
            Some(source) => source.next(&now.config).map(|(at, sight)| {
                service.note("recogniser", source.problem());
                service.looked(&source.looked());
                let is_on = now.state == PowerState::On;
                if source.another_person() {
                    engine.another_person();
                    if is_on {
                        record.event(at, Event::Hfr { another: true });
                    }
                }
                if source.another_by_itself() {
                    engine.another_by_itself();
                    if is_on {
                        record.event(at, Event::Another);
                    }
                }
                if source.look_again() {
                    engine.look_again();
                    if is_on {
                        record.event(at, Event::Hfr { another: false });
                    }
                }
                match sight {
                    // Only the faces are wanted. The engine would read the lens for the panels.
                    _ if !measured => {}
                    Some(sight) => {
                        engine.on_frame(at, sight);
                        let happened = engine.happened();
                        // Off, only the panels are watched, and that would push the service out.
                        if is_on {
                            for what in happened {
                                record.event(at, Event::Engine(what));
                            }
                            record.picture(at, &sight, source.person(), engine.moment());
                        }
                    }
                    None => engine.unread(at),
                }
            }),
            None => camera.open().map(|source| frames = Some(source)),
        };
        if let Err(why) = result {
            engine.no_frames(&why);
            service.publish(engine.report());
            frames = None;
            // A change of mind ends the wait.
            let wait = async { tokio::time::timeout(RETRY_AFTER, wanted.changed()).await };
            if matches!(runtime.block_on(wait), Ok(Ok(()))) {
                wanted.mark_changed();
            }
        }
    }
}

fn follow<L: Lens>(engine: &mut Engine<L>, old: Wanted, new: Wanted) {
    if old.config != new.config {
        engine.set_config(new.config.controller());
    }
    engine.set_on(new.state == PowerState::On);
}
