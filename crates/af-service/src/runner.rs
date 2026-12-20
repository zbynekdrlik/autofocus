//! The loop that feeds the engine with frames and follows what the operator wants.

use crate::api::{Service, Wanted};
use crate::engine::{Engine, Lens};
use af_api::Report;
use af_api::config::Config;
use af_core::controller::Frame;
use rig_service::PowerState;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where frames come from. Dropped while autofocus is off.
pub trait Frames {
    /// Wait for the next frame and measure it as `config` says. Returns its capture time in
    /// milliseconds, monotonic, and the measurement if there was something to measure. An error (also no frame for a while) closes the source.
    fn next(&mut self, config: &Config) -> Result<(u64, Option<Frame>), String>;
}

/// Sharpness changes with every frame; nobody reads it that fast.
const REPORT_EVERY: Duration = Duration::from_millis(200);
const RETRY_AFTER: Duration = Duration::from_secs(1);

/// Run on a thread of its own, entered into the tokio runtime.
pub fn run<F: Frames>(
    service: &Arc<Service>,
    lens: impl Lens,
    mut open: impl FnMut() -> Result<F, String>,
) -> Infallible {
    let runtime = tokio::runtime::Handle::current();
    let mut wanted = service.wanted();
    let mut now = *wanted.borrow_and_update();
    let mut engine = Engine::new(lens, now.config.controller());
    engine.set_on(now.state == PowerState::On);
    let mut frames = None;
    let mut shown: Option<(Instant, Report)> = None;
    loop {
        let report = engine.report();
        let due = shown.as_ref().is_none_or(|(at, old)| {
            at.elapsed() >= REPORT_EVERY
                || (old.activity, &old.problem) != (report.activity, &report.problem)
        });
        if due {
            service.publish(report.clone());
            shown = Some((Instant::now(), report));
        }

        if now.state == PowerState::Off {
            frames = None;
            // The sender lives in `service`, so this only returns on a change.
            if runtime.block_on(wanted.changed()).is_ok() {
                wanted.mark_changed();
            }
        }
        if wanted.has_changed().unwrap_or(false) {
            let new = *wanted.borrow_and_update();
            follow(&mut engine, now, new);
            now = new;
            continue;
        }

        let result = match &mut frames {
            Some(source) => {
                F::next(source, &now.config).map(|(at, frame)| engine.on_frame(at, frame))
            }
            None => open().map(|source| frames = Some(source)),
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
