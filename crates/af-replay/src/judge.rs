//! Who had the square, against the list of who is where. Judged at the times of the list, and each
//! of them counts for one step.

use crate::clip::{Clip, Limits, Mark, Seen};

/// The square may be as old as one detection, so the way of the last moments counts too.
const LATE: [f64; 5] = [0.0, 0.1, 0.2, 0.3, 0.35];
/// Marks farther apart say nothing about the way between them.
const DENSE: f64 = 1.0;
/// After switching on or a press nobody can be known at once.
const BEGINS: f64 = 1.5;
/// The square is on somebody else when it is nearer to them by this part of a head.
const NEARER: f64 = 0.15;
/// A little rounding: the pictures come every 0.13 s.
const SOON: f64 = 0.07;
/// The list may go on for so long after the last picture.
const ENDS: f64 = 1.0;

/// The square after a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub at: f64,
    /// The middle of the head that is held.
    pub head: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// Seconds that were judged, on somebody else, and in one piece.
    pub judged: f64,
    pub others: f64,
    pub longest: f64,
    /// Seconds in which the held person was seen, and percent of them with the square.
    pub seen: f64,
    pub right: f64,
    /// When the square was on somebody else.
    pub wrong: Vec<f64>,
    /// Seconds of the list after the last picture. A clip that broke off judges nothing there.
    pub missing: f64,
}

/// The same clip in several plays, which differ in how soon the answers come and where it begins.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plays(pub Vec<Outcome>);

impl Plays {
    fn worst(&self, value: impl Fn(&Outcome) -> f64) -> f64 {
        self.0.iter().map(value).fold(0.0, f64::max)
    }

    fn mean(&self, value: impl Fn(&Outcome) -> f64) -> f64 {
        self.0.iter().map(value).sum::<f64>() / self.0.len().max(1) as f64
    }

    /// What this version reaches.
    pub fn reached(&self) -> Limits {
        Limits {
            others: self.worst(|o| o.others),
            mean: self.mean(|o| o.others),
            longest: self.worst(|o| o.longest),
            right: self.mean(|o| o.right),
            least: self.0.iter().map(|o| o.right).fold(100.0, f64::min),
        }
    }

    /// The most percent held.
    pub fn most(&self) -> f64 {
        self.worst(|o| o.right)
    }

    /// What is worse than allowed.
    pub fn faults(&self, limits: &Limits) -> Vec<String> {
        let mut faults = Vec::new();
        let (r, l) = (self.reached(), limits);
        let mut most = |what: &str, is: f64, allowed: f64| {
            if is > allowed + 0.05 {
                faults.push(format!("{is:.1} s {what}, allowed {allowed:.1}"));
            }
        };
        most("on others", r.others, l.others);
        most("on others in the mean", r.mean, l.mean);
        most("on others in one piece", r.longest, l.longest);
        if r.right < l.right - 0.05 {
            let (is, least) = (r.right, l.right);
            faults.push(format!("held {is:.1} % of the time, at least {least:.1}"));
        }
        if r.least < l.least - 0.05 {
            let (is, least) = (r.least, l.least);
            faults.push(format!(
                "held {is:.1} % of the time in the worst play, at least {least:.1}"
            ));
        }
        let missing = self.worst(|o| o.missing);
        if missing > ENDS {
            faults.push(format!("{missing:.1} s of the list have no picture"));
        }
        if self.0.is_empty() {
            faults.push("not played".to_owned());
        }
        faults
    }
}

/// Where `who` was at this time, between the marks when they are dense.
fn place(clip: &Clip, who: char, at: f64) -> Option<(f64, f64)> {
    let mut way = clip
        .marks
        .iter()
        .filter(|m| m.who == who && m.seen != Seen::Hidden);
    let mut before: Option<&Mark> = None;
    way.find_map(|m| {
        if (m.at - at).abs() < 0.01 {
            return Some((m.x, m.y));
        }
        let last = before.replace(m)?;
        let between = last.at <= at && at <= m.at && m.at - last.at <= clip.step * 1.01;
        let part = (at - last.at) / (m.at - last.at);
        between.then_some((
            last.x + part * (m.x - last.x),
            last.y + part * (m.y - last.y),
        ))
    })
}

/// How many heads the square is away from `who`.
fn away(clip: &Clip, who: char, at: f64, head: (f64, f64)) -> f64 {
    let late = if clip.step <= DENSE {
        &LATE[..]
    } else {
        &LATE[..1]
    };
    let places = late.iter().filter_map(|l| place(clip, who, at - l));
    let away = places.map(|(x, y)| {
        let across = (head.0 - x).abs() / (0.85 * clip.head);
        across.max((head.1 - y).abs() / clip.head)
    });
    away.fold(f64::MAX, f64::min)
}

pub fn judge(clip: &Clip, states: &[State]) -> Outcome {
    let mut outcome = Outcome::default();
    let mut times: Vec<f64> = clip.marks.iter().map(|m| m.at).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let last = states.last().map_or(0.0, |s| s.at);
    outcome.missing = (times.last().copied().unwrap_or_default() - last).max(0.0);
    let end = last + 0.2;
    let (mut run, mut right) = (0.0, 0.0);
    for at in times {
        let begun = clip.presses.iter().map(|p| p.0).chain([0.0]);
        if at > end || begun.into_iter().any(|b| (b..b + BEGINS).contains(&at)) {
            run = 0.0;
            continue;
        }
        let Some(state) = states.iter().rfind(|s| s.at <= at + SOON) else {
            continue;
        };
        let now = || clip.marks.iter().filter(|m| m.at == at);
        let held = clip.held_at(at);
        let seen = now()
            .find(|m| m.who == held)
            .map_or(Seen::Hidden, |m| m.seen);
        outcome.judged += clip.step;
        let on_them = state.head.is_some_and(|head| {
            let away_from = |who| away(clip, who, at, head);
            let own = away_from(held);
            let others = now().filter(|m| m.who != held && m.seen != Seen::Hidden);
            let nearer = others.map(|m| away_from(m.who)).any(|d| d < own - NEARER);
            seen != Seen::Hidden && own <= 1.0 && !nearer
        });
        if state.head.is_some() && !on_them {
            outcome.others += clip.step;
            run += clip.step;
            outcome.longest = outcome.longest.max(run);
            outcome.wrong.push(at);
        } else {
            run = 0.0;
        }
        if seen == Seen::Whole {
            outcome.seen += clip.step;
            right += if on_them { clip.step } else { 0.0 };
        }
    }
    outcome.right = 100.0 * right / outcome.seen.max(1e-9);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "held P\nhead 100\nstep 1\npress 6 W\npictures 1 1 1 50 40\n\
        0 P 100 200 v\n1 P 100 200 v\n2 P 200 200 v\n3 P 200 200 v\n4 P -1 -1 h\n5 P 200 200 p\n\
        2 W 600 200 v\n3 W 600 200 v\n4 W 600 200 v\n7 W 600 200 v\n8 W 600 200 v\n";

    fn states(heads: &[(f64, Option<f64>)]) -> Vec<State> {
        let state = |&(at, x): &(f64, Option<f64>)| State {
            at,
            head: x.map(|x| (x, 210.0)),
        };
        heads.iter().map(state).collect()
    }

    #[test]
    fn it_counts_the_seconds_on_others_and_the_part_that_is_right() {
        let clip = Clip::parse("test", TEXT).unwrap();
        let right = [
            (0.0, Some(100.0)),
            (1.9, Some(190.0)),
            (3.9, None),
            (5.0, Some(210.0)),
            (6.0, Some(600.0)),
            (9.0, Some(600.0)),
        ];
        let outcome = judge(&clip, &states(&right));
        // The first 1.5 s after the start and after the press are not judged.
        assert_eq!((outcome.judged, outcome.others), (5.0, 0.0));
        assert_eq!((outcome.seen, outcome.right), (3.0, 100.0));
        let good = outcome.clone();
        assert!(Plays(vec![outcome]).faults(&clip.pictures).is_empty());

        // On W from 3 s on, also while P is hidden, and on P again after the press.
        let wrong = [
            (0.0, Some(100.0)),
            (1.9, Some(190.0)),
            (2.9, Some(600.0)),
            (4.9, None),
            (6.5, Some(200.0)),
            (9.0, None),
        ];
        let outcome = judge(&clip, &states(&wrong));
        assert_eq!(outcome.wrong, [3.0, 4.0, 8.0]);
        assert_eq!((outcome.others, outcome.longest), (3.0, 2.0));
        assert!((outcome.right - 100.0 / 3.0).abs() < 0.1);
        assert_eq!(Plays(vec![outcome.clone()]).faults(&clip.pictures).len(), 5);

        // The worst play counts and the mean of all: one that loses the person is not hidden by others.
        let plays = Plays(vec![good.clone(), outcome, good]);
        let reached = plays.reached();
        assert_eq!(
            (reached.others, reached.mean, reached.longest),
            (3.0, 1.0, 2.0)
        );
        assert!((reached.right - 700.0 / 9.0).abs() < 0.1);
        let faults = plays.faults(&clip.pictures);
        assert_eq!(faults.len(), 3, "{faults:?}");
        assert!(faults[2].contains("held 33.3 % of the time in the worst play"));
        assert_eq!(Plays::default().faults(&clip.pictures).len(), 2);
    }

    #[test]
    fn a_square_as_old_as_a_detection_is_not_wrong() {
        let clip = Clip::parse("test", TEXT).unwrap();
        // They walk 100 pixels in a second; the square shows the place a third of a second ago.
        let old = judge(&clip, &states(&[(1.9, Some(100.0)), (2.5, None)]));
        assert_eq!(old.others, 0.0);
        let too_old = judge(&clip, &states(&[(1.9, Some(60.0)), (2.5, None)]));
        assert_eq!(too_old.others, 1.0);
    }

    #[test]
    fn a_clip_that_breaks_off_has_not_passed() {
        let clip = Clip::parse("test", TEXT).unwrap();
        let outcome = judge(&clip, &states(&[(0.0, Some(100.0)), (2.5, Some(200.0))]));
        assert_eq!(outcome.others, 0.0);
        let faults = Plays(vec![outcome]).faults(&clip.pictures);
        assert_eq!(faults, ["5.5 s of the list have no picture"]);
    }

    #[test]
    fn a_line_that_is_wrong_is_told() {
        for (text, why) in [
            ("held P\nhead 1\nstep 1\n0 P 1 1 x", "line 4"),
            ("hold P", "line 1"),
            ("held P\nhead 1\nstep 1", "missing"),
        ] {
            let e = Clip::parse("test", text).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }
}
