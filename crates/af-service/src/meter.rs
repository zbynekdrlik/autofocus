//! How sharp the face is, for the people who watch the panel. Steering has its own idea of the
//! best sharpness, which takes the operator's focus as sharp; the operator must see when it is not.

use af_core::controller::Frame;

/// Weight of one picture in the shown sharpness.
const WEIGHT: f64 = 0.25;
/// Weight of a sharper picture than ever in what counts as sharp. One lucky picture is not enough.
const SHARPER: f64 = 0.1;
/// Autofocus has to be sure of its focus for this long before its sharpness counts.
const SURE_MS: u64 = 700;
/// How fast a face with less detail than the one before is learnt meanwhile.
const LEARN_MS: f64 = 4000.0;
/// No face is sharp with less than this. A usual one in focus has 30.
const LEAST: f64 = 10.0;
/// Turned by hand: a peak is a rise by this factor and then a fall by it. Less may be noise, or a
/// turn to and fro in a blurred picture.
const PEAK: f64 = 2.0;
/// Weight of one picture for finding the peak. A fast turn is through it in a few pictures.
const QUICK: f64 = 0.5;
/// When the face was gone for this long, another person may have come.
const GONE_MS: u64 = 3000;
/// The same when nobody measured at all: the panel was not on the screen.
const UNSEEN_MS: u64 = 30_000;
/// The lens has moved when its position differs by more than this. Its smallest step is 0.0006.
const MOVED: f64 = 0.001;
/// Bigger faces show coarser detail, as in af-core's guide.
const SIZE_POWER: f64 = 1.5;

#[derive(Debug, Default)]
pub struct Meter {
    /// Logarithm of the sharpness, as if the face had the size 1.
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
    /// It has risen enough.
    top: Option<Top>,
}

/// The sharpest since the rise.
#[derive(Debug)]
struct Top {
    sharpness: f64,
    /// Where the lens was at the rise and at the top.
    risen_at: Option<f64>,
    at: Option<f64>,
}

impl Top {
    /// Whether the lens went on in the same direction. Turned back before the sharp point, the
    /// sharpness rises and falls just the same.
    fn passed(&self, lens: Option<f64>) -> bool {
        let (Some(risen), Some(top), Some(fallen)) = (self.risen_at, self.at, lens) else {
            return false;
        };
        let (up, down) = (top - risen, fallen - top);
        up * down > 0.0 && up.abs() > MOVED && down.abs() > MOVED
    }
}

impl Meter {
    /// Take a picture. `coarser`: by how much the zoom makes the detail coarser. `sure`: autofocus
    /// found this focus by itself and is sure of it.
    pub fn read(&mut self, now: u64, frame: &Frame, coarser: f64, sure: bool) {
        self.gone_since = None;
        let dt = self.last.replace(now).map_or(0, |l| now.saturating_sub(l)) as f64;
        let Some(size) = frame.size.filter(|s| s.is_finite() && *s > 0.0) else {
            // Nothing tells what would be sharp.
            *self = Self::default();
            return;
        };
        let grown = SIZE_POWER * size.ln() + coarser.ln();
        let seen = frame.sharpness.max(1.0).ln() + grown;
        let shown = self.shown.map_or(seen, |old| old + WEIGHT * (seen - old));
        self.shown = Some(shown);
        self.least = LEAST.ln() + grown;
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
    /// position, if it was read lately.
    pub fn read_by_hand(&mut self, now: u64, frame: &Frame, lens: Option<f64>) {
        if self.last.is_some_and(|last| now > last + UNSEEN_MS) {
            self.sharp = None;
        }
        self.read(now, frame, 1.0, false);
        let Some(size) = frame.size.filter(|_| self.shown.is_some()) else {
            return;
        };
        let seen = frame.sharpness.max(1.0).ln() + SIZE_POWER * size.ln();
        let turn = self.turn.get_or_insert(Turn {
            quick: seen,
            low: seen,
            top: None,
        });
        turn.quick += QUICK * (seen - turn.quick);
        let (quick, step) = (turn.quick, PEAK.ln());
        match &mut turn.top {
            None => {
                turn.low = turn.low.min(quick);
                if quick > turn.low + step {
                    turn.top = Some(Top {
                        sharpness: quick,
                        risen_at: lens,
                        at: lens,
                    });
                }
            }
            Some(top) => {
                if quick > top.sharpness {
                    (top.sharpness, top.at) = (quick, lens);
                }
                if quick < top.sharpness - step {
                    let (peak, passed) = (top.sharpness, top.passed(lens));
                    (turn.low, turn.top) = (quick, None);
                    let known = self.sharp.is_some_and(|sharp| sharp >= peak);
                    if passed && peak > self.least && !known {
                        self.sharp = Some(peak);
                    }
                }
            }
        }
    }

    /// A picture without a face while autofocus is off.
    pub fn lose_by_hand(&mut self, now: u64) {
        self.lose();
        if now > *self.gone_since.get_or_insert(now) + GONE_MS {
            self.sharp = None;
        }
    }

    /// The face is gone. What is sharp stays known.
    pub fn lose(&mut self) {
        self.shown = None;
        self.turn = None;
        self.sure_since = None;
    }

    /// `1` = as sharp as this face gets. `None` until that is known.
    pub fn quality(&self) -> Option<f64> {
        let (shown, sharp) = (self.shown?, self.sharp?);
        Some((shown - sharp.max(self.least)).exp().min(1.0))
    }
}
