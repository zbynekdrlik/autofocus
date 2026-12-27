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
/// A face this many times bigger or smaller is another person, who walks past.
const OTHER: f64 = 1.35;
/// Lost for longer than this, only the operator goes over to somebody else, and the lost one is
/// waited for, however long it takes. Until 27.12.2026 anybody was taken after 3 s: on cam3
/// somebody in the front row, on cam5 somebody who walked to the camera.
const LONG_MS: u64 = 1500;
/// Where a lost face is taken again, in its widths: the camera turns sideways to find them, and the
/// speaker of cam5 was back 2.4 beside the last place. In height it was 0.1 and stayed within 0.5 all
/// the time, for they walk on a floor. Whoever came nearer was 1.3 lower with nearly the same size.
const ASIDE: f64 = 3.0;
const HIGHER: f64 = 0.6;
/// And it has to be there for this long with a steady size: whoever grows walks to the camera.
const STEADY_MS: u64 = 500;
const STEADY: f64 = 1.15;
/// Taken again and then grown to another size within this time, it was somebody else after all.
const PROVES_MS: u64 = 10_000;
/// Who was seen beside the followed one is known for this long.
const KNOWN_MS: u64 = 60_000;
/// Weight of a new face size. The position is taken at once, the size slowly: a box that grows
/// and shrinks would change the measured sharpness.
const SIZE_WEIGHT: f64 = 0.35;

/// The measured middle part of a face. Its outline would bring in the background.
const INNER: f64 = 0.7;

/// Follows one face from detection to detection.
#[derive(Debug, Clone)]
pub struct Target {
    width: usize,
    height: usize,
    keep_ms: u64,
    last: Option<(u64, Face)>,
    /// The focal length of the last picture. A zoom changes the size of a face and its place.
    focal_length: Option<f64>,
    /// The faces of the last detection from left to right, and which of them is followed.
    seen: Vec<Face>,
    followed: Option<usize>,
    seen_at: u64,
    /// Where the head of the followed person was last, while they were turned away.
    head: Option<(u64, Face)>,
    /// Who was seen beside the followed one, where and when.
    others: Vec<(u64, Face)>,
    /// Since when a face is seen that may be the lost one, as it was then and as it is now.
    maybe: Option<(u64, Face, Face)>,
    /// When a lost one was taken again, and how they were seen before.
    again: Option<(u64, (u64, Face))>,
}

/// The bigger size divided by the smaller one.
fn size_ratio(a: &Face, b: &Face) -> f64 {
    let ratio = (a.width * a.height / (b.width * b.height)).sqrt();
    ratio.max(1.0 / ratio)
}

/// `new` with its size on the way from the `old` one. With the sizes as they are found the lens
/// moved 42 times a minute on the walks of 20.12.2026 and swung back 18 times, instead of 22 and 3.
fn smooth(old: Face, new: Face) -> Face {
    let size = |old: f64, new: f64| old + SIZE_WEIGHT * (new - old);
    Face {
        width: size(old.width, new.width),
        height: size(old.height, new.height),
        ..new
    }
}

impl Target {
    /// For pictures of `width` x `height`. A face is kept for `keep_ms` after it was last seen.
    pub fn new(width: usize, height: usize, keep_ms: u64) -> Self {
        Self {
            width,
            height,
            keep_ms,
            last: None,
            focal_length: None,
            seen: Vec::new(),
            followed: None,
            seen_at: 0,
            head: None,
            others: Vec::new(),
            maybe: None,
            again: None,
        }
    }

    /// Tell the zoom, before the faces that were found with it.
    pub fn zoomed(&mut self, focal_length: Option<f64>) {
        let Some(new) = focal_length.filter(|mm| *mm > 0.0) else {
            return;
        };
        let by = new / self.focal_length.replace(new).unwrap_or(new);
        let (x, y) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        let zoom = |f: &mut Face| {
            (f.x, f.y) = (x + by * (f.x - x), y + by * (f.y - y));
            (f.width, f.height) = (by * f.width, by * f.height);
        };
        self.last.iter_mut().for_each(|(_, face)| zoom(face));
        self.head.iter_mut().for_each(|(_, face)| zoom(face));
        self.others.iter_mut().for_each(|(_, face)| zoom(face));
        self.maybe.iter_mut().for_each(|(_, first, last)| {
            zoom(first);
            zoom(last);
        });
        self.again
            .iter_mut()
            .for_each(|(_, lost)| zoom(&mut lost.1));
    }

    /// The operator starts anew: whoever is nearest to the wish.
    pub fn forget(&mut self) {
        (self.last, self.head, self.followed) = (None, None, None);
        self.start_over();
    }

    fn start_over(&mut self) {
        self.others.clear();
        (self.maybe, self.again) = (None, None);
    }

    /// Nobody was found for so long that only the lost one is waited for.
    pub fn is_lost(&self, now: u64) -> bool {
        self.last
            .is_some_and(|(seen, _)| now.saturating_sub(seen) > LONG_MS)
    }

    /// Whether the followed one was taken again so lately that it may be somebody else.
    pub fn is_on_trial(&self) -> bool {
        self.again.is_some()
    }

    /// It is not the lost one who was taken again: wait on for them.
    pub fn refuse(&mut self) {
        if let Some((_, lost)) = self.again.take() {
            (self.last, self.head) = (Some(lost), None);
        }
        (self.followed, self.maybe) = (None, None);
    }

    /// The lost one, if this is they: at the height and with the size they had, not where somebody
    /// else stood, steady for a while, and the only one.
    fn lost(&mut self, now: u64, old: &Face, faces: &[Face]) -> Option<Face> {
        let possible = |f: &&Face| {
            let other = self.others.iter().any(|(_, o)| {
                size_ratio(f, o) < OTHER && o.distance(f.x, f.y) < f.distance(old.x, old.y)
            });
            size_ratio(f, old) < OTHER
                && (f.x - old.x).abs() <= ASIDE * old.width
                && (f.y - old.y).abs() <= HIGHER * old.width
                && !other
        };
        let there =
            |f: &&Face| f.distance(old.x, old.y) < 0.5 * old.width && size_ratio(f, old) < STEADY;
        let before = self.maybe.take();
        let found: Vec<&Face> = faces.iter().filter(possible).collect();
        if let Some(face) = found.iter().copied().find(there) {
            // Exactly where they were.
            return Some(*face);
        }
        let [&new] = found[..] else {
            return None;
        };
        let (since, first) = before
            .filter(|(_, first, last)| {
                last.distance(new.x, new.y) <= NEAR * new.width && size_ratio(first, &new) < STEADY
            })
            .map_or((now, new), |(since, first, _)| (since, first));
        self.maybe = Some((since, first, new));
        (now.saturating_sub(since) >= STEADY_MS).then_some(new)
    }

    /// Remember who is there beside the followed one, or let go whoever turns out to be somebody
    /// else.
    fn check(&mut self, now: u64) {
        let Some(found) = self.followed.and_then(|i| self.seen.get(i)).copied() else {
            return;
        };
        self.maybe = None;
        if let Some((at, (_, lost))) = self.again {
            if now.saturating_sub(at) > PROVES_MS {
                self.again = None;
            } else if size_ratio(&found, &lost) > OTHER {
                self.refuse();
                return;
            }
        }
        let beside = self.seen.iter().filter(|f| **f != found);
        let beside: Vec<Face> = beside.copied().collect();
        self.others.retain(|(at, o)| {
            now.saturating_sub(*at) < KNOWN_MS
                && !beside.iter().any(|f| f.distance(o.x, o.y) < f.width)
        });
        self.others.extend(beside.into_iter().map(|f| (now, f)));
    }

    /// Take the faces found at `now`. Without a face to follow, the one nearest to `x`, `y` is
    /// chosen.
    pub fn found(&mut self, now: u64, faces: &[Face], x: f64, y: f64) {
        let followed = self.followed.take();
        let before = std::mem::replace(&mut self.seen, faces.to_vec());
        self.seen.sort_by(|a, b| a.x.total_cmp(&b.x));
        self.seen_at = now;
        // The last sight of the body counts as one of the face.
        let head = self.head.filter(|h| self.last.is_none_or(|l| l.0 < h.0));
        if let Some((seen, face)) = head {
            self.last = Some((seen.min(now.saturating_sub(self.keep_ms + 1)), face));
        }
        if self.is_lost(now)
            && let Some(lost) = self.last
        {
            if let Some(face) = self.lost(now, &lost.1, faces) {
                self.follow(now, face, face);
                self.again = Some((now, lost));
                self.check(now);
            }
            return;
        }
        let old = self.last.map(|(_, face)| face);
        let (x, y) = old.map_or((x, y), |f| (f.x, f.y));
        let nearest = faces
            .iter()
            .filter(|f| {
                old.is_none_or(|old| {
                    // Somebody who stood beside the followed one is not taken for them.
                    let neighbour = before.iter().enumerate().any(|(i, b)| {
                        Some(i) != followed
                            && size_ratio(f, b) < OTHER
                            && b.distance(f.x, f.y) < old.distance(f.x, f.y)
                    });
                    let near = f.distance(x, y) <= NEAR * old.width;
                    size_ratio(f, &old) < OTHER && near && !neighbour
                })
            })
            .min_by(|a, b| a.distance(x, y).total_cmp(&b.distance(x, y)));
        if let Some(&new) = nearest {
            self.follow(now, new, old.map_or(new, |old| smooth(old, new)));
            self.check(now);
        }
    }

    /// Take the faces found at `now`, but only `mine` can be the followed one: its body is known.
    pub fn found_by_body(&mut self, now: u64, faces: &[Face], mine: Option<Face>) {
        self.seen = faces.to_vec();
        self.seen.sort_by(|a, b| a.x.total_cmp(&b.x));
        self.seen_at = now;
        self.followed = None;
        if let Some(face) = mine {
            let old = self
                .last
                .filter(|(seen, _)| now.saturating_sub(*seen) <= LONG_MS);
            self.follow(now, face, old.map_or(face, |(_, old)| smooth(old, face)));
            self.check(now);
        }
    }

    /// The followed person is turned away and has the head here.
    pub fn turned(&mut self, now: u64, head: Face) {
        self.head = Some((now, head));
    }

    /// Whether the followed face was found by the last detection.
    pub fn is_found(&self) -> bool {
        self.followed.is_some()
    }

    /// `found` is one of the faces of the last detection, `face` the same one with a smooth size.
    fn follow(&mut self, now: u64, found: Face, face: Face) {
        self.last = Some((now, face));
        self.followed = self.seen.iter().position(|f| *f == found);
    }

    /// The operator wants somebody else: go on to the next face on the right, after the last one
    /// to the first. Returns whether there was another one.
    pub fn next(&mut self, now: u64) -> bool {
        let (faces, followed) = self.faces(now);
        let next = match (followed, self.last) {
            (Some(i), _) => (i + 1) % faces.len(),
            // The followed face is not found just now.
            (None, Some((_, old))) => faces.iter().position(|f| f.x > old.x).unwrap_or(0),
            (None, None) => 0,
        };
        match faces.get(next) {
            Some(&face) if followed != Some(next) => {
                self.start_over();
                self.follow(now, face, face);
                true
            }
            _ => false,
        }
    }

    /// The faces seen lately from left to right, and which of them is followed.
    pub fn faces(&self, now: u64) -> (&[Face], Option<usize>) {
        if now.saturating_sub(self.seen_at) > self.keep_ms {
            return (&[], None);
        }
        (&self.seen, self.followed)
    }

    /// The region to measure at `now`, while there is a face.
    pub fn region(&self, now: u64) -> Option<Region> {
        let face = self.face(now)?;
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

    /// The followed face, if it was seen lately.
    pub fn face(&self, now: u64) -> Option<Face> {
        let (seen, face) = self.last?;
        (now.saturating_sub(seen) <= self.keep_ms).then_some(face)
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

    fn middle(t: &Target, now: u64) -> Option<(usize, usize)> {
        t.region(now)
            .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
    }

    #[test]
    fn it_takes_the_face_nearest_to_the_wish_and_stays_with_it() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0), face(1000.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 0), Some((1000, 300)));
        // The person walks to the side, another one is nearer to the wish now.
        for (i, x) in [1100.0, 1200.0, 1300.0, 1400.0].into_iter().enumerate() {
            t.found(
                200 * (i as u64 + 1),
                &[face(960.0, 540.0), face(x, 300.0)],
                960.0,
                540.0,
            );
        }
        assert_eq!(middle(&t, 800), Some((1400, 300)));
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
    fn only_the_operator_takes_another_person_when_the_first_is_gone() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0)], 400.0, 300.0);
        t.found(200, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&t, 200), Some((400, 300)));
        t.found(600, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&t, 600), None);
        for now in (800..60_000).step_by(200) {
            t.found(now, &[face(1500.0, 300.0)], 400.0, 300.0);
            assert_eq!(middle(&t, now), None, "{now}");
        }
        assert!(t.next(60_000));
        assert_eq!(middle(&t, 60_000), Some((1500, 300)));
    }

    #[test]
    fn the_next_face_is_the_one_on_the_right_and_then_the_first() {
        let mut t = target();
        let all = [face(1500.0, 300.0), face(300.0, 500.0), face(900.0, 300.0)];
        t.found(0, &all, 960.0, 540.0);
        assert_eq!(t.faces(0), (&[all[1], all[2], all[0]][..], Some(1)));
        for (i, x) in [(2, 1500), (0, 300), (1, 900)] {
            assert!(t.next(100));
            assert_eq!(t.faces(100).1, Some(i));
            assert_eq!(middle(&t, 100).unwrap().0, x);
        }
        // It stays with the picked one, although another one is nearer to the wish.
        assert!(t.next(100));
        t.found(300, &all, 960.0, 540.0);
        assert_eq!(
            (t.faces(300).1, middle(&t, 300)),
            (Some(2), Some((1500, 300)))
        );
    }

    #[test]
    fn a_picked_face_that_is_gone_is_waited_for() {
        let mut t = target();
        let (left, right) = (face(900.0, 300.0), face(1500.0, 300.0));
        t.found(0, &[left, right], 960.0, 540.0);
        assert!(t.next(0));
        t.found(200, &[left], 960.0, 540.0);
        assert_eq!(t.faces(200), (&[left][..], None));
        t.found(3001, &[left], 960.0, 540.0);
        assert_eq!(t.faces(3001).1, None);
        t.found(6000, &[left, right], 960.0, 540.0);
        assert_eq!(t.faces(6000).1, Some(1));
    }

    #[test]
    fn a_neighbour_does_not_take_over_when_the_picked_face_is_missed_once() {
        for apart in [220.0, 260.0, 290.0] {
            let mut t = target();
            let (left, right) = (face(900.0, 300.0), face(900.0 + apart, 300.0));
            t.found(0, &[left, right], 900.0, 300.0);
            assert!(t.next(0));
            t.found(200, &[left], 960.0, 540.0);
            t.found(400, &[left], 960.0, 540.0);
            assert_eq!(t.faces(400).1, None, "{apart}");
            t.found(600, &[left, right], 960.0, 540.0);
            assert_eq!(t.faces(600).1, Some(1), "{apart}");
        }
    }

    #[test]
    fn after_a_long_turn_nobody_else_is_taken_at_once() {
        let mut t = target();
        t.found(0, &[face(1500.0, 300.0)], 1500.0, 300.0);
        for i in 1..40 {
            t.turned(i * 260, face(1500.0 - 20.0 * i as f64, 300.0));
            t.found_by_body(i * 260, &[], None);
        }
        // The body is lost at 720. Somebody else looks at the camera in the middle.
        let now = 40 * 260;
        t.found(now, &[face(1300.0, 300.0)], 960.0, 540.0);
        assert_eq!(t.region(now), None);
        t.found(
            now + 260,
            &[face(700.0, 300.0), face(1300.0, 300.0)],
            960.0,
            540.0,
        );
        assert_eq!(middle(&t, now + 260), Some((700, 300)));
    }

    #[test]
    fn a_lost_face_is_left_for_the_next_one_at_once() {
        let mut t = target();
        t.found(0, &[face(900.0, 300.0)], 960.0, 540.0);
        t.found(
            200,
            &[face(300.0, 300.0), face(1500.0, 300.0)],
            960.0,
            540.0,
        );
        assert_eq!(t.faces(200).1, None);
        assert!(t.next(200));
        assert_eq!(middle(&t, 200), Some((1500, 300)));
    }

    #[test]
    fn without_another_face_nothing_happens() {
        let mut t = target();
        assert!(!t.next(0));
        t.found(0, &[face(900.0, 300.0)], 960.0, 540.0);
        assert!(!t.next(100));
        assert_eq!(middle(&t, 100), Some((900, 300)));
        // An old list is worth nothing.
        t.found(
            200,
            &[face(900.0, 300.0), face(1500.0, 300.0)],
            960.0,
            540.0,
        );
        assert!(!t.next(701));
        assert_eq!(t.faces(701), (&[][..], None));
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
        assert_eq!(t.region(200).unwrap().width, 165);
    }

    #[test]
    fn the_size_follows_as_slowly_when_the_body_is_known() {
        // cam5, 27.12.2026, 11:26:53: one look at 144 instead of 184 pixels.
        let mut t = target();
        let usual = face(1000.0, 300.0);
        t.found_by_body(0, &[usual], Some(usual));
        let odd = Face {
            width: 156.0,
            x: 1100.0,
            ..usual
        };
        t.found_by_body(260, &[odd], Some(odd));
        let seen = t.face(260).unwrap();
        assert_eq!((seen.x, seen.width.round()), (1100.0, 185.0));
        assert_eq!(t.faces(260).1, Some(0));
        // After a long time away the old size says nothing.
        t.found_by_body(4000, &[odd], Some(odd));
        assert_eq!(t.face(4000).unwrap().width, 156.0);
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

    #[test]
    fn somebody_who_walks_past_in_front_is_not_taken() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let near = Face {
            width: 420.0,
            height: 560.0,
            ..face(1050.0, 320.0)
        };
        // Beside the person, then in front of them, then gone.
        t.found(200, &[near, face(1000.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 200), Some((1000, 300)));
        for now in (400..2600).step_by(200) {
            t.found(now, &[near], 960.0, 540.0);
        }
        assert_eq!(middle(&t, 2400), None);
        t.found(2600, &[face(1010.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 2600), Some((1010, 300)));
    }
}
