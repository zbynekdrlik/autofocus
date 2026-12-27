//! Who is followed: the face, and the body while the person is turned away. It knows nothing of
//! pictures or detectors, so that the tests can ask it with any people.

use af_core::body::{Body, Look};
use af_core::memory::Portrait;
use af_core::sharpness::Region;
use af_core::target::{Face, Target};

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
}

impl Who {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            target: Target::new(width, height, KEEP_MS),
            body: Body::default(),
            turned: false,
            rounds: 0,
            focal_length: None,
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
            self.body.let_go();
            (self.turned, self.rounds) = (false, 0);
        }
    }

    /// The operator wants the next one. Returns whether there was another one.
    pub fn next(&mut self, now: u64) -> bool {
        let changed = self.target.next(now);
        if changed {
            self.body.let_go();
            (self.turned, self.rounds) = (false, 0);
        }
        changed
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
        let lost = self.target.is_lost(now);
        let on_trial = self.target.is_on_trial();
        if self.turned && self.body.is_followed() {
            // Only a face of that body can be the same person, however big it is now.
            let people = people()?;
            self.body.follow(now, &people, self.focal_length);
            let mine = self.body.mine(now, faces, &people);
            if let Some(head) = self.body.head(now) {
                self.target.turned(now, head);
                self.target.found_by_body(now, faces, mine);
            } else {
                self.target.found(now, faces, wish.0, wish.1);
            }
        } else {
            self.target.found(now, faces, wish.0, wish.1);
        }
        if lost
            && !self.body.is_followed()
            && let Some(face) = self.target.face(now).filter(|_| self.target.is_found())
            && self.body.is_other(&face, &people()?)
        {
            self.target.refuse();
        }
        if on_trial && !self.target.is_on_trial() && !self.target.is_found() {
            // They were somebody else, and so is the body.
            self.body.let_go();
        }
        let before = std::mem::replace(&mut self.turned, !self.target.is_found());
        if self.turned && !before && self.body.is_followed() {
            self.miss(now, faces, &people()?);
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
        if !self.turned {
            let (seen, followed) = self.target.faces(now);
            let others = seen
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != followed);
            let others: Vec<Face> = others.map(|(_, f)| *f).collect();
            self.body.others(now, &others);
        }
        Ok(untied)
    }

    /// The face was found a moment ago and is not now: go on with its body.
    fn miss(&mut self, now: u64, faces: &[Face], people: &[(Face, Look)]) {
        self.body.follow(now, people, self.focal_length);
        // The only person in the picture with the only face: the camera was turned quickly.
        if let ([face], [_]) = (faces, people)
            && !self.body.is_crowded(now)
            && self.body.mine(now, faces, people).is_some()
        {
            self.target.found_by_body(now, faces, Some(*face));
            self.turned = false;
        }
    }

    /// Tie the body to the face that [`Who::found`] returned. Returns whether it was found.
    pub fn tie(&mut self, now: u64, face: &Face, people: &[(Face, Look)]) -> bool {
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
    pub fn wants(&self, _now: u64) -> Option<(u32, Face)> {
        None
    }

    /// The answer to [`Who::wants`]. `None`: the face could not be looked at.
    pub fn told(&mut self, _now: u64, _track: u32, _portrait: Option<Portrait>) {}

    /// Autofocus was switched off: nobody's face is remembered.
    pub fn switched_off(&mut self) {}

    /// The faces seen lately from left to right, and which of them is followed.
    pub fn faces(&self, now: u64) -> (&[Face], Option<usize>) {
        self.target.faces(now)
    }

    /// The followed face, if it was seen lately.
    pub fn face(&self, now: u64) -> Option<Face> {
        self.target.face(now)
    }

    /// The part of it to measure.
    pub fn region(&self, now: u64) -> Option<Region> {
        self.target.region(now)
    }

    /// The head of the followed person who is turned away, while the body is really seen.
    pub fn head(&self, now: u64) -> Option<Face> {
        self.body.head_in_sight(now)
    }

    /// The followed face was not found by the last detection.
    pub fn is_turned(&self) -> bool {
        self.turned
    }
}
