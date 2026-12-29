//! Keeps a person sharp by putting together everything that was seen in the last seconds.
//!
//! The sharp focus position is `offset + gain * (size / first size - 1)`: a nearer face looks
//! bigger. The offset is not known, and it wanders. For each possible offset, [`Guide`] asks how
//! well it explains the sharpness of the last seconds at the positions the lens had. The moves
//! that follow the person tell this by themselves. Only when they do not tell enough, the lens
//! makes small test moves.

use crate::controller::{Activity, Frame, OnAir};
use crate::lens::{Lens, Zoom};
use std::collections::VecDeque;

/// Tuning. Focus positions and distances are the camera's normalised `0..1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub lens: Lens,
    /// Change of the sharp focus position when the face gets twice as big.
    pub size_gain: f64,
    /// Distance from the best position at which half of the sharpness is lost.
    pub half_width: f64,
    /// Focus never leaves this distance from where autofocus was switched on.
    pub max_travel: f64,
    /// Size of a test move.
    pub probe: f64,
    /// Time from a command to the picture.
    pub delay_ms: u64,
    /// Sharpness of a usual face in focus.
    pub usual: f64,
}

impl Default for Config {
    /// Measured on cam5 on 20.12.2026. The half width came out between 0.013 and 0.023; a smaller
    /// value asks for more certainty.
    fn default() -> Self {
        Self {
            lens: Lens::default(),
            size_gain: -0.095,
            half_width: 0.015,
            max_travel: 0.12,
            probe: 0.004,
            delay_ms: 85,
            usual: 20.0,
        }
    }
}

/// Possible offsets on each side of the last one, and their distance in half widths.
const SIDE: usize = 24;
const GRID: f64 = 0.14;
/// How long a picture counts.
const MEMORY_MS: f64 = 1800.0;
/// How much the sharpness of a face changes by itself (logarithm), and how long such a change
/// lasts: pictures closer together say the same.
const FACE_NOISE: f64 = 0.16;
const FACE_NOISE_MS: f64 = 800.0;
/// How well the sharpness of a face in focus is known beforehand (logarithm).
const BEST_SPREAD: f64 = 0.35;
/// The times over which it is learnt.
const BETTER_MS: f64 = 3000.0;
const WORSE_MS: f64 = 60_000.0;
/// Below this brightness a face may have less detail than the noise (cam5, 22.12.2026: a face
/// near the camera had 21 to 33).
const DARK: f64 = 35.0;
/// What counts as sharp stays between these parts of a usual face.
const POOREST: f64 = 0.25;
const RICHEST: f64 = 2.2;
/// A face of this size was never sharp farther than this from its place, and usually is much
/// nearer. Before that place was seen, only the lens tells it.
const HOME: f64 = 0.045;
const HOME_SPREAD: f64 = 0.02;
const HOME_UNSEEN_SPREAD: f64 = 0.03;
/// The lens still stands where it was when it is this near to it.
const SAME_PLACE: f64 = 0.002;
/// Nobody comes nearer to the camera than with a face of this size.
const NEAREST: f64 = 5.0;
/// The place follows the sharp pictures in this time.
const HOME_MS: f64 = 60_000.0;
/// How far the offset may have wandered, in half widths.
const OFFSET_SPREAD: f64 = 1.8;
/// Below this part of the sharpness in focus the picture is lost, and the offset may be anywhere.
const LOST: f64 = 0.45;
const LOST_SPREAD: f64 = 3.0;
/// At least this part of it is a sharp picture.
const SHARP: f64 = 0.75;
/// After this time lost, the positions around the last sharp one are tried.
const PATIENCE_MS: u64 = 1000;
/// Every search in vain doubles it, up to this. Turned away the lens is more patient.
const PATIENCE_MAX_MS: u64 = 16_000;
const PATIENCE_BACK_MS: u64 = 2000;
/// So long nothing was measured, and the lens goes back once to where it was sharp last.
const NOTHING_MS: u64 = 2000;
/// The permission for a whole search is worth nothing any more after this time: nobody remembers
/// having asked. A tour without a face takes up to 8 s with its wait.
const ASKED_MS: u64 = 20_000;
/// A zoom gives it only when the person was measured so shortly before.
const MEASURED_MS: u64 = 500;
/// During a search the place beside one that reads this many times the least that can be measured
/// must read something too. If it does not, the light is out, and it is waited for so long.
const BESIDE: f64 = 3.3;
const BLINK_MS: u64 = 600;
/// Distance between them, in half widths.
const SCAN_STEP: f64 = 0.9;
/// So many places on each side while everything is blurred. Where it gets sharper it goes on.
const SCAN_SMALL: i32 = 2;
/// The same when the operator has asked for a whole search.
const SCAN_SIDE: i32 = 5;
const SCAN_FAR: i32 = 14;
/// A picture that far out of focus, in half widths, still passes for sharp. In a wide picture that is
/// a long way, and after zooming in the sharp place may be anywhere on it.
const PASSES: f64 = 0.7;
/// So many half widths out of focus, little more can be measured than of nobody.
const BEYOND: f64 = 2.0;
/// Turned away only the nearest ones: far away the lens would lose the person.
const SCAN_SIDE_BACK: i32 = 3;
/// Turned away, the size is compared with that of about this long ago. This part of a half width
/// further, the person goes that way.
const GONE_MS: f64 = 2500.0;
const GOING: f64 = 0.12;
/// At least this part of the sharpness in focus ends the search at once.
const ENOUGH: f64 = 0.9;
/// Below this part of the sharpness in focus the picture is soft. When it stays so for this long
/// with a resting lens, the lens looks once whether it is sharper beside.
const SOFT: f64 = 0.8;
/// Once it was looked, a pose with less detail is more likely than a wrong focus.
const SOFT_LATER: f64 = 0.6;
const SOFT_MS: u64 = 1500;
/// Everybody sees the lens look, so on air only a clearly soft picture is worth it, and later. In
/// preview it has to be done before the cut.
const SOFT_ON_AIR_MS: u64 = 3000;
const SOFT_NEXT_MS: u64 = 500;
/// Not again at the same place, until it is this much softer still.
const SOFTER: f64 = 0.75;
/// Light that returns has stopped growing when it stays within this part for so long.
const BRIGHTER: f64 = 0.9;
const BRIGHTER_MS: u64 = 500;
/// The sharp range is so many times as wide as usual: it depends on the aperture.
const NARROWEST: f64 = 0.5;
const WIDEST: f64 = 1.5;
const SCAN_SETTLE_MS: u64 = 35;
/// A move by more half widths than this is far.
const FAR: f64 = 0.7;
const SCAN_MEASURE_MS: u64 = 60;
/// Without a face for this long, and with a blurred picture, the lens goes back to where faces
/// were sharp, once. Only when the operator has asked it goes over the other places too. In
/// preview it has to be done before the cut.
const BLIND_AFTER_MS: u64 = 4000;
const BLIND_NEXT_MS: u64 = 1500;
const BLIND_PICTURES: u32 = 10;
/// Time at one place after the picture shows it: the face has to be found there.
const BLIND_PLACE_MS: u64 = 335;
/// Distance of two places in half widths. A face is found also when it is a little blurred.
const BLIND_APART: f64 = 1.6;
/// So many usual places, and so many on each side of the last one.
const BLIND_USUAL: usize = 4;
const BLIND_BESIDE: usize = 3;
/// Usual places are forgotten in this time.
const PLACES_MS: f64 = 900_000.0;
/// Smoothing of the sharpness for that.
const SEEN_MS: f64 = 400.0;
/// Above this uncertainty, in half widths, the lens makes test moves.
const UNSURE: f64 = 0.6;
/// Test moves and following the sharpness while unsure end after this time, also when they did not
/// tell enough: the light that changes meanwhile looks like the focus.
const TRY_MS: u64 = 2000;
/// The focus changes only when the person moves, the detail also with the light. So after a try the
/// lens rests for this long while the person stays there. Every further try doubles it.
const TRIED_MS: u64 = 3000;
const TRIED_MAX_MS: u64 = 24_000;
const TRIED_TIMES: u32 = 8;
/// A light that comes and goes shows a sharp place as sharp now and then. When it was not for this
/// long, the place is blurred, and the lens does not rest there any longer.
const NEVER_SHARP_MS: u64 = 8000;
/// So many tries that moved the lens are free: from a big blur it takes more than one.
const TRIED_FREE: u32 = 3;
/// So many half widths away is another place.
const ELSEWHERE: f64 = 0.5;
/// The person walks when the part of the size changes by so many half widths, and stands again when
/// it has not for this long.
const STEP: f64 = 0.2;
const STANDS_MS: u64 = 3000;
const STEP_SMOOTH_MS: f64 = 1000.0;
/// Sharp for this long, the next blur is a new one and may be tried at once. After the longer time
/// all tries are forgotten.
const CALM_MS: u64 = 5000;
const CALM_LONG_MS: u64 = 20_000;
/// A test position is held this long.
const PROBE_MS: u64 = 400;
/// The sharpness that falls by this much (logarithm) and comes back while the lens stands is no blur
/// of the lens: a head moves so, and a hand or another head before it (cam5, 27.12. and 29.12.2026).
/// Whoever walks out of focus only gets less sharp, until the lens follows. The fall has to end where
/// the picture counts as lost: the noise of a face does not go so far.
const SWING: f64 = 0.7;
/// The highest and the lowest reading are forgotten in this time: a slow change is no swing.
const SWING_MS: f64 = 2000.0;
/// There and back within this time is a swing. From then on the readings say nothing about the lens,
/// until the sharpness went neither up nor down by so much for the same time again.
const SWINGS_MS: u64 = 3500;
/// A lens that went farther than this, in half widths, may have made the change itself: a face that is
/// sharp again because the lens followed did not come back by itself. The test moves are smaller.
const EXPLAINS: f64 = 0.45;
/// The mean of this time is what swings: single pictures are noisy.
const SWING_MEAN_MS: f64 = 100.0;
/// Pictures farther apart tell no swing.
const SWING_GAP_MS: f64 = 300.0;
/// So many sizes are remembered with the place where they were sharp, which is a mean over this time.
const PROOFS: usize = 12;
const PROOF_MS: f64 = 2000.0;
/// Smaller corrections, in half widths, are not worth a move.
const WORTH: f64 = 0.2;
/// A move against the last one, or after a rest, has to be worth this much.
const TURN: f64 = 0.45;
/// How long after a move the next one counts as going on.
const SAME_WAY_MS: u64 = 600;
/// Time between two corrections.
/// Long enough to read before each one whether the operator has moved the lens.
const COMMAND_MS: u64 = 165;
/// The operator's focus is taken as sharp. It is measured for this long, and kept until this part
/// of its sharpness is left for this long.
const CONTENT_LEARN_MS: u64 = 500;
const CONTENT: f64 = 0.65;
const CONTENT_LOST_MS: u64 = 600;
/// A face below this part of a usual one is completely blurred. After this time nobody can have
/// wanted that: a small movement of the zoom, which the camera does not tell, moves the lens too.
const NOBODY_WANTS: f64 = 0.12;
const NOBODY_WANTS_MS: u64 = 4000;
/// A hand on the lens is noticed this late at most.
const HAND_NOTICED_MS: u64 = 800;
/// The zoom is noticed this late at most.
const ZOOM_LAG_MS: u64 = 700;
/// Smoothing of the face size, times how much narrower the sharp range is than usual, less one.
const SIZE_SMOOTH_MS: f64 = 600.0;
/// The jitter of the size part, in focus units.
const SIZE_JITTER: f64 = 0.002;
/// The logarithm needs a number above 0.
const LEAST: f64 = 1.0;
/// Turned away the size is that of the body, and is smoothed at least this long.
const BACK_SMOOTH_MS: f64 = 600.0;

/// Where the lens was while a face was sharp: the places to look when it is lost.
#[derive(Debug, Clone, Default)]
struct Places {
    /// Focus position and for how long it was sharp there, in milliseconds.
    seen: Vec<(f64, f64)>,
    last: Option<f64>,
    /// The last one where a face really was sharp. The operator does not change it.
    sharp: Option<f64>,
}

impl Places {
    fn sharp_at(&mut self, focus: f64, dt: f64, apart: f64) {
        (self.last, self.sharp) = (Some(focus), Some(focus));
        for place in &mut self.seen {
            place.1 *= (-dt / PLACES_MS).exp();
        }
        let near = self
            .seen
            .iter_mut()
            .find(|place| (place.0 - focus).abs() < apart / 2.0);
        match near {
            Some(place) => place.1 += dt,
            None => self.seen.push((focus, dt)),
        }
    }

    /// The last one first, then the usual ones, then the ones beside the last.
    fn in_order(&self, apart: f64) -> Vec<f64> {
        let Some(last) = self.last else {
            return Vec::new();
        };
        let mut usual = self.seen.clone();
        usual.sort_by(|a, b| b.1.total_cmp(&a.1));
        let beside = (1..=BLIND_BESIDE).flat_map(|n| {
            let by = n as f64 * apart;
            [last + by, last - by]
        });
        let mut order: Vec<f64> = vec![last];
        for focus in usual.iter().map(|p| p.0).take(BLIND_USUAL).chain(beside) {
            if order.iter().all(|o| (o - focus).abs() > 0.8 * apart) {
                order.push(focus);
            }
        }
        order
    }
}

/// The tries to get a sharper picture of a person who stays where they are.
#[derive(Debug, Clone, Copy)]
struct Tried {
    /// The offset before the first one.
    first: f64,
    /// No other one before this time.
    until: u64,
    times: u32,
    /// The end of the last one, and the sharpest picture since then.
    ended: u64,
    sharpest: f64,
}

/// A size that was seen sharp: its part of the focus, the offset the lens had, and the logarithm of
/// the sharpness.
#[derive(Debug, Clone, Copy)]
struct Proof {
    shift: f64,
    offset: f64,
    sharpness: f64,
}

/// The sharpness went up or down by a lot.
#[derive(Debug, Clone, Copy)]
struct Turn {
    at: u64,
    up: bool,
    lens: f64,
}

/// How the sharpness goes up and down while the lens stands.
#[derive(Debug, Clone, Copy, Default)]
struct Swings {
    /// The mean of the last pictures (logarithm).
    mean: Option<f64>,
    /// The lowest and the highest reading lately (logarithm).
    range: Option<(f64, f64)>,
    /// Where the lens was when that range began, and the part of the size.
    place: (f64, f64),
    last: Option<Turn>,
    /// Until then the readings say nothing about the lens.
    until: u64,
}

impl Swings {
    /// The lens is at `lens`, and moves smaller than `still` do not count.
    fn add(&mut self, now: u64, dt: f64, (seen, lost): (f64, f64), (lens, still): (f64, f64)) {
        let mean = self.mean.unwrap_or(seen);
        let seen = mean + (dt / SWING_MEAN_MS).min(1.0) * (seen - mean);
        self.mean = Some(seen);
        let (low, high) = self.range.unwrap_or((seen, seen));
        let share = (dt / SWING_MS).min(1.0);
        let low = (low + share * (seen - low)).min(seen);
        let high = (high + share * (seen - high)).max(seen);
        self.range = Some((low, high));
        let was_up = self.last.map(|last| last.up);
        let up = seen - low > SWING && was_up != Some(true);
        let down = high - seen > SWING && seen < lost && was_up != Some(false);
        if up || down {
            let back = |last: Turn| {
                now.saturating_sub(last.at) < SWINGS_MS && (lens - last.lens).abs() < still
            };
            if self.last.is_some_and(back) {
                self.until = now + SWINGS_MS;
            }
            self.last = Some(Turn { at: now, up, lens });
            self.range = Some((seen, seen));
        }
    }
}

/// Where the person stands, as the part of the size.
#[derive(Debug, Clone, Copy)]
struct Stood {
    average: f64,
    place: f64,
    /// When they left the place before.
    left: Option<u64>,
}

/// How one possible offset explains what was seen.
#[derive(Debug, Clone, Copy, Default)]
struct Trial {
    /// Mean and variance of the logarithm of the best possible sharpness it would mean. A right
    /// offset always gives the same one.
    mean: f64,
    variance: f64,
}

/// What one picture says about the focus.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Reading {
    /// Logarithm of the sharpness.
    Of(f64),
    /// Nothing: completely blurred, without detail, or too dark. Nobody can tell these apart, so
    /// it is neither sharp nor blurred, teaches nothing and starts no search.
    Nothing,
}

/// Whether the lens may search far.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    No,
    /// The operator has zoomed with the person measured, and a picture that was sharp enough before
    /// may be blurred now. For a blur that is measured, and after zooming in from a wide picture
    /// also when nothing is.
    Zoomed,
    /// They have asked, and the tour without a face is made already: for somebody who is seen.
    Person,
    /// The operator has switched it on or pressed HFR. Also without a face, over the usual places.
    Whole,
}

/// The way back without a face.
#[derive(Debug, Clone)]
struct Blind {
    since: u64,
    /// Everything was looked at. Nothing more until a face is seen or the operator asks.
    done: bool,
    /// The places still to look at, the next one last.
    order: Vec<f64>,
    /// Blurred pictures in a row.
    blurred: u32,
    /// Where the lens was when it was sent to the first of them. Nobody was found there.
    from: Option<f64>,
}

/// One place of a search.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Looked {
    /// Counted from where the search began.
    pub place: i32,
    pub focus: f64,
    /// The mean of its pictures, free of the zoom.
    pub sharpness: f64,
    /// The part of the focus that the size of the person explains.
    pub by_size: f64,
}

/// A walk through the positions around the last sharp one: on in one direction while it gets
/// sharper, then at most once back to the other side.
#[derive(Debug, Clone)]
struct Scan {
    /// The offset of place 0.
    middle: f64,
    /// The place measured now, and the direction the lens goes.
    at: i32,
    way: i32,
    since: u64,
    sum: f64,
    pictures: u32,
    /// The places so far and the logarithm of the sharpness there.
    seen: Vec<(i32, f64)>,
    /// Only a look whether a soft picture can be sharper.
    look: bool,
    /// The first look at another person: nothing before it says how sharp they get.
    first: bool,
    /// The operator has asked for it, so it goes far. And how they did.
    whole: bool,
    asked: Asked,
    /// How sharp the place was before, if it was measured, and since when the light is out.
    before: Option<f64>,
    dark_since: Option<u64>,
}

/// The peak of a scan.
struct Peak {
    /// In places from the middle.
    place: f64,
    sharpness: f64,
    /// Half of the sharpness is lost this many places away, if it was seen.
    half: Option<f64>,
}

impl Scan {
    fn new(now: u64, middle: f64, way: i32, look: bool) -> Self {
        Self {
            middle,
            at: 0,
            way,
            since: now,
            sum: 0.0,
            pictures: 0,
            seen: Vec::new(),
            look,
            first: false,
            whole: false,
            asked: Asked::No,
            before: None,
            dark_since: None,
        }
    }

    fn seen_at(&self, place: i32) -> Option<f64> {
        self.seen.iter().find(|s| s.0 == place).map(|s| s.1)
    }

    /// Whether something must be measured at this place, where nothing is above `least`.
    fn has_to_read(&self, least: f64) -> bool {
        let beside = [self.at - 1, self.at + 1]
            .into_iter()
            .filter_map(|place| self.seen_at(place));
        let here = self.before.filter(|_| self.seen.is_empty());
        beside.chain(here).any(|seen| seen > least + BESIDE.ln())
    }

    fn sharpest(&self) -> (i32, f64) {
        let first = (0, f64::NEG_INFINITY);
        self.seen
            .iter()
            .fold(first, |top, s| if s.1 > top.1 { *s } else { top })
    }

    /// The next place to measure, `None` when the peak is found. Below `poorest` everything is
    /// blurred and says nothing about the direction. `may`: whether a face can be sharp there.
    fn next(&mut self, poorest: f64, side: i32, may: impl Fn(i32) -> bool) -> Option<i32> {
        let (top, sharpness) = self.sharpest();
        if sharpness >= poorest {
            let open =
                |place: i32| place.abs() <= SCAN_FAR && self.seen_at(place).is_none() && may(place);
            let on = [self.way, -self.way]
                .into_iter()
                .find(|way| open(top + way))?;
            self.way = on;
            return Some(top + on);
        }
        let ends = [self.way, -self.way].map(|way| {
            let mut place = way;
            while self.seen_at(place).is_some() {
                place += way;
            }
            (way, place)
        });
        if self.whole
            && ends
                .iter()
                .all(|(_, place)| place.abs() > side || !may(*place))
        {
            // Asked for: farther, first where the end was less blurred.
            let end = |(way, place): &(i32, i32)| self.seen_at(place - way).unwrap_or(f64::MIN);
            let (way, place) = ends
                .into_iter()
                .filter(|(_, place)| place.abs() <= SCAN_FAR && may(*place))
                .max_by(|a, b| end(a).total_cmp(&end(b)))?;
            self.way = way;
            return Some(place);
        }
        let (way, place) = ends
            .into_iter()
            .find(|(_, place)| place.abs() <= side && may(*place))?;
        self.way = way;
        Some(place)
    }

    /// One over the sharpness is a parabola, however wide it is: three places tell its peak.
    fn peak(&self) -> Peak {
        let (top, sharpness) = self.sharpest();
        let beside = self.seen_at(top - 1).zip(self.seen_at(top + 1));
        let alone = Peak {
            place: f64::from(top),
            sharpness,
            half: None,
        };
        let Some((below, above)) = beside else {
            return alone;
        };
        let (y0, y1, y2) = ((-below).exp(), (-sharpness).exp(), (-above).exp());
        let bend = (y0 - 2.0 * y1 + y2) / 2.0;
        if bend <= 1e-3 * y1 {
            return alone;
        }
        let by = ((y0 - y2) / (4.0 * bend)).clamp(-0.5, 0.5);
        // The noise must not promise a sharpness that nobody has seen.
        let least = (y1 - bend * by * by).max(0.6 * y1);
        Peak {
            place: f64::from(top) + by,
            sharpness: -least.ln(),
            half: Some((least / bend).sqrt()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Guide {
    cfg: Config,
    on: bool,
    anchor: f64,
    offset: f64,
    trials: Vec<Trial>,
    /// Weight of the pictures in `trials`, in milliseconds.
    weight: f64,
    /// Logarithm of the sharpness in focus.
    best: f64,
    /// The picture is far less sharp than it could be.
    lost: bool,
    lost_since: Option<u64>,
    /// The last offset that gave a sharp picture.
    sharp_offset: f64,
    scan: Option<Scan>,
    on_air: OnAir,
    /// The camera went on air while the lens looked beside: that ends now.
    cut: bool,
    /// Since when the picture is soft with a resting lens, and where and how soft it was when the
    /// lens found nothing sharper beside.
    soft_since: Option<u64>,
    has_looked: bool,
    as_good_as_it_gets: Option<(f64, f64)>,
    /// The sharpness that was expected before that search.
    best_before: f64,
    /// Since when it is clearly brighter there without growing more, and how sharp it was then.
    brighter: Option<(u64, f64)>,
    /// How many times as wide as usual the sharp range is.
    wide: f64,
    /// The last picture had a face, or the operator has turned the lens away from one since.
    had_face: bool,
    face_at: u64,
    places: Places,
    blind: Option<Blind>,
    /// The lens is where the lost person may be sharp.
    guessed: bool,
    /// A face was measured since the start. Before that the operator knows better where to look.
    met: bool,
    /// The offset is known together with the size of a face.
    sized: bool,
    /// The offset where faces were sharp, once it was seen, else where the lens has it.
    home: Option<f64>,
    /// The person is turned away: the sharpness is that of head and shoulders.
    back: bool,
    /// Turned away: what the size asked for a while ago.
    gone: Option<f64>,
    /// The offset when they turned away: the size of a body is less exact than that of a face.
    face_offset: f64,
    /// Turned away they were found at another place, so that offset says nothing any more.
    moved_on: bool,
    /// Searches in vain, in a row.
    in_vain: u32,
    /// The permission for one whole search. Nothing else lets the lens go far.
    asked: Asked,
    asked_at: Option<u64>,
    /// When the person was measured last.
    measured_at: Option<u64>,
    /// Since when nothing can be measured, and whether the lens went back for that.
    nothing_since: Option<u64>,
    went_back: bool,
    /// Since when there is no face.
    gap: Option<u64>,
    /// The operator chose the last focus, so what counts as sharp may be blurred.
    chosen: bool,
    /// Nobody knows yet how sharp this person gets.
    stranger: bool,
    /// The part of the focus position that follows the face size.
    shift: f64,
    last: Option<u64>,
    /// Logarithm of the sharpness, smoothed.
    now_seen: f64,
    /// Commands and when they show in the picture.
    lens: VecDeque<(u64, f64)>,
    next_command: u64,
    /// After a far move the pictures count again from here on.
    settled_at: u64,
    /// The first picture since the start. Until the delay is over they show the lens as it was before.
    started: Option<u64>,
    /// The place of a search that was measured last.
    looked: Option<Looked>,
    /// The last move.
    going: f64,
    /// The lens is not where it was sent: every correction is worth a move.
    astray: bool,
    probe_since: Option<u64>,
    /// When a try began, and the offset with the part of the size then.
    trying: Option<(u64, f64)>,
    tried: Option<Tried>,
    /// The picture is sharp since then.
    calm_since: Option<u64>,
    stood: Option<Stood>,
    /// The sizes that were seen sharp, the latest last.
    proofs: Vec<Proof>,
    /// The swings of the sharpness while the lens stands.
    swings: Swings,
    unsure: bool,
    content: Option<Content>,
    zoomed: bool,
    zoom: Zoom,
    /// The place where the person is sharp is known this well, in focus units.
    known: f64,
    /// The way of a search on which the face was gone.
    lost_on: Option<i32>,
    /// Where the operator set the lens last. It holds over a break in the pictures.
    by_hand: Option<f64>,
    /// The lens stood where nobody can be sharp, so only the usual place tells where to look.
    started_astray: bool,
    /// Time, shift and offset of the last moments. A zoom is noticed late, and what was learnt
    /// meanwhile is wrong.
    shifts: VecDeque<(u64, f64, f64)>,
}

/// The operator has chosen this focus: no test moves until it is clearly lost.
#[derive(Debug, Clone, Copy)]
struct Content {
    since: Option<u64>,
    lost_since: Option<u64>,
    blurred_since: Option<u64>,
    /// There was a face until the lens was turned.
    had_face: bool,
    /// Since when the person is measured at this focus, and whether it was long enough.
    good_since: Option<u64>,
    measured: bool,
}

impl Guide {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            on: false,
            anchor: 0.0,
            offset: 0.0,
            trials: vec![Trial::default(); 2 * SIDE + 1],
            weight: 0.0,
            best: cfg.usual.ln(),
            lost: false,
            lost_since: None,
            sharp_offset: 0.0,
            scan: None,
            on_air: OnAir::default(),
            cut: false,
            soft_since: None,
            has_looked: false,
            as_good_as_it_gets: None,
            best_before: f64::MIN,
            brighter: None,
            wide: 1.0,
            had_face: false,
            face_at: 0,
            places: Places::default(),
            blind: None,
            guessed: false,
            met: false,
            sized: false,
            home: None,
            back: false,
            gone: None,
            face_offset: 0.0,
            moved_on: false,
            in_vain: 0,
            asked: Asked::No,
            asked_at: None,
            measured_at: None,
            nothing_since: None,
            went_back: false,
            gap: None,
            chosen: false,
            stranger: false,
            shift: 0.0,
            last: None,
            now_seen: cfg.usual.ln(),
            lens: VecDeque::new(),
            next_command: 0,
            settled_at: 0,
            started: None,
            looked: None,
            going: 0.0,
            astray: false,
            probe_since: None,
            trying: None,
            tried: None,
            calm_since: None,
            stood: None,
            proofs: Vec::new(),
            swings: Swings::default(),
            unsure: true,
            content: None,
            zoomed: false,
            zoom: Zoom::new(cfg.lens),
            known: 0.0,
            lost_on: None,
            by_hand: None,
            started_astray: false,
            shifts: VecDeque::new(),
        }
    }

    /// Go on from a focus position that the operator chose.
    pub fn enable(&mut self, focus: f64) {
        self.take_over(focus);
        self.unsure = false;
        self.asked = Asked::No;
        self.chosen = true;
        self.by_hand = Some(focus);
        self.content = Some(Content {
            since: None,
            lost_since: None,
            blurred_since: None,
            had_face: self.had_face,
            good_since: None,
            measured: false,
        });
    }

    /// Somebody else is followed from now on. Where faces are sharp stays known, how sharp this one
    /// gets is not: one has a beard, another one has not. Nobody chose a focus for them either.
    pub fn another_person(&mut self) {
        self.content = None;
        self.chosen = false;
        self.has_looked = false;
        self.scan = None;
        self.proofs.clear();
        self.forget();
        self.stranger = true;
        if self.by_hand.take().is_some() {
            // The focus they chose is not what they want any more, and nobody has to be near it.
            self.home = None;
            self.places.last = self.places.sharp.or(self.places.last);
        }
        self.ask();
    }

    /// The operator wants a sharp picture now: one whole search is allowed.
    pub fn ask(&mut self) {
        self.permit(Asked::Whole);
        self.tried = None;
        self.in_vain = 0;
        self.blind = None;
        self.as_good_as_it_gets = None;
        (self.nothing_since, self.went_back) = (None, false);
    }

    /// The operator has turned the lens and zoomed at once, so it stands where nobody wanted it:
    /// whoever is there may be looked for.
    pub fn turned_and_zoomed(&mut self) {
        self.permit(Asked::Person);
    }

    /// The time of the permission counts from the next picture.
    fn permit(&mut self, asked: Asked) {
        (self.asked, self.asked_at) = (asked, None);
    }

    /// A permission does not hold for ever.
    fn expire(&mut self, now: u64) {
        if now.saturating_sub(*self.asked_at.get_or_insert(now)) > ASKED_MS {
            self.permit(Asked::No);
        }
    }

    /// Whether the lens may go far to look for the sharp place of somebody who is there.
    fn may_search_whole(&self) -> bool {
        match self.asked {
            Asked::No => false,
            // What passed for sharp in the wide picture can be blurred beyond measure now.
            Asked::Zoomed => {
                let narrow = self.cfg.half_width * self.zoom.width();
                self.nothing_since.is_none() || self.known > BEYOND * narrow
            }
            Asked::Person | Asked::Whole => true,
        }
    }

    /// Logarithm of the sharpness below which nothing is measured.
    fn least(&self) -> f64 {
        (NOBODY_WANTS * self.cfg.usual).ln()
    }

    /// Logarithm of the sharpness below which a search knows no direction.
    fn poorest(&self) -> f64 {
        (POOREST * self.cfg.usual).ln()
    }

    /// The lens is at this position and not where it was sent. What was learnt still holds.
    pub fn lens_is_at(&mut self, now: u64, focus: f64) {
        // A command of this moment was not sent.
        while self.lens.back().is_some_and(|l| l.0 >= now) {
            self.lens.pop_back();
        }
        self.next_command = self.next_command.min(now);
        self.lens
            .push_back((now.saturating_sub(self.cfg.delay_ms), focus));
        self.astray = true;
        // A blurred picture says nothing as long as the lens does not go where it is sent.
        self.drop_scan();
        self.lost_since = None;
    }

    /// Measure the largest travel from here, not from where it was enabled last.
    pub fn set_anchor(&mut self, anchor: f64) {
        self.anchor = anchor;
    }

    /// The same after a short break: what the operator has asked for a moment ago still holds, and
    /// no longer than without the break.
    pub fn go_on(&mut self, focus: f64) {
        let asked = (self.asked, self.asked_at);
        self.take_over(focus);
        (self.asked, self.asked_at) = asked;
    }

    /// Start at the focus position the lens has now. It may be out of focus.
    pub fn take_over(&mut self, focus: f64) {
        self.content = None;
        self.zoomed = false;
        self.shifts.clear();
        self.next_command = 0;
        self.settled_at = 0;
        self.started = None;
        self.on = true;
        self.anchor = focus;
        self.lens = VecDeque::from([(0, focus)]);
        self.sized = false;
        self.back = false;
        self.moved_on = false;
        self.in_vain = 0;
        self.permit(Asked::No);
        self.tried = None;
        self.stood = None;
        self.swings = Swings::default();
        self.proofs.clear();
        self.measured_at = None;
        self.as_good_as_it_gets = None;
        (self.nothing_since, self.went_back) = (None, false);
        self.gap = None;
        self.has_looked = false;
        self.chosen = false;
        self.started_astray = false;
        self.stranger = false;
        self.shift = 0.0;
        self.offset = focus - self.zoom.focus();
        self.sharp_offset = self.offset;
        self.places.last = Some(self.offset);
        self.blind = None;
        self.met = false;
        self.scan = None;
        self.forget();
        self.best = self.cfg.usual.ln();
        self.now_seen = self.best;
    }

    /// A picture without a face. The hand on the lens is noticed a moment after the face is gone.
    fn miss(&mut self, now: u64) {
        let lately = now.saturating_sub(self.face_at) < HAND_NOTICED_MS;
        self.had_face &= self.content.is_some() || lately;
    }

    /// There is no face. Returns where the lens should go if it stands on a test position.
    pub fn pause(&mut self, now: u64, zooming: bool) -> Option<f64> {
        self.expire(now);
        self.gap.get_or_insert(now);
        if self.on && zooming {
            return self.zoom(now);
        }
        if self.on
            && let Some(look) = self.cut_look()
        {
            return self.end_look(now, &look);
        }
        if let Some(scan) = self.scan.take() {
            return self.leave(now, &scan);
        }
        self.last = None;
        self.miss(now);
        let rest = self.offset + self.shift + self.zoom.focus();
        self.on.then(|| self.command(now, rest)).flatten()
    }

    /// Nobody is known, but the lost person may be this blurred face. The lens goes once to where
    /// somebody of this size is sharp, so that a look can tell. Nothing is learnt from the picture,
    /// and without an answer the lens goes back.
    pub fn guess(&mut self, now: u64, size: f64, zooming: bool) -> Option<f64> {
        let by_hand = self.chosen || self.content.is_some();
        if !self.on || zooming || by_hand || !self.sized || self.scan.is_some() {
            return self.look_around(now, None, zooming);
        }
        self.expire(now);
        self.gap.get_or_insert(now);
        self.last = None;
        self.miss(now);
        self.guessed = true;
        let offset = if self.back && !self.moved_on {
            self.face_offset
        } else {
            self.offset
        };
        let wanted = self.cfg.lens.by_size(size, self.cfg.size_gain);
        self.send(now, self.possible(offset) + wanted + self.zoom.focus())
    }

    /// There is no face, since a while. `detail` is the sharpness of the place where it was last.
    /// When that place is blurred too, the lens looks where faces usually were sharp: a face that
    /// is blurred enough is not found, so nothing else would ever bring it back.
    pub fn look_around(&mut self, now: u64, detail: Option<f64>, zooming: bool) -> Option<f64> {
        if std::mem::take(&mut self.guessed) {
            let back = self.pause(now, zooming);
            // Too soon after the last command: it goes back with the next picture.
            self.guessed = back.is_none() && now < self.next_command;
            return back;
        }
        self.expire(now);
        if self.on && zooming {
            self.blind = None;
            return self.zoom(now);
        }
        if self.on
            && let Some(look) = self.cut_look()
        {
            return self.end_look(now, &look);
        }
        if let Some(scan) = self.scan.take() {
            return self.leave(now, &scan);
        }
        // Turned by hand until the face was gone: nobody wants that for long.
        let turned_away =
            self.content.is_some_and(|c| c.had_face && !c.measured) && self.places.sharp.is_some();
        self.miss(now);
        // Switched on where nobody can be sharp, as the camera leaves its lens when it starts.
        // Where the operator set it, it stays: that may be something without a face.
        let by_hand = self.chosen
            || self
                .by_hand
                .zip(self.lens.back())
                .is_some_and(|(hand, lens)| (hand - lens.1).abs() < SAME_PLACE);
        let astray = !self.met && !by_hand && !self.anybody_sharp_at(self.offset);
        if !self.on {
            return None;
        }
        let whole = self.asked == Asked::Whole && !by_hand;
        let usual = self
            .zoom
            .usual_place()
            .map(|place| place - self.zoom.focus());
        let coarser = self.zoom.coarser();
        let wait_ms = if self.on_air == OnAir::Preview {
            BLIND_NEXT_MS
        } else {
            BLIND_AFTER_MS
        };
        let blind = self.blind.get_or_insert_with(|| Blind {
            since: now,
            done: false,
            order: Vec::new(),
            blurred: 0,
            from: None,
        });
        if blind.done {
            return None;
        }
        if blind.order.is_empty() {
            let sharp = !astray
                && detail.map_or(!turned_away, |d| {
                    (d.max(LEAST) * coarser).ln() > self.best + LOST.ln()
                });
            blind.blurred = if sharp { 0 } else { blind.blurred + 1 };
            if now.saturating_sub(blind.since) < wait_ms || blind.blurred < BLIND_PICTURES {
                return None;
            }
            if turned_away || astray {
                (self.content, self.chosen, self.met) = (None, false, true);
                self.started_astray |= astray;
            } else if self.content.is_some() || !self.met && !whole {
                // The operator, or nobody so far, and somebody could be sharp there.
                return None;
            }
            let last = if turned_away {
                self.places.sharp
            } else if astray {
                usual
            } else if self.met {
                self.places.sharp.or(self.places.last)
            } else {
                self.places.last
            };
            self.places.last = last;
            blind.order.extend(last);
            if whole {
                let half_width = self.cfg.half_width * self.zoom.width();
                blind.order = self.places.in_order(BLIND_APART * half_width);
                blind.order.reverse();
                // The last sharp place once more at the end: it stays there if nobody is found.
                blind.order.splice(0..0, last);
                (self.asked, self.asked_at) = (Asked::Person, None);
            }
            blind.since = now;
        } else if now.saturating_sub(blind.since) < self.cfg.delay_ms + BLIND_PLACE_MS {
            return None;
        }
        let next = blind.order.pop()?;
        (blind.since, blind.blurred) = (now, 0);
        blind.from = blind.from.or(self.lens.back().map(|l| l.1));
        blind.done = blind.order.is_empty();
        // Nobody knows how far away the person is now, but somewhere between far and very near.
        let next = self.home().map_or(next, |(home, reach, _)| {
            let nearest = home + self.cfg.lens.by_size(NEAREST, self.cfg.size_gain);
            next.clamp(nearest - reach, home + reach)
        });
        // A place is free of the zoom, so that it still holds after one.
        self.send(now, next + self.zoom.focus())
    }

    /// Who sees the picture from now on. On air the lens makes no picture worse to find a better
    /// one, unless it is clearly blurred. In preview it hurries, the cut may come at any moment.
    pub fn on_air(&mut self, on_air: OnAir) {
        if std::mem::replace(&mut self.on_air, on_air) == on_air {
            return;
        }
        self.cut = on_air == OnAir::Program;
        if on_air == OnAir::Preview {
            // Searches in vain have made it patient.
            self.in_vain = 0;
        }
    }

    pub fn disable(&mut self) {
        self.on = false;
    }

    /// By how much the zoom makes the detail of a face coarser.
    pub fn zoom_coarser(&self) -> f64 {
        self.zoom.coarser()
    }

    /// Sure of a focus that it found by itself, not one that the operator chose.
    pub fn sure(&self) -> bool {
        self.on
            && !self.unsure
            && self.nothing_since.is_none()
            && !self.zoomed
            && !self.chosen
            && self.scan.is_none()
            && self.soft_since.is_none()
    }

    /// The place of a search that was measured just now, once. For the log.
    pub fn looked(&mut self) -> Option<Looked> {
        self.looked.take()
    }

    pub fn activity(&self) -> Activity {
        match (self.on, self.unsure) {
            (false, _) => Activity::Off,
            (true, true) => Activity::Searching,
            (true, false) => Activity::Holding,
        }
    }

    fn forget(&mut self) {
        self.trying = None;
        self.calm_since = None;
        self.trials.fill(Trial::default());
        self.weight = 0.0;
        self.last = None;
        self.probe_since = None;
        self.unsure = true;
        self.lost = false;
        self.lost_since = None;
        self.soft_since = None;
    }

    /// The distance from the best position at which half of the sharpness is lost, at this zoom.
    fn half_width(&self) -> f64 {
        self.cfg.half_width * self.zoom.width() * self.wide
    }

    /// The distance of two places of a search. It has to find the peak whatever the aperture is.
    fn scan_step(&self) -> f64 {
        SCAN_STEP * self.cfg.half_width * self.zoom.width()
    }

    fn step(&self) -> f64 {
        self.half_width() * GRID
    }

    fn offset_of(&self, trial: usize) -> f64 {
        self.offset + (trial as f64 - SIDE as f64) * self.step()
    }

    /// The offset around which faces are sharp, how far from it they may be, and how far they
    /// usually are. `None` while neither the picture nor the lens tells it.
    fn home(&self) -> Option<(f64, f64, f64)> {
        if !self.sized {
            return None;
        }
        if let Some(home) = self.home {
            return Some((home, HOME.max(self.known), HOME_SPREAD));
        }
        // A visible face says more than the usual place of a lens whose scale shifts.
        if self.cfg.lens.shifts() && !self.started_astray {
            return None;
        }
        let place = self.zoom.usual_place()? - self.zoom.focus();
        let reach = self.cfg.lens.unseen();
        Some((place, reach, HOME_UNSEEN_SPREAD))
    }

    /// Whether a face of any size could be sharp at this offset. Also if nobody knows.
    fn anybody_sharp_at(&self, offset: f64) -> bool {
        let Some(place) = self.zoom.usual_place() else {
            return true;
        };
        let (usual, reach) = (place - self.zoom.focus(), self.cfg.lens.unseen());
        let nearest = usual + self.cfg.lens.by_size(NEAREST, self.cfg.size_gain);
        (nearest - reach..=usual + reach).contains(&offset)
    }

    /// The nearest offset where a face can be sharp.
    fn possible(&self, offset: f64) -> f64 {
        let offset = self.home().map_or(offset, |(home, reach, _)| {
            offset.clamp(home - reach, home + reach)
        });
        // Beyond an end of the lens every place looks the same, so nothing can be learnt there.
        let ((near, far), rest) = (self.cfg.lens.ends(), self.shift + self.zoom.focus());
        offset.clamp(near - rest, far - rest)
    }

    /// The zoom may have moved unseen. Start over after this.
    pub fn forget_zoom(&mut self) {
        self.zoom = Zoom::new(self.cfg.lens);
        self.home = None;
        self.by_hand = None;
    }

    /// Take a reading of the zoom. Call it for every picture, also without a face and while the
    /// guide does not steer: a focus position means something only together with the zoom.
    pub fn read_zoom(&mut self, focal_length: f64) {
        let width = self.zoom.width();
        let first = self.zoom.usual_place().is_none();
        if self.zoom.read(focal_length) && self.zoom.width() != width {
            self.known = self.known.max(PASSES * self.cfg.half_width * width);
            // What was learnt in widths of the old zoom does not fit any more.
            self.proofs.clear();
            self.forget();
        }
        if first && self.sized && !self.chosen {
            // The face was seen before the zoom was known.
            self.started_astray |= !self.anybody_sharp_at(self.offset + self.shift);
        }
    }

    /// Take one frame of the person turned away: the size is that of the body, the sharpness that
    /// of head and shoulders, both as if it were the face. The lens goes with the size and does not
    /// test, only a long blur starts a search.
    pub fn on_back(&mut self, now: u64, frame: Frame) -> Option<f64> {
        self.turn(true);
        self.take(now, frame)
    }

    /// Take one frame. Returns the position the lens should move to, if it should move.
    pub fn on_frame(&mut self, now: u64, frame: Frame) -> Option<f64> {
        self.turn(false);
        self.take(now, frame)
    }

    fn turn(&mut self, back: bool) {
        if std::mem::replace(&mut self.back, back) != back {
            // Two ways to measure do not fit into one estimate.
            let moved_on = std::mem::take(&mut self.moved_on);
            if back {
                self.face_offset = self.offset;
            } else if moved_on {
                self.sharp_offset = self.offset;
            } else if self.known > HOME {
                // Zoomed in meanwhile from a wide picture: the place from before was a guess, and
                // the long blur says nothing about how sharp this face gets.
                self.best = self.best.max(self.cfg.usual.ln());
                self.in_vain = 0;
                if self.scan.is_some() {
                    // Nothing was found yet. A search from the middle reaches both sides.
                    self.offset = self.face_offset;
                }
                self.sharp_offset = self.offset;
            } else {
                self.offset = self.face_offset;
            }
            self.gone = None;
            self.drop_scan();
            let unsure = self.unsure;
            self.forget();
            self.unsure = unsure;
            // In doubt it is not taken for sharp before it was seen.
            let doubt = !back && self.known > HOME;
            self.now_seen = self.best + if doubt { LOST.ln() } else { 0.0 };
        }
    }

    /// `seen` is the logarithm of the sharpness of this picture.
    fn reading(&self, seen: f64, dark: bool) -> Reading {
        if dark || seen < self.least() {
            Reading::Nothing
        } else {
            Reading::Of(seen)
        }
    }

    /// Somebody is there and nothing can be measured. The lens goes with their size, and once back
    /// to where it was sharp last. It searches only when the operator has asked.
    fn nothing(&mut self, now: u64, dark: bool) -> Option<f64> {
        let since = *self.nothing_since.get_or_insert(now);
        let long = now.saturating_sub(since);
        (self.lost_since, self.soft_since, self.unsure) = (None, None, false);
        if !dark && self.may_search_whole() && (self.stranger || long >= PATIENCE_MS) {
            let first = std::mem::take(&mut self.stranger);
            let middle = self.possible(self.sharp_offset);
            let target = self.search(now, middle, first);
            if let Some(scan) = &mut self.scan {
                scan.first = first;
            }
            return target;
        }
        if long >= NOTHING_MS && !std::mem::replace(&mut self.went_back, true) {
            self.offset = self.possible(self.sharp_offset);
        }
        if self.swings(now) {
            return self.rest(now);
        }
        let target = self.offset + self.shift + self.zoom.focus();
        (now >= self.next_command)
            .then(|| self.command(now, target))
            .flatten()
    }

    fn take(&mut self, now: u64, frame: Frame) -> Option<f64> {
        if !self.on || !frame.sharpness.is_finite() {
            return None;
        }
        self.expire(now);
        let size = frame.size.filter(|s| s.is_finite() && *s > 0.0);
        if size.is_some() {
            if frame.zooming {
                return self.zoom(now);
            }
            if std::mem::take(&mut self.zoomed) {
                // The same distance as before the zoom.
                self.forget();
            }
        }
        let fresh = !self.sized;
        let wanted = size.map_or(self.shift, |s| self.cfg.lens.by_size(s, self.cfg.size_gain));
        if fresh && size.is_some() {
            // The lens stands where it stands: the offset takes what the size explains.
            self.sized = true;
            self.started_astray |= !self.chosen && !self.anybody_sharp_at(self.offset);
            self.offset -= wanted;
            self.sharp_offset = self.offset;
            if self.chosen {
                // The operator knows best, until nothing is sharp there.
                self.home = Some(self.offset);
            } else if let Some((home, reach, _)) = self.home()
                && (self.offset - home).abs() > reach
            {
                // No face is sharp there, so the lens tells nothing.
                self.offset = home;
                self.sharp_offset = home;
            }
            self.face_offset = self.offset;
        }
        // The sharp range of a long zoom is narrower than the jitter of the face size.
        // A real step is bigger than the jitter and is followed at once.
        let step = (wanted - self.shift) / SIZE_JITTER;
        let mut smooth_ms =
            SIZE_SMOOTH_MS * (1.0 / self.zoom.width() - 1.0).max(0.0) / (1.0 + step.powi(4));
        if self.back {
            smooth_ms = smooth_ms.max(BACK_SMOOTH_MS);
        }
        let since = self.last.map_or(33.0, |l| now.saturating_sub(l) as f64);
        let share = if fresh {
            1.0
        } else {
            since / (smooth_ms + since).max(1.0)
        };
        self.shift += share * (wanted - self.shift);
        let shift = self.shift;
        self.shifts.push_back((now, shift, self.offset));
        self.follow_steps(now, since);
        while self
            .shifts
            .front()
            .is_some_and(|s| s.0 + ZOOM_LAG_MS < now && self.shifts.len() > 1)
        {
            self.shifts.pop_front();
        }
        if self.back {
            // Where the person was a while ago, to tell which way they go.
            let before = self.gone.get_or_insert(shift);
            *before += (since / GONE_MS).min(1.0) * (shift - *before);
        }
        let mut seen = (frame.sharpness.max(LEAST) * self.zoom.coarser()).ln();
        if self.back {
            // Only a face shows how sharp it can be.
            seen = seen.min(self.best);
        }
        let started = *self.started.get_or_insert(now);
        if self.content.is_none()
            && (started..started + self.cfg.delay_ms + SCAN_SETTLE_MS).contains(&now)
        {
            // Nor may the place be taken for sharp before it was seen.
            self.now_seen = seen;
            return None;
        }
        let known = self.home.is_some() || self.chosen;
        // Too dark to tell sharp from blurred: only the size says something.
        let dark = frame.brightness < DARK && seen < self.best + LOST.ln() && known;
        let reading = self.reading(seen, dark);
        if self.last.is_none() || dark {
            // Nothing to compare the next picture with.
            (self.swings.mean, self.swings.range) = (None, None);
        }
        if dark {
            self.last = Some(now);
            self.drop_scan();
            return self.nothing(now, true);
        }
        if let Some(gap) = self.gap.take() {
            // Only the time counts in which the person was seen.
            let away = now.saturating_sub(gap);
            for since in [
                &mut self.lost_since,
                &mut self.soft_since,
                &mut self.nothing_since,
            ] {
                *since = since.map(|since| since + away);
            }
            if let Reading::Of(seen) = reading {
                self.now_seen = seen;
            }
        }
        let nobody_at = self.blind.take().and_then(|blind| blind.from);
        self.met = true;
        (self.had_face, self.face_at) = (true, now);
        while self.lens.len() > 1 && self.lens[1].0 + self.cfg.delay_ms <= now {
            self.lens.pop_front();
        }
        let shown = self.lens[0].1;
        let rest = self.shift + self.zoom.focus();
        if let Some((from, &(_, lens))) = nobody_at.zip(self.lens.back())
            && (lens - from).abs() > 0.5 * self.scan_step()
            && (self.offset + rest - from).abs() < 0.5 * self.scan_step()
        {
            // It would go back to where nobody was found, and lose them again. So they are looked
            // for from here on, first the other way.
            self.forget();
            self.offset = self.possible(lens - rest);
            self.sharp_offset = self.offset;
            self.moved_on = self.back;
            self.lost_on = Some(if from < lens { -1 } else { 1 });
            if reading == Reading::Nothing && !self.may_search_whole() {
                return self.nothing(now, false);
            }
            let first = std::mem::take(&mut self.stranger);
            return self.search(now, self.offset, first);
        }
        if self.stranger && self.sized && !self.back && reading != Reading::Nothing {
            // Another face has another size at the same distance and other detail. So the peak is
            // looked for at once, and nothing seen on the way is taken for sharp enough.
            self.stranger = false;
            let target = self.search(now, self.offset, true);
            if let Some(scan) = &mut self.scan {
                scan.first = true;
            }
            return target;
        }
        if let Some(look) = self.cut_look() {
            return self.end_look(now, &look);
        }
        if let Some(scan) = self.scan.take() {
            return self.scan(now, scan, reading, seen, shift);
        }
        if now < self.settled_at && self.settled_at - now < 1000 && self.content.is_none() {
            self.last = Some(now);
            return None;
        }
        let dt = self.last.map_or(33.0, |l| now.saturating_sub(l) as f64);
        self.last = Some(now);
        if reading != Reading::Nothing {
            self.measured_at = Some(now);
        }
        if let Some(content) = self.content {
            return self.stay(now, content, dt, seen);
        }
        self.follow_swings(now, dt, seen);
        let Reading::Of(seen) = reading else {
            return self.nothing(now, false);
        };
        (self.nothing_since, self.went_back) = (None, false);
        let zoomed = self.zoom.focus();
        if self.is_as_good_as_it_gets(now, dt, seen) {
            return (now >= self.next_command)
                .then(|| self.command(now, self.offset + shift + zoomed))
                .flatten();
        }
        if self.swings(now) {
            self.now_seen += (dt / SEEN_MS).min(1.0) * (seen - self.now_seen);
            return self.rest(now);
        }
        self.learn(dt.min(200.0), shown - shift - zoomed, seen);
        let rests = self.has_tried(now);
        let spread = self.estimate(dt.min(200.0), rests);
        self.now_seen += (dt / SEEN_MS).min(1.0) * (seen - self.now_seen);
        self.shorten_rest(now, seen);
        self.lost = self.now_seen < self.best + LOST.ln();
        if self.now_seen > self.best + SHARP.ln() {
            self.sharp_offset = self.offset;
            self.keep_calm(now);
            self.in_vain = 0;
            self.lost_on = None;
            // Right after a zoom `now_seen` is still that of the old picture.
            if self.sized && !self.stranger && seen > self.best + SHARP.ln() {
                self.permit(Asked::No);
            }
            if spread < UNSURE * self.half_width() {
                self.prove(dt, shown - zoomed);
            }
            if self.sized && !self.back && spread < UNSURE * self.half_width() {
                let share = (dt / HOME_MS).min(1.0);
                let home = self.home.get_or_insert(self.offset);
                *home += share * (self.offset - *home);
                if self.known > HOME {
                    // The place from the wide picture was a guess, and this one was seen.
                    self.home = Some(self.offset);
                    self.face_offset = self.offset;
                }
                let known = PASSES * self.cfg.half_width * self.zoom.width();
                self.known = self.known.min(known);
            }
            let apart = BLIND_APART * self.half_width();
            self.places.sharp_at(shown - zoomed, dt.min(200.0), apart);
        } else {
            self.calm_since = None;
        }
        if self.lost {
            let patience = if self.back && self.going_way().is_none() {
                PATIENCE_BACK_MS
            } else {
                PATIENCE_MS
            };
            let patience = (patience << self.in_vain.min(5)).min(PATIENCE_MAX_MS);
            if now.saturating_sub(*self.lost_since.get_or_insert(now)) >= patience
                && (!self.has_tried(now) || self.tried.is_some_and(|t| t.times == 0))
            {
                // One try says little about the light, so it holds no clear blur back.
                let middle = self.possible(self.sharp_offset);
                return self.search(now, middle, false);
            }
        } else {
            self.lost_since = None;
        }
        let soft_ms = match self.on_air {
            OnAir::Program => SOFT_ON_AIR_MS,
            OnAir::Preview => SOFT_NEXT_MS,
            OnAir::Unknown | OnAir::No => SOFT_MS,
        };
        if self.is_soft(now)
            && now.saturating_sub(*self.soft_since.get_or_insert(now)) >= soft_ms
            && !self.has_tried(now)
        {
            return self.search(now, self.offset, true);
        }

        // After a gap the estimate begins anew. Where a sharp face was proven and one is sharp now,
        // there is nothing to test.
        let proven = self.now_seen > self.best + SHARP.ln()
            && self
                .proof()
                .is_some_and(|proof| self.is_near(self.offset, proof.offset));
        let wide = spread > UNSURE * self.half_width();
        self.unsure = self.lost || (!self.back && wide && !proven);
        if now < self.next_command {
            return None;
        }
        let tries = self.unsure && !self.back && !self.has_tried(now);
        if tries && self.trying.is_none() {
            self.trying = Some((now, self.offset + shift));
        }
        // It ends when it is sure, or takes too long.
        let over = self
            .trying
            .filter(|(since, _)| !tries || now.saturating_sub(*since) >= TRY_MS);
        if let Some((_, from)) = over {
            self.end_test(now, from);
        }
        let tries = tries && over.is_none();
        let mut target = self.offset + shift + zoomed;
        // Turned away or lost, a test move says little and only makes the picture jump.
        if tries && !self.lost {
            let since = *self.probe_since.get_or_insert(now);
            // One side, the other side, and again.
            let side = if (now.saturating_sub(since) / PROBE_MS).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            target += side * self.cfg.probe * self.zoom.width();
        } else {
            self.probe_since = None;
        }
        self.command(now, target)
    }

    fn is_near(&self, a: f64, b: f64) -> bool {
        (a - b).abs() < ELSEWHERE * self.half_width()
    }

    /// Where a face of this size was sharp.
    fn proof(&self) -> Option<Proof> {
        let size = self.stood.filter(|_| !self.back)?.average;
        let away = |proof: &&Proof| (proof.shift - size).abs();
        self.proofs
            .iter()
            .filter(|proof| self.is_near(proof.shift, size))
            .min_by(|a, b| away(a).total_cmp(&away(b)))
            .copied()
    }

    /// This picture is sharp for sure, with the lens at `position` without the part of the zoom.
    fn prove(&mut self, dt: f64, position: f64) {
        let Some(stood) = self.stood.filter(|_| !self.back) else {
            return;
        };
        let shift = stood.average;
        if (self.shift - shift).abs() > STEP * self.half_width() {
            // On the way the average is late.
            return;
        }
        let mut proof = Proof {
            shift,
            offset: position - shift,
            sharpness: self.now_seen,
        };
        let sharper = |p: &Proof| {
            self.is_near(p.shift, shift)
                && !self.is_near(p.offset, proof.offset)
                && self.now_seen < p.sharpness + SHARP.ln()
        };
        if self.proofs.iter().any(sharper) {
            // What passes for sharp now is not what this size can be.
            return;
        }
        let near = ELSEWHERE / 2.0 * self.half_width();
        let known = |p: &Proof| (p.shift - shift).abs() < near;
        if let Some(i) = self.proofs.iter().position(known) {
            let old = self.proofs.remove(i);
            if self.is_near(old.offset, proof.offset) {
                let share = (dt / PROOF_MS).min(1.0);
                proof.shift = old.shift + share * (proof.shift - old.shift);
                proof.offset = old.offset + share * (proof.offset - old.offset);
                proof.sharpness = old.sharpness + share * (proof.sharpness - old.sharpness);
            }
        } else if self.proofs.len() == PROOFS {
            self.proofs.remove(0);
        }
        self.proofs.push(proof);
    }

    /// Follow how the sharpness swings while the lens stands, `dt` after the last picture.
    fn follow_swings(&mut self, now: u64, dt: f64, seen: f64) {
        let place = self.lens.front().map_or(0.0, |lens| lens.1);
        let size = self.stood.map_or(0.0, |stood| stood.average);
        let (lens, person) = self.swings.place;
        let far = |by: f64, widths: f64| by.abs() > widths * self.half_width();
        if far(place - lens, EXPLAINS) || far(size - person, STEP) {
            // The lens or the person went on, so that may be the reason.
            (self.swings.range, self.swings.place) = (None, (place, size));
        }
        if dt > SWING_GAP_MS {
            (self.swings.mean, self.swings.range) = (None, None);
        }
        let seen = seen.max(self.least());
        let known = self
            .proof()
            .map_or(self.best, |p| p.sharpness.max(self.best));
        let still = EXPLAINS * self.half_width();
        self.swings
            .add(now, dt, (seen, known + LOST.ln()), (place, still));
    }

    /// The readings swing as no lens makes them: the head moves, or something is before it. Another
    /// size at once is another place.
    fn swings(&self, now: u64) -> bool {
        // One far in the future means that the clock was set back.
        let lately = now < self.swings.until && self.swings.until - now <= SWINGS_MS;
        let near = |stood: Stood| (self.shift - stood.average).abs() < self.half_width();
        !self.back && lately && self.stood.is_some_and(near)
    }

    /// The readings say nothing about the lens. So it rests, where this size was sharp if that is
    /// known, and goes only with the size. A head that moves changes that too, so its mean counts.
    fn rest(&mut self, now: u64) -> Option<f64> {
        (self.lost_since, self.soft_since, self.calm_since) = (None, None, None);
        self.probe_since = None;
        (self.unsure, self.lost) = (false, false);
        if let Some((_, from)) = self.trying {
            // It counts, or the pauses between the tries would never grow.
            self.end_try(now, from);
        }
        let size = self.stood.map_or(self.shift, |stood| stood.average);
        if let Some(proof) = self.proof() {
            self.offset = self.possible(proof.offset);
            // A try before the sharpness came back has learnt from the head, and that would move
            // the lens as soon as the picture is sharp again.
            self.best = self.best.max(proof.sharpness);
            self.trials.fill(Trial::default());
            self.weight = 0.0;
        }
        if now < self.next_command {
            return None;
        }
        self.command(now, self.offset + size + self.zoom.focus())
    }

    /// A try is over that began at `from`, an offset with the part of the size.
    fn end_try(&mut self, now: u64, from: f64) -> bool {
        self.trying = None;
        let moved = (self.offset + self.shift - from).abs() > ELSEWHERE * self.half_width();
        if self.walks(now) {
            // What it has learnt on the way is worth more than a rest.
            self.tried = None;
            return moved;
        }
        let before = self.tried;
        let times = before.map_or(0, |t| (t.times + 1).min(TRIED_TIMES));
        let doubled = if moved {
            times.checked_sub(TRIED_FREE)
        } else {
            Some(times)
        };
        let pause = doubled.map_or(0, |n| (TRIED_MS << n).min(TRIED_MAX_MS));
        self.tried = Some(Tried {
            first: before.map_or(from - self.shift, |t| t.first),
            until: now + pause,
            times,
            ended: now,
            sharpest: f64::NEG_INFINITY,
        });
        moved
    }

    /// The same after test moves. What was learnt from them may be the light, so when the lens
    /// rests now without a sharp picture, it does so where it was before.
    fn end_test(&mut self, now: u64, from: f64) {
        let moved = self.end_try(now, from);
        let blurred = self.now_seen < self.best + SHARP.ln();
        let first = self.tried.filter(|t| t.until > now && blurred);
        if let Some(tried) = first {
            self.offset = self.possible(tried.first);
        }
        if !moved || first.is_some() {
            let (lost_since, calm_since) = (self.lost_since, self.calm_since);
            self.forget();
            (self.lost_since, self.calm_since) = (lost_since, calm_since);
        }
    }

    /// Notice when the person walks nearer or farther, `dt` after the last picture. The noise of the
    /// size is no step, so its average is compared.
    fn follow_steps(&mut self, now: u64, dt: f64) {
        let step = STEP * self.half_width();
        let Some(stood) = &mut self.stood else {
            self.stood = Some(Stood {
                average: self.shift,
                place: self.shift,
                left: None,
            });
            return;
        };
        stood.average += dt / (STEP_SMOOTH_MS + dt) * (self.shift - stood.average);
        if (stood.average - stood.place).abs() > step {
            (stood.place, stood.left) = (stood.average, Some(now));
        }
    }

    /// The person walks, or has just stopped: the moves that follow them tell the focus.
    fn walks(&self, now: u64) -> bool {
        let left = self.stood.and_then(|stood| stood.left);
        left.is_some_and(|left| now.saturating_sub(left) < STANDS_MS)
    }

    /// The lens has tried here lately, so it rests.
    fn has_tried(&self, now: u64) -> bool {
        self.tried.is_some_and(|t| now < t.until) && !self.walks(now)
    }

    /// See whether the place where the lens rests is ever sharp.
    fn shorten_rest(&mut self, now: u64, seen: f64) {
        let least = self.best + SHARP.ln();
        let Some(tried) = &mut self.tried else {
            return;
        };
        tried.sharpest = tried.sharpest.max(seen);
        if tried.sharpest < least && now.saturating_sub(tried.ended) >= NEVER_SHARP_MS {
            tried.until = tried.until.min(now);
        }
    }

    /// The picture is sharp.
    fn keep_calm(&mut self, now: u64) {
        let calm = now.saturating_sub(*self.calm_since.get_or_insert(now));
        if calm >= CALM_LONG_MS {
            self.tried = None;
        } else if calm >= CALM_MS
            && let Some(tried) = &mut self.tried
        {
            (tried.times, tried.until) = (0, now);
        }
    }

    /// Break a search off. The first look at another person is made again later.
    fn drop_scan(&mut self) {
        self.stranger |= self.scan.take().is_some_and(|scan| scan.first);
    }

    /// The look beside that a cut to this camera ends, if there is one.
    fn cut_look(&mut self) -> Option<Scan> {
        let cut = std::mem::take(&mut self.cut);
        self.scan.take_if(|scan| cut && scan.look && !scan.first)
    }

    /// A search cannot go on, because the face or the light went: back to where it began, whoever
    /// sees the picture. At a test place nobody is sharp, and a cut would show the jump.
    fn leave(&mut self, now: u64, scan: &Scan) -> Option<f64> {
        // Another person is looked at once more, but not again and again.
        self.stranger |= scan.first && self.in_vain == 0;
        if self.in_vain > 0 {
            self.permit(Asked::No);
        } else if scan.seen.len() < 2 {
            // It has not looked anywhere yet.
            self.permit(scan.asked);
        }
        self.in_vain += 1;
        self.lost_on = Some(scan.way);
        self.offset = self.possible(scan.middle);
        self.forget();
        self.miss(now);
        self.command(now, self.offset + self.shift + self.zoom.focus())
    }

    /// The look beside is over before its end: to the sharpest place it has seen.
    fn end_look(&mut self, now: u64, scan: &Scan) -> Option<f64> {
        let (place, sharpness) = scan.sharpest();
        self.offset = self.possible(scan.middle + f64::from(place) * self.scan_step());
        self.forget();
        if sharpness.is_finite() {
            self.now_seen = sharpness;
        }
        self.command(now, self.offset + self.shift + self.zoom.focus())
    }

    /// A search has found nothing sharper than this dim picture. So the lens rests until it changes
    /// clearly. Learning from it moved the lens to and fro, and the next search found the same.
    fn is_as_good_as_it_gets(&mut self, now: u64, dt: f64, seen: f64) -> bool {
        let Some((offset, found)) = self.as_good_as_it_gets else {
            return false;
        };
        let here = (offset - self.offset).abs() < 0.5 * self.half_width();
        let now_seen = self.now_seen + (dt / SEEN_MS).min(1.0) * (seen - self.now_seen);
        let change = now_seen - found;
        if !here || found > self.best_before + SOFT_LATER.ln() || change < SOFTER.ln() {
            return false;
        }
        if change > -SOFTER.ln() {
            // The light is coming back. Only when it does not grow any more it tells how sharp the
            // picture is, and what was sharp before it went is what to expect.
            let (since, then) = *self.brighter.get_or_insert((now, now_seen));
            if now_seen > then - BRIGHTER.ln() {
                self.brighter = Some((now, now_seen));
            } else if now.saturating_sub(since) >= BRIGHTER_MS {
                self.in_vain = 0;
                self.best = self.best.max(self.best_before);
                self.as_good_as_it_gets = None;
                // What was learnt in the dark would make any brighter place look like the peak.
                self.forget();
                self.now_seen = now_seen;
                return false;
            }
        } else {
            self.brighter = None;
        }
        self.now_seen = now_seen;
        (self.lost_since, self.soft_since) = (None, None);
        (self.unsure, self.lost) = (false, false);
        true
    }

    /// Softer than this person was, with a lens that rests, and nobody has looked yet whether it
    /// can be sharper here.
    fn is_soft(&mut self, now: u64) -> bool {
        let looked = self.as_good_as_it_gets.is_some_and(|(offset, seen)| {
            (offset - self.offset).abs() < 0.5 * self.half_width()
                && self.now_seen > seen + SOFTER.ln()
        });
        let clearly = self.has_looked || self.on_air == OnAir::Program;
        let soft = self.sized
            && !self.back
            && !self.lost
            && !looked
            && self.now_seen < self.best + if clearly { SOFT_LATER } else { SOFT }.ln();
        if !soft || now < self.next_command + SAME_WAY_MS {
            self.soft_since = None;
        }
        soft
    }

    /// Turned away and on the way nearer or farther: that way. The width of a body tells it late and
    /// too little, so the sharp place is on that side.
    fn going_way(&self) -> Option<i32> {
        let by = self.shift - self.gone.filter(|_| self.back)?;
        (by.abs() > GOING * self.half_width()).then_some(if by < 0.0 { -1 } else { 1 })
    }

    /// Look for the sharp position, from here.
    fn search(&mut self, now: u64, middle: f64, look: bool) -> Option<f64> {
        // First the way the person goes, else to where faces usually are sharp.
        let way = self.going_way().unwrap_or(match self.home() {
            Some((home, _, _)) if home < middle => -1,
            _ => 1,
        });
        // That way the face got lost before.
        let way = self.lost_on.take().map_or(way, |lost| -lost);
        self.unsure = true;
        self.soft_since = None;
        let mut scan = Scan::new(now, middle, way, look);
        scan.whole = self.may_search_whole();
        scan.asked = self.asked;
        // What the operator asked for may be another person or another place.
        let known = !scan.whole && self.nothing_since.is_none();
        scan.before = known.then_some(self.now_seen);
        if scan.whole && self.asked == Asked::Whole {
            // Somebody is there, so the usual places need no tour any more.
            self.asked = Asked::Person;
        }
        self.scan = Some(scan);
        self.command(now, middle + self.shift + self.zoom.focus())
    }

    /// The zoom moves: the person stays at the distance from before it, the focus follows the zoom.
    fn zoom(&mut self, now: u64) -> Option<f64> {
        let measured = self.nothing_since.is_none()
            && self
                .measured_at
                .is_some_and(|at| now.saturating_sub(at) <= MEASURED_MS);
        if self.asked == Asked::Zoomed || self.asked == Asked::No && !self.zoomed && measured {
            // The time counts from its end.
            self.permit(Asked::Zoomed);
        }
        self.as_good_as_it_gets = None;
        self.tried = None;
        self.proofs.clear();
        if let Some(content) = &mut self.content {
            // Good enough before the zoom may be blurred after it.
            (content.good_since, content.measured) = (None, false);
        }
        self.last = None;
        if !std::mem::replace(&mut self.zoomed, true) {
            self.drop_scan();
            if let Some(&(_, shift, offset)) = self.shifts.front() {
                (self.shift, self.offset) = (shift, offset);
            }
            self.forget();
        }
        let target = self.offset + self.shift + self.zoom.focus();
        (now >= self.next_command)
            .then(|| self.command(now, target))
            .flatten()
    }

    /// Keep the operator's focus on the person, without any test move, until it is clearly lost.
    fn stay(&mut self, now: u64, mut content: Content, dt: f64, seen: f64) -> Option<f64> {
        let first = content.since.is_none();
        let since = *content.since.get_or_insert(now);
        self.now_seen = if first {
            seen
        } else {
            self.now_seen + (dt / SEEN_MS).min(1.0) * (seen - self.now_seen)
        };
        let least = self.least();
        if seen < least && !content.measured {
            content.good_since = None;
        }
        if self.now_seen >= least {
            content.blurred_since = None;
            let good = *content.good_since.get_or_insert(now);
            content.measured |= now.saturating_sub(good) >= CONTENT_LEARN_MS;
        } else if content.measured {
            // It was good enough before, and now nothing can be measured. That says nothing.
            content.lost_since = None;
            self.content = Some(content);
            return (now >= self.next_command)
                .then(|| self.command(now, self.offset + self.shift + self.zoom.focus()))
                .flatten();
        } else if self.sized
            && now.saturating_sub(*content.blurred_since.get_or_insert(now)) >= NOBODY_WANTS_MS
        {
            self.home = None;
            (self.content, self.chosen) = (None, false);
            // Where the lens stands says nothing. Where a face was sharp last says most.
            let sharp = self.places.sharp.map_or(self.offset, |s| s - self.shift);
            self.offset = self.possible(sharp);
            self.sharp_offset = self.offset;
            // Turned away: the face that returns must not bring the blur back.
            self.face_offset = self.offset;
            self.best = self.cfg.usual.ln();
            self.forget();
            return self.command(now, self.offset + self.shift + self.zoom.focus());
        }
        if now.saturating_sub(since) < CONTENT_LEARN_MS {
            self.best = self.now_seen;
        } else if self.now_seen < self.best + CONTENT.ln() {
            let lost = *content.lost_since.get_or_insert(now);
            if now.saturating_sub(lost) >= CONTENT_LOST_MS {
                self.forget();
                self.content = None;
                return None;
            }
        } else {
            content.lost_since = None;
            self.best = self.best.max(self.now_seen);
        }
        self.content = Some(content);
        if now < self.next_command {
            return None;
        }
        self.command(now, self.offset + self.shift + self.zoom.focus())
    }

    /// Send the lens somewhere, if it is worth a move.
    fn command(&mut self, now: u64, target: f64) -> Option<f64> {
        // Where a face of this size can be sharp is known better than how far the lens may travel
        // from where it was switched on: that may have been out of focus.
        let travel = self.cfg.max_travel;
        let target = match self.home() {
            Some(_) if self.content.is_none() => {
                let rest = self.shift + self.zoom.focus();
                self.possible(target - rest) + rest
            }
            _ => target.clamp(self.anchor - travel, self.anchor + travel),
        };
        self.send(now, target)
    }

    fn send(&mut self, now: u64, target: f64) -> Option<f64> {
        let (near, far) = self.cfg.lens.ends();
        let target = target.clamp(near, far);
        let last = self.lens.back()?.1;
        let by = target - last;
        // Going on the same way is cheap, turning round is what the eye sees as pulsing.
        let same_way = by * self.going > 0.0 && now < self.next_command + SAME_WAY_MS;
        let worth = if same_way || (self.unsure && !self.has_tried(now)) || self.astray {
            WORTH
        } else {
            TURN
        };
        if by.abs() < worth * self.half_width() {
            return None;
        }
        if by.abs() > FAR * self.half_width() {
            // The picture may show the old or the new place for a moment.
            self.settled_at = now + self.cfg.delay_ms + SCAN_SETTLE_MS;
        }
        self.going = by;
        self.astray = false;
        self.next_command = now + COMMAND_MS;
        self.lens.push_back((now, target));
        Some(target)
    }

    /// Measure one position of the scan, then go to the next one or stop at the sharpest.
    fn scan(
        &mut self,
        now: u64,
        mut scan: Scan,
        reading: Reading,
        seen: f64,
        shift: f64,
    ) -> Option<f64> {
        let age = now.saturating_sub(scan.since);
        if age < self.cfg.delay_ms + SCAN_SETTLE_MS {
            self.scan = Some(scan);
            return None;
        }
        if reading == Reading::Of(seen) {
            scan.dark_since = None;
        } else if scan.has_to_read(self.least()) {
            if now.saturating_sub(*scan.dark_since.get_or_insert(now)) <= BLINK_MS {
                // Look at this place again when the light is back.
                scan.since = now.saturating_sub(self.cfg.delay_ms + SCAN_SETTLE_MS);
                (scan.sum, scan.pictures) = (0.0, 0);
                self.scan = Some(scan);
                return None;
            }
            if !scan.whole {
                return self.leave(now, &scan);
            }
            // The operator has asked for it, so it goes on: there is nothing at this place.
        }
        scan.sum += seen;
        scan.pictures += 1;
        if age < self.cfg.delay_ms + SCAN_SETTLE_MS + SCAN_MEASURE_MS {
            self.scan = Some(scan);
            return None;
        }
        let sharp = scan.sum / f64::from(scan.pictures);
        scan.seen.push((scan.at, sharp));
        self.looked = self.lens.back().map(|&(_, focus)| Looked {
            place: scan.at,
            focus,
            sharpness: sharp.exp(),
            by_size: shift,
        });
        let step = self.scan_step();
        let poorest = self.poorest();
        let side = if self.back {
            SCAN_SIDE_BACK
        } else if !scan.whole {
            SCAN_SMALL
        } else {
            // A place beside the sharp one is enough to find it.
            let known = (self.known / step - 1.0).ceil() as i32;
            known.clamp(SCAN_SIDE, SCAN_FAR)
        };
        let next = if !scan.first && sharp > self.best + ENOUGH.ln() {
            None
        } else {
            // Places where no face of this size can be sharp are left out.
            let middle = scan.middle;
            scan.next(poorest, side, |place| {
                let offset = middle + f64::from(place) * step;
                (self.possible(offset) - offset).abs() < 0.3 * step
            })
        };
        let rest = shift + self.zoom.focus();
        if let Some(next) = next {
            (scan.at, scan.since, scan.sum, scan.pictures) = (next, now, 0.0, 0);
            let offset = scan.middle + f64::from(next) * step;
            self.scan = Some(scan);
            return self.command(now, offset + rest);
        }
        let peak = scan.peak();
        if scan.whole {
            self.permit(Asked::No);
        }
        self.has_looked = scan.look;
        self.offset = self.possible(scan.middle + peak.place * step);
        if let Some(half) = peak.half {
            let wide = (half * SCAN_STEP).clamp(NARROWEST, WIDEST);
            self.wide += 0.5 * (wide - self.wide);
        }
        let found = !scan.first && peak.sharpness > self.best + SHARP.ln();
        let whole = peak.half.is_some() && peak.sharpness >= poorest;
        if whole {
            // It was seen to be the sharpest place, so it is not the operator's choice any more.
            self.chosen = false;
        }
        if whole || (found && peak.sharpness >= poorest) {
            if self.known > HOME {
                // The place from the wide picture was a guess, and this one was seen.
                self.home = Some(self.offset);
                self.face_offset = self.offset;
            }
            self.known = 0.0;
        }
        if !found && peak.sharpness < self.least() {
            // Blurred everywhere, so none of it says anything: go where faces are sharp.
            // If that was the operator's choice, it is no use any more.
            if self.chosen {
                self.home = None;
            }
            let usual = self.home().filter(|_| self.started_astray).map(|h| h.0);
            self.offset = self.possible(usual.unwrap_or(self.sharp_offset));
            self.went_back = true;
        }
        self.forget();
        self.now_seen = peak.sharpness;
        let way = (self.offset - scan.middle).abs();
        if scan.whole || scan.first || (found && way > ELSEWHERE * self.half_width()) {
            self.tried = None;
        } else {
            self.end_try(now, scan.middle + shift);
        }
        if peak.half.is_some() || scan.look || peak.sharpness >= self.least() {
            self.as_good_as_it_gets = Some((self.offset, peak.sharpness));
            // Of another person, and where everything was tried, nobody expects more.
            self.brighter = None;
            self.best_before = if scan.whole || scan.first {
                peak.sharpness
            } else {
                self.best
            };
        }
        if found {
            self.in_vain = 0;
        } else {
            self.in_vain += u32::from(!scan.look);
            // Nothing is as sharp as before: the light or the face is another one.
            if peak.sharpness >= poorest {
                self.best = peak.sharpness;
            }
        }
        self.command(now, self.offset + rest)
    }

    /// Put the picture into every trial. `position` is the lens position without the part that
    /// follows the face size.
    fn learn(&mut self, dt: f64, position: f64, seen: f64) {
        let keep = (-dt / MEMORY_MS).exp();
        self.weight = self.weight * keep + dt;
        let share = dt / self.weight;
        for i in 0..self.trials.len() {
            let away = (position - self.offset_of(i)) / self.half_width();
            let best = seen + (1.0 + away * away).ln();
            let t = &mut self.trials[i];
            let off = best - t.mean;
            t.mean += share * off;
            t.variance = (1.0 - share) * (t.variance + share * off * off);
        }
    }

    /// Find the most likely offset and make it the middle of the trials. Returns how far off it
    /// may be. While the lens `rests` the offset stays: the changes of the light tell nothing.
    fn estimate(&mut self, dt: f64, rests: bool) -> f64 {
        let pictures = self.weight / FACE_NOISE_MS;
        let half = self.half_width();
        let offset_spread = if self.lost {
            LOST_SPREAD
        } else {
            OFFSET_SPREAD
        };
        let home = self.home();
        let cost: Vec<f64> = (0..self.trials.len())
            .map(|i| {
                let t = &self.trials[i];
                let wandered = (i as f64 - SIDE as f64) * GRID / offset_spread;
                let odd = (t.mean - self.best) / BEST_SPREAD;
                let strange =
                    home.map_or(0.0, |(home, _, spread)| (self.offset_of(i) - home) / spread);
                0.5 * (pictures * t.variance / FACE_NOISE.powi(2)
                    + wandered.powi(2)
                    + odd.powi(2)
                    + strange.powi(2))
            })
            .collect();
        let least = cost.iter().copied().fold(f64::INFINITY, f64::min);
        let (mut sum, mut mean, mut square) = (0.0, 0.0, 0.0);
        for (i, c) in cost.iter().enumerate() {
            let (p, x) = ((least - c).exp(), i as f64 - SIDE as f64);
            sum += p;
            mean += p * x;
            square += p * x * x;
        }
        mean /= sum;
        let spread = (square / sum - mean * mean).max(0.0).sqrt() * GRID * half;

        let steps = mean.round() as isize;
        let top = self.trials[(SIDE as isize + steps).clamp(0, 2 * SIDE as isize) as usize].mean;
        // Believe in better at once, in worse only slowly: a blurred picture is not the new best.
        let time = if top > self.best { BETTER_MS } else { WORSE_MS };
        self.best += (dt / time).min(1.0) * (top - self.best);
        let usual = self.cfg.usual;
        self.best = self
            .best
            .clamp((POOREST * usual).ln(), (RICHEST * usual).ln());
        if !rests {
            self.recentre(steps);
        }
        spread
    }

    /// Move the trials by whole steps, so that the likely offset stays in the middle.
    fn recentre(&mut self, steps: isize) {
        if steps == 0 {
            return;
        }
        let end = self.trials.len() as isize - 1;
        let old = self.trials.clone();
        for (i, t) in self.trials.iter_mut().enumerate() {
            *t = old[(i as isize + steps).clamp(0, end) as usize];
        }
        let next = self.offset + steps as f64 * self.step();
        // Where no face of this size can be sharp there is nothing to find.
        self.offset = if self.home().is_some() {
            self.possible(next)
        } else {
            let rest = self.shift + self.zoom.focus();
            let travel = self.cfg.max_travel;
            self.possible(next.clamp(self.anchor - travel - rest, self.anchor + travel - rest))
        };
    }
}
