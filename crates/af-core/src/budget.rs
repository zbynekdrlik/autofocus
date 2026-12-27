//! How much processor time autofocus may use. The capture runs on the same box, and with many people
//! in the picture there would always be one more face to look at.

/// This part of one core comes in, and so much is saved at most, in milliseconds. A whole minute
/// has 24 s at most, the 40 % that vstack#114 allows.
const SHARE: f64 = 0.38;
const MOST_MS: f64 = 1200.0;
/// More debt than this is forgotten: the detectors go on without asking, and on a slow box nobody would
/// be known for minutes afterwards.
const DEBT_MS: f64 = 2000.0;
/// A clock that jumps gives no more than this.
const STEP_MS: u64 = 60_000;

/// What came in and is not used yet. It is below zero when more was used.
#[derive(Debug, Clone)]
pub struct Budget {
    left: f64,
    /// The time and the processor time of the last call.
    last: Option<(u64, u64)>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            left: MOST_MS,
            last: None,
        }
    }
}

impl Budget {
    /// At `now` the whole process has used `used` milliseconds of processor time since its start.
    pub fn used(&mut self, now: u64, used: u64) {
        let (at, before) = self.last.replace((now, used)).unwrap_or((now, used));
        let came = SHARE * now.saturating_sub(at).min(STEP_MS) as f64;
        self.left =
            (self.left + came - used.saturating_sub(before) as f64).clamp(-DEBT_MS, MOST_MS);
    }

    /// Whether something that can wait may be done now.
    pub fn allows(&self) -> bool {
        self.left > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Work of `cost` whenever it is allowed, with `always` on top every 260 ms. Returns the most
    /// that was used in any minute, and the mean of the last ten minutes, as parts of a core.
    fn run(cost: u64, always: u64, idle: u64) -> (f64, f64) {
        let mut budget = Budget::default();
        let (mut used, mut uses) = (0, Vec::new());
        for now in (0..1_200_000_u64).step_by(20) {
            if now >= idle && now % 260 == 0 {
                used += always;
            }
            budget.used(now, used);
            if now >= idle && budget.allows() {
                used += cost;
            }
            uses.push(used);
        }
        let minute = 3000;
        let most = (minute..uses.len()).map(|i| uses[i] - uses[i - minute]);
        let last = uses[uses.len() - 1] - uses[uses.len() / 2];
        (
            most.max().unwrap_or(0) as f64 / 60_000.0,
            last as f64 / 600_000.0,
        )
    }

    #[test]
    fn no_minute_has_more_than_the_box_can_spare() {
        for cost in [60, 360, 800] {
            for always in [0, 15, 60] {
                for idle in [0, 300_000] {
                    let (most, mean) = run(cost, always, idle);
                    let case = format!("{cost} {always} {idle}: {most} {mean}");
                    assert!(most <= 0.40 + (cost + always) as f64 / 60_000.0, "{case}");
                    assert!((0.37..0.39).contains(&mean), "{case}");
                }
            }
        }
    }

    /// Fourth review: after ten minutes with too much other work nobody was looked at for eight more.
    #[test]
    fn a_time_with_too_much_work_is_soon_forgotten() {
        let mut budget = Budget::default();
        let mut used = 0;
        for now in (0..600_000_u64).step_by(100) {
            used += 60;
            budget.used(now, used);
        }
        assert!(!budget.allows());
        let from = 600_000;
        let again = (from..from + 600_000).step_by(100).find(|now| {
            budget.used(*now, used);
            budget.allows()
        });
        assert!(again.is_some_and(|at| at - from < 7000), "{again:?}");
    }

    #[test]
    fn a_clock_that_goes_back_gives_nothing() {
        let mut budget = Budget::default();
        budget.used(100_000, 0);
        budget.used(100_000, 5000);
        budget.used(5000, 5000);
        assert!(!budget.allows());
        budget.used(30_000, 5000);
        assert!(budget.allows());
    }
}
