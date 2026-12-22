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
/// How much a place that is farther away counts against clothes that are alike.
const PLACE_WEIGHT: f64 = 0.5;
/// Not found for this long, the body is lost.
const KEEP_MS: u64 = 1500;
/// A face that comes back has this many times the size at most that its body tells.
const GROWN: f64 = 1.6;
/// Weight of the newest look, and of the newest width while the face is seen.
const WEIGHT: f64 = 0.3;
/// Turned sideways the body looks narrower, so its width is believed only slowly.
const WIDTH_MS: f64 = 1200.0;
/// Nobody walks so fast that their size changes by more than this part in a second.
const FASTEST: f64 = 0.12;

#[derive(Debug, Clone, Copy)]
struct Followed {
    seen: u64,
    place: Face,
    look: Look,
    /// The smoothed width, and how many times wider than the face it is.
    width: f64,
    faces: f64,
    /// How many times higher than wide the face is.
    high: f64,
    /// The face as it was seen last.
    face: Face,
}

#[derive(Debug, Clone, Default)]
pub struct Body {
    followed: Option<Followed>,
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

impl Body {
    /// The followed face was seen here: tie it to the body it belongs to.
    /// Returns whether it was found.
    pub fn tie(&mut self, now: u64, face: &Face, people: &[(Face, Look)]) -> bool {
        // Of two bodies one behind the other, the one that fits the face more tightly.
        let mine = people
            .iter()
            .filter(|(p, _)| belongs(face, p))
            .min_by(|a, b| a.0.width.total_cmp(&b.0.width));
        let Some(&(place, look)) = mine else {
            return false;
        };
        let faces = place.width / face.width;
        let old = self.followed.filter(|f| f.place.shared(&place) > 0.2);
        let mix = |old: f64, new: f64| old + WEIGHT * (new - old);
        self.followed = Some(old.map_or(
            Followed {
                seen: now,
                place,
                look,
                width: place.width,
                faces,
                high: face.height / face.width,
                face: *face,
            },
            |old| Followed {
                seen: now,
                place,
                look: std::array::from_fn(|i| mix(old.look[i], look[i])),
                width: place.width,
                faces: mix(old.faces, faces),
                high: mix(old.high, face.height / face.width),
                face: *face,
            },
        ));
        true
    }

    /// The face is not seen: find the same body among the people.
    pub fn follow(&mut self, now: u64, people: &[(Face, Look)]) {
        let Some(old) = self.followed else {
            return;
        };
        if now.saturating_sub(old.seen) > KEEP_MS {
            self.followed = None;
            return;
        }
        let away = |p: &Face| (p.x - old.place.x).hypot(p.y - old.place.y) / old.place.width;
        let near = if people.len() == 1 { ONLY } else { NEAR };
        let possible: Vec<&(Face, Look)> = people
            .iter()
            .filter(|(p, _)| {
                let ratio = p.width / old.width;
                away(p) < near && ratio.max(1.0 / ratio) < OTHER
            })
            .collect();
        let alone = possible.len() == 1 && (people.len() == 1 || away(&possible[0].0) < ALONE);
        let cost = |(p, look): &(Face, Look)| PLACE_WEIGHT * away(p) - alike(look, &old.look);
        let mine = possible
            .into_iter()
            .filter(|(_, look)| alone || alike(look, &old.look) > ALIKE)
            .min_by(|a, b| cost(a).total_cmp(&cost(b)));
        if let Some(&(place, look)) = mine {
            let dt = now.saturating_sub(old.seen) as f64;
            let share = dt / (WIDTH_MS + dt);
            let most = FASTEST * old.width * dt / 1000.0;
            let wider = (share * (place.width - old.width)).clamp(-most, most);
            self.followed = Some(Followed {
                seen: now,
                place,
                width: old.width + wider,
                // Beside somebody else it stays the old one, or it would drift to a neighbour.
                look: if alone {
                    std::array::from_fn(|i| old.look[i] + WEIGHT * (look[i] - old.look[i]))
                } else {
                    old.look
                },
                ..old
            });
        }
    }

    /// The operator wants somebody else.
    pub fn let_go(&mut self) {
        self.followed = None;
    }

    /// Whether this face is the one of the followed body: at its head, of its size, and not on
    /// somebody else's shoulders.
    pub fn owns(&self, face: &Face, people: &[(Face, Look)]) -> bool {
        let Some(f) = self.followed else {
            return false;
        };
        let ratio = face.width * f.faces / f.width;
        let own =
            |p: &Face| p.shared(&f.place) < 0.6 && belongs(face, p) && p.width < f.place.width;
        belongs(face, &f.place)
            && ratio.max(1.0 / ratio) < GROWN
            && !people.iter().any(|(p, _)| own(p))
    }

    /// Whether there is a body to follow.
    pub fn is_followed(&self) -> bool {
        self.followed.is_some()
    }

    /// The face was found again and nobody looked for the body: it goes with the face.
    pub fn go_along(&mut self, now: u64, face: &Face) {
        if let Some(f) = &mut self.followed {
            let last = f.face;
            f.place.x += face.x - last.x;
            f.place.y += face.y - last.y;
            (f.seen, f.face) = (now, *face);
        }
    }

    /// The head of the followed body as a face would be there, if it was found lately.
    pub fn head(&self, now: u64) -> Option<Face> {
        let f = self
            .followed
            .filter(|f| now.saturating_sub(f.seen) <= KEEP_MS)?;
        let width = f.width / f.faces;
        // The middle of a face is a little below the top of the head.
        Some(Face {
            x: f.place.x,
            y: f.place.y - f.place.height / 2.0 + 0.9 * width,
            width,
            height: f.high * width,
        })
    }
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
        let people = [(person(500.0, 560.0), DARK), (person(1000.0, 560.0), WHITE)];
        body.tie(0, &face(1010.0), &people);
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
            body.follow(u64::from(i) * 260, &people);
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
            body.follow(i * 260, &[(person(1020.0, 560.0), DARK)]);
        }
        assert!(body.head(8 * 260).is_some());
    }

    #[test]
    fn alone_in_the_picture_they_may_jump_when_the_camera_turns() {
        let mut body = tied();
        body.follow(260, &[(person(300.0, 500.0), WHITE)]);
        assert_eq!(body.head(260).unwrap().x, 300.0);
        // With somebody else in the picture nobody knows who it is.
        let mut body = tied();
        let two = [
            (person(300.0, 500.0), WHITE),
            (person(1700.0, 500.0), WHITE),
        ];
        body.follow(260, &two);
        assert_eq!(body.head(260).unwrap().x, 1000.0);
    }

    #[test]
    fn a_crowd_of_backs_does_not_take_over() {
        let mut body = tied();
        let crowd: Vec<_> = (0..8)
            .map(|i| (person(f64::from(i) * 240.0, 230.0), WHITE))
            .collect();
        for i in 1..10 {
            body.follow(i * 260, &crowd);
        }
        assert_eq!(body.head(9 * 260), None);
    }

    #[test]
    fn only_a_face_of_that_body_is_the_same_person() {
        let mut body = tied();
        body.follow(260, &[(person(1100.0, 500.0), WHITE)]);
        assert!(body.owns(&face(1150.0), &[]));
        assert!(!body.owns(&face(500.0), &[]));
        let low = Face {
            y: 900.0,
            ..face(1100.0)
        };
        assert!(!body.owns(&low, &[]));
        body.let_go();
        assert!(!body.owns(&face(1150.0), &[]));
    }

    #[test]
    fn a_strange_face_over_the_shoulder_is_not_the_same_person() {
        let mut body = tied();
        let me = (person(1000.0, 560.0), WHITE);
        body.follow(260, &[me]);
        // Somebody far behind, and somebody of the same size with a body of their own.
        let small = Face {
            width: 50.0,
            height: 65.0,
            ..face(1150.0)
        };
        assert!(!body.owns(&small, &[me]));
        let other = (person(1230.0, 420.0), DARK);
        assert!(!body.owns(&face(1200.0), &[me, other]));
        assert!(body.owns(&face(1030.0), &[me, other]));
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
        body.follow(9 * 260, &people);
        assert_eq!(body.head(9 * 260).unwrap().x, 1330.0);
    }

    #[test]
    fn a_body_that_is_gone_is_lost_after_a_while() {
        let mut body = tied();
        for i in 1..=5 {
            body.follow(i * 260, &[]);
        }
        assert!(body.head(1300).is_some());
        assert_eq!(body.head(1600), None);
    }
}
