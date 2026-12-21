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
/// Turned by hand, a peak was passed when this part of its sharpness is left.
const PASSED: f64 = 0.7;
/// A peak below this part of what was sharp before is a bump in a blurred picture.
const BUMP: f64 = 0.5;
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
    /// The sharpest since the last peak, while the operator focuses by hand.
    top: Option<f64>,
}

impl Meter {
    /// Take a picture. `coarser`: by how much the zoom makes the detail coarser. `sure`: autofocus
    /// found this focus by itself and is sure of it.
    pub fn read(&mut self, now: u64, frame: &Frame, coarser: f64, sure: bool) {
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
    /// through it: the picture gets sharper and then blurred again.
    pub fn read_by_hand(&mut self, now: u64, frame: &Frame) {
        self.read(now, frame, 1.0, false);
        let Some(shown) = self.shown else {
            return;
        };
        let top = self.top.map_or(shown, |top| top.max(shown));
        self.top = Some(top);
        if shown > top + PASSED.ln() {
            return;
        }
        self.top = Some(shown);
        self.sharp = match self.sharp {
            Some(sharp) if top < sharp + BUMP.ln() => Some(sharp),
            // Another face may have less detail, so a lower peak counts by half.
            Some(sharp) if top < sharp => Some((sharp + top) / 2.0),
            _ => Some(top),
        };
    }

    /// The face is gone. What is sharp stays known.
    pub fn lose(&mut self) {
        self.shown = None;
        self.top = None;
        self.sure_since = None;
    }

    /// `1` = as sharp as this face gets. `None` until that is known.
    pub fn quality(&self) -> Option<f64> {
        let (shown, sharp) = (self.shown?, self.sharp?);
        Some((shown - sharp.max(self.least)).exp().min(1.0))
    }
}
