//! How sharp the face is, for the people who watch the panel. Steering has its own idea of the
//! best sharpness, which takes the operator's focus as sharp; the operator must see when it is not.

use af_core::controller::Frame;
use af_core::lens::{Lens, Zoom};

/// Weight of one picture in the shown sharpness.
const WEIGHT: f64 = 0.25;
/// Weight of a sharper picture than ever in what counts as sharp. One lucky picture is not enough.
const SHARPER: f64 = 0.1;
/// Autofocus has to be sure of its focus for this long before its sharpness counts.
const SURE_MS: u64 = 700;
/// How fast a face with less detail than the one before is learnt meanwhile.
const LEARN_MS: f64 = 3000.0;
/// No face is sharp with less than this. A usual one in focus has 22 to 27, a blurred one 0 to 1.
const LEAST: f64 = 8.0;
/// Turned by hand: a peak is a rise by this factor and then a fall by it. Less may be noise, or a
/// turn to and fro in a blurred picture.
const PEAK: f64 = 2.0;
/// Weight of one picture for finding the peak. A fast turn is through it in a few pictures.
const QUICK: f64 = 0.5;
/// When the face was gone for this long, another person may have come.
const GONE_MS: u64 = 3000;
/// The same when nobody measured at all: the panel was not on the screen.
const UNSEEN_MS: u64 = 30_000;
/// A peak is passed when the lens went this far beyond it, at 150 mm: a third of the way on which
/// half of the sharpness is lost. Not less than a step of the lens.
const BEYOND: f64 = 0.005;
const STEP: f64 = 0.0008;
#[derive(Debug, Default)]
pub struct Meter {
    /// Logarithm of the sharpness.
    shown: Option<f64>,
    /// The same of what is known as sharp.
    sharp: Option<f64>,
    least: f64,
    last: Option<u64>,
    sure_since: Option<u64>,
    /// Since when there are pictures without a face.
    gone_since: Option<u64>,
    /// The operator turns the focus by hand.
    turn: Option<Turn>,
}

/// The way of the sharpness (logarithm) over the peaks.
#[derive(Debug)]
struct Turn {
    quick: f64,
    low: f64,
    /// Where the lens was then.
    low_at: Option<f64>,
    /// It has risen enough.
    top: Option<Top>,
}

/// The sharpest since the rise.
#[derive(Debug)]
struct Top {
    sharpness: f64,
    /// Where the lens was at the most blurred point before, and at the top.
    low_at: Option<f64>,
    at: Option<f64>,
    /// The ends of the way of the lens since the rise.
    way: Option<(f64, f64)>,
}

impl Top {
    fn follow(&mut self, lens: Option<f64>) {
        if let Some(lens) = lens {
            let (from, to) = self.way.unwrap_or((lens, lens));
            self.way = Some((from.min(lens), to.max(lens)));
        }
    }

    /// How far the lens went beyond the top, in the direction it came. Turned back before the
    /// sharp point, the sharpness rises and falls just the same, but the lens never gets beyond.
    fn beyond(&self) -> Option<f64> {
        let ((from, to), at) = (self.way?, self.at?);
        Some(if at > self.low_at? {
            to - at
        } else {
            at - from
        })
    }
}

impl Meter {
    /// Take a picture. `coarser`: by how much the zoom makes the detail coarser. `sure`: autofocus
    /// found this focus by itself and is sure of it.
    pub fn read(&mut self, now: u64, frame: &Frame, coarser: f64, sure: bool) {
        self.gone_since = None;
        let dt = self.last.replace(now).map_or(0, |l| now.saturating_sub(l)) as f64;
        if !frame.size.is_some_and(|s| s.is_finite() && s > 0.0) {
            // Nothing tells what would be sharp.
            *self = Self::default();
            return;
        }
        let seen = frame.sharpness.max(1.0).ln() + coarser.ln();
        let shown = self.shown.map_or(seen, |old| old + WEIGHT * (seen - old));
        self.shown = Some(shown);
        self.least = LEAST.ln() + coarser.ln();
        if let Some(sharp) = &mut self.sharp
            && shown > *sharp
        {
            *sharp += SHARPER * (shown - *sharp);
        }
        if !sure {
            self.sure_since = None;
            return;
        }
        if now.saturating_sub(*self.sure_since.get_or_insert(now)) < SURE_MS {
            return;
        }
        let sharp = self.sharp.get_or_insert(shown);
        *sharp += (dt / LEARN_MS).min(1.0) * (shown - *sharp);
    }

    /// Take a picture while autofocus is off. What is sharp shows when the operator turns the focus
    /// through it: the picture gets much sharper and then much more blurred again. `lens`: its
    /// position when the picture was taken, if it is known.
    pub fn read_by_hand(&mut self, now: u64, frame: &Frame, lens: Option<f64>, kind: Lens) {
        let gone = self.gone_since.is_some_and(|since| now > since + GONE_MS);
        if gone || self.last.is_some_and(|last| now > last + UNSEEN_MS) {
            self.sharp = None;
        }
        self.read(now, frame, 1.0, false);
        if self.shown.is_none() {
            return;
        }
        let seen = frame.sharpness.max(1.0).ln();
        let turn = self.turn.get_or_insert(Turn {
            quick: seen,
            low: seen,
            low_at: lens,
            top: None,
        });
        turn.quick += QUICK * (seen - turn.quick);
        let (quick, step) = (turn.quick, PEAK.ln());
        let mut zoom = Zoom::new(kind);
        zoom.read(frame.zoom.unwrap_or(150.0));
        let beyond = (BEYOND * zoom.width()).max(STEP);
        match &mut turn.top {
            None => {
                // At first the position is not known yet.
                if quick < turn.low || turn.low_at.is_none() {
                    (turn.low, turn.low_at) = (turn.low.min(quick), lens);
                }
                if quick > turn.low + step {
                    turn.top = Some(Top {
                        sharpness: quick,
                        low_at: turn.low_at,
                        at: lens,
                        way: None,
                    });
                }
            }
            Some(top) => {
                if quick > top.sharpness {
                    (top.sharpness, top.at) = (quick, lens);
                }
                top.follow(lens);
                if quick < top.sharpness - step {
                    let (peak, passed) = (top.sharpness, top.beyond().is_some_and(|b| b > beyond));
                    (turn.low, turn.low_at, turn.top) = (quick, lens, None);
                    let known = self.sharp.is_some_and(|sharp| sharp >= peak);
                    if passed && peak > self.least && !known {
                        self.sharp = Some(peak);
                    }
                }
            }
        }
    }

    /// Take a picture of the person turned away. It never says how sharp the face can be.
    pub fn read_back(&mut self, now: u64, frame: &Frame) {
        let sharp = self.sharp;
        self.read(now, frame, 1.0, false);
        if let (Some(shown), Some(sharp)) = (&mut self.shown, sharp) {
            *shown = shown.min(sharp);
        }
        self.sharp = sharp;
    }

    /// A picture without a face. What is sharp stays known: autofocus learns another person by
    /// itself, and by hand it is forgotten after a while.
    pub fn no_face(&mut self, now: u64) {
        self.lose();
        self.gone_since.get_or_insert(now);
    }

    /// Nothing is measured.
    pub fn lose(&mut self) {
        self.shown = None;
        self.turn = None;
        self.sure_since = None;
    }

    /// The sharpness that counts as sharp for this face at this zoom. `None` until it is known.
    pub fn expected(&self) -> Option<f64> {
        // `least` is the same limit at this zoom.
        let coarser = self.least - LEAST.ln();
        Some((self.sharp?.max(self.least) - coarser).exp())
    }

    /// `1` = as sharp as this face gets. `None` until that is known.
    pub fn quality(&self) -> Option<f64> {
        let (shown, sharp) = (self.shown?, self.sharp?);
        Some((shown - sharp.max(self.least)).exp().min(1.0))
    }
}
