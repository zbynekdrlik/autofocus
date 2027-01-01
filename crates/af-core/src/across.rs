//! How fast a face goes sideways in the picture.

/// Two detections closer together tell the jitter, and farther apart one was missed between them.
/// The usual time is 264 ms (measured on cam5, 31.12.2026).
const LEAST_MS: u64 = 90;
const MOST_MS: u64 = 450;

/// Where the face was found by the last detection, and how fast it came there.
#[derive(Debug, Default)]
pub struct Across {
    last: Option<Found>,
}

#[derive(Debug, Clone, Copy)]
struct Found {
    at: u64,
    who: u32,
    x: f64,
    speed: f64,
}

impl Across {
    /// A detection has found the face of `who` at `x`.
    pub fn found(&mut self, at: u64, who: u32, x: f64) {
        let speed = self
            .last
            .filter(|last| last.who == who)
            .map_or(0.0, |last| match at.checked_sub(last.at) {
                Some(took @ LEAST_MS..=MOST_MS) => (x - last.x).abs() * 1000.0 / took as f64,
                _ => 0.0,
            });
        self.last = Some(Found { at, who, x, speed });
    }

    /// A detection has not found it.
    pub fn missed(&mut self) {
        self.last = None;
    }

    /// Its speed in pixels a second, 0 while nobody can tell.
    pub fn speed(&self, now: u64) -> f64 {
        let fresh = |last: &Found| now.checked_sub(last.at).is_some_and(|age| age <= MOST_MS);
        self.last.filter(fresh).map_or(0.0, |last| last.speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The speeds told for every picture, of a face that goes at `speed` and is found every 264 ms.
    fn told(speed: f64) -> Vec<f64> {
        let mut across = Across::default();
        (0..60_u64)
            .map(|i| {
                let now = 1000 + i * 33;
                if i % 8 == 0 {
                    across.found(now, 1, 400.0 + speed * (now - 1000) as f64 / 1000.0);
                }
                across.speed(now)
            })
            .collect()
    }

    #[test]
    fn the_speed_is_right_in_every_picture_between_two_detections() {
        for speed in [0.0, 150.0, -240.0, 400.0] {
            let told = told(speed);
            assert!(told[..8].iter().all(|&v| v == 0.0), "{told:?}");
            assert!(
                told[8..].iter().all(|v| (v - speed.abs()).abs() < 1.0),
                "{speed}: {told:?}"
            );
        }
    }

    #[test]
    fn a_jump_to_another_face_or_after_a_gap_is_no_movement() {
        let mut across = Across::default();
        across.found(1000, 1, 400.0);
        across.found(1264, 2, 1400.0);
        assert_eq!(across.speed(1264), 0.0, "another one");
        across.found(1792, 2, 1500.0);
        assert_eq!(across.speed(1792), 0.0, "one detection was missed");
        across.missed();
        across.found(2056, 2, 1700.0);
        assert_eq!(across.speed(2056), 0.0, "not seen before");
        across.found(2320, 2, 1832.0);
        assert!((across.speed(2400) - 500.0).abs() < 1.0);
        assert_eq!(across.speed(2800), 0.0, "too long ago");
        assert_eq!(across.speed(500), 0.0, "the clock went back");
        across.found(600, 2, 400.0);
        assert_eq!(across.speed(600), 0.0);
    }
}
