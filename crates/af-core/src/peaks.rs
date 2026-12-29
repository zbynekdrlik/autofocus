//! What a moving head tells about the lens. A bowed head, a hand or another head before the face only
//! takes sharpness away. So while the readings swing, their peaks measure the lens and the falls say
//! nothing (#1, cam5 27.12. and 29.12.2026).

use std::collections::VecDeque;

/// With the sharpness `1 / (1 + x²)` a lens that moves by `d` half widths changes the logarithm by
/// `d` at most. What changes by this at a lens that stands, almost a factor of 2, is not its doing.
pub const SWING: f64 = 0.6;
/// A fall that did not return in this time is no swing.
const RETURNS_MS: u64 = 3500;
/// A head is up again at once. Somebody who walks out of the focus and back needs longer.
const QUICK_MS: u64 = 400;
/// Two returns within this time are one: while the head still gets up it may seem to fall again.
const ONCE_MS: u64 = 1000;
/// The head moves for so long after the last swing. A peak that was there only for a moment is the
/// best of a place when no better one came in this time.
pub const LATELY_MS: u64 = 8000;
/// A place is judged for somewhat longer than the head stayed down lately. A long time down is
/// forgotten in steps: the bowed head of 29.12.2026 was not up again for 5.5 s now and then.
const LONGER_MS: u64 = 300;
const FORGET: f64 = 0.8;
/// A peak is steady when half of the pictures are as sharp as this.
const NEAR: f64 = 0.35;
/// Less than this many half widths away is the same place.
const SAME: f64 = 0.5;
/// Single pictures are noisy, so their mean over this time counts while the lens stands.
const MEAN_MS: f64 = 100.0;
const STANDS: f64 = 0.1;
/// The delay of the picture is known to one picture only.
const SETTLE_MS: u64 = 35;

#[derive(Debug, Clone, Copy)]
struct Picture {
    at: u64,
    /// Where the lens was, in half widths.
    place: f64,
    stands: bool,
    seen: f64,
}

impl Picture {
    /// The least that the lens can make of this at another place.
    fn least(&self, at: f64) -> f64 {
        self.seen - (self.place - at).abs()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swing {
    Fell,
    /// It came back, and not because of the lens.
    Returned,
}

/// The last pictures. Every sharpness here is a logarithm.
#[derive(Debug, Clone, Default)]
pub struct Peaks {
    pictures: VecDeque<Picture>,
    /// Since when it is down, and from where it fell.
    fall: Option<(u64, f64)>,
    /// When it was sharp last, and where the lens was then.
    sharp: Option<(u64, f64)>,
    /// So long the head stayed down lately.
    down: u64,
    /// The head counts as moving until then.
    until: u64,
    /// When the lens moved last.
    moved: u64,
    /// So often it came back, and when it did last.
    times: u32,
    returned: u64,
}

impl Peaks {
    /// Take a picture of the lens at `place`, in half widths, which `moves` when it was sent somewhere
    /// else already. Above `sharp` nobody would call it blurred.
    pub fn add(
        &mut self,
        now: u64,
        place: f64,
        moves: bool,
        seen: f64,
        sharp: f64,
    ) -> Option<Swing> {
        if self.pictures.back().is_some_and(|last| last.at > now) {
            // The clock was set back.
            *self = Self::default();
        }
        let last = self.pictures.back().copied();
        if moves || last.is_none_or(|last| (last.place - place).abs() >= STANDS) {
            self.moved = now;
        }
        // While the lens moves, and a little longer, nobody knows what place a picture shows.
        let stands = now.saturating_sub(self.moved) >= SETTLE_MS;
        let mut seen = seen;
        if let Some(last) = last.filter(|last| stands && last.stands) {
            let share = ((now - last.at) as f64 / MEAN_MS).min(1.0);
            seen = last.seen + share * (seen - last.seen);
        }
        self.pictures.push_back(Picture {
            at: now,
            place,
            stands,
            seen,
        });
        self.pictures.retain(|p| p.at + LATELY_MS >= now);
        // Elsewhere it is the lens that is not sharp.
        self.sharp
            .take_if(|(_, there)| (*there - place).abs() >= SAME);
        if seen > sharp {
            let before = self.sharp.replace((now, place));
            let down = before.map_or(0, |(at, _)| now.saturating_sub(at));
            if (LONGER_MS..LATELY_MS).contains(&down) {
                self.down = down.max((self.down as f64 * FORGET) as u64);
            }
        }
        let Some((since, from)) = self.fall else {
            let top = self.highest(now.saturating_sub(RETURNS_MS), place);
            if seen >= top - SWING {
                return None;
            }
            self.fall = Some((now, top));
            if self.swing(now) {
                self.until = now + LATELY_MS;
            }
            return Some(Swing::Fell);
        };
        let bottom = self
            .pictures
            .iter()
            .rev()
            .take_while(|p| p.stands)
            .take_while(|p| p.at >= since.max(now.saturating_sub(QUICK_MS)))
            .map(|p| p.seen)
            .fold(f64::INFINITY, f64::min);
        if seen > bottom + SWING {
            self.fall = None;
            self.down = self.down.max(now - since);
            if !self.swing(now) {
                self.times = 0;
            }
            if self.times == 0 || now.saturating_sub(self.returned) > ONCE_MS {
                (self.times, self.returned) = (self.times + 1, now);
            }
            self.until = now + LATELY_MS;
            return Some(Swing::Returned);
        }
        if seen > from - SWING / 2.0 {
            // The lens has repaired it.
            self.fall = None;
        } else if now - since > RETURNS_MS {
            // It was the lens.
            self.fall = None;
        }
        None
    }

    /// The head moves.
    pub fn swing(&self, now: u64) -> bool {
        now < self.until
    }

    /// The head still counts as moving for this time longer.
    pub fn wait(&mut self, ms: u64) {
        self.until += ms;
    }

    /// It was seen to come back only once: that may have been the light or a step.
    pub fn once(&self) -> bool {
        self.times == 1
    }

    /// The head does not move after all.
    pub fn end(&mut self) {
        self.until = 0;
    }

    /// So long a place has to be watched until a peak could have come.
    pub fn patience(&self) -> u64 {
        (self.down + self.down / 2 + LONGER_MS).min(LATELY_MS)
    }

    /// What this place showed at best, and whether that was steady. A steady peak counts at once, one
    /// that was there only for a moment when no better one came for long.
    pub fn best(&self, now: u64, place: f64) -> (f64, bool) {
        let since = now.saturating_sub(self.patience());
        let top = self.highest(since, place);
        let lately = || self.pictures.iter().filter(|p| p.at >= since);
        let near = |p: &&Picture| p.least(place) > top - NEAR;
        if 2 * lately().filter(near).count() >= lately().count() {
            (top, true)
        } else {
            (self.highest(0, place), false)
        }
    }

    /// The least that the lens can reach here, as the pictures since then tell.
    fn highest(&self, since: u64, place: f64) -> f64 {
        self.pictures
            .iter()
            .filter(|p| p.at >= since)
            .map(|p| p.least(place))
            .fold(f64::NEG_INFINITY, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARP: f64 = 2.0;

    /// Pictures for so long, all the same.
    fn show(peaks: &mut Peaks, now: &mut u64, ms: u64, place: f64, seen: f64) -> Vec<Swing> {
        let end = *now + ms;
        let mut swings = Vec::new();
        while *now < end {
            *now += 33;
            swings.extend(peaks.add(*now, place, false, seen, SHARP));
        }
        swings
    }

    #[test]
    fn a_nod_is_a_swing_and_its_peak_counts() {
        let (mut peaks, mut now) = (Peaks::default(), 0);
        show(&mut peaks, &mut now, 1000, 0.0, 3.0);
        assert_eq!(show(&mut peaks, &mut now, 500, 0.0, 1.5), [Swing::Fell]);
        assert!(!peaks.swing(now));
        assert_eq!(show(&mut peaks, &mut now, 500, 0.0, 3.0), [Swing::Returned]);
        assert!(peaks.swing(now) && peaks.once());
        show(&mut peaks, &mut now, 300, 0.0, 1.5);
        assert!((peaks.best(now, 0.0).0 - 3.0).abs() < 0.1);
        show(&mut peaks, &mut now, LATELY_MS, 0.0, 1.5);
        assert!(!peaks.swing(now));
    }

    #[test]
    fn what_the_lens_did_is_no_swing() {
        let (mut peaks, mut now) = (Peaks::default(), 0);
        for place in [0.0, 2.0, 0.0, 2.0, 0.0] {
            let swings = show(&mut peaks, &mut now, 300, place, 3.0 - place);
            assert!(!swings.contains(&Swing::Returned), "{place}");
        }
        assert!(!peaks.swing(now));
    }

    #[test]
    fn a_clock_that_is_set_back_ends_it() {
        let (mut peaks, mut now) = (Peaks::default(), 100_000);
        for seen in [3.0, 1.5, 3.0] {
            show(&mut peaks, &mut now, 500, 0.0, seen);
        }
        assert!(peaks.swing(now));
        show(&mut peaks, &mut 0, 100, 0.0, 3.0);
        assert!(!peaks.swing(100));
    }
}
