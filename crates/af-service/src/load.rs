//! How much processor time the service uses. It has to leave the box to the capture: 40 % of one core
//! on average over a minute (vstack#114).

use serde::Serialize;
use std::time::Duration;

/// The kernel counts in hundredths of a second.
const TICK_MS: u64 = 10;

/// Processor time of the whole process since its start, in milliseconds, also of threads that have
/// ended.
pub fn cpu_time() -> Option<u64> {
    from_stat(&std::fs::read_to_string("/proc/self/stat").ok()?)
}

/// The times are the 14th and 15th value. The name before may have spaces and brackets.
fn from_stat(stat: &str) -> Option<u64> {
    let (_, values) = stat.rsplit_once(')')?;
    let mut values = values.split_whitespace().skip(11);
    let mut next = || values.next()?.parse::<u64>().ok();
    Some((next()? + next()?) * TICK_MS)
}

/// The load as parts of one core, for the status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Load {
    /// In the last whole minute, on average since the start, and in the highest minute.
    pub minute: f64,
    pub average: f64,
    pub highest: f64,
    /// Closer looks at a face in the last minute, and how long one took, in milliseconds. While
    /// others need the processor it takes longer than its processor time.
    pub looks: u32,
    pub look_ms: Option<u64>,
    #[serde(skip)]
    lasted: Duration,
    #[serde(skip)]
    used: f64,
}

/// Counts what happens between two calls of [`Counter::minute`].
#[derive(Debug, Default)]
pub struct Counter {
    load: Load,
    last_used: u64,
    looks: u32,
    looked: Duration,
}

impl Counter {
    /// A closer look took this long.
    pub fn looked(&mut self, took: Duration) {
        self.looks += 1;
        self.looked += took;
    }

    /// `lasted` has gone by, and the process has used `used` milliseconds since its start.
    pub fn minute(&mut self, lasted: Duration, used: u64) -> Load {
        let ms = used.saturating_sub(std::mem::replace(&mut self.last_used, used)) as f64;
        let part = |ms: f64, of: Duration| (ms / of.as_millis().max(1) as f64 * 1e3).round() / 1e3;
        let load = &mut self.load;
        load.lasted += lasted;
        load.used += ms;
        load.minute = part(ms, lasted);
        load.average = part(load.used, load.lasted);
        load.highest = load.highest.max(load.minute);
        load.look_ms = self
            .looked
            .checked_div(self.looks)
            .map(|d| d.as_millis() as u64);
        load.looks = std::mem::take(&mut self.looks);
        self.looked = Duration::ZERO;
        *load
    }

    pub fn load(&self) -> Load {
        self.load
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_the_times_behind_any_name() {
        let stat = "7 (a (b) c) S 1 2 3 4 5 6 7 8 9 10 250 50 9 9 20 0";
        assert_eq!(from_stat(stat), Some(3000));
        assert_eq!(from_stat("7 (a) S 1"), None);
    }

    #[test]
    fn it_grows_with_the_work() {
        let before = cpu_time().unwrap();
        let mut sum = 0_u64;
        while cpu_time().unwrap() < before + 30 {
            sum = (0..100_000).fold(sum, |a, b| a ^ std::hint::black_box(b));
        }
        assert!(cpu_time().unwrap() >= before + 30, "{sum}");
    }

    #[test]
    fn every_minute_counts_by_itself() {
        let mut counter = Counter::default();
        let minute = Duration::from_secs(60);
        counter.looked(Duration::from_millis(300));
        counter.looked(Duration::from_millis(500));
        let first = counter.minute(minute, 24_000);
        assert_eq!(
            (first.minute, first.average, first.highest),
            (0.4, 0.4, 0.4)
        );
        assert_eq!((first.looks, first.look_ms), (2, Some(400)));
        let second = counter.minute(minute, 30_000);
        assert_eq!(
            (second.minute, second.average, second.highest),
            (0.1, 0.25, 0.4)
        );
        assert_eq!((second.looks, second.look_ms), (0, None));
        assert_eq!(counter.load(), second);
    }
}
