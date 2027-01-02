//! Who is followed: the person whose face is known, and their body while the face says nothing. It
//! knows nothing of pictures or detectors, so that the tests can ask it with any people.

use af_core::across::Across;
use af_core::body::{Body, Look};
use af_core::memory::Portrait;
use af_core::sharpness::Region;
use af_core::target::{Face, May, Target};

/// A face that is not found again is kept this long.
const KEEP_MS: u64 = 600;
/// While the face is seen, every so many times its body is looked for too. Turned away, always.
const BODY_EVERY: u32 = 4;

pub struct Who {
    target: Target,
    body: Body,
    /// The followed face was not found by the last detection.
    turned: bool,
    /// So many detections until the body is looked for again.
    rounds: u32,
    focal_length: Option<f64>,
    /// A face is seen at the head of the followed body, and nobody knows whether it is theirs.
    doubtful: bool,
    across: Across,
    /// The next person may be taken without the operator, and was.
    may_choose: May,
    has_chosen: bool,
}

impl Who {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            target: Target::new(width, height, KEEP_MS),
            body: Body::default(),
            turned: false,
            rounds: 0,
            focal_length: None,
            doubtful: false,
            across: Across::default(),
            may_choose: May::No,
            has_chosen: false,
        }
    }

    /// Tell the zoom, before what was found with it.
    pub fn zoomed(&mut self, focal_length: Option<f64>) {
        self.focal_length = focal_length;
        self.target.zoomed(focal_length);
    }

    /// Autofocus was switched on. Somebody who is not seen is not waited for any more.
    pub fn switched_on(&mut self, now: u64) {
        if self.target.face(now).is_none() && self.head(now).is_none() {
            self.target.forget();
            self.body.forget();
            (self.turned, self.rounds) = (false, 0);
        }
        self.body.chosen();
        self.target.forget_face();
        self.across.missed();
    }

    /// Autofocus was switched off: nobody's face is remembered.
    pub fn switched_off(&mut self) {
        self.target.forget_face();
    }

    /// The operator wants the next one. Returns whether there was another one.
    pub fn next(&mut self, now: u64) -> bool {
        let changed = self.target.next(now);
        if changed {
            self.is_another();
        }
        changed
    }

    fn is_another(&mut self) {
        self.body.forget();
        (self.turned, self.rounds) = (false, 0);
        self.across.missed();
    }

    /// Whether somebody else may be taken without the operator, when the held one is gone.
    pub fn may_choose(&mut self, may: May) {
        self.may_choose = may;
    }

    /// Whether somebody else was taken that way since the last call.
    pub fn has_chosen(&mut self) -> bool {
        std::mem::take(&mut self.has_chosen)
    }

    /// Take the faces of a detection, the one nearest to `wish` when nobody is followed. `people`
    /// is slow and asked for only when it is needed. Returns the face whose body should be tied
    /// to it now.
    pub fn found<E>(
        &mut self,
        now: u64,
        faces: &[Face],
        wish: (f64, f64),
        mut people: impl FnMut() -> Result<Vec<(Face, Look)>, E>,
    ) -> Result<Option<Face>, E> {
        self.target.somebody_beside(self.body.is_beside(now));
        // Turned away they are not gone.
        let gone = self.body.head_in_sight(now).is_none();
        self.target
            .may_choose(if gone { self.may_choose } else { May::No });
        let held = self.target.is_held();
        if self.turned && self.body.is_followed() {
            let people = people()?;
            self.body.follow(now, &people, self.focal_length);
            if let Some(head) = self.body.head(now) {
                self.target.turned(now, head);
            }
            self.with_body(now, faces, wish, &people, false);
        } else {
            self.doubtful = false;
            self.target.found(now, faces, wish.0, wish.1);
            if held && !self.target.is_held() {
                // Nobody knows any more whose face it is, and so not whose body.
                self.body.let_go();
            }
        }
        let before = std::mem::replace(&mut self.turned, !self.target.is_found());
        if self.turned && !before && self.body.is_followed() {
            // The face was found a moment ago and is not now: go on with its body.
            let people = people()?;
            self.body.follow(now, &people, self.focal_length);
            // The only person in the picture with the only face: the camera was turned quickly.
            let only = faces.len() == 1 && people.len() == 1 && self.target.is_alone();
            self.with_body(now, faces, wish, &people, !only);
            self.turned = !self.target.is_found();
        }
        if self.target.has_chosen() {
            self.is_another();
            self.has_chosen = true;
        }
        let mut untied = None;
        match self.target.face(now).filter(|_| !self.turned) {
            Some(face) if self.rounds == 0 => untied = Some(face),
            Some(face) => {
                self.body.go_along(now, &face);
                self.rounds -= 1;
            }
            None => self.rounds = 0,
        }
        // Also with a new number: the target gives one to a face that has made a big step.
        match self.target.face(now).filter(|_| !self.turned) {
            Some(face) => self.across.found(now, face.x),
            None => self.across.missed(),
        }
        Ok(untied)
    }

    /// Take the faces while the body is followed. Its face is the followed one, when nobody else is
    /// near. When that is known to be somebody else, or the person is known somewhere else, it was
    /// the wrong body. `only_known`: nobody is taken because of the body.
    fn with_body(
        &mut self,
        now: u64,
        faces: &[Face],
        wish: (f64, f64),
        people: &[(Face, Look)],
        only_known: bool,
    ) {
        let at_head = self.body.at_head(now, faces, people);
        let sure = at_head.filter(|_| !only_known && !self.body.is_crowded(now));
        self.target.found_with(now, faces, wish, sure);
        let (seen, followed) = self.target.faces(now);
        self.doubtful = at_head.is_some() && followed.is_none();
        let elsewhere = followed.is_some_and(|i| Some(seen[i]) != at_head);
        if elsewhere || at_head.is_some_and(|face| self.target.is_other(&face)) {
            self.body.let_go();
            self.rounds = 0;
        }
    }

    /// Tie the body to the face that [`Who::found`] returned. Returns whether it was found.
    pub fn tie(&mut self, now: u64, face: &Face, people: &[(Face, Look)]) -> bool {
        if !self.target.is_sure() {
            self.body.is_not_sure();
        }
        let tied = self.body.tie(now, face, people, self.focal_length);
        if tied {
            self.rounds = BODY_EVERY - 1;
        } else {
            self.body.go_along(now, face);
        }
        tied
    }

    /// The followed face, when it is enough to look for it near its last place.
    pub fn near(&self, now: u64) -> Option<Face> {
        let (_, followed) = self.target.faces(now);
        self.target
            .face(now)
            .filter(|_| self.rounds > 0 && !self.turned && followed.is_some())
    }

    /// Look for everybody at the next detection.
    pub fn look_everywhere(&mut self) {
        self.rounds = 0;
    }

    /// The face to look at more closely now, and the number to tell the answer with.
    pub fn wants(&self, now: u64) -> Option<(u32, Face)> {
        self.target.wants(now)
    }

    /// A blurred face that may be the lost person, when nobody is followed.
    pub fn guess(&self, now: u64) -> Option<Face> {
        let nobody = self.face(now).is_none() && self.head(now).is_none();
        self.target.guess().filter(|_| nobody)
    }

    /// Whether it is known what the followed person looks like.
    pub fn knows_them(&self) -> bool {
        self.target.knows_them()
    }

    /// Whether they are seen for long and nobody knows yet what they look like.
    pub fn is_unknown(&self) -> bool {
        self.target.is_unknown()
    }

    /// The face of [`Who::wants`] is looked at now.
    pub fn asked(&mut self, track: u32) {
        self.target.asked(track);
    }

    /// The answer to [`Who::wants`]. `None`: the face could not be looked at.
    pub fn told(&mut self, now: u64, track: u32, portrait: Option<Portrait>) {
        let found = self.target.is_found();
        self.target.told(now, track, portrait);
        if found && !self.target.is_found() {
            // It was somebody else, and so is the body.
            self.body.let_go();
            (self.turned, self.rounds) = (true, 0);
            self.across.missed();
        }
    }

    /// Where the person is or was last, to look for them there.
    pub fn place(&self, now: u64) -> Option<Face> {
        self.head(now)
            .filter(|_| self.turned)
            .or_else(|| self.target.last_place())
    }

    /// Whether the body of the person is followed.
    pub fn has_body(&self) -> bool {
        self.body.is_followed()
    }

    /// The faces seen lately from left to right, and which of them is followed.
    pub fn faces(&self, now: u64) -> (&[Face], Option<usize>) {
        self.target.faces(now)
    }

    /// The followed face, if it was seen lately.
    pub fn face(&self, now: u64) -> Option<Face> {
        self.target.face(now)
    }

    /// How fast the face goes sideways, in pixels a second.
    pub fn across(&self, now: u64) -> f64 {
        self.across.speed(now)
    }

    /// The part of it to measure.
    pub fn region(&self, now: u64) -> Option<Region> {
        self.target.region(now)
    }

    /// The head of the followed person who is turned away, while the body is really seen.
    pub fn head(&self, now: u64) -> Option<Face> {
        self.body.head_in_sight(now).filter(|_| !self.doubtful)
    }

    /// The followed face was not found by the last detection.
    pub fn is_turned(&self) -> bool {
        self.turned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_of_a_small_face_is_known_also_when_it_is_fast() {
        // The fast ones step by more than half of their width, which the target takes for a jump.
        for (speed, width) in [
            (0.0, 100.0),
            (150.0, 100.0),
            (300.0, 100.0),
            (400.0, 100.0),
            (600.0, 240.0),
        ] {
            let mut who = Who::new(1920, 1080);
            let mut told = Vec::new();
            for i in 0..12_u64 {
                let now = 1000 + i * 264;
                // It stands for a second first.
                let face = Face {
                    x: 300.0 + speed * i.saturating_sub(4) as f64 * 0.264,
                    y: 400.0,
                    width,
                    height: 1.3 * width,
                };
                who.found::<()>(now, &[face], (300.0, 400.0), || Ok(Vec::new()))
                    .unwrap();
                told.push(who.across(now + 33));
            }
            let end = &told[6..];
            assert!(
                end.iter().all(|v| (v - speed).abs() < 0.35 * speed + 1.0),
                "{speed}: {told:?}"
            );
        }
    }

    #[test]
    fn switched_on_before_somebody_else_nobody_has_moved() {
        let mut who = Who::new(1920, 1080);
        let face = |x| Face {
            x,
            y: 400.0,
            width: 150.0,
            height: 195.0,
        };
        let found = |who: &mut Who, now, x| {
            who.found::<()>(now, &[face(x)], (x, 400.0), || Ok(Vec::new()))
                .unwrap();
        };
        found(&mut who, 1000, 400.0);
        who.switched_on(1100);
        found(&mut who, 1264, 500.0);
        assert_eq!(who.across(1264), 0.0);
    }
}
