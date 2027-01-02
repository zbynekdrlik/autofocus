//! Joins the controller with the lens: follows the operator and survives a lost camera.

use crate::eye::Sight;
use crate::meter::Meter;
use crate::pilot::Pilot;
use af_api::{Activity, Report};
use af_core::controller::{self, OnAir};
use std::collections::VecDeque;
use std::time::Instant;

/// Something that can tell and set the focus position, `0..1`.
pub trait Lens {
    fn position(&self) -> Result<f64, String>;
    fn move_to(&self, focus: f64) -> Result<(), String>;
}

/// A lens that does not answer is tried again after this long.
const RETRY_MS: u64 = 1000;
/// Except the first time: one lost answer is no lost lens.
const ONCE_MORE_MS: u64 = 50;
/// How often the position of a resting lens is read. The operator's hand is noticed this late.
const READ_EVERY_MS: u64 = 500;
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
/// Pictures come, but none could be read for this long: tell it.
const BUSY_MS: u64 = 5000;
/// After a movement of the zoom was noticed, the lens may ignore commands for this long, without an
/// error (measured on the cam5 lens: 2 s after the last step it took 99 %).
const DEAF_MS: u64 = 2500;
/// While the zoom moves, that lens also moves its focus by itself. It has stopped this long after
/// the movement was noticed. If the position changes later, somebody turns the focus.
const DRIFTS_MS: u64 = 300;
/// A movement of the zoom is noticed at most this long after it began.
const ZOOM_LAG_MS: u64 = 700;
/// The lens drifts by less than this much, and this much for each millimetre of zooming (measured:
/// up to 0.0007). What moved it farther was a hand.
const DRIFT: f64 = 0.002;
const DRIFT_PER_MM: f64 = 0.001;
/// A smaller change of the focal length is no zooming.
const ZOOMED_MM: f64 = 2.0;
/// Zoomed farther than this right after the operator's hand, the lens has drifted away from the
/// focus they chose.
const FAR_MM: f64 = 12.0;
/// A zoom drags the lens this far at most before it is told (cam5 on 23.12.2026: 0.005 at once).
/// With 0.010 and more a focus turned by hand between two zooms was lost in the simulation.
const DRAGGED: f64 = 0.008;
/// A sharp face is logged this often.
const NOTE_EVERY_MS: u64 = 5000;
/// While it is off and the panels are watched, the position is read this often. A quick turn by
/// hand takes about half a second.
const LOOK_EVERY_MS: u64 = 66;
const MAX_PAUSE_MS: u64 = 10_000;
/// A camera that did not tell its lens for this long was perhaps switched off and on. A picture
/// that breaks off on cam5 is back within 3 s.
const AWAY_MS: u64 = 5000;
/// After a break of up to this long (cam5 needs it) the operator still wants what they asked for.
const SHORT_BREAK_MS: u64 = 3000;
/// Its lens may go to its start by itself so long after that.
const WAKES_MS: u64 = 20_000;
/// The relay answers within 34 ms (measured on cam5 under load).
const SLOW_MS: u64 = 50;
/// Positions farther apart in time say nothing about the way between them.
const MAX_GAP_MS: u64 = 250;
/// The meter smooths over about one more picture.
const METER_MS: u64 = 33;
/// Positions are kept for this long, more than a picture can be late.
const KEEP_MS: u64 = 1000;
/// A lens that moved by less than this since the last reading has only not taken the command: it
/// is deaf during a zoom that is too small for the camera to tell. After so many times something
/// else is wrong, and it is left alone.
const DEAF_DRIFT: f64 = 0.003;
const DEAF_TIMES: u32 = 40;
/// The lens settles within 0.0001 of a command and its smallest step is 0.0006. A bigger
/// difference means that somebody else moved it.
const MOVED: f64 = 0.0015;

/// Of the text of an error the recording keeps the beginning.
const LONGEST: usize = 160;

/// What happened to the lens, for the recording.
#[derive(Debug, Clone, PartialEq)]
pub enum Happened {
    /// It is not where autofocus left it. A hand, or the zoom.
    Moved {
        to: f64,
    },
    /// The operator chose this focus.
    Chosen {
        focus: f64,
    },
    /// The relay or the camera did not answer, or refused.
    NoLens {
        why: String,
    },
    LensBack,
}

/// Where the engine is after a picture, for the recording.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// The position as the camera told it last, and the last command, each with the time of the
    /// answer on the clock of the pictures.
    pub told: Option<(u64, f64)>,
    pub sent: Option<(u64, f64)>,
    /// The sharpness that counts as sharp on the page. The guide has one of its own.
    pub expected: Option<f64>,
    pub activity: Activity,
    pub on_air: OnAir,
}

fn clock() -> u64 {
    frame_tap::monotonic_ns() / 1_000_000
}

pub struct Engine<L> {
    lens: L,
    pilot: Pilot,
    on_air: OnAir,
    on: bool,
    focus: Option<f64>,
    /// The position as it was read last, and how often in a row the lens has not gone where it was
    /// sent.
    real: Option<f64>,
    deaf: u32,
    /// The commands since then.
    sent: Vec<f64>,
    last_frame: Option<u64>,
    last_move: u64,
    /// A command that has to wait for [`COMMAND_GAP_MS`].
    waiting: Option<f64>,
    /// There is no face to measure.
    no_face: bool,
    next_read: u64,
    /// When a sharp face is logged again.
    next_note: u64,
    /// The operator has moved the lens just now.
    hands_off_until: u64,
    hands_off: bool,
    /// When the lens was moved first and last since autofocus keeps its hands off.
    moved_first: u64,
    /// When the lens position was last told.
    told: Option<u64>,
    /// When the camera came back after it had been away for long.
    came_back: Option<u64>,
    moved_last: u64,
    /// The zoom began to move at about the same time.
    moved_with_zoom: bool,
    /// Where the lens and the zoom were before that.
    moved_from: (f64, Option<f64>),
    /// The hand has stopped, and the pilot knows the focus it chose.
    settled: bool,
    /// Where the lens is for sure after a zoom: it has stopped drifting, or took a command. Any
    /// other position is the operator's.
    base: Option<f64>,
    /// The last command since the zoom moved, until the lens is seen to have taken it.
    untaken: Option<f64>,
    /// It was seen not to take it.
    ignored: bool,
    /// The focal length that changes are counted from.
    zoom: Option<f64>,
    /// When the last movement of the zoom was noticed.
    zoomed_at: Option<u64>,
    /// The focal length before that zoom began.
    zoomed_from: Option<f64>,
    /// Switched on, but the focus was not checked yet.
    fresh: bool,
    /// The operator has set the focus where the lens is, and other settings came after that.
    by_hand: bool,
    /// The button was pressed while the pilot could not be told: it was off, the relay was away or
    /// the operator had the lens in the hand.
    pressed: bool,
    /// The last reading of the position failed.
    failed: bool,
    sharpness: Option<f64>,
    /// For the people who watch.
    meter: Meter,
    /// While it is off: when the lens was where, and when it is read again.
    seen: VecDeque<(u64, f64)>,
    next_look: u64,
    /// The last answer with the position came late.
    slow: bool,
    /// The last picture had no face.
    lost: bool,
    /// It showed the person turned away.
    turned: bool,
    moves: u64,
    /// The picture is so much older than the position that is read with it.
    delay_ms: u64,
    /// Which lens is on the camera.
    kind: af_core::lens::Lens,
    /// No picture could be read since then.
    unread_since: Option<u64>,
    problem: Option<String>,
    /// For the recording.
    last_told: Option<(u64, f64)>,
    last_sent: Option<(u64, f64)>,
    no_lens: bool,
    happened: Vec<Happened>,
}

impl<L: Lens> Engine<L> {
    pub fn new(lens: L, config: controller::Config) -> Self {
        Self {
            lens,
            pilot: Pilot::new(config),
            on_air: OnAir::default(),
            on: false,
            focus: None,
            real: None,
            deaf: 0,
            sent: Vec::new(),
            last_frame: None,
            last_move: 0,
            waiting: None,
            no_face: false,
            next_read: 0,
            next_note: 0,
            hands_off_until: 0,
            hands_off: false,
            moved_first: 0,
            told: None,
            came_back: None,
            moved_last: 0,
            moved_with_zoom: false,
            moved_from: (0.0, None),
            settled: false,
            base: None,
            untaken: None,
            ignored: false,
            zoom: None,
            zoomed_at: None,
            zoomed_from: None,
            fresh: false,
            by_hand: false,
            pressed: false,
            failed: false,
            sharpness: None,
            meter: Meter::default(),
            seen: VecDeque::new(),
            next_look: 0,
            slow: false,
            lost: false,
            turned: false,
            moves: 0,
            delay_ms: config.delay_ms,
            kind: config.lens,
            problem: None,
            unread_since: None,
            last_told: None,
            last_sent: None,
            no_lens: false,
            happened: Vec::new(),
        }
    }

    /// What happened to the lens since the last call.
    pub fn happened(&mut self) -> Vec<Happened> {
        std::mem::take(&mut self.happened)
    }

    pub fn moment(&self) -> Moment {
        Moment {
            told: self.last_told,
            sent: self.last_sent,
            expected: self.meter.expected(),
            activity: self.activity(),
            on_air: self.on_air,
        }
    }

    fn note_no_lens(&mut self, why: &str) {
        if !std::mem::replace(&mut self.no_lens, true) {
            let why = why.chars().take(LONGEST).collect();
            self.happened.push(Happened::NoLens { why });
        }
    }

    /// Switch on or off. Switching on starts from where the lens is.
    pub fn set_on(&mut self, on: bool) {
        if on != self.on {
            tracing::info!(on, "autofocus switched");
            self.on = on;
            self.fresh = on;
            // The choice may come before the switch, then it counts for this start.
            self.pressed &= on;
            self.by_hand = false;
            self.hands_off = false;
            self.hands_off_until = 0;
            self.told = None;
            self.came_back = None;
            self.forget_zoom();
            self.start_over();
            if on {
                // It finds out by itself what is sharp. Off, that stays known for the operator.
                self.meter = Meter::default();
            }
            self.problem = None;
        }
    }

    /// Take new settings. The region may have changed too, so autofocus starts over.
    pub fn set_config(&mut self, config: controller::Config) {
        let another = self.on && self.kind != config.lens;
        self.by_hand |= another && (self.hands_off || self.pilot.keeps_choice());
        self.pilot = Pilot::new(config);
        self.pilot.on_air(self.on_air);
        self.delay_ms = config.delay_ms;
        // With the wrong lens nothing was found, so the search that switching on allows comes again.
        // But not when the operator has set the focus themselves.
        self.fresh |= another && !self.by_hand;
        self.kind = config.lens;
        self.meter = Meter::default();
        self.start_over();
    }

    /// Who sees the picture from now on.
    pub fn set_on_air(&mut self, on_air: OnAir) {
        let before = std::mem::replace(&mut self.on_air, on_air);
        if before != on_air {
            tracing::info!(?before, now = ?on_air, "who sees this camera");
            self.pilot.on_air(on_air);
        }
    }

    /// While it is off: read where the operator has turned the lens.
    fn look_at_lens(&mut self, now: u64) {
        if now < self.next_look && now + MAX_PAUSE_MS >= self.next_look {
            return;
        }
        let asked = Instant::now();
        let position = self.lens.position();
        // A relay that hangs may hold up only a tenth of the pictures.
        let took = asked.elapsed().as_millis() as u64;
        let slow = took > SLOW_MS;
        // One late answer may be this busy box, two are the relay.
        let hangs = std::mem::replace(&mut self.slow, slow) && slow;
        let pause = if hangs || position.is_err() {
            tracing::warn!(
                took,
                failed = position.is_err(),
                "the lens position came late"
            );
            (10 * took).clamp(RETRY_MS, MAX_PAUSE_MS)
        } else {
            LOOK_EVERY_MS
        };
        self.next_look = now + pause;
        match position {
            Ok(position) => self.seen.push_back((now, position)),
            Err(_) => self.seen.clear(),
        }
        // One from the future means that the clock was set back.
        self.seen.retain(|s| s.0 <= now && now - s.0 <= KEEP_MS);
    }

    /// While it is off: where the lens was when it took the picture that is measured `now`.
    fn lens_in_picture(&self, now: u64) -> Option<f64> {
        let at = now.checked_sub(self.delay_ms + METER_MS)?;
        let after = self.seen.iter().position(|s| s.0 >= at)?;
        let (&(t1, p1), &(t0, p0)) = (self.seen.get(after)?, self.seen.get(after.checked_sub(1)?)?);
        if t1 <= t0 || t1 - t0 > MAX_GAP_MS {
            return None;
        }
        Some(p0 + (p1 - p0) * (at - t0) as f64 / (t1 - t0) as f64)
    }

    /// Nobody watches while it is off.
    pub fn unwatch(&mut self) {
        self.meter.lose();
    }

    /// No frame arrives: say why.
    pub fn no_frames(&mut self, why: &str) {
        self.meter.lose();
        if self.on {
            // Not told since the box started: the camera is still to come.
            self.told.get_or_insert(0);
            self.start_over();
            self.fail(why.to_owned());
        }
    }

    /// The button chose another person: what was sharp for the one before says nothing about them.
    pub fn another_person(&mut self) {
        self.meter = Meter::default();
        self.press();
    }

    /// The same without the button. While the operator turns the focus, that counts.
    pub fn another_by_itself(&mut self) {
        self.meter = Meter::default();
        if self.on && self.focus.is_some() && !self.hands_off {
            self.pilot.another_by_itself();
        }
    }

    fn press(&mut self) {
        let in_hand = self
            .last_frame
            .is_some_and(|now| now < self.hands_off_until);
        if !self.on || self.focus.is_none() || in_hand {
            // The pilot is about to start from another focus, and that would forget it.
            self.pressed = true;
        } else {
            self.pilot.another_person();
        }
    }

    /// The button was pressed, and there is nobody else: the operator wants this person sharp.
    pub fn look_again(&mut self) {
        if self.on {
            self.press();
        }
    }

    /// Pictures come, but the box was too busy to read any for a while. That says nothing about the
    /// person, so the lens rests and nothing is forgotten.
    pub fn unread(&mut self, now: u64) {
        self.meter.lose();
        if !self.on {
            return;
        }
        let last = self.last_frame.filter(|last| *last <= now);
        if now.saturating_sub(*self.unread_since.get_or_insert(last.unwrap_or(now))) > BUSY_MS {
            self.fail("this box is too busy to read the frames in time".into());
        }
        // The camera was there all the time.
        self.told = self.told.map(|_| now);
        // After a real break the next picture starts over.
        if last.is_some_and(|last| now - last <= BREAK_MS) {
            self.last_frame = Some(now);
        }
    }

    /// Take one frame captured at `now` (milliseconds, monotonic).
    pub fn on_frame(&mut self, now: u64, sight: Sight) {
        if !self.on {
            // Only for the people who watch. The lens belongs to the operator: it is read, never
            // moved.
            match sight {
                Sight::Measured(frame) => {
                    if frame.size.is_some() {
                        self.look_at_lens(now);
                    }
                    self.meter
                        .read_by_hand(now, &frame, self.lens_in_picture(now), self.kind);
                }
                // The operator sees a back, and only a face shows how sharp it can be.
                Sight::Back(_) | Sight::NoFace { .. } | Sight::Guess { .. } => {
                    self.meter.no_face(now);
                }
            }
            return;
        }
        self.sharpness = match sight {
            Sight::Measured(frame) | Sight::Back(frame) => Some(frame.sharpness),
            Sight::NoFace { .. } | Sight::Guess { .. } => None,
        };
        self.lost = matches!(sight, Sight::NoFace { .. } | Sight::Guess { .. });
        self.turned = matches!(sight, Sight::Back(_));
        let back = self.last_frame.is_some_and(|last| now < last);
        let gap = self.last_frame.map_or(0, |last| now.abs_diff(last));
        if back || gap > BREAK_MS {
            tracing::warn!(gap, back, "break in the frames, starting over");
            self.start_over();
            self.last_move = 0;
            self.hands_off_until = 0;
            self.next_note = 0;
            self.forget_zoom();
        }
        self.last_frame = Some(now);
        self.unread_since = None;
        let zoom = match sight {
            Sight::Measured(frame) | Sight::Back(frame) => frame.zoom,
            Sight::NoFace { zoom, .. } | Sight::Guess { zoom, .. } => zoom,
        };
        if let Some(zoom) = zoom {
            self.read_zoom(now, zoom);
        }
        if self.read_is_due(now) && !self.read(now) {
            return;
        }
        // Before anything returns: the operator needs it most while they turn the focus.
        match sight {
            Sight::Measured(frame) => {
                let sure = now >= self.hands_off_until && self.pilot.sure();
                self.meter
                    .read(now, &frame, self.pilot.zoom_coarser(), sure);
                if sure && now >= self.next_note {
                    // To learn how the detail of a face depends on the zoom.
                    self.next_note = now + NOTE_EVERY_MS;
                    let (sharpness, size, zoom) = (frame.sharpness, frame.size, frame.zoom);
                    tracing::info!(sharpness, size, zoom, focus = self.focus, "sharp face");
                }
            }
            Sight::Back(frame) => self.meter.read_back(now, &frame),
            Sight::NoFace { .. } | Sight::Guess { .. } => self.meter.no_face(now),
        }
        if now < self.hands_off_until {
            self.forgive_drift(now);
        }
        if now < self.hands_off_until {
            self.hands_off = true;
            return;
        }
        if std::mem::take(&mut self.hands_off)
            && !self.settled
            && let Some(focus) = self.focus
        {
            let far = |from: Option<f64>| {
                self.zoom
                    .zip(from)
                    .is_some_and(|(to, from)| (to - from).abs() > FAR_MM)
            };
            // A long zoom drags the lens along in several goes, and each may have looked like the
            // beginning. A longer way than that was a hand.
            let dragged = (focus - self.moved_from.0).abs() <= DRAGGED
                && self
                    .zoomed_at
                    .is_some_and(|at| self.moved_first < at + DRIFTS_MS);
            if far(self.moved_from.1) || (dragged && far(self.zoomed_from)) {
                tracing::info!(
                    focus,
                    "the lens was turned and zoomed, nobody chose this focus"
                );
                self.pilot.turned_and_zoomed(focus);
            } else {
                self.chosen(focus);
            }
        }
        if self.focus.is_some() && std::mem::take(&mut self.pressed) {
            // After the hand: the last word was the button.
            self.pilot.another_person();
        }
        if let Some(target) = self.waiting
            && now >= self.last_move + COMMAND_GAP_MS
        {
            self.move_to(now, target);
        }
        let Some(focus) = self.focus else {
            return;
        };
        // Until the lens obeys, there is nothing to learn from the picture.
        let ignored = self.ignored && self.just_zoomed(now);
        let target = match sight {
            Sight::Measured(mut frame) => {
                frame.zooming |= ignored;
                if std::mem::take(&mut self.no_face) {
                    self.pilot.resume(self.waiting.unwrap_or(focus));
                }
                self.pilot.on_frame(now, frame, focus)
            }
            Sight::Back(mut frame) => {
                frame.zooming |= ignored;
                if std::mem::take(&mut self.no_face) {
                    self.pilot.resume(self.waiting.unwrap_or(focus));
                }
                self.pilot.on_back(now, frame)
            }
            Sight::Guess { size, zooming, .. } => {
                self.no_face = true;
                self.pilot.guess(now, size, zooming || ignored)
            }
            Sight::NoFace {
                detail, zooming, ..
            } => {
                let zooming = zooming || ignored;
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

    /// Take a reading of the zoom. It comes a little late, so what happened to the lens just before
    /// may have been the zoom.
    fn read_zoom(&mut self, now: u64, focal_length: f64) {
        if self.zoom.is_none() {
            // Switched on, maybe right after a zoom.
            self.zoomed_at = Some(now);
            self.zoomed_from = Some(focal_length);
        }
        let from = *self.zoom.get_or_insert(focal_length);
        if (focal_length - from).abs() < ZOOMED_MM {
            self.pilot.read_zoom(focal_length);
            return;
        }
        if !self.just_zoomed(now) {
            self.untaken = None;
            self.zoomed_from = Some(from);
        }
        self.zoom = Some(focal_length);
        self.zoomed_at = Some(now);
        self.base = None;
        self.next_read = now;
        let Some(focus) = self.focus.filter(|_| now < self.hands_off_until) else {
            self.pilot.read_zoom(focal_length);
            return;
        };
        if self.settled {
            self.pilot.read_zoom(focal_length);
            self.hands_on(now, focus);
            return;
        }
        self.pilot.read_zoom(focal_length);
        self.moved_with_zoom |= now < self.moved_first + ZOOM_LAG_MS;
        self.forgive_drift(now);
    }

    /// Autofocus keeps its hands off, but the zoom explains where the lens went: go on.
    /// The zoom is read later than the lens, so this may come out only at the next reading.
    fn forgive_drift(&mut self, now: u64) {
        let (Some(focus), Some(zoom)) = (self.focus, self.zoom) else {
            return;
        };
        let (was, zoom_was) = self.moved_from;
        let zoomed = (zoom - zoom_was.unwrap_or(zoom)).abs();
        let drifted = (focus - was).abs() <= DRIFT + DRIFT_PER_MM * zoomed;
        if self.moved_with_zoom && drifted {
            self.hands_on(now, focus);
        }
    }

    fn hands_on(&mut self, now: u64, focus: f64) {
        self.hands_off_until = 0;
        self.hands_off = false;
        self.moved_with_zoom = false;
        self.pilot.lens_is_at(now, focus);
    }

    /// The zoom moved a moment ago: the lens may drift and ignore commands.
    fn just_zoomed(&self, now: u64) -> bool {
        self.zoomed_at.is_some_and(|at| now < at + DEAF_MS)
    }

    /// After a zoom: learn where the lens is for sure, and whether it obeys.
    fn find_base(&mut self, now: u64, real: f64) {
        let taken = self.untaken.is_some_and(|f| (f - real).abs() <= MOVED);
        if taken {
            self.untaken = None;
        }
        self.ignored = self.untaken.is_some();
        let rests = self.zoomed_at.is_some_and(|at| now >= at + DRIFTS_MS);
        if taken || (self.base.is_none() && rests) {
            self.base = Some(real);
        }
    }

    /// The lens is not where it was sent. Whether it does that by itself because of the zoom.
    fn lens_went_by_itself(&mut self, now: u64, real: f64) -> bool {
        if !self.just_zoomed(now) {
            return false;
        }
        self.find_base(now, real);
        self.base.is_none_or(|base| (base - real).abs() <= MOVED)
    }

    /// Before a command: whether the lens still is where autofocus left it. The picture also
    /// changes when the operator turns the focus, and nobody may pull it out of their hand.
    fn lens_is_ours(&mut self, now: u64) -> bool {
        let readable = self.waiting.is_none() && now >= self.last_move + READABLE_MS;
        if !readable {
            return true;
        }
        let before = self.focus;
        if !self.read(now) {
            if let Some(focus) = self.focus {
                // It was not sent.
                self.pilot.lens_is_at(now, focus);
            }
            return false;
        }
        self.focus == before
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
                self.last_sent = Some((clock(), target));
                self.focus = Some(target);
                self.sent.push(target);
                if self.just_zoomed(now) {
                    self.next_read = self.next_read.min(now + READABLE_MS);
                    self.untaken = Some(target);
                }
                self.last_move = now;
                self.moves += 1;
            }
            Err(e) => self.lose_lens(now, e),
        }
    }

    fn activity(&self) -> Activity {
        match (self.on, self.focus, self.pilot.activity()) {
            (false, _, _) => Activity::Off,
            (true, Some(_), _) if self.no_face || self.lost => Activity::NoFace,
            (true, None, _) | (true, _, controller::Activity::Off) => Activity::Waiting,
            (true, _, controller::Activity::Holding) => Activity::Holding,
            (true, _, controller::Activity::Searching) => Activity::Searching,
        }
    }

    pub fn report(&self) -> Report {
        Report {
            activity: self.activity(),
            focus: self.focus,
            sharpness: self.sharpness,
            quality: self.meter.quality(),
            turned: self.turned,
            // Only the source of the frames can tell.
            unknown: false,
            moves: self.moves,
            problem: self.problem.clone(),
        }
    }

    fn read_is_due(&self, now: u64) -> bool {
        let readable = self.waiting.is_none() && now >= self.last_move + READABLE_MS;
        now >= self.next_read && (self.focus.is_none() || self.failed || readable)
    }

    /// Read the lens position. Returns whether it answered.
    fn read(&mut self, now: u64) -> bool {
        self.next_read = now + READ_EVERY_MS;
        let real = match self.lens.position() {
            Ok(real) => real,
            Err(e) if self.focus.is_some() && !std::mem::replace(&mut self.failed, true) => {
                // One lost answer says nothing about the lens. Another one does.
                self.note_no_lens(&e);
                tracing::warn!(e, "the lens position was not read, once more");
                self.next_read = now + ONCE_MORE_MS;
                return false;
            }
            Err(e) => {
                self.lose_lens(now, e);
                return false;
            }
        };
        self.failed = false;
        self.problem = None;
        self.last_told = Some((clock(), real));
        if std::mem::take(&mut self.no_lens) {
            self.happened.push(Happened::LensBack);
        }
        let away = self.told.replace(now).map(|told| now.abs_diff(told));
        if away.is_some_and(|away| away > AWAY_MS) {
            tracing::info!("the camera is back, its lens may go to its start");
            self.came_back = Some(now);
        }
        let elsewhere = self.focus.is_some_and(|f| (real - f).abs() > MOVED);
        // It stands where it stood before one of the commands since the last reading. A hand would
        // have moved it.
        let old = self.real.replace(real);
        let sent = std::mem::take(&mut self.sent);
        let target = self.focus.unwrap_or(real);
        let stood = !sent.is_empty()
            && old.iter().chain(&sent).any(|at| {
                // Clearly nearer to there than to where it was sent: a slow hand is not.
                let off = (at - real).abs();
                off < DEAF_DRIFT && off < 0.5 * (target - real).abs()
            });
        self.deaf = if elsewhere && stood { self.deaf + 1 } else { 0 };
        let by_itself =
            elsewhere && ((stood && self.deaf < DEAF_TIMES) || self.lens_went_by_itself(now, real));
        match self.focus {
            Some(expected) if (real - expected).abs() <= MOVED => {
                self.find_base(now, real);
                // Any sooner it may have been a zoom that is not noticed yet.
                let stood = now >= self.moved_last + ZOOM_LAG_MS && !self.just_zoomed(now);
                if now < self.hands_off_until && stood && !self.settled {
                    self.settled = true;
                    self.chosen(expected);
                }
            }
            Some(_) if by_itself => {
                self.pilot.lens_is_at(now, real);
                self.focus = Some(real);
                self.waiting = None;
            }
            Some(expected) => {
                // The operator, or the zoom: the next half second tells.
                tracing::info!(real, expected, "the lens was moved");
                if now >= self.hands_off_until || self.settled {
                    self.happened.push(Happened::Moved { to: real });
                    self.moved_first = now;
                    self.moved_with_zoom = false;
                    // After a zoom the lens may never have gone where it was sent.
                    let base = self.base.filter(|_| self.just_zoomed(now));
                    self.moved_from = (base.unwrap_or(expected), self.zoom);
                    self.settled = false;
                }
                self.moved_last = now;
                self.focus = Some(real);
                self.waiting = None;
                self.hands_off_until = now + HANDS_OFF_MS;
            }
            None => {
                tracing::info!(real, "starting from the lens position");
                if std::mem::take(&mut self.by_hand) {
                    self.pilot.operator(real);
                } else if std::mem::take(&mut self.fresh) {
                    self.pilot.switched_on(real);
                } else {
                    let short = away.is_some_and(|away| away <= SHORT_BREAK_MS);
                    self.pilot.again(real, short);
                }
                self.focus = Some(real);
            }
        }
        if now < self.hands_off_until || self.just_zoomed(now) {
            self.next_read = now + WATCH_EVERY_MS;
        }
        true
    }

    /// The lens was moved and rests now.
    fn chosen(&mut self, focus: f64) {
        let woke = self
            .came_back
            .is_some_and(|at| self.moved_first >= at && self.moved_first < at + WAKES_MS);
        if woke {
            tracing::info!(
                focus,
                "the camera was just switched on, nobody chose this focus"
            );
            self.pilot.again(focus, false);
        } else {
            tracing::info!(focus, "the operator chose this focus");
            self.happened.push(Happened::Chosen { focus });
            self.pilot.operator(focus);
        }
    }

    fn lose_lens(&mut self, now: u64, why: String) {
        self.note_no_lens(&why);
        self.told.get_or_insert(now);
        self.start_over();
        self.last_frame = Some(now);
        self.next_read = now + RETRY_MS;
        self.fail(why);
    }

    fn forget_zoom(&mut self) {
        self.zoom = None;
        self.zoomed_at = None;
        self.zoomed_from = None;
    }

    fn start_over(&mut self) {
        self.pilot.disable();
        self.waiting = None;
        self.no_face = false;
        self.focus = None;
        self.real = None;
        self.deaf = 0;
        self.sent.clear();
        self.base = None;
        self.untaken = None;
        self.ignored = false;
        self.sharpness = None;
        self.meter.lose();
        self.lost = false;
        self.turned = false;
        self.last_frame = None;
        self.unread_since = None;
        self.next_read = 0;
    }

    fn fail(&mut self, why: String) {
        if self.problem.as_ref() != Some(&why) {
            tracing::warn!(why, "autofocus waits");
            self.problem = Some(why);
        }
    }
}
