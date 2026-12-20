//! Chooses who steers: with the face size the [`Guide`], otherwise the [`Controller`], which has
//! to search.

use af_core::controller::{Activity, Config, Controller, Frame};
use af_core::guide::{self, Guide};

pub struct Pilot {
    guide: Guide,
    controller: Controller,
    /// The guide steers. It stays so while the size is missing for a moment.
    guided: bool,
}

impl Pilot {
    pub fn new(config: Config) -> Self {
        let guide = guide::Config {
            probe: config.probe,
            max_travel: config.max_travel,
            ..guide::Config::default()
        };
        Self {
            guide: Guide::new(guide),
            controller: Controller::new(config),
            guided: false,
        }
    }

    /// Switched on at this focus position, which may be out of focus.
    pub fn take_over(&mut self, focus: f64) {
        self.guide.enable(focus);
        self.controller.take_over(focus);
    }

    /// Go on from a position that the operator chose.
    pub fn enable(&mut self, focus: f64) {
        self.guide.enable(focus);
        self.controller.enable(focus);
    }

    pub fn disable(&mut self) {
        self.guide.disable();
        self.controller.disable();
    }

    /// There is nothing to measure. Returns where the lens should go, if anywhere.
    pub fn pause(&mut self, now: u64) -> Option<f64> {
        if self.guided {
            self.guide.pause(now)
        } else {
            self.controller.pause()
        }
    }

    /// There is still nothing to measure. `detail` is the sharpness of the place where the person
    /// was. Returns where the lens should look.
    pub fn look_around(&mut self, now: u64, detail: Option<f64>) -> Option<f64> {
        if self.guided {
            self.guide.look_around(now, detail)
        } else {
            None
        }
    }

    /// There is something to measure again, with the lens at this position.
    pub fn resume(&mut self, focus: f64) {
        // The guide remembers the person, the controller has to look again.
        if !self.guided {
            self.take_over(focus);
        }
    }

    pub fn activity(&self) -> Activity {
        if self.guided {
            self.guide.activity()
        } else {
            self.controller.activity()
        }
    }

    /// Take one frame with the lens at `focus`. Returns where the lens should go, if anywhere.
    pub fn on_frame(&mut self, now: u64, frame: Frame, focus: f64) -> Option<f64> {
        let guided = frame.size.is_some();
        if guided != self.guided {
            tracing::info!(guided, "steering changed");
            self.guided = guided;
            self.enable(focus);
        }
        if guided {
            self.guide.on_frame(now, frame)
        } else {
            self.controller.on_frame(now, frame)
        }
    }
}
