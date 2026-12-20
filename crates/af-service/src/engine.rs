//! Joins the controller with the lens: follows the operator and survives a lost camera.

use crate::eye::Sight;
use crate::pilot::Pilot;
use af_api::{Activity, Report};
use af_core::controller;
use std::collections::VecDeque;

/// Something that can tell and set the focus position, `0..1`.
pub trait Lens {
    fn position(&self) -> Result<f64, String>;
    fn move_to(&self, focus: f64) -> Result<(), String>;
}

/// How often the position of a resting lens is read, and a lost lens is tried again.
const READ_EVERY_MS: u64 = 1000;
/// The position read this long after a command is the final one (measured: 40-80 ms).
const READABLE_MS: u64 = 150;
/// After the operator moved the lens, autofocus keeps its hands off for this long, and reads the
/// position this often to see whether they still turn it.
const HANDS_OFF_MS: u64 = 1500;
const WATCH_EVERY_MS: u64 = 200;
/// The camera drops a command that comes sooner after another one, although it answers as if it
/// had taken it: at 30 ms one of 8 was lost on cam5, at 45 ms none.
const COMMAND_GAP_MS: u64 = 60;
/// Frames farther apart than this are a break: what was learnt before no longer holds.
const BREAK_MS: u64 = 1000;
/// After a movement of the zoom was noticed, the lens may ignore commands for this long, without an
/// error (measured on the cam5 lens: 2 s after the last step it took 99 %).
const DEAF_MS: u64 = 2500;
/// While the zoom moves, that lens also moves its focus by itself. It has stopped this long after
/// the movement was noticed. If the position changes later, somebody turns the focus.
const DRIFTS_MS: u64 = 300;
/// So many commands fit into the time that the lens is deaf.
const SENT: usize = 16;
/// A smaller change of the focal length is no zooming.
const ZOOMED_MM: f64 = 2.0;
/// The lens settles within 0.0001 of a command and its smallest step is 0.0006. A bigger
/// difference means that somebody else moved it.
const MOVED: f64 = 0.0015;

pub struct Engine<L> {
    lens: L,
    pilot: Pilot,
    on: bool,
    focus: Option<f64>,
    last_frame: Option<u64>,
    last_move: u64,
    /// A command that has to wait for [`COMMAND_GAP_MS`].
    waiting: Option<f64>,
    /// There is no face to measure.
    no_face: bool,
    next_read: u64,
    /// The operator has moved the lens just now.
    hands_off_until: u64,
    hands_off: bool,
    /// The position as it was read last, and when.
    real: Option<(u64, f64)>,
    /// The last commands.
    sent: VecDeque<f64>,
    /// The focal length that changes are counted from.
    zoom: Option<f64>,
    /// When the last movement of the zoom was noticed.
    zoomed_at: Option<u64>,
    /// Switched on, but the focus was not checked yet.
    fresh: bool,
    sharpness: Option<f64>,
    moves: u64,
    problem: Option<String>,
}

impl<L: Lens> Engine<L> {
    pub fn new(lens: L, config: controller::Config) -> Self {
        Self {
            lens,
            pilot: Pilot::new(config),
            on: false,
            focus: None,
            last_frame: None,
            last_move: 0,
            waiting: None,
            no_face: false,
            next_read: 0,
            hands_off_until: 0,
            hands_off: false,
            real: None,
            sent: VecDeque::new(),
            zoom: None,
            zoomed_at: None,
            fresh: false,
            sharpness: None,
            moves: 0,
            problem: None,
        }
    }

    /// Switch on or off. Switching on starts from where the lens is.
    pub fn set_on(&mut self, on: bool) {
        if on != self.on {
            tracing::info!(on, "autofocus switched");
            self.on = on;
            self.fresh = on;
            self.start_over();
            self.problem = None;
        }
    }

    /// Take new settings. The region may have changed too, so autofocus starts over.
    pub fn set_config(&mut self, config: controller::Config) {
        self.pilot = Pilot::new(config);
        self.start_over();
    }

    /// No frame arrives: say why.
    pub fn no_frames(&mut self, why: &str) {
        if self.on {
            self.start_over();
            self.fail(why.to_owned());
        }
    }

    /// Take one frame captured at `now` (milliseconds, monotonic).
    pub fn on_frame(&mut self, now: u64, sight: Sight) {
        if !self.on {
            return;
        }
        self.sharpness = match sight {
            Sight::Measured(frame) => Some(frame.sharpness),
            Sight::NoFace { .. } => None,
        };
        let back = self.last_frame.is_some_and(|last| now < last);
        let gap = self.last_frame.map_or(0, |last| now.abs_diff(last));
        if back || gap > BREAK_MS {
            tracing::warn!(gap, back, "break in the frames, starting over");
            self.start_over();
            self.last_move = 0;
            self.hands_off_until = 0;
            self.zoomed_at = None;
        }
        self.last_frame = Some(now);
        let zoom = match sight {
            Sight::Measured(frame) => frame.zoom,
            Sight::NoFace { zoom, .. } => zoom,
        };
        if let Some(zoom) = zoom {
            self.pilot.read_zoom(zoom);
            self.notice_zoom(now, zoom);
        }
        if self.read_is_due(now) && !self.read(now) {
            return;
        }
        if now < self.hands_off_until {
            self.hands_off = true;
            return;
        }
        if std::mem::take(&mut self.hands_off)
            && let Some(focus) = self.focus
        {
            tracing::info!(focus, "the operator chose this focus");
            self.pilot.operator(focus);
        }
        if let Some(target) = self.waiting
            && now >= self.last_move + COMMAND_GAP_MS
        {
            self.move_to(now, target);
        }
        let Some(focus) = self.focus else {
            return;
        };
        let target = match sight {
            Sight::Measured(frame) => {
                if std::mem::take(&mut self.no_face) {
                    self.pilot.resume(self.waiting.unwrap_or(focus));
                }
                self.pilot.on_frame(now, frame, focus)
            }
            Sight::NoFace {
                detail, zooming, ..
            } => {
                if std::mem::replace(&mut self.no_face, true) {
                    self.pilot.look_around(now, detail, zooming)
                } else {
                    self.pilot.pause(now, zooming)
                }
            }
        };
        if let Some(target) = target
            && self.lens_is_ours(now)
        {
            self.command(now, target);
        }
    }

    fn notice_zoom(&mut self, now: u64, focal_length: f64) {
        let from = *self.zoom.get_or_insert(focal_length);
        if (focal_length - from).abs() < ZOOMED_MM {
            return;
        }
        self.zoom = Some(focal_length);
        self.zoomed_at = Some(now);
        if now < self.hands_off_until
            && let Some(focus) = self.focus
        {
            // It was not the operator's hand but the zoom, which is read a little late.
            self.hands_off_until = 0;
            self.hands_off = false;
            self.pilot.lens_is_at(now, focus);
        }
    }

    /// The lens is not where it was sent. Whether it does that by itself because of the zoom.
    fn lens_went_by_itself(&self, now: u64, real: f64, before: Option<(u64, f64)>) -> bool {
        let Some(zoomed) = self.zoomed_at.filter(|at| now < at + DEAF_MS) else {
            return false;
        };
        let turned = before.is_some_and(|(at, position)| {
            at >= zoomed + DRIFTS_MS && (position - real).abs() > MOVED
        });
        // It may also have taken one of the commands before the last one.
        let sent = self.sent.iter().any(|s| (s - real).abs() <= MOVED);
        !turned || sent
    }

    /// Before a command: whether the lens still is where autofocus left it. The picture also
    /// changes when the operator turns the focus, and nobody may pull it out of their hand.
    fn lens_is_ours(&mut self, now: u64) -> bool {
        let readable = self.waiting.is_none() && now >= self.last_move + READABLE_MS;
        if !readable {
            return true;
        }
        let before = self.focus;
        self.read(now) && (self.focus == before || now >= self.hands_off_until)
    }

    /// Send a command, or keep it until the camera takes it. A newer one replaces it.
    fn command(&mut self, now: u64, target: f64) {
        if self.moves > 0 && now < self.last_move + COMMAND_GAP_MS {
            self.waiting = Some(target);
        } else {
            self.move_to(now, target);
        }
    }

    fn move_to(&mut self, now: u64, target: f64) {
        self.waiting = None;
        match self.lens.move_to(target) {
            Ok(()) => {
                tracing::debug!(target, "focus moved");
                self.focus = Some(target);
                self.sent.push_back(target);
                if self.sent.len() > SENT {
                    self.sent.pop_front();
                }
                self.last_move = now;
                self.moves += 1;
            }
            Err(e) => self.lose_lens(now, e),
        }
    }

    pub fn report(&self) -> Report {
        let activity = match (self.on, self.focus, self.pilot.activity()) {
            (false, _, _) => Activity::Off,
            (true, Some(_), _) if self.no_face => Activity::NoFace,
            (true, None, _) | (true, _, controller::Activity::Off) => Activity::Waiting,
            (true, _, controller::Activity::Holding) => Activity::Holding,
            (true, _, controller::Activity::Searching) => Activity::Searching,
        };
        Report {
            activity,
            focus: self.focus,
            sharpness: self.sharpness,
            moves: self.moves,
            problem: self.problem.clone(),
        }
    }

    fn read_is_due(&self, now: u64) -> bool {
        let readable = self.waiting.is_none() && now >= self.last_move + READABLE_MS;
        now >= self.next_read && (self.focus.is_none() || readable)
    }

    /// Read the lens position. Returns whether it answered.
    fn read(&mut self, now: u64) -> bool {
        self.next_read = now + READ_EVERY_MS;
        let real = match self.lens.position() {
            Ok(real) => real,
            Err(e) => {
                self.lose_lens(now, e);
                return false;
            }
        };
        self.problem = None;
        let before = self.real.replace((now, real));
        match self.focus {
            Some(expected) if (real - expected).abs() <= MOVED => {}
            Some(_) if self.lens_went_by_itself(now, real, before) => {
                self.pilot.lens_is_at(now, real);
                self.focus = Some(real);
                self.waiting = None;
            }
            Some(expected) => {
                // The operator, or the zoom: the next half second tells.
                tracing::info!(real, expected, "the lens was moved");
                self.focus = Some(real);
                self.waiting = None;
                self.hands_off_until = now + HANDS_OFF_MS;
            }
            None => {
                tracing::info!(real, "starting from the lens position");
                if std::mem::take(&mut self.fresh) {
                    self.pilot.switched_on(real);
                } else {
                    self.pilot.again(real);
                }
                self.focus = Some(real);
            }
        }
        if now < self.hands_off_until {
            self.next_read = now + WATCH_EVERY_MS;
        }
        true
    }

    fn lose_lens(&mut self, now: u64, why: String) {
        self.start_over();
        self.last_frame = Some(now);
        self.next_read = now + READ_EVERY_MS;
        self.fail(why);
    }

    fn start_over(&mut self) {
        self.pilot.disable();
        self.waiting = None;
        self.no_face = false;
        self.focus = None;
        self.real = None;
        self.sharpness = None;
        self.last_frame = None;
        self.next_read = 0;
    }

    fn fail(&mut self, why: String) {
        if self.problem.as_ref() != Some(&why) {
            tracing::warn!(why, "autofocus waits");
            self.problem = Some(why);
        }
    }
}
