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
/// With somebody near, the clothes have to tell the two apart by this much. In the dark all clothes
/// look alike (cam5, 27.12.2026: the box went to the audience for 17 s of 300).
const APART: f64 = 0.15;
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
/// Somebody else this near, in widths, may be taken for the followed one, and for so long after.
const CROSSING: f64 = 1.5;
const CROWDED_MS: u64 = 12_000;
/// A head this near to the followed one, in widths of the face, may be found instead of it. For so
/// long after: bodies are looked for only once a second.
const HEAD: f64 = 2.0;
const BESIDE_MS: u64 = 2500;
/// A body not really seen for this long is not measured: something else is at its place.
const UNSEEN_MS: u64 = 600;
/// Weight of the newest look, and of the newest width while the face is seen.
const WEIGHT: f64 = 0.3;
/// Turned sideways the body looks narrower, so its width is believed only slowly.
const WIDTH_MS: f64 = 1200.0;
/// The middle of a body is this near to its own face, in widths of the face. A body that hides most
/// of another one is found alone, with the face of the hidden one beside its middle.
const OWN: f64 = 0.8;
/// Nobody walks so fast that their size changes by more than this part in a second.
const FASTEST: f64 = 0.12;

/// A body this many times wider than usual for the person is somebody in front (cam5, 27.12.2026: a boy
/// of 4.4 to 7.3 faces was tied to a speaker of 2.3 to 3.1).
const WIDER: f64 = 1.5;
/// Unless it is the person from the front, who was seen only from the side: then so many looks in a row
/// tell about the same width, in the clothes of the person, and nobody is wider than this many faces
/// (in the clips 4.4 to 4.7 from the front). The boy was never as wide for longer than 1.6 s.
const EQUAL: f64 = 1.2;
const EQUAL_LOOKS: usize = 4;
const WIDEST: f64 = 5.0;
/// Usual is the middle one of the last so many ties, when there are a few. It goes along with
/// whoever turns to the camera: everything up to that is taken and counts.
const TIES: usize = 15;
const FEW_TIES: usize = 3;

#[derive(Debug, Clone, Copy)]
struct Followed {
    /// When it was seen last.
    seen: u64,
    place: Face,
    look: Look,
    /// The smoothed width for each millimetre of focal length, and that one: a zoom changes the
    /// width and not the distance. While it is not known it counts as 1.
    width: f64,
    mm: f64,
    /// The height that belongs to that width, in the same measure.
    height: f64,
    /// How many times wider than the face it is, and how many times higher than wide the face.
    faces: f64,
    high: f64,
    /// The face as it was seen last.
    face: Face,
    /// When somebody else was near last, and when their head was beside the followed one.
    crowded: Option<u64>,
    beside: Option<u64>,
}

impl Followed {
    fn is_crowded(&self, now: u64) -> bool {
        self.crowded.is_some_and(|at| now < at + CROWDED_MS)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Body {
    followed: Option<Followed>,
    /// Where the others around stood at the last look.
    others: Vec<Face>,
    /// How many times wider than the face the body was at the last ties. It belongs to the person,
    /// and stays when the body is let go.
    widths: Vec<f64>,
    /// The clothes at these ties. They belong to the person too.
    clothes: Option<Look>,
    /// The last widths that were not usual, one after the other.
    refused: Vec<f64>,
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
            .filter(|(p, _)| belongs(face, p) && (p.x - face.x).abs() < OWN * face.width)
            .min_by(|a, b| a.0.width.total_cmp(&b.0.width));
        let Some(&(place, look)) = mine else {
            if let Some(old) = &mut self.followed
                && people.iter().any(|(p, _)| belongs(face, p))
            {
                (old.beside, old.crowded) = (Some(now), Some(now));
            }
            return false;
        };
        let width = place.width / face.width;
        let turned = !self.is_usual(width);
        if turned && !self.is_from_the_front(width, &look) {
            // Somebody in front was found. Looking again at once would find them again.
            if let Some(old) = &mut self.followed {
                old.crowded = Some(now);
            }
            self.go_along(now, face);
            return true;
        }
        if turned {
            // What was usual before was from the side, and the marks were for somebody in front.
            self.widths = std::mem::take(&mut self.refused);
            self.let_go();
        } else {
            self.refused.clear();
            if self.widths.len() == TIES {
                self.widths.remove(0);
            }
            self.widths.push(width);
        }
        let mixed = |old: Look| std::array::from_fn(|i| mix(old[i], look[i]));
        self.clothes = Some(self.clothes.map_or(look, mixed));
        let mm = mm.unwrap_or(1.0);
        let new = Followed {
            seen: now,
            place,
            look,
            width: place.width / mm,
            mm,
            height: place.height / mm,
            faces: place.width / face.width,
            high: face.height / face.width,
            face: *face,
            crowded: is_crowd(&place, people).then_some(now),
            beside: has_head_beside(face, &place, people).then_some(now),
        };
        self.others = others(&place, people);
        let old = self.followed.filter(|f| f.place.shared(&place) > 0.2);
        self.followed = Some(old.map_or(new, |old| Followed {
            look: std::array::from_fn(|i| mix(old.look[i], look[i])),
            faces: mix(old.faces, new.faces),
            high: mix(old.high, new.high),
            crowded: new.crowded.or(old.crowded),
            beside: new.beside.or(old.beside),
            ..new
        }));
        true
    }

    /// The face is not seen: find the same body among the people. It is let go when it may be
    /// somebody else's: only the face can tell then.
    pub fn follow(&mut self, now: u64, people: &[(Face, Look)], mm: Option<f64>) {
        let Some(mut old) = self.followed else {
            return;
        };
        if now.saturating_sub(old.seen) > KEEP_MS {
            self.let_go();
            return;
        }
        if is_crowd(&old.place, people) {
            old.crowded = Some(now);
            self.followed = Some(old);
        }
        let mm = mm.unwrap_or(old.mm);
        let away = |p: &Face| (p.x - old.place.x).hypot(p.y - old.place.y) / old.place.width;
        let near = if people.len() == 1 { ONLY } else { NEAR };
        let top = |p: &Face| p.y - p.height / 2.0;
        if let Some(head) = self.head(now)
            && has_head_beside(&head, &old.place, people)
        {
            old.beside = Some(now);
            self.followed = Some(old);
        }
        let alone = !old.is_crowded(now);
        let possible = people.iter().filter(|(p, look)| {
            let ratio = p.width / (old.width * mm);
            let ratio = ratio.max(1.0 / ratio);
            let stays = alone && away(p) < ALONE;
            away(p) < near
                && ratio < OTHER
                && (top(p) - top(&old.place)).abs() < RISE * old.place.width
                && (stays || ratio < JUMPED && alike(look, &old.look) > ALIKE)
        });
        let cost = |(p, look): &(Face, Look)| PLACE_WEIGHT * away(p) - alike(look, &old.look);
        let Some(&(place, look)) = possible.min_by(|a, b| cost(a).total_cmp(&cost(b))) else {
            return;
        };
        // Whoever else is near and wears about the same may be them as well.
        let mine = cost(&(place, look));
        let either = people
            .iter()
            .any(|p| p.0 != place && is_near(&p.0, &old.place) && cost(p) < mine + APART);
        // Or one of those who stood around is not seen there any more, and this is about as near to
        // their place.
        let gone = |other: &Face| {
            let near = |p: &Face| (p.x - other.x).hypot(p.y - other.y) / old.place.width;
            let seen = people.iter().any(|(p, _)| *p != place && near(p) < ALONE);
            !seen && near(&place) < away(&place) + ALONE
        };
        if either || self.others.iter().any(gone) {
            self.let_go();
            return;
        }
        self.others = others(&place, people);
        let dt = now.saturating_sub(old.seen) as f64;
        let share = dt / (WIDTH_MS + dt);
        // Sideways a body is narrower and as high as before. Whoever goes away gets both smaller.
        let lower = (place.height / mm) / old.height;
        let width = (place.width / mm).max(old.width.min(old.width * lower));
        let most = FASTEST * old.width * dt / 1000.0;
        let wider = (share * (width - old.width)).clamp(-most, most);
        self.followed = Some(Followed {
            seen: now,
            place,
            width: old.width + wider,
            height: old.height * (1.0 + wider / old.width),
            mm,
            // Beside somebody else it stays the old one, or it would drift to a neighbour.
            look: if alone {
                std::array::from_fn(|i| mix(old.look[i], look[i]))
            } else {
                old.look
            },
            ..old
        });
    }

    /// Whether a body so many times wider than the face can be theirs.
    fn is_usual(&self, width: f64) -> bool {
        let mut widths = self.widths.clone();
        widths.sort_by(f64::total_cmp);
        widths.len() < FEW_TIES || width < WIDER * widths[widths.len() / 2]
    }

    /// The same for a body that is not usual: after a few looks that agree it is the person, who has
    /// turned to the camera.
    fn is_from_the_front(&mut self, width: f64, look: &Look) -> bool {
        let equal = |w: &f64| (width / w).max(w / width) < EQUAL;
        if !self.refused.iter().all(equal) {
            self.refused.clear();
        }
        if width > WIDEST || self.clothes.is_some_and(|c| alike(&c, look) < ALIKE) {
            self.refused.clear();
            return false;
        }
        self.refused.push(width);
        self.refused.len() >= EQUAL_LOOKS
    }

    /// Nobody knows for sure whose face is seen: what is not usual says nothing about the person.
    pub fn is_not_sure(&mut self) {
        self.refused.clear();
    }

    /// The operator has chosen: what was usual before may be somebody else's. The body that is
    /// followed is that of the chosen one.
    pub fn chosen(&mut self) {
        self.widths.clear();
        self.refused.clear();
        self.clothes = None;
    }

    /// Another person is followed from now on.
    pub fn forget(&mut self) {
        self.chosen();
        self.let_go();
    }

    /// It is not the one to follow, or not any more.
    pub fn let_go(&mut self) {
        self.followed = None;
        self.others.clear();
        self.refused.clear();
    }

    /// The face at the head of the followed body, if it was seen just now: not one on somebody else's
    /// shoulders. Whose face that is, the face tells.
    pub fn at_head(&self, now: u64, faces: &[Face], people: &[(Face, Look)]) -> Option<Face> {
        let f = self.followed.filter(|f| f.seen == now)?;
        let width = f.width * f.mm;
        let own =
            |face: &Face, p: &Face| p.shared(&f.place) < 0.6 && belongs(face, p) && p.width < width;
        let ratio = |a: f64, b: f64| (a / b).max(b / a);
        let there = faces.iter().copied().filter(|face| {
            belongs(face, &f.place)
                && ratio(face.width * f.faces, width) < GROWN
                && !people.iter().any(|(p, _)| own(face, p))
        });
        there.max_by(|a, b| a.width.total_cmp(&b.width))
    }

    /// How many times wider than the face the followed body is.
    #[cfg(test)]
    fn width_in_faces(&self) -> Option<f64> {
        self.followed.map(|f| (100.0 * f.faces).round() / 100.0)
    }

    /// Whether there is a body to follow.
    pub fn is_followed(&self) -> bool {
        self.followed.is_some()
    }

    /// Whether somebody else was near a moment ago.
    pub fn is_crowded(&self, now: u64) -> bool {
        self.followed.is_some_and(|f| f.is_crowded(now))
    }

    /// Whether somebody else's head was beside the followed one a moment ago.
    pub fn is_beside(&self, now: u64) -> bool {
        let at = self.followed.and_then(|f| f.beside);
        at.is_some_and(|at| now < at + BESIDE_MS)
    }

    /// The face was found again and nobody looked for the body: it goes with the face.
    pub fn go_along(&mut self, now: u64, face: &Face) {
        if let Some(f) = &mut self.followed {
            let last = f.face;
            f.place.x += face.x - last.x;
            f.place.y += face.y - last.y;
            f.seen = now;
            f.face = *face;
        }
    }

    /// The same head while the body is really seen, so that it can be measured.
    pub fn head_in_sight(&self, now: u64) -> Option<Face> {
        let seen = self.followed?.seen;
        self.head(now)
            .filter(|_| now.saturating_sub(seen) <= UNSEEN_MS)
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

/// Whether somebody at `p` is near enough to this place to be mistaken.
fn is_near(p: &Face, place: &Face) -> bool {
    (p.x - place.x).hypot(p.y - place.y) < CROSSING * place.width && p.width > 0.5 * place.width
}

/// Whether somebody else than the one at `place` has the head beside this one.
fn has_head_beside(head: &Face, place: &Face, people: &[(Face, Look)]) -> bool {
    people.iter().any(|(p, _)| {
        let y = p.y - p.height / 2.0 + 0.9 * head.width;
        p.shared(place) < 0.6 && (p.x - head.x).hypot(y - head.y) < HEAD * head.width
    })
}

/// The others around the one at `place`.
fn others(place: &Face, people: &[(Face, Look)]) -> Vec<Face> {
    let others = people.iter().map(|(p, _)| *p);
    others.filter(|p| p != place && is_near(p, place)).collect()
}

/// Whether two or more people are around this place.
fn is_crowd(place: &Face, people: &[(Face, Look)]) -> bool {
    people.iter().filter(|(p, _)| is_near(p, place)).count() > 1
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
            let width = 560.0 - 8.0 * step;
            let height = 900.0 / 560.0 * width;
            // The head stays where it is, and all of them gets smaller.
            let mine = Face {
                y: 150.0 + height / 2.0,
                height,
                ..person(1000.0 - 30.0 * step, width)
            };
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
        assert!(body.at_head(260, &[face(1150.0)], &[]).is_some());
        assert_eq!(body.at_head(260, &[face(500.0)], &[]), None);
        // Not from an older look.
        assert_eq!(body.at_head(293, &[face(1150.0)], &[]), None);
        let low = Face {
            y: 900.0,
            ..face(1100.0)
        };
        assert_eq!(body.at_head(260, &[low], &[]), None);
        body.let_go();
        assert_eq!(body.at_head(260, &[face(1150.0)], &[]), None);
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
        assert_eq!(body.at_head(260, &[small], &[me]), None);
        let other = (person(1230.0, 420.0), DARK);
        assert_eq!(body.at_head(260, &[face(1200.0)], &[me, other]), None);
        assert!(body.at_head(260, &[face(1030.0)], &[me, other]).is_some());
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
    fn crossing(clothes: Look, step: f64) -> Vec<f64> {
        let mut body = tied();
        let steps = (1700.0 / step) as u32;
        let heads = (1..=steps).map(|i| {
            let now = u64::from(i) * 260;
            let x = 100.0 + step * f64::from(i);
            let (me, other) = ((person(1000.0, 560.0), WHITE), (person(x, 600.0), clothes));
            let hidden = (x - 1000.0).abs() < 280.0;
            let people = if hidden { vec![other] } else { vec![me, other] };
            body.follow(now, &people, None);
            body.head(now).map_or(f64::NAN, |h| h.x)
        });
        heads.collect()
    }

    #[test]
    fn somebody_who_crosses_in_front_does_not_take_over() {
        for clothes in [DARK, WHITE] {
            for step in [40.0, 65.0, 100.0] {
                let heads = crossing(clothes, step);
                // It may be let go, because in front of each other nobody knows who it is.
                let right = heads.iter().all(|x| x.is_nan() || (x - 1000.0).abs() < 1.0);
                assert!(right, "{step}: {heads:?}");
            }
        }
    }

    /// cam5, 27.12.2026, 10:39 to 10:41: the speaker was turned or hidden, and the box went to the
    /// audience, where everybody is dark, for 17 s of 302.
    #[test]
    fn hidden_among_people_who_look_alike_nobody_else_is_followed() {
        for beside in [180.0, 260.0, 330.0] {
            let mut body = Body::default();
            let me = (person(1000.0, 560.0), DARK);
            let near = (person(1000.0 + beside, 560.0), DARK);
            let far = (person(1000.0 - 1.2 * 560.0, 560.0), DARK);
            body.tie(0, &face(1000.0), &[me, near, far], None);
            body.follow(260, &[me, near, far], None);
            for i in 2..=10 {
                body.follow(i * 260, &[near, far], None);
                let head = body.head(i * 260).map(|h| h.x);
                assert!(head.is_none_or(|x| x == 1000.0), "{beside}: {head:?}");
            }
        }
    }

    /// Third review: ten seconds sideways took the lens 4.7 half widths away.
    #[test]
    fn sideways_they_are_not_farther_away() {
        let mut body = tied();
        let before = body.head(0).unwrap().width;
        for i in 1..=40 {
            body.follow(i * 260, &[(person(1000.0, 340.0), WHITE)], None);
        }
        let after = body.head(40 * 260).unwrap().width;
        assert!((after / before - 1.0).abs() < 0.02, "{before} {after}");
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
        // Whose it is afterwards, only the face can tell.
        assert!(body.head(45 * 260).is_none_or(|h| h.x == 1000.0));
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
        assert_eq!(body.at_head(260, &[face(1500.0)], &people), None);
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
        assert!(body.at_head(260, &[face(1020.0)], &people).is_some());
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

    /// A body this many faces wide with the face at 1000, and somebody else around.
    fn wide(faces: f64, clothes: Look) -> [(Face, Look); 2] {
        let own = person(1000.0, faces * face(0.0).width);
        [(own, clothes), (person(1500.0, 560.0), DARK)]
    }

    /// The boy of `behind-the-boy`: his body is the only one found. Letting the own body go made him
    /// alone, and nobody asked how wide the person usually is.
    #[test]
    fn a_body_let_go_does_not_make_the_next_one_theirs() {
        let mut body = Body::default();
        for i in 0..8 {
            body.tie(i * 1040, &face(1000.0), &wide(2.5, WHITE), None);
        }
        body.let_go();
        let boy = [(person(1000.0, 4.5 * face(0.0).width), WHITE)];
        body.tie(11_000, &face(1000.0), &boy, None);
        assert_eq!(body.head_in_sight(11_000), None);
    }

    /// The speaker had been alone, and somebody covers them from one look to the next. Whoever stays as
    /// wide for longer than that cannot be told from somebody who has turned to the camera.
    #[test]
    fn who_covers_somebody_alone_is_not_theirs_either() {
        let mut body = Body::default();
        for i in 0..8 {
            let alone = [wide(2.5, WHITE)[0]];
            body.tie(i * 1040, &face(1000.0), &alone, None);
        }
        for i in 8..8 + TIES as u64 - 1 {
            let boy = [(person(1000.0, 6.5 * face(0.0).width), DARK)];
            body.tie(i * 1040, &face(1000.0), &boy, None);
            let head = body.head_in_sight(i * 1040).map(|h| h.width);
            assert!(head.is_none_or(|w| w < 1.2 * face(0.0).width), "{i}");
            assert_eq!(body.width_in_faces(), Some(2.5), "{i}: the boy is tied");
        }
    }

    /// Seen only from the side at first, and then from the front: sixth review, also wider than five faces
    /// or in other light. They were never tied again, not even alone.
    #[test]
    fn who_turns_to_the_camera_gets_their_body_back() {
        for (faces, clothes) in [(4.3, WHITE), (5.4, WHITE), (4.3, DARK)] {
            for (let_go, around) in [(false, 2), (true, 2), (false, 1), (true, 1)] {
                let mut body = Body::default();
                let mut looks = (0..123).map(|i| {
                    if i == 3 && let_go {
                        body.let_go();
                    }
                    let people = if i < 3 {
                        wide(2.3, WHITE)
                    } else {
                        wide(faces, clothes)
                    };
                    body.tie(i * 1040, &face(1000.0), &people[..around], None);
                    body.width_in_faces().is_some_and(|w| w > 2.5)
                });
                let first = looks.position(|tied| tied);
                let soon = first.is_some_and(|i| i < 3 + TIES);
                assert!(soon, "{faces} {let_go} {around}: {first:?}");
            }
        }
    }

    /// Whoever stands in front while the face is seen above them, in the same clothes too, or for long but
    /// never twice as wide.
    #[test]
    fn who_stands_in_front_is_not_theirs() {
        let long: &[f64] = &[4.4, 6.0, 4.9, 7.0];
        for (widths, looks) in [
            (&[4.6][..], TIES as u64 - 1),
            (&[6.5], TIES as u64 - 1),
            (long, 52),
        ] {
            for clothes in [WHITE, DARK] {
                let mut body = Body::default();
                for i in 0..8 {
                    body.tie(i * 1040, &face(1000.0), &wide(2.5, WHITE), None);
                }
                for i in 8..8 + looks {
                    let faces = widths[i as usize % widths.len()];
                    body.tie(i * 1040, &face(1000.0), &wide(faces, clothes), None);
                    assert_eq!(body.width_in_faces(), Some(2.5), "{i}: {widths:?}");
                }
            }
        }
    }
}
