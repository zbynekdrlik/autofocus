//! Which of the people in the picture belongs to the followed face, also while they are turned
//! away. Nobody has to know who the preacher is: the body is tied to the face while it is seen,
//! and is not let go.

use crate::target::Face;

/// How the brightness of somebody's clothes is spread, in [`BINS`] steps.
pub type Look = [f64; BINS];
pub const BINS: usize = 8;

/// The body is found again within this part of its width, although the camera may turn.
const NEAR: f64 = 0.8;
/// Somebody this many times wider or narrower is another person.
const OTHER: f64 = 1.7;
/// Clothes that share less than this are somebody else's.
const ALIKE: f64 = 0.5;
/// Alone within this part of the width it is the same person in another light: on 22.12.2026 the
/// preacher walked turned away from the dark into the light.
const ALONE: f64 = 0.5;
/// Alone in the whole picture they may have jumped this far: the camera was turned quickly.
const ONLY: f64 = 2.0;
/// Farther than [`ALONE`] it is a jump, and only somebody of about the same size can have made it.
const JUMPED: f64 = 1.3;
/// The top of a body moves by at most this part of its width from one look to the next. Lower is
/// somebody who stands in front (cam5, 27.12.2026).
const RISE: f64 = 0.35;
/// How much a place that is farther away counts against clothes that are alike.
const PLACE_WEIGHT: f64 = 0.5;
/// Not found for this long, the body is lost.
const KEEP_MS: u64 = 1500;
/// A face that comes back has this many times the size at most that its body tells.
const GROWN: f64 = 1.6;
/// Somebody else this near, in widths, may walk past in front of the followed one: a body found
/// alone after that may be theirs. For this long the place is held until the two part.
const CROSSING: f64 = 1.5;
const PARTED_MS: u64 = 4000;
/// Nobody farther away than this, in widths, is at the place of the followed one at the next look.
const REACH: f64 = 1.0;
/// So long nobody else is taken for them, and so long they may be hidden.
const HIDDEN_MS: u64 = 12_000;
/// A face seen beside the body stays a stranger's for this long, while it moves by less than its
/// width from one look to the next. After that it may be the followed one who came there, but only
/// their clothes can tell: for [`HIDDEN_MS`] nobody is taken for them in doubt.
const STRANGER_MS: u64 = 1500;
/// A body not really seen for this long is not measured: something else is at its place.
const UNSEEN_MS: u64 = 600;
/// After this time a face elsewhere can be theirs.
const ELSEWHERE_MS: u64 = 500;
/// So long after the face was seen, one of its size within so many of its widths is the same one.
const FACE_MS: u64 = 1500;
const FACE_NEAR: f64 = 1.5;
const FACE_ALIKE: f64 = 1.4;
/// Weight of the newest look, and of the newest width while the face is seen.
const WEIGHT: f64 = 0.3;
/// Turned sideways the body looks narrower, so its width is believed only slowly.
const WIDTH_MS: f64 = 1200.0;
/// Nobody walks so fast that their size changes by more than this part in a second.
const FASTEST: f64 = 0.12;

#[derive(Debug, Clone, Copy)]
struct Followed {
    /// When it was seen last, or was known to be hidden.
    seen: u64,
    /// When it really was seen last.
    there: u64,
    place: Face,
    look: Look,
    /// The smoothed width for each millimetre of focal length, and that one: a zoom changes the
    /// width and not the distance. While it is not known it counts as 1.
    width: f64,
    mm: f64,
    /// How many times wider than the face it is, and how many times higher than wide the face.
    faces: f64,
    high: f64,
    /// The face as it was seen last, and when.
    face: Face,
    faced: u64,
    /// When somebody else was near last, and how many people were in the picture then.
    crowded: Option<u64>,
    count: usize,
}

impl Followed {
    fn is_crowded(&self, now: u64) -> bool {
        self.crowded.is_some_and(|at| now < at + HIDDEN_MS)
    }

    /// Hidden for this long, somebody alike at the same place is taken for them.
    fn may_have_parted(&self, now: u64) -> bool {
        self.crowded.is_none_or(|at| now >= at + PARTED_MS)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Body {
    followed: Option<Followed>,
    /// Who stood within [`REACH`] of the followed one at the last look, with them.
    group: Vec<Face>,
    /// Faces of others, and when they were seen last.
    strangers: Vec<(u64, Face)>,
    /// What the followed one wore. It is known also after the body is lost.
    wore: Option<Look>,
}

/// The shared part of two looks, `0..1`.
fn alike(a: &Look, b: &Look) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.min(*b)).sum()
}

/// Whether this face can belong to this body: near its middle and in its upper part.
fn belongs(face: &Face, body: &Face) -> bool {
    let top = body.y - body.height / 2.0;
    (face.x - body.x).abs() < 0.45 * body.width
        && face.y > top - 0.1 * body.height
        && face.y < top + 0.5 * body.height
        && body.width > 1.2 * face.width
}

/// Whether a face that was at `then` a moment ago can be at `now`.
fn went(then: &Face, now: &Face) -> bool {
    let ratio = then.width / now.width;
    (then.x - now.x).hypot(then.y - now.y) < now.width && ratio.max(1.0 / ratio) < 1.4
}

fn mix(old: f64, new: f64) -> f64 {
    old + WEIGHT * (new - old)
}

impl Body {
    /// The followed face was seen here: tie it to the body it belongs to. `mm` is the focal
    /// length, if it is known. Returns whether the body was found.
    pub fn tie(&mut self, now: u64, face: &Face, people: &[(Face, Look)], mm: Option<f64>) -> bool {
        // Of two bodies one behind the other, the one that fits the face more tightly.
        let mine = people
            .iter()
            .filter(|(p, _)| belongs(face, p))
            .min_by(|a, b| a.0.width.total_cmp(&b.0.width));
        let Some(&(place, look)) = mine else {
            return false;
        };
        let mm = mm.unwrap_or(1.0);
        let new = Followed {
            seen: now,
            there: now,
            faced: now,
            place,
            look,
            width: place.width / mm,
            mm,
            faces: place.width / face.width,
            high: face.height / face.width,
            face: *face,
            crowded: crowd(&place, people).then_some(now),
            count: people.len(),
        };
        self.group = around(&place, people, REACH);
        let old = self.followed.filter(|f| f.place.shared(&place) > 0.2);
        self.followed = Some(old.map_or(new, |old| Followed {
            look: std::array::from_fn(|i| mix(old.look[i], look[i])),
            faces: mix(old.faces, new.faces),
            high: mix(old.high, new.high),
            crowded: new.crowded.or(old.crowded),
            ..new
        }));
        self.wore = self.followed.map(|f| f.look);
        true
    }

    /// The face is not seen: find the same body among the people.
    pub fn follow(&mut self, now: u64, people: &[(Face, Look)], mm: Option<f64>) {
        let Some(mut old) = self.followed else {
            return;
        };
        if now.saturating_sub(old.seen) > KEEP_MS {
            self.lose();
            return;
        }
        if crowd(&old.place, people) {
            old.crowded = Some(now);
            self.followed = Some(old);
        }
        let mm = mm.unwrap_or(old.mm);
        let away = |p: &Face| (p.x - old.place.x).hypot(p.y - old.place.y) / old.place.width;
        let near = if people.len() == 1 { ONLY } else { NEAR };
        let top = |p: &Face| p.y - p.height / 2.0;
        let possible: Vec<&(Face, Look)> = people
            .iter()
            .filter(|(p, look)| {
                let ratio = p.width / (old.width * mm);
                let ratio = ratio.max(1.0 / ratio);
                let stays = away(p) < ALONE;
                away(p) < near
                    && ratio < OTHER
                    && (top(p) - top(&old.place)).abs() < RISE * old.place.width
                    && (stays || ratio < JUMPED && alike(look, &old.look) > ALIKE)
            })
            .collect();
        // When there is one less than before they are hidden, or they hide somebody. Whoever is
        // missed far away says nothing while they are seen at their place.
        let same = |(p, look): &(Face, Look)| away(p) < ALONE && alike(look, &old.look) > ALIKE;
        let still_there = possible.iter().any(|p| same(p));
        let hidden = old.is_crowded(now)
            && people.len() < old.count
            && (!still_there || self.one_is_missing(people));
        if hidden && !(old.may_have_parted(now) && still_there) {
            // Only behind somebody. Where nobody stands, nobody is hidden.
            let covered = people
                .iter()
                .any(|(p, _)| (p.x - old.place.x).abs() < 0.5 * old.place.width);
            if covered && now < old.there + HIDDEN_MS {
                self.followed = Some(Followed { seen: now, ..old });
            }
            return;
        }
        let alone = !old.is_crowded(now)
            && possible.len() == 1
            && (people.len() == 1 || away(&possible[0].0) < ALONE);
        let cost = |(p, look): &(Face, Look)| PLACE_WEIGHT * away(p) - alike(look, &old.look);
        let mine = possible
            .into_iter()
            .filter(|(_, look)| alone || alike(look, &old.look) > ALIKE)
            .min_by(|a, b| cost(a).total_cmp(&cost(b)));
        if let Some(&(place, look)) = mine {
            self.group = around(&place, people, REACH);
            let dt = now.saturating_sub(old.seen) as f64;
            let share = dt / (WIDTH_MS + dt);
            let most = FASTEST * old.width * dt / 1000.0;
            let wider = (share * (place.width / mm - old.width)).clamp(-most, most);
            self.followed = Some(Followed {
                seen: now,
                there: now,
                place,
                width: old.width + wider,
                mm,
                // Beside somebody else it stays the old one, or it would drift to a neighbour.
                look: if alone {
                    std::array::from_fn(|i| mix(old.look[i], look[i]))
                } else {
                    old.look
                },
                count: people.len(),
                ..old
            });
        }
    }

    /// Whether one of those who stood near is not there any more.
    fn one_is_missing(&self, people: &[(Face, Look)]) -> bool {
        let mut free: Vec<&Face> = people.iter().map(|(p, _)| p).collect();
        self.group.iter().any(|then| {
            let away = |p: &Face| (p.x - then.x).hypot(p.y - then.y);
            let nearest = (0..free.len())
                .filter(|i| away(free[*i]) < ALONE * then.width)
                .min_by(|a, b| away(free[*a]).total_cmp(&away(free[*b])));
            nearest.map(|i| free.swap_remove(i)).is_none()
        })
    }

    /// Whether this face, seen after the body was lost, wears other clothes. The same clothes prove
    /// nothing, and without a body nobody knows.
    pub fn is_other(&self, face: &Face, people: &[(Face, Look)]) -> bool {
        let bodies = people.iter().filter(|(p, _)| belongs(face, p));
        let body = bodies.min_by(|a, b| a.0.width.total_cmp(&b.0.width));
        body.zip(self.wore)
            .is_some_and(|((_, look), wore)| alike(look, &wore) <= ALIKE)
    }

    /// The operator wants somebody else.
    pub fn let_go(&mut self) {
        self.lose();
        self.wore = None;
    }

    fn lose(&mut self) {
        self.followed = None;
        self.group.clear();
        self.strangers.clear();
    }

    /// Which of the faces is the one of the followed body: near the last one, or at its head and of
    /// its size, or elsewhere while the body is not seen. Not on somebody else's shoulders, and not
    /// one that was beside it a moment ago.
    pub fn mine(&mut self, now: u64, faces: &[Face], people: &[(Face, Look)]) -> Option<Face> {
        let f = self.followed?;
        let width = f.width * f.mm;
        let (strange, doubtful, missing) = self.strangers(now, faces);
        let own =
            |face: &Face, p: &Face| p.shared(&f.place) < 0.6 && belongs(face, p) && p.width < width;
        let ratio = |a: f64, b: f64| (a / b).max(b / a);
        // The body this face belongs to, and whether it wears their clothes.
        let clothes = |face: &Face| {
            let bodies = people.iter().filter(|(p, _)| belongs(face, p));
            bodies
                .min_by(|a, b| a.0.width.total_cmp(&b.0.width))
                .map(|(_, look)| alike(look, &f.look) > ALIKE)
        };
        let seen = f.there == now;
        let possible: Vec<(usize, Face)> = faces
            .iter()
            .copied()
            .enumerate()
            .filter(|(i, face)| {
                let doubt = doubtful.contains(i) && clothes(face) != Some(true);
                !strange.contains(i) && !doubt
            })
            .collect();
        let from_last = |face: &Face| (face.x - f.face.x).hypot(face.y - f.face.y);
        let near_last = possible
            .iter()
            .filter(|(_, face)| {
                now.saturating_sub(f.faced) <= FACE_MS
                    && from_last(face) < FACE_NEAR * f.face.width
                    && ratio(face.width, f.face.width) < FACE_ALIKE
                    && clothes(face) != Some(false)
            })
            .min_by(|a, b| from_last(&a.1).total_cmp(&from_last(&b.1)));
        let of_size = |face: &Face| ratio(face.width * f.faces, width) < GROWN;
        let at_head = || {
            let there = possible.iter().filter(|(_, face)| {
                belongs(face, &f.place)
                    && of_size(face)
                    && !people.iter().any(|(p, _)| own(face, p))
                    && (seen || clothes(face) != Some(false))
            });
            there.max_by(|a, b| a.1.width.total_cmp(&b.1.width))
        };
        let elsewhere = || {
            if now.saturating_sub(f.there) < ELSEWHERE_MS {
                return None;
            }
            let theirs = |wanted| {
                let mut found = possible
                    .iter()
                    .filter(move |(_, face)| of_size(face) && clothes(face) == wanted);
                // Of two nobody knows which.
                found.next().filter(|_| found.next().is_none())
            };
            // A face without a body can be a stranger's whose face is missing, unless that one is
            // seen elsewhere with clothes that are not theirs.
            let others = faces.iter().filter(|f| clothes(f) == Some(false)).count();
            let unknown = || (missing <= others).then(|| theirs(None)).flatten();
            theirs(Some(true)).or_else(unknown)
        };
        let mine = near_last.or_else(at_head).or_else(elsewhere).copied();
        // While the body is not seen, a new face may be theirs.
        let others = faces.iter().enumerate().filter(|(i, face)| {
            let not_mine = mine.is_none_or(|m| m.0 != *i);
            strange.contains(i)
                || doubtful.contains(i) && not_mine
                || (seen && not_mine && !belongs(face, &f.place))
        });
        let others: Vec<Face> = others.map(|(_, face)| *face).collect();
        self.others(now, &others);
        mine.map(|(_, face)| face)
    }

    /// These faces are somebody else's.
    pub fn others(&mut self, now: u64, faces: &[Face]) {
        self.strangers.retain(|(at, then)| {
            now.saturating_sub(*at) < HIDDEN_MS && !faces.iter().any(|f| went(then, f))
        });
        self.strangers.extend(faces.iter().map(|f| (now, *f)));
    }

    /// The faces that strangers have now, each one only the nearest, those where a stranger was
    /// some time ago, and how many strangers are missing.
    fn strangers(&self, now: u64, faces: &[Face]) -> (Vec<usize>, Vec<usize>, usize) {
        let (mut strange, mut doubtful, mut missing) = (Vec::new(), Vec::new(), 0);
        for (at, then) in &self.strangers {
            let age = now.saturating_sub(*at);
            if age >= HIDDEN_MS {
                continue;
            }
            let away = |f: &Face| (f.x - then.x).hypot(f.y - then.y);
            let near = faces.iter().enumerate().filter(|(_, f)| went(then, f));
            match near.min_by(|a, b| away(a.1).total_cmp(&away(b.1))) {
                Some((i, _)) if age < STRANGER_MS => strange.push(i),
                Some((i, _)) => doubtful.push(i),
                None => missing += 1,
            }
        }
        (strange, doubtful, missing)
    }

    /// Whether there is a body to follow.
    pub fn is_followed(&self) -> bool {
        self.followed.is_some()
    }

    /// Whether somebody else was near a moment ago.
    pub fn is_crowded(&self, now: u64) -> bool {
        self.followed.is_some_and(|f| f.is_crowded(now))
    }

    /// The face was found again and nobody looked for the body: it goes with the face.
    pub fn go_along(&mut self, now: u64, face: &Face) {
        if let Some(f) = &mut self.followed {
            let last = f.face;
            f.place.x += face.x - last.x;
            f.place.y += face.y - last.y;
            (f.seen, f.there) = (now, now);
            (f.face, f.faced) = (*face, now);
        }
    }

    /// The same head while the body is really seen, so that it can be measured.
    pub fn head_in_sight(&self, now: u64) -> Option<Face> {
        let there = self.followed?.there;
        self.head(now)
            .filter(|_| now.saturating_sub(there) <= UNSEEN_MS)
    }

    /// The head of the followed body as a face would be there, if it was found lately.
    pub fn head(&self, now: u64) -> Option<Face> {
        let f = self
            .followed
            .filter(|f| now.saturating_sub(f.seen) <= KEEP_MS)?;
        let width = f.width * f.mm / f.faces;
        // The middle of a face is a little below the top of the head.
        Some(Face {
            x: f.place.x,
            y: f.place.y - f.place.height / 2.0 + 0.9 * width,
            width,
            height: f.high * width,
        })
    }
}

/// The people within `reach` widths of this place.
fn around(place: &Face, people: &[(Face, Look)], reach: f64) -> Vec<Face> {
    let near = people.iter().map(|(p, _)| *p).filter(|p| {
        let away = (p.x - place.x).hypot(p.y - place.y);
        away < reach * place.width && p.width > 0.5 * place.width
    });
    near.collect()
}

/// Whether two or more people are around this place.
fn crowd(place: &Face, people: &[(Face, Look)]) -> bool {
    around(place, people, CROSSING).len() > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Look = [0.1, 0.1, 0.0, 0.0, 0.1, 0.3, 0.4, 0.0];
    const DARK: Look = [0.6, 0.3, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0];

    fn person(x: f64, width: f64) -> Face {
        Face {
            x,
            y: 600.0,
            width,
            height: 900.0,
        }
    }

    fn face(x: f64) -> Face {
        Face {
            x,
            y: 270.0,
            width: 130.0,
            height: 170.0,
        }
    }

    fn tied() -> Body {
        let mut body = Body::default();
        // Somebody else is in the picture, but not near.
        let people = [(person(100.0, 560.0), DARK), (person(1000.0, 560.0), WHITE)];
        body.tie(0, &face(1010.0), &people, None);
        body
    }

    #[test]
    fn turned_away_the_same_body_is_followed_among_others() {
        let mut body = tied();
        // They walk to the side past somebody in dark clothes and get smaller.
        for i in 1..20_u32 {
            let step = f64::from(i);
            let mine = person(1000.0 - 30.0 * step, 560.0 - 8.0 * step);
            let people = [(person(620.0, 520.0), DARK), (mine, WHITE)];
            body.follow(u64::from(i) * 260, &people, None);
            let head = body.head(u64::from(i) * 260).unwrap();
            assert!((head.x - mine.x).abs() < 1.0, "step {i}: {}", head.x);
        }
        let head = body.head(19 * 260).unwrap();
        assert!((90.0..125.0).contains(&head.width), "{}", head.width);
    }

    #[test]
    fn from_the_dark_into_the_light_it_is_the_same_person_when_alone() {
        let mut body = tied();
        for i in 1..=8 {
            body.follow(i * 260, &[(person(1020.0, 560.0), DARK)], None);
        }
        assert!(body.head(8 * 260).is_some());
    }

    #[test]
    fn alone_in_the_picture_they_may_jump_when_the_camera_turns() {
        let mut body = tied();
        body.follow(260, &[(person(300.0, 500.0), WHITE)], None);
        assert_eq!(body.head(260).unwrap().x, 300.0);
        // With somebody else in the picture nobody knows who it is.
        let mut body = tied();
        let two = [
            (person(300.0, 500.0), WHITE),
            (person(1700.0, 500.0), WHITE),
        ];
        body.follow(260, &two, None);
        assert_eq!(body.head(260).unwrap().x, 1000.0);
    }

    #[test]
    fn a_crowd_of_backs_does_not_take_over() {
        let mut body = tied();
        let crowd: Vec<_> = (0..8)
            .map(|i| (person(f64::from(i) * 240.0, 230.0), WHITE))
            .collect();
        for i in 1..10 {
            body.follow(i * 260, &crowd, None);
        }
        assert_eq!(body.head(9 * 260), None);
    }

    #[test]
    fn only_a_face_of_that_body_is_the_same_person() {
        let mut body = tied();
        body.follow(260, &[(person(1100.0, 500.0), WHITE)], None);
        assert!(body.mine(260, &[face(1150.0)], &[]).is_some());
        assert_eq!(body.mine(260, &[face(500.0)], &[]), None);
        let low = Face {
            y: 900.0,
            ..face(1100.0)
        };
        assert_eq!(body.mine(260, &[low], &[]), None);
        body.let_go();
        assert_eq!(body.mine(260, &[face(1150.0)], &[]), None);
    }

    #[test]
    fn a_strange_face_over_the_shoulder_is_not_the_same_person() {
        let mut body = tied();
        let me = (person(1000.0, 560.0), WHITE);
        body.follow(260, &[me], None);
        // Somebody far behind, and somebody of the same size with a body of their own.
        let small = Face {
            width: 50.0,
            height: 65.0,
            ..face(1150.0)
        };
        assert_eq!(body.mine(260, &[small], &[me]), None);
        let other = (person(1230.0, 420.0), DARK);
        assert_eq!(body.mine(260, &[face(1200.0)], &[me, other]), None);
        assert!(body.mine(260, &[face(1030.0)], &[me, other]).is_some());
    }

    #[test]
    fn one_missed_detection_before_the_turn_does_not_lose_the_body() {
        let mut body = tied();
        // The face walks on for two seconds and its body is not found in that time.
        for i in 1..=8 {
            body.go_along(i * 260, &face(1010.0 + 40.0 * i as f64));
        }
        let people = [
            (person(1330.0, 560.0), WHITE),
            (person(960.0, 560.0), WHITE),
        ];
        body.follow(9 * 260, &people, None);
        assert_eq!(body.head(9 * 260).unwrap().x, 1330.0);
    }

    /// Somebody of the same size walks past in front of the turned preacher and hides them.
    /// Returns where the head was thought to be.
    fn crossing(clothes: Look, step: f64, faces: bool) -> Vec<f64> {
        let mut body = tied();
        let steps = (1700.0 / step) as u32;
        let heads = (1..=steps).map(|i| {
            let now = u64::from(i) * 260;
            let x = 100.0 + step * f64::from(i);
            let (me, other) = ((person(1000.0, 560.0), WHITE), (person(x, 600.0), clothes));
            let hidden = (x - 1000.0).abs() < 280.0;
            let people = if hidden { vec![other] } else { vec![me, other] };
            body.follow(now, &people, None);
            if faces {
                assert_eq!(body.mine(now, &[face(x)], &people), None, "at {x}");
            }
            body.head(now).map_or(f64::NAN, |h| h.x)
        });
        heads.collect()
    }

    #[test]
    fn somebody_who_crosses_in_front_does_not_take_over() {
        for clothes in [DARK, WHITE] {
            for step in [40.0, 65.0, 100.0] {
                for faces in [false, true] {
                    let heads = crossing(clothes, step, faces);
                    let right = heads.iter().all(|x| (x - 1000.0).abs() < 1.0);
                    assert!(right, "{step} {faces}: {heads:?}");
                }
            }
        }
    }

    #[test]
    fn walking_away_from_somebody_who_stays_it_is_followed() {
        for gap in [0.6, 1.0, 1.3] {
            for clothes in [DARK, WHITE] {
                let mut body = tied();
                let other = (person(1000.0 + gap * 560.0, 560.0), clothes);
                for i in 1..=12_u32 {
                    let x = 1000.0 - 60.0 * f64::from(i);
                    let now = u64::from(i) * 260;
                    body.follow(now, &[(person(x, 560.0), WHITE), other], None);
                    let head = body.head(now).unwrap().x;
                    assert!((head - x).abs() < 1.0, "{gap}: {head} {x}");
                }
            }
        }
    }

    #[test]
    fn somebody_who_stops_in_front_is_not_followed_when_they_go_on() {
        let mut body = tied();
        let me = (person(1000.0, 560.0), WHITE);
        body.follow(260, &[me, (person(400.0, 560.0), DARK)], None);
        // For eight seconds they hide the preacher, then they walk on.
        for i in 2..=32 {
            body.follow(i * 260, &[(person(1000.0, 570.0), DARK)], None);
        }
        for i in 33..=45_u32 {
            let x = 1000.0 + 70.0 * f64::from(i - 32);
            let other = (person(x, 570.0), DARK);
            let people = if x < 1280.0 {
                vec![other]
            } else {
                vec![me, other]
            };
            body.follow(u64::from(i) * 260, &people, None);
        }
        assert_eq!(body.head(45 * 260).map(|h| h.x), Some(1000.0));
    }

    /// The preacher in white with somebody in dark clothes near, both seen, then at 260 ms the face
    /// is missed for the first time. The next look is at 520 ms.
    fn beside_somebody() -> Body {
        let mut body = tied();
        let people = [
            (person(1000.0, 560.0), WHITE),
            (person(1500.0, 560.0), DARK),
        ];
        body.follow(260, &people, None);
        assert_eq!(body.mine(260, &[face(1500.0)], &people), None);
        body
    }

    #[test]
    fn a_place_where_nobody_stands_is_not_held() {
        // cam5, 27.12.2026, 10:41: for 9 s the box stood beside the preacher who walked (#1).
        let mut body = beside_somebody();
        for i in 2..=8 {
            body.follow(i * 260, &[(person(1500.0, 560.0), DARK)], None);
        }
        assert_eq!(body.head(8 * 260), None);
    }

    #[test]
    fn the_face_of_who_walks_on_is_theirs_although_the_body_was_missed() {
        let mut body = beside_somebody();
        // The camera turns after them, so everybody is elsewhere now.
        let mine = (2..=5_u32).find(|i| {
            let now = u64::from(*i) * 260;
            let x = 700.0 - 40.0 * f64::from(*i);
            let people = [(person(x + 600.0, 560.0), DARK)];
            body.follow(now, &people, None);
            let faces = [face(x), face(x + 600.0)];
            body.mine(now, &faces, &people)
                .inspect(|f| assert_eq!(f.x, x))
                .is_some()
        });
        assert!(mine.is_some_and(|i| i <= 4), "{mine:?}");
    }

    #[test]
    fn a_new_face_is_theirs_unless_its_body_wears_other_clothes() {
        // Without a body it can be the one who stood beside them: not sure, so nobody.
        for (body_there, theirs) in [(Some(WHITE), true), (Some(DARK), false), (None, false)] {
            let mut body = beside_somebody();
            let mut mine = None;
            for i in 2..=6 {
                // Somebody stands where the preacher was, and there is a new face.
                let mut people = vec![(person(1050.0, 560.0), DARK)];
                people.extend(body_there.map(|clothes| (person(400.0, 560.0), clothes)));
                body.follow(i * 260, &people, None);
                mine = mine.or(body.mine(i * 260, &[face(400.0)], &people));
            }
            assert_eq!(mine.is_some(), theirs, "{body_there:?}");
        }
    }

    #[test]
    fn the_face_of_a_neighbour_stays_a_strangers_when_the_body_is_missed() {
        let mut body = beside_somebody();
        for i in 2..=5_u32 {
            let now = u64::from(i) * 260;
            body.follow(now, &[], None);
            let x = 1500.0 - 60.0 * f64::from(i - 1);
            assert_eq!(body.mine(now, &[face(x)], &[]), None, "{i}");
        }
    }

    #[test]
    fn somebody_far_away_who_is_missed_hides_nobody() {
        // Review of 27.12.2026: the preacher beside a neighbour was dropped after 1.5 s.
        let mut body = Body::default();
        let neighbour = (person(1500.0, 560.0), DARK);
        let far = (person(100.0, 560.0), DARK);
        body.tie(
            0,
            &face(1010.0),
            &[(person(1000.0, 560.0), WHITE), neighbour, far],
            None,
        );
        for i in 1..=16_u32 {
            let (now, x) = (u64::from(i) * 260, 1000.0 - 25.0 * f64::from(i));
            body.follow(now, &[(person(x, 560.0), WHITE), neighbour], None);
            assert_eq!(body.head_in_sight(now).map(|h| h.x), Some(x), "{i}");
        }
    }

    #[test]
    fn the_face_of_a_neighbour_stays_a_strangers_after_a_while() {
        // Review of 27.12.2026: looked away for 1.8 s and then taken for the preacher.
        for unseen in [2, 6, 9, 12] {
            let mut body = beside_somebody();
            for i in 2..=unseen + 8 {
                let people = [(person(1050.0, 560.0), DARK)];
                body.follow(i * 260, &people, None);
                let faces = [face(1500.0)];
                let faces = if i < unseen { &[][..] } else { &faces[..] };
                assert_eq!(body.mine(i * 260, faces, &people), None, "{unseen}: {i}");
            }
        }
    }

    #[test]
    fn nobody_is_hidden_for_ever() {
        let mut body = beside_somebody();
        let two = [(person(1050.0, 560.0), DARK), (person(1500.0, 560.0), DARK)];
        let people = [&two[..], &[(person(100.0, 560.0), DARK)]].concat();
        // Three were there, now one of them stands in front and another one beside.
        body.follow(
            520,
            &[&people[..], &[(person(1000.0, 560.0), WHITE)]].concat(),
            None,
        );
        for i in 3..=60 {
            body.follow(i * 260, &people, None);
        }
        assert_eq!(body.head(60 * 260), None);
    }

    #[test]
    fn somebody_who_stands_in_front_does_not_get_the_focus_by_a_jump() {
        // cam5, 27.12.2026, 10:54: each time the face was missed, the box went to somebody whose
        // head was 300 to 400 lower, and the lens with it (#1).
        let low = |x: f64, width: f64| Face {
            x,
            y: 950.0,
            width,
            height: 900.0,
        };
        let others = [
            ("lower", low(1000.0, 560.0), WHITE),
            ("lower and beside", low(700.0, 560.0), WHITE),
            ("lower, in other clothes", low(1100.0, 560.0), DARK),
            ("far, in other clothes", person(500.0, 560.0), DARK),
            ("far and bigger", person(500.0, 850.0), WHITE),
            ("much bigger", person(1000.0, 1300.0), WHITE),
        ];
        for (name, other, clothes) in others {
            for more in [false, true] {
                let mut body = tied();
                let mut people = vec![(other, clothes)];
                if more {
                    people.push((person(1800.0, 300.0), DARK));
                }
                for i in 1..=5 {
                    body.follow(i * 260, &people, None);
                    let head = body.head(i * 260).unwrap();
                    assert_eq!((head.x, head.y), (1000.0, 267.0), "{name}, {more}, {i}");
                }
            }
        }
    }

    #[test]
    fn a_face_near_the_last_one_wins_over_the_body() {
        // Somebody alike was found instead, and the preacher walks on with the face to the camera.
        let mut body = tied();
        let other = [(person(760.0, 560.0), WHITE)];
        body.follow(260, &other, None);
        let mine = body.mine(260, &[face(1130.0)], &other);
        assert_eq!(mine.map(|f| f.x), Some(1130.0));
        // Not a face of another size, nor one that was there before.
        let mut body = tied();
        body.others(0, &[face(1130.0)]);
        body.follow(260, &other, None);
        assert_eq!(body.mine(260, &[face(1130.0)], &other), None);
        let big = Face {
            width: 230.0,
            height: 300.0,
            ..face(1130.0)
        };
        let mut body = tied();
        body.follow(260, &other, None);
        assert_eq!(body.mine(260, &[big], &other), None);
    }

    #[test]
    fn stepping_down_or_seen_only_in_part_it_is_the_same_body() {
        let mut body = tied();
        // The top 100 lower than at 150, and the legs are not seen.
        let part = Face {
            y: 500.0,
            height: 500.0,
            ..person(1010.0, 560.0)
        };
        body.follow(260, &[(part, WHITE)], None);
        assert_eq!(body.head(260).map(|h| (h.x, h.y)), Some((1010.0, 367.0)));
    }

    #[test]
    fn a_body_that_is_not_seen_is_soon_out_of_sight() {
        let mut body = beside_somebody();
        // Somebody stands in front, so it is still known where they are.
        let other = [(person(1050.0, 560.0), DARK)];
        for i in 2..=4 {
            body.follow(i * 260, &other, None);
        }
        assert!(body.head_in_sight(860).is_some());
        assert_eq!(body.head_in_sight(861), None);
        assert!(body.head(861).is_some());
    }

    #[test]
    fn in_another_light_the_face_on_the_followed_body_is_theirs() {
        let mut body = tied();
        let people = [(person(1020.0, 560.0), DARK)];
        body.follow(260, &people, None);
        assert!(body.mine(260, &[face(1020.0)], &people).is_some());
    }

    #[test]
    fn beside_their_own_face_the_other_one_is_a_strangers() {
        let mut body = tied();
        let people = [(person(1000.0, 560.0), WHITE)];
        body.follow(260, &people, None);
        let mine = body.mine(260, &[face(1000.0), face(400.0)], &people);
        assert_eq!(mine.map(|f| f.x), Some(1000.0));
        // The body is missed, and both walk.
        for i in 2..=4_u32 {
            let (now, by) = (u64::from(i) * 260, 30.0 * f64::from(i));
            body.follow(now, &[], None);
            assert_eq!(body.mine(now, &[face(400.0 + by)], &[]), None);
            let mine = body.mine(now, &[face(1000.0 + by), face(400.0 + by)], &[]);
            assert_eq!(mine.map(|f| f.x), Some(1000.0 + by));
        }
    }

    #[test]
    fn a_zoom_changes_the_width_and_not_the_distance() {
        let mut body = Body::default();
        let people = [(person(1000.0, 560.0), WHITE)];
        body.tie(0, &face(1010.0), &people, Some(100.0));
        for i in 1..=8_u32 {
            let mm = 100.0 + 12.5 * f64::from(i);
            let people = [(person(1000.0, 5.6 * mm), WHITE)];
            body.follow(u64::from(i) * 260, &people, Some(mm));
            let size = body.head(u64::from(i) * 260).unwrap().width / mm;
            assert!((size / 1.3 - 1.0).abs() < 0.03, "{mm}: {size}");
        }
    }

    #[test]
    fn a_body_that_is_gone_is_lost_after_a_while() {
        let mut body = tied();
        for i in 1..=5 {
            body.follow(i * 260, &[], None);
        }
        assert!(body.head(1300).is_some());
        assert_eq!(body.head(1600), None);
    }
}
