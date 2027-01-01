//! How fast a face goes sideways in the picture.

use std::collections::VecDeque;

/// Over so much time. The detector tells a new place only every 130 ms or so.
const OVER_MS: u64 = 300;
/// A shorter way says nothing.
const LEAST_MS: u64 = 100;

/// Where the face was lately.
#[derive(Debug, Default)]
pub struct Across {
    places: VecDeque<(u64, f64)>,
}

impl Across {
    /// The face is at `x` now. Returns its speed in pixels a second, 0 while nobody can tell.
    pub fn speed(&mut self, now: u64, x: f64) -> f64 {
        if self.places.back().is_some_and(|last| now < last.0) {
            // The clock went back.
            self.forget();
        }
        self.places.push_back((now, x));
        while self.places.front().is_some_and(|p| p.0 + OVER_MS < now) {
            self.places.pop_front();
        }
        let (since, from) = self.places[0];
        let took = now - since;
        if took < LEAST_MS {
            return 0.0;
        }
        (x - from).abs() * 1000.0 / took as f64
    }

    /// It is another face, or none.
    pub fn forget(&mut self) {
        self.places.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_is_that_of_the_last_moment() {
        let mut across = Across::default();
        let mut speeds = Vec::new();
        for i in 0..60_u64 {
            let now = 1000 + i * 33;
            // It stands for a second and then goes to the left, seen anew every fourth picture.
            let way = (i / 4 * 4 * 33).saturating_sub(1000) as f64;
            speeds.push(across.speed(now, 900.0 - 0.4 * way));
        }
        assert!(speeds[..30].iter().all(|&v| v == 0.0), "{speeds:?}");
        let end = &speeds[45..];
        assert!(end.iter().all(|v| (250.0..600.0).contains(v)), "{speeds:?}");
    }

    #[test]
    fn another_face_elsewhere_is_no_movement() {
        let mut across = Across::default();
        for i in 0..10 {
            across.speed(1000 + i * 33, 400.0);
        }
        across.forget();
        assert_eq!(across.speed(1330, 1400.0), 0.0);
        // Nor is one that was away for a while, or a clock that went back.
        assert_eq!(across.speed(2330, 400.0), 0.0);
        assert_eq!(across.speed(500, 1400.0), 0.0);
    }
}
