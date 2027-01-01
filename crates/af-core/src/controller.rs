//! Decides when the lens moves and where.
//!
//! [`Controller::on_frame`] takes the measurements of each frame and returns a focus position when
//! the lens should move. Time is the capture time of the frame in milliseconds, on the same clock
//! for every call.

use crate::lens::Lens;
use crate::peak::{Peak, find_peak};

/// Tuning. Focus positions and distances are the camera's normalised `0..1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub lens: Lens,
    /// Distance of the two outer measurements from the middle one.
    pub probe: f64,
    /// Largest single move of the middle.
    pub max_step: f64,
    /// Focus never leaves this distance from where autofocus was switched on.
    pub max_travel: f64,
    /// Change of the sharp focus position when the face gets twice as big. A start value, the
    /// controller learns from the sharp pictures it sees.
    pub size_gain: f64,
    /// Time from a command to the picture that shows it.
    pub delay_ms: u64,
    /// How long one position is measured.
    pub measure_ms: u64,
    /// Relative loss of sharpness that starts a search.
    pub drop: f64,
    /// How long the loss must last.
    pub drop_ms: u64,
    /// Relative difference of sharpness that says nothing.
    pub noise: f64,
    /// The longest rest between two searches that found nothing better.
    pub max_patience_ms: u64,
    /// Relative change of brightness that makes sharpness before and after it incomparable.
    pub light_change: f64,
    /// Rounds in a row without a peak before giving up until the next loss.
    pub max_lost: u32,
}

impl Default for Config {
    /// Values for the cam5 lens at the short end of its zoom, measured on 20.12.2026. The delay
    /// from a command to the picture was 65-104 ms.
    fn default() -> Self {
        Self {
            lens: Lens::default(),
            probe: 0.004,
            max_step: 0.012,
            max_travel: 0.12,
            size_gain: -0.095,
            delay_ms: 85,
            measure_ms: 50,
            drop: 0.12,
            drop_ms: 150,
            noise: 0.03,
            max_patience_ms: 4000,
            light_change: 0.25,
            max_lost: 8,
        }
    }
}

/// The lens still moves, and the delay varies by about this much.
const SETTLE_MS: u64 = 35;

impl Config {
    /// Frames captured this soon after a command may not show it yet.
    pub fn settle_ms(&self) -> u64 {
        self.delay_ms + SETTLE_MS
    }
}

/// What was measured in the chosen region of one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub sharpness: f64,
    /// Mean luma.
    pub brightness: f64,
    /// How big the face looks, in any unit that does not change with the zoom. It tells at once
    /// whether the person came nearer.
    pub size: Option<f64>,
    /// The focal length in millimetres, if it is known.
    pub zoom: Option<f64>,
    /// The zoom is moving, so a changed size says nothing about the distance.
    pub zooming: bool,
    /// How fast the face goes sideways, in pixels of the picture a second, 0 if nobody knows. It
    /// smears the picture, and that is no blur of the lens.
    pub across: f64,
}

/// Mean sharpness at one focus position, without the frames that may not show it yet.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Measurement {
    since: Option<u64>,
    sum: f64,
    frames: u32,
}

impl Measurement {
    /// Measure the position commanded at `now`.
    fn commanded(now: u64) -> Self {
        Self {
            since: Some(now),
            ..Self::default()
        }
    }

    /// Add a frame. Returns the mean once the position has been measured long enough.
    fn add(&mut self, now: u64, sharpness: f64, cfg: &Config) -> Option<f64> {
        let since = *self.since.get_or_insert(now);
        let age = now.saturating_sub(since);
        if age < cfg.settle_ms() {
            return None;
        }
        self.sum += sharpness;
        self.frames += 1;
        (age >= cfg.settle_ms() + cfg.measure_ms).then(|| self.sum / f64::from(self.frames))
    }
}

/// What the rounds before say about a moving subject.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Track {
    /// The peak of the round before, if it found one.
    peak: Option<f64>,
    /// How far the peak moves from one measurement to the next.
    drift: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Off,
    /// The lens has just stopped: learn how sharp the picture is.
    Settle(Measurement),
    /// The lens stands still and the picture is watched.
    Hold {
        reference: f64,
        smooth: f64,
        low_since: Option<u64>,
    },
    /// Measuring before, at and behind `centre` in the direction of the subject; `done` holds the
    /// finished measurements.
    Search {
        done: [f64; 3],
        index: usize,
        current: Measurement,
        /// Rounds in a row that did not find the peak.
        lost: u32,
        track: Track,
    },
}

/// Who sees the picture of this camera now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnAir {
    /// Nobody tells it.
    #[default]
    Unknown,
    /// Everybody.
    Program,
    /// It is the next one.
    Preview,
    No,
}

/// What autofocus is doing, for the status display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Off,
    Holding,
    Searching,
}

/// A peak found this close to the middle, in probe widths, means the subject stands still. Farther
/// away the subject is probably still moving, so the search goes on.
const RESTING: f64 = 0.2;

/// A picture at least this good, against the best one, is sharp.
const SHARP: f64 = 0.75;
/// The face size moves the focus when it says that it is this many probes away.
const FOLLOW: f64 = 1.4;
/// The relative loss of sharpness that starts a search while the face size guides the focus. A
/// face that turns loses more than the 8-12 % that would do without it.
const GUIDED_DROP: f64 = 0.3;
/// Change of the face size from which the controller learns, and how much.
const LEARN_FROM: f64 = 0.08;
const LEARN_WEIGHT: f64 = 0.3;

/// Part of the largest step taken when the peak is first found to be farther away.
const FIRST_STEP: f64 = 0.5;

/// The rest after the first search in vain. It doubles with each further one.
const PATIENCE_MS: u64 = 500;

/// Below this part of the best sharpness the picture is out of focus.
const BLURRED: f64 = 0.45;
/// How much farther a search looks after one that ended out of focus.
const WIDE: f64 = 2.5;
/// The best sharpness is forgotten in this time.
const FORGET_MS: f64 = 30_000.0;
/// Weight of the newest frame in the watched sharpness.
const SMOOTHING: f64 = 0.2;

/// The autofocus controller. It starts switched off.
#[derive(Debug, Clone)]
pub struct Controller {
    cfg: Config,
    state: State,
    anchor: f64,
    centre: f64,
    /// Where the subject moved last, `1.0` or `-1.0`. Positions are measured in this order, so the
    /// lens goes with the subject and not away from it.
    direction: f64,
    /// Brightness since the last light change.
    light: Option<f64>,
    /// Searches that found nothing better, in a row, and the time before which none follows. A
    /// face that turns or talks changes its sharpness all the time without losing focus.
    in_vain: u32,
    not_before: u64,
    /// The best sharpness of the last time, slowly forgotten. Sharpness is a ratio that is about
    /// the same for every face, so far below it the picture is out of focus.
    best: f64,
    seen: u64,
    /// The search looks farther, because the one before ended out of focus.
    wide: bool,
    size: Option<f64>,
    /// Focus position and face size of the last sharp picture.
    sharp: Option<(f64, f64)>,
    size_gain: f64,
    /// When the face size moved the focus last.
    followed: u64,
    /// Where the running search began.
    began: f64,
    /// Search as soon as the picture is steady: after a take-over, or because the subject may have
    /// moved during a light change.
    check: bool,
}

impl Controller {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            state: State::Off,
            anchor: 0.0,
            centre: 0.0,
            direction: 1.0,
            light: None,
            in_vain: 0,
            not_before: 0,
            best: 0.0,
            seen: 0,
            wide: false,
            size: None,
            sharp: None,
            size_gain: cfg.lens.gain(cfg.size_gain),
            followed: 0,
            began: 0.0,
            check: false,
        }
    }

    /// Switch on at the focus position the lens has now and check the focus once: the picture may
    /// be out of focus already.
    pub fn take_over(&mut self, focus: f64) {
        self.enable(focus);
        self.check = true;
    }

    /// Go on from a focus position that the operator chose, without checking it.
    pub fn enable(&mut self, focus: f64) {
        self.anchor = focus;
        self.centre = focus;
        self.light = None;
        self.in_vain = 0;
        self.not_before = 0;
        self.best = 0.0;
        self.wide = false;
        self.sharp = None;
        self.check = false;
        self.state = State::Settle(Measurement::default());
    }

    /// There is nothing to measure. Returns where the lens should go, if a search is cut short.
    /// Goes on with [`Controller::take_over`].
    pub fn pause(&mut self) -> Option<f64> {
        let searching = self.activity() == Activity::Searching;
        self.state = State::Off;
        searching.then_some(self.centre)
    }

    /// Measure the largest travel from here, not from where it was enabled last.
    pub fn set_anchor(&mut self, anchor: f64) {
        self.anchor = anchor;
    }

    /// Switch off. The lens stays where it is.
    pub fn disable(&mut self) {
        self.state = State::Off;
    }

    pub fn activity(&self) -> Activity {
        match self.state {
            State::Off => Activity::Off,
            State::Settle(_) | State::Hold { .. } => Activity::Holding,
            State::Search { .. } => Activity::Searching,
        }
    }

    /// Take one frame. Returns the position the lens should move to, if it should move.
    pub fn on_frame(&mut self, now: u64, frame: Frame) -> Option<f64> {
        let Frame {
            sharpness,
            brightness,
            size,
            zoom: _,
            zooming: _,
            across: _,
        } = frame;
        if self.state == State::Off || !sharpness.is_finite() || !brightness.is_finite() {
            return None;
        }
        self.size = size.filter(|s| s.is_finite() && *s > 0.0);
        let cfg = self.cfg;
        let expected = self.expected();
        let light = *self.light.get_or_insert(brightness);
        if (brightness - light).abs() > cfg.light_change * light {
            self.light = Some(brightness);
            self.check = true;
            let searching = self.activity() == Activity::Searching;
            let centre = self.rest(now);
            return searching.then_some(centre);
        }
        match &mut self.state {
            State::Off => None,
            State::Settle(m) => {
                let mean = m.add(now, sharpness, &cfg)?;
                self.learn(mean);
                if std::mem::take(&mut self.check) {
                    self.began = self.centre;
                    return Some(self.search(now, 0, Track::default()));
                }
                self.state = State::Hold {
                    reference: mean,
                    smooth: mean,
                    low_since: None,
                };
                None
            }
            State::Hold {
                reference,
                smooth,
                low_since,
            } => {
                *smooth += SMOOTHING * (sharpness - *smooth);
                *reference = reference.max(*smooth);
                let forgotten = now.saturating_sub(self.seen) as f64 / FORGET_MS;
                self.seen = now;
                self.best = (self.best * (1.0 - forgotten.min(1.0))).max(*smooth);
                let blurred = *smooth < self.best * BLURRED;
                // Follow the face size without any search.
                if let Some(expected) = expected
                    && (expected - self.centre).abs() > cfg.probe * FOLLOW
                    && now >= self.followed + cfg.settle_ms()
                {
                    *low_since = None;
                    self.followed = now;
                    self.centre = expected;
                    return Some(expected);
                }
                if now < self.followed + cfg.settle_ms() {
                    return None;
                }
                let drop = if expected.is_some() {
                    GUIDED_DROP
                } else {
                    cfg.drop
                };
                if !blurred && *smooth >= *reference * (1.0 - drop) {
                    *low_since = None;
                    return None;
                }
                let since = *low_since.get_or_insert(now);
                if now.saturating_sub(since) < cfg.drop_ms || now < self.not_before {
                    return None;
                }
                Some(self.begin(now))
            }
            State::Search {
                done,
                index,
                current,
                lost,
                track,
            } => {
                done[*index] = current.add(now, sharpness, &cfg)?;
                *index += 1;
                *current = Measurement::commanded(now);
                if *index < done.len() {
                    let offset = (*index as f64 - 1.0) * self.probe() * self.direction;
                    return Some(self.limit(self.centre + offset));
                }
                let (done, lost, track) = (*done, *lost, *track);
                Some(self.conclude(now, done, lost, track))
            }
        }
    }

    /// Where the focus should be, judged by how the face size changed since it was sharp.
    fn expected(&self) -> Option<f64> {
        let ((focus, then), now) = (self.sharp?, self.size?);
        Some(self.limit(focus + self.size_gain * (now / then - 1.0)))
    }

    /// The picture was measured at the centre: if it is sharp, remember the face size that goes
    /// with it, and learn from two such pictures.
    fn learn(&mut self, sharpness: f64) {
        self.best = self.best.max(sharpness);
        let Some(size) = self.size else {
            return;
        };
        if sharpness < self.best * SHARP {
            return;
        }
        if let Some((focus, then)) = self.sharp {
            let grown = size / then - 1.0;
            if grown.abs() > LEARN_FROM {
                let gain = (self.centre - focus) / grown;
                let own = self.cfg.lens.gain(self.cfg.size_gain);
                let gain = gain.clamp((3.0 * own).min(own / 3.0), (3.0 * own).max(own / 3.0));
                self.size_gain += LEARN_WEIGHT * (gain - self.size_gain);
            }
        }
        self.sharp = Some((self.centre, size));
    }

    /// Start a search for a lost focus, where the face size says it is. Returns the first position.
    fn begin(&mut self, now: u64) -> f64 {
        self.began = self.centre;
        if let Some(expected) = self.expected()
            && (expected - self.centre).abs() > self.cfg.probe
        {
            self.direction = (expected - self.centre).signum();
            self.centre = expected;
            self.wide = false;
        }
        self.search(now, 0, Track::default())
    }

    /// Start measuring around the current centre. Returns the first position.
    fn search(&mut self, now: u64, lost: u32, track: Track) -> f64 {
        // The outer positions must stay inside the travel, or the three are not evenly spaced.
        let room = self.cfg.max_travel - self.probe();
        let (low, high) = self.travel(room);
        self.centre = self.centre.clamp(low, high);
        self.state = State::Search {
            done: [0.0; 3],
            index: 0,
            current: Measurement::commanded(now),
            lost,
            track,
        };
        self.limit(self.centre - self.probe() * self.direction)
    }

    /// All three positions are measured: search on or stop. Returns the next position.
    fn conclude(&mut self, now: u64, mut done: [f64; 3], lost: u32, track: Track) -> f64 {
        let probe = self.probe();
        let Config {
            max_step,
            noise,
            max_lost,
            ..
        } = self.cfg;
        let high = done.into_iter().fold(0.0, f64::max);
        if self.direction < 0.0 {
            done.reverse();
        }
        // The peak moved by `drift` while the lens went the same way: seen from the subject, the
        // three positions lie that much closer together.
        match find_peak(self.centre, probe - track.drift.abs(), done, noise) {
            Peak::At(peak) if (peak - self.centre).abs() > probe * RESTING => {
                // The subject moves. The next round measures one round later, so aim where the
                // subject will be then if it keeps its speed.
                let limit = probe / 2.0;
                let drift = track.peak.map_or(0.0, |p| {
                    ((peak - p) / done.len() as f64).clamp(-limit, limit)
                });
                self.direction = (peak - self.centre).signum();
                let drift = if drift * self.direction < 0.0 {
                    0.0
                } else {
                    drift
                };
                let lead = drift * done.len() as f64;
                self.shift(peak + lead - self.centre, max_step);
                let peak = Some(peak);
                self.search(now, 0, Track { peak, drift })
            }
            Peak::At(peak) => {
                self.shift(peak - self.centre, max_step);
                self.finish(now, high)
            }
            Peak::Towards(direction) if lost + 1 < max_lost => {
                self.direction = direction;
                // One odd measurement must not throw the lens far; a second one that agrees may.
                let reach = if lost == 0 { FIRST_STEP } else { 1.0 };
                self.shift(direction * max_step * reach, max_step);
                self.search(now, lost + 1, Track::default())
            }
            Peak::Towards(_) | Peak::Flat => self.finish(now, high),
        }
    }

    /// The distance of the outer measurements in this search.
    fn probe(&self) -> f64 {
        self.cfg.probe * if self.wide { WIDE } else { 1.0 }
    }

    /// End a search that measured `best_here` at most. One that stayed where it began was in vain,
    /// and the next one waits longer. Out of focus the next one looks farther instead.
    fn finish(&mut self, now: u64, best_here: f64) -> f64 {
        let moved = (self.centre - self.began).abs() > self.cfg.probe / 2.0;
        let looked_far = std::mem::take(&mut self.wide);
        self.wide = best_here < self.best * BLURRED;
        if self.wide && looked_far && !moved {
            // Nothing here, so look on the other side next time, but not all the time: the face
            // may be turned away.
            self.direction = -self.direction;
            self.not_before = now + self.cfg.max_patience_ms / 2;
        } else if self.wide || moved {
            self.in_vain = 0;
        } else {
            let wait = PATIENCE_MS << self.in_vain.min(10);
            self.not_before = now + wait.min(self.cfg.max_patience_ms);
            self.in_vain += 1;
        }
        self.rest(now)
    }

    /// Stop at the centre and learn how sharp the picture is there.
    fn rest(&mut self, now: u64) -> f64 {
        self.state = State::Settle(Measurement::commanded(now));
        self.centre
    }

    fn shift(&mut self, by: f64, max_step: f64) {
        self.centre = self.limit(self.centre + by.clamp(-max_step, max_step));
    }

    fn travel(&self, room: f64) -> (f64, f64) {
        let room = room.max(0.0);
        let (near, far) = self.cfg.lens.ends();
        (
            (self.anchor - room).clamp(near, far),
            (self.anchor + room).clamp(near, far),
        )
    }

    fn limit(&self, focus: f64) -> f64 {
        let (low, high) = self.travel(self.cfg.max_travel);
        focus.clamp(low, high)
    }
}
