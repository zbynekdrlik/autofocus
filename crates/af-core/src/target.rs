//! Keeps the measured region on one face.

use crate::sharpness::Region;

/// A face in picture pixels. `x`, `y` is its middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Face {
    /// The shared part of two faces, `0..1` of both together.
    pub fn shared(&self, other: &Face) -> f64 {
        let overlap = |a: f64, aw: f64, b: f64, bw: f64| {
            ((a + aw / 2.0).min(b + bw / 2.0) - (a - aw / 2.0).max(b - bw / 2.0)).max(0.0)
        };
        let both = overlap(self.x, self.width, other.x, other.width)
            * overlap(self.y, self.height, other.y, other.height);
        both / (self.width * self.height + other.width * other.height - both)
    }

    fn distance(&self, x: f64, y: f64) -> f64 {
        (self.x - x).hypot(self.y - y)
    }
}

/// A face found this far away, in widths of the last one, is still the same person.
const NEAR: f64 = 1.5;
/// Weight of a new face size. The position is taken at once, the size slowly: a box that grows
/// and shrinks would change the measured sharpness.
const SIZE_WEIGHT: f64 = 0.2;

/// The measured middle part of a face. Its outline would bring in the background.
const INNER: f64 = 0.7;

/// Follows one face from detection to detection.
#[derive(Debug, Clone)]
pub struct Target {
    width: usize,
    height: usize,
    keep_ms: u64,
    last: Option<(u64, Face)>,
}

impl Target {
    /// For pictures of `width` x `height`. A face is kept for `keep_ms` after it was last seen.
    pub fn new(width: usize, height: usize, keep_ms: u64) -> Self {
        Self {
            width,
            height,
            keep_ms,
            last: None,
        }
    }

    /// Take the faces found at `now`. Without a face to follow, the one nearest to `x`, `y` is
    /// chosen.
    pub fn found(&mut self, now: u64, faces: &[Face], x: f64, y: f64) {
        self.expire(now);
        let old = self.last.map(|(_, face)| face);
        let (x, y) = old.map_or((x, y), |f| (f.x, f.y));
        let nearest = faces
            .iter()
            .min_by(|a, b| a.distance(x, y).total_cmp(&b.distance(x, y)));
        let Some(&new) = nearest else {
            return;
        };
        let Some(old) = old else {
            self.last = Some((now, new));
            return;
        };
        if new.distance(x, y) <= NEAR * old.width {
            let size = |old: f64, new: f64| old + SIZE_WEIGHT * (new - old);
            let face = Face {
                width: size(old.width, new.width),
                height: size(old.height, new.height),
                ..new
            };
            self.last = Some((now, face));
        }
    }

    /// The region to measure at `now`, while there is a face.
    pub fn region(&mut self, now: u64) -> Option<Region> {
        self.expire(now);
        let (_, face) = self.last?;
        let side = |middle: f64, size: f64, limit: usize| {
            let start = (middle - size / 2.0).clamp(0.0, limit as f64) as usize;
            let end = (middle + size / 2.0).clamp(0.0, limit as f64) as usize;
            (start, end - start)
        };
        let (x, width) = side(face.x, face.width * INNER, self.width);
        let (y, height) = side(face.y, face.height * INNER, self.height);
        Some(Region {
            x,
            y,
            width,
            height,
        })
    }

    fn expire(&mut self, now: u64) {
        if let Some((seen, _)) = self.last
            && now.saturating_sub(seen) > self.keep_ms
        {
            self.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f64, y: f64) -> Face {
        Face {
            x,
            y,
            width: 200.0,
            height: 260.0,
        }
    }

    fn target() -> Target {
        Target::new(1920, 1080, 500)
    }

    fn middle(t: &mut Target, now: u64) -> Option<(usize, usize)> {
        t.region(now)
            .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
    }

    #[test]
    fn it_takes_the_face_nearest_to_the_wish_and_stays_with_it() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0), face(1000.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&mut t, 0), Some((1000, 300)));
        // The person walks to the side, another one is nearer to the wish now.
        for (i, x) in [1100.0, 1200.0, 1300.0, 1400.0].into_iter().enumerate() {
            t.found(
                200 * (i as u64 + 1),
                &[face(960.0, 540.0), face(x, 300.0)],
                960.0,
                540.0,
            );
        }
        assert_eq!(middle(&mut t, 800), Some((1400, 300)));
    }

    #[test]
    fn a_missed_detection_keeps_the_face_for_a_while() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        t.found(200, &[], 960.0, 540.0);
        assert!(t.region(500).is_some());
        assert_eq!(t.region(501), None);
    }

    #[test]
    fn it_jumps_to_another_person_only_when_the_first_is_gone() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0)], 400.0, 300.0);
        t.found(200, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&mut t, 200), Some((400, 300)));
        t.found(600, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&mut t, 600), Some((1500, 300)));
    }

    #[test]
    fn the_size_follows_slowly() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let big = Face {
            width: 300.0,
            ..face(1000.0, 300.0)
        };
        t.found(200, &[big], 960.0, 540.0);
        assert_eq!(t.region(200).unwrap().width, 154);
    }

    #[test]
    fn a_face_at_the_edge_gives_a_region_inside_the_picture() {
        let mut t = target();
        t.found(0, &[face(20.0, 1060.0)], 0.0, 0.0);
        let r = t.region(0).unwrap();
        assert_eq!((r.x, r.x + r.width), (0, 90));
        assert_eq!((r.y, r.y + r.height), (969, 1080));
    }

    #[test]
    fn the_shared_part_is_right() {
        let a = face(100.0, 100.0);
        assert!((a.shared(&a) - 1.0).abs() < 1e-12);
        assert_eq!(a.shared(&face(400.0, 100.0)), 0.0);
        assert!((a.shared(&face(200.0, 100.0)) - 1.0 / 3.0).abs() < 1e-12);
    }
}
