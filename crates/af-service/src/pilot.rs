//! Chooses who steers: with the face size the [`Guide`], otherwise the [`Controller`], which has
//! to search.

use af_core::controller::{Activity, Config, Controller, Frame, OnAir};
use af_core::guide::{self, Guide};

pub struct Pilot {
    guide: Guide,
    controller: Controller,
    /// The guide steers.
    guided: bool,
    /// The largest travel is measured from here: where it was switched on, or where the operator
    /// put the focus last. Nothing else moves it, or the limit would creep along.
    anchor: f64,
    max_travel: f64,
}

impl Pilot {
    pub fn new(config: Config) -> Self {
        let guide = guide::Config {
            lens: config.lens,
            probe: config.probe,
            max_travel: config.max_travel,
            delay_ms: config.delay_ms,
            ..guide::Config::default()
        };
        Self {
            guide: Guide::new(guide),
            controller: Controller::new(config),
            // Until a picture says otherwise: without a face only the guide looks for one.
            guided: true,
            anchor: 0.0,
            max_travel: config.max_travel,
        }
    }

    /// Switched on at this focus position, which may be out of focus.
    pub fn switched_on(&mut self, focus: f64) {
        self.anchor = focus;
        // The zoom may have moved while it was off, and nobody knows from where.
        self.guide.forget_zoom();
        self.take_over(focus);
        self.guide.ask();
    }

    /// The operator chose this focus position.
    pub fn operator(&mut self, focus: f64) {
        self.anchor = focus;
        self.keep(focus);
    }

    /// Another person, and not by the operator.
    pub fn another_by_itself(&mut self) {
        self.guide.another_by_itself();
    }

    /// Whether the lens stays where the operator has set it.
    pub fn keeps_choice(&self) -> bool {
        self.guided && self.guide.keeps_choice()
    }

    /// The lens is at this position, but nobody wanted it there: it was zoomed.
    pub fn lens_is_at(&mut self, now: u64, focus: f64) {
        if self.guided {
            self.guide.lens_is_at(now, focus);
        } else {
            self.take_over(focus);
        }
    }

    /// Go on after a break with the lens at this position. After a `short` one the operator still
    /// wants what they have just asked for.
    pub fn again(&mut self, focus: f64, short: bool) {
        if (focus - self.anchor).abs() > self.max_travel {
            // Autofocus never goes there, so the operator did.
            self.anchor = focus;
        }
        // Nobody chose this picture, so it may be out of focus. The controller finds out by itself
        // when it gets blurred, the guide has to be told not to trust it.
        if short {
            self.guide.go_on(focus);
        } else {
            self.guide.take_over(focus);
        }
        self.controller.enable(focus);
        self.hold_anchor();
    }

    /// The same after the operator has turned the lens and zoomed at once.
    pub fn turned_and_zoomed(&mut self, focus: f64) {
        self.again(focus, false);
        self.guide.turned_and_zoomed();
    }

    fn take_over(&mut self, focus: f64) {
        self.guide.take_over(focus);
        self.controller.take_over(focus);
        self.hold_anchor();
    }

    fn keep(&mut self, focus: f64) {
        self.guide.enable(focus);
        self.controller.enable(focus);
        self.hold_anchor();
    }

    fn hold_anchor(&mut self) {
        self.guide.set_anchor(self.anchor);
        self.controller.set_anchor(self.anchor);
    }

    /// Who sees the picture from now on. Only the guide knows how to be careful.
    pub fn on_air(&mut self, on_air: OnAir) {
        self.guide.on_air(on_air);
    }

    /// Take a reading of the zoom, whoever steers.
    pub fn read_zoom(&mut self, focal_length: f64) {
        self.guide.read_zoom(focal_length);
    }

    pub fn disable(&mut self) {
        self.guide.disable();
        self.controller.disable();
    }

    /// There is nothing to measure. Returns where the lens should go, if anywhere.
    pub fn pause(&mut self, now: u64, zooming: bool) -> Option<f64> {
        if self.guided {
            self.guide.pause(now, zooming)
        } else {
            self.controller.pause()
        }
    }

    /// There is still nothing to measure. `detail` is the sharpness of the place where the person
    /// was. Returns where the lens should look.
    pub fn look_around(&mut self, now: u64, detail: Option<f64>, zooming: bool) -> Option<f64> {
        if self.guided {
            let next = self.guide.look_around(now, detail, zooming);
            if next.is_some() && !zooming {
                tracing::info!(next, detail, "search without a face");
            }
            next
        } else {
            None
        }
    }

    /// The lost person may be a blurred face of this size. Returns where the lens should go to see.
    pub fn guess(&mut self, now: u64, size: f64, zooming: bool) -> Option<f64> {
        if !self.guided {
            return self.controller.pause();
        }
        let next = self.guide.guess(now, size, zooming);
        if next.is_some() {
            tracing::info!(next, size, "is it the lost person?");
        }
        next
    }

    /// There is something to measure again, with the lens at this position.
    pub fn resume(&mut self, focus: f64) {
        // The guide remembers the person, the controller has to look again.
        if !self.guided {
            self.take_over(focus);
        }
    }

    /// The button was pressed: another person, or the same one looked at again.
    pub fn another_person(&mut self) {
        self.guide.another_person();
    }

    /// By how much the zoom makes the detail of a face coarser.
    pub fn zoom_coarser(&self) -> f64 {
        self.guide.zoom_coarser()
    }

    /// Sure of a focus that it found by itself, not one that the operator chose.
    pub fn sure(&self) -> bool {
        self.guided && self.guide.sure()
    }

    pub fn activity(&self) -> Activity {
        if self.guided {
            self.guide.activity()
        } else {
            self.controller.activity()
        }
    }

    /// One line for each place of a search that was measured: a trace of the lens alone does not
    /// tell why it went on from there. `next` is where it goes now.
    fn log_search(&mut self, frame: &Frame, back: bool, next: Option<f64>) {
        if let Some(place) = self.guide.looked() {
            tracing::info!(
                ?place,
                next,
                size = frame.size,
                zoom = frame.zoom,
                back,
                "search"
            );
        }
    }

    /// Take one frame of the person turned away.
    pub fn on_back(&mut self, now: u64, frame: Frame) -> Option<f64> {
        if self.guided && frame.size.is_some() {
            let target = self.guide.on_back(now, frame);
            self.log_search(&frame, true, target);
            target
        } else {
            // Without the size nobody knows how far they are: hold.
            self.pause(now, frame.zooming)
        }
    }

    /// Take one frame with the lens at `focus`. Returns where the lens should go, if anywhere.
    pub fn on_frame(&mut self, now: u64, frame: Frame, focus: f64) -> Option<f64> {
        let guided = frame.size.is_some();
        if guided != self.guided {
            tracing::info!(guided, "steering changed");
            self.guided = guided;
            self.take_over(focus);
        }
        if guided {
            let target = self.guide.on_frame(now, frame);
            self.log_search(&frame, false, target);
            target
        } else {
            self.controller.on_frame(now, frame)
        }
    }
}
