//! Measures what has to be sharp in a picture: the face it follows, or a fixed area.

use crate::asker::Asker;
use crate::faces::{Faces, Held};
use crate::who::Who;
use af_api::config::{Config, HEIGHT, WIDTH};
use af_core::body::{BINS, Look};
use af_core::budget::Budget;
use af_core::controller::Frame;
use af_core::sharpness::{Region, sharpness};
use af_core::target::{Face, May};
use af_face::known::Cut;
use af_face::person::People;
use af_face::{Detector, Found, SHRINK, View};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// What the eye saw in a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sight {
    /// The face, or the fixed area.
    Measured(Frame),
    /// The person is turned away: head and shoulders, as if they were the face.
    Back(Frame),
    /// Nobody is known, but the lost person may be a blurred face of this size.
    Guess {
        size: f64,
        zoom: Option<f64>,
        zooming: bool,
    },
    /// No face. `detail` is the sharpness around the place where it was last.
    NoFace {
        detail: Option<f64>,
        zoom: Option<f64>,
        zooming: bool,
    },
}

impl Sight {
    pub fn no_face(detail: Option<f64>) -> Self {
        Self::NoFace {
            detail,
            zoom: None,
            zooming: false,
        }
    }
}

/// More about the followed person in the last picture, for the recording. Nothing steers by it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Person {
    /// The face, or the head of somebody turned away.
    pub face: Option<Face>,
    /// Sharpness of the chest below the face, when it was measured.
    pub chest: Option<f64>,
}

/// A picture of [`WIDTH`] x [`HEIGHT`] whose luma can be copied out.
pub trait Picture {
    /// Copy the luma of `region` into `luma`, row after row without gaps.
    fn copy(&mut self, region: Region, luma: &mut Vec<u8>) -> Result<(), String>;
}

/// Faces are looked for this often. Twice as often costs twice as much and follows no better
/// (tests/real_walks.rs in af-core).
const FIND_EVERY_MS: u64 = 260;
/// While the person is not seen, small faces are looked for in the whole picture this often, and with
/// their body in sight or after a while half as often. It takes 60 ms on an N100.
const WIDE_EVERY_MS: u64 = 520;
const WIDE_LATER_MS: u64 = 1040;
const LATER_MS: u64 = 10_000;
/// Without processor time to spare, everything that is not near the followed one waits this long.
const WIDE_SPARING_MS: u64 = 4000;
/// A recogniser that broke is started again after this.
const START_AGAIN: Duration = Duration::from_secs(10);
/// The whole picture this many times smaller.
const WIDE_SHRINK: usize = 3;
/// The face found again for a closer look shares at least this part with the one that was meant.
const SAME: f64 = 0.3;
/// Head and shoulders are measured in a square this many times wider than the face, its middle
/// this many widths below that of the face.
const SHOULDERS: f64 = 2.4;
const BELOW: f64 = 0.4;
/// The part of the chest that is measured beside the face, in widths and heights of the face: its
/// size, and how far its middle is below that of the face.
const CHEST: (f64, f64) = (1.2, 0.8);
const CHEST_BELOW: f64 = 1.4;
/// So many of its pixels for each picture, or a big one would cost up to 6 % of a core on an N100. This
/// is 0.8 % at 30 pictures a second (0.3 ms for 36,500 pixels). A bigger chest is measured less often.
const CHEST_PIXELS: usize = 30_000;
/// Their sharpness when completely blurred: the outline before the dark stage is still there.
const OUTLINE: f64 = 6.7;
/// How many times the rest is worth as the sharpness of a face, until it was seen side by side,
/// and how sharp the face has to be to learn it.
const FACE_WORTH: f64 = 1.5;
const LEARN_FROM: f64 = 12.0;

/// What the networks take on an N100, in milliseconds, for a replay: the picture around a face, the
/// whole picture at a third, the bodies, and a closer look.
const AROUND_MS: u64 = 10;
const WIDE_MS: u64 = 60;
const BODIES_MS: u64 = 38;
const LOOK_MS: u64 = 360;

pub struct Eye {
    faces: Faces,
    detector: Detector,
    people: People,
    who: Who,
    /// Autofocus was switched on since the last picture.
    starts: bool,
    /// Autofocus is on, so that faces may be known.
    on: bool,
    asker: Option<Asker>,
    /// It broke then, and has given no answer since.
    broke: Option<Instant>,
    /// How long the last looks took, until somebody asks.
    took: Vec<Duration>,
    /// The processor time of the process, when it is limited.
    cpu_time: Option<fn() -> Option<u64>>,
    /// In a replay: what an N100 would have used, and until an answer is there, in milliseconds.
    replay: Option<Rc<Cell<u64>>>,
    answer_ms: u64,
    budget: Budget,
    /// The next closer look, not sooner.
    next_look: u64,
    /// When the whole picture was searched for small faces last, and since when nobody is seen.
    wide: Option<u64>,
    missing: Option<u64>,
    /// Presses of the button that wait for a picture.
    presses: u32,
    another: bool,
    by_itself: bool,
    again: bool,
    face_worth: f64,
    next_find: u64,
    luma: Vec<u8>,
    /// The whole picture for the detectors, made for this picture.
    small: Option<Vec<u8>>,
    /// Head and shoulders, where the face was last.
    place: Option<Region>,
    person: Person,
    /// Pixels of the chest that may be measured.
    chest_pixels: usize,
}

impl Eye {
    /// `faces` is where the found faces are shown, and where the next one is asked for.
    pub fn new(faces: Faces) -> Result<Self, String> {
        Ok(Self {
            faces,
            detector: Detector::new()?,
            people: People::new()?,
            who: Who::new(WIDTH, HEIGHT),
            starts: false,
            on: false,
            asker: None,
            broke: None,
            took: Vec::new(),
            cpu_time: None,
            replay: None,
            answer_ms: 0,
            budget: Budget::default(),
            next_look: 0,
            wide: None,
            missing: None,
            presses: 0,
            another: false,
            by_itself: false,
            again: false,
            face_worth: FACE_WORTH,
            next_find: 0,
            luma: Vec::new(),
            small: None,
            place: None,
            person: Person::default(),
            chest_pixels: 0,
        })
    }

    /// Keep the process, which has used `cpu_time` milliseconds since its start, within its
    /// [`Budget`].
    pub fn limited(mut self, cpu_time: fn() -> Option<u64>) -> Self {
        self.cpu_time = Some(cpu_time);
        self
    }

    /// For recorded pictures: the same ones always give the same result, however fast this machine
    /// is. The time is that of the pictures, the work counts as on an N100, and an answer about a
    /// face is there after `answer_ms`.
    pub fn replayed(mut self, answer_ms: u64) -> Self {
        (self.replay, self.answer_ms) = (Some(Rc::default()), answer_ms);
        self
    }

    /// The processor time that an N100 would have used in this replay, in milliseconds.
    pub fn replay_used(&self) -> u64 {
        self.replay.as_ref().map_or(0, |used| used.get())
    }

    /// The same as a clock that goes on during a look, for pictures that do not stand for long.
    pub fn replay_clock(&self) -> Rc<Cell<u64>> {
        self.replay.clone().unwrap_or_default()
    }

    fn count_time(&mut self, now: u64) {
        let used = match &self.replay {
            Some(used) => Some(used.get()),
            None => self.cpu_time.and_then(|time| time()),
        };
        if let Some(used) = used {
            self.budget.used(now, used);
        }
    }

    fn detect(&self, view: &View, grey: &[u8]) -> Result<Vec<Found>, String> {
        let wide = *view == View::whole(WIDE_SHRINK);
        spend(&self.replay, if wide { WIDE_MS } else { AROUND_MS });
        self.detector.find(view, grey)
    }

    /// Why nobody can be known by the face now.
    pub fn problem(&self) -> Option<String> {
        let hangs = self.asker.as_ref().is_some_and(Asker::hangs);
        let why = if hangs {
            "a look does not come back"
        } else if self.broke.is_some() {
            "it has stopped"
        } else {
            return None;
        };
        Some(format!(
            "face recogniser: {why}, nobody is known by the face"
        ))
    }

    /// Whether the held person is seen for long and still not known by the face.
    pub fn is_unknown(&self) -> bool {
        self.who.is_unknown()
    }

    /// How long the closer looks since the last call took.
    pub fn looked(&mut self) -> Vec<Duration> {
        std::mem::take(&mut self.took)
    }

    /// Tell the zoom, before the picture that was taken with it.
    pub fn zoomed(&mut self, focal_length: Option<f64>) {
        self.who.zoomed(focal_length);
    }

    /// Autofocus was switched on: somebody who is not seen is not waited for any more.
    pub fn switched_on(&mut self) {
        (self.starts, self.on) = (true, true);
    }

    /// Autofocus was switched off: nobody's face is remembered, and the memory for that is free.
    pub fn switched_off(&mut self) {
        (self.starts, self.on, self.asker, self.broke) = (false, false, None, None);
        self.who.switched_off();
    }

    /// Whether the button chose another person since the last call.
    pub fn another_person(&mut self) -> bool {
        std::mem::take(&mut self.another)
    }

    /// Whether another person was taken without the button since the last call.
    pub fn another_by_itself(&mut self) -> bool {
        std::mem::take(&mut self.by_itself)
    }

    /// Whether the button was pressed since the last call and nobody else could be chosen.
    pub fn look_again(&mut self) -> bool {
        std::mem::take(&mut self.again)
    }

    /// Measure the picture captured at `now`.
    pub fn look(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
    ) -> Result<Sight, String> {
        let searched = self.next_find;
        if let Some(answer) = self.asker.as_mut().and_then(|a| a.answer(now)) {
            self.who.told(now, answer.id, answer.portrait);
            self.took.push(answer.took);
            self.broke = None;
        }
        if self.asker.as_ref().is_some_and(Asker::is_dead) {
            (self.asker, self.broke) = (None, Some(Instant::now()));
        }
        self.person = Person::default();
        let sight = self.see(now, picture, config)?;
        if self.on && config.follow_face {
            self.person = self.describe(now, &sight, picture);
        }
        // Not after a search: that has taken long, and the picture may be overwritten soon.
        if self.on && config.follow_face && searched == self.next_find {
            // The picture was measured, so it does not matter when this comes too late.
            if let Err(why) = self.look_closely(now, picture) {
                tracing::debug!(why, "no closer look at a face");
            }
        }
        Ok(sight)
    }

    /// The followed person in the last picture.
    pub fn person(&self) -> Person {
        self.person
    }

    fn describe(&mut self, now: u64, sight: &Sight, picture: &mut impl Picture) -> Person {
        let face = match sight {
            Sight::Measured(_) => self.who.face(now),
            Sight::Back(_) => self.who.head(now),
            Sight::Guess { .. } | Sight::NoFace { .. } => None,
        };
        let region = face.filter(|_| matches!(sight, Sight::Measured(_)));
        let region = region.and_then(|face| chest(&face));
        let chest = region.and_then(|region| {
            let pixels = region.width * region.height;
            self.chest_pixels = (self.chest_pixels + CHEST_PIXELS).min(pixels.max(CHEST_PIXELS));
            self.chest_pixels = self.chest_pixels.checked_sub(pixels)?;
            // A picture that is overwritten meanwhile is no loss: the face was measured.
            self.measure(picture, region).ok().flatten()
        });
        Person {
            face,
            chest: chest.map(|(sharpness, _)| sharpness),
        }
    }

    fn see(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
    ) -> Result<Sight, String> {
        self.small = None;
        if std::mem::take(&mut self.starts) {
            self.who.switched_on(now);
        }
        self.who.may_choose(self.faces.may_choose());
        self.presses += self.faces.pressed();
        if self.presses > 0 && config.follow_face {
            // The others may be known from a second ago, and they walk. A late picture fails here,
            // and the press waits for the next one.
            self.who.look_everywhere();
            self.who.may_choose(May::No);
            self.wide = None;
            self.find(now, picture, config, true)?;
        }
        for _ in 0..std::mem::take(&mut self.presses) {
            let changed = config.follow_face && self.who.next(now);
            tracing::info!(changed, "the next face was asked for");
            if changed {
                self.another = true;
                self.show(now);
            } else {
                self.again = true;
            }
        }
        let region = if config.follow_face {
            // Also when the clock went back.
            if now >= self.next_find || now + FIND_EVERY_MS < self.next_find {
                self.find(now, picture, config, false)?;
            }
            match self.who.region(now) {
                Some(region) => {
                    self.place = Some(around(region));
                    region
                }
                None => {
                    if let Some(back) = self.back(now, picture)? {
                        return Ok(back);
                    }
                    if let Some(face) = self.who.guess(now) {
                        return Ok(Sight::Guess {
                            size: (face.width * face.height).sqrt(),
                            zoom: None,
                            zooming: false,
                        });
                    }
                    let detail = match self.place {
                        Some(place) => self.measure(picture, place)?.map(|(detail, _)| detail),
                        None => None,
                    };
                    return Ok(Sight::no_face(detail));
                }
            }
        } else {
            config.area.into()
        };
        let size = config
            .follow_face
            .then(|| self.who.face(now))
            .flatten()
            .map(|f| (f.width * f.height).sqrt());
        let across = if config.follow_face {
            self.who.across(now)
        } else {
            0.0
        };
        let measured = self.measure(picture, region)?;
        Ok(match measured {
            Some((sharpness, brightness)) => Sight::Measured(Frame {
                sharpness,
                brightness,
                size,
                zoom: None,
                zooming: false,
                across,
            }),
            None => Sight::no_face(None),
        })
    }

    /// Sharpness and mean luma of a region.
    fn measure(
        &mut self,
        picture: &mut impl Picture,
        region: Region,
    ) -> Result<Option<(f64, f64)>, String> {
        picture.copy(region, &mut self.luma)?;
        let whole = Region {
            x: 0,
            y: 0,
            ..region
        };
        let total: u64 = self.luma.iter().map(|&p| u64::from(p)).sum();
        let brightness = total as f64 / self.luma.len() as f64;
        Ok(sharpness(&self.luma, region.width, whole).map(|s| (s, brightness)))
    }

    /// Look for the faces. `all`: also the small ones, whoever is seen.
    fn find(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
        all: bool,
    ) -> Result<(), String> {
        self.count_time(now);
        let faces = self.faces_in(now, picture, all)?;
        // A picture that is overwritten sooner fails, and the next one is searched. Later than this
        // a slow box would do nothing but search.
        self.next_find = now + FIND_EVERY_MS;
        let a = config.area;
        let middle = |start: usize, size: usize| start as f64 + size as f64 / 2.0;
        let wish = (middle(a.x, a.width), middle(a.y, a.height));
        let (people, small, replay) = (&self.people, &mut self.small, &self.replay);
        let untied = self.who.found(now, &faces, wish, || {
            spend(replay, BODIES_MS);
            find_people(people, whole(small, picture)?)
        })?;
        if self.who.has_chosen() {
            tracing::info!("the followed person is gone, and another one is taken");
            self.by_itself = true;
        }
        if let Some(face) = untied {
            self.tie(now, &face, picture)?;
        }
        if self.who.face(now).is_some() {
            self.missing = None;
        }
        self.show(now);
        Ok(())
    }

    /// The faces in this picture. Around the followed one it is looked at finely, or around the
    /// place where they were last. The others are looked for only now and then.
    fn faces_in(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        all: bool,
    ) -> Result<Vec<Face>, String> {
        let place = self.who.near(now).or_else(|| self.who.place(now));
        let part = place.map(|face| View::around(&face));
        let fine = match &part {
            Some(view) => Some(grey(view, picture)?),
            None => None,
        };
        let seen = self.who.near(now).is_some();
        // Before the slow detector: afterwards the picture may be overwritten.
        let wide = if all || !seen && self.is_time_for_all(now) {
            self.wide = Some(now);
            Some(View::whole(WIDE_SHRINK))
        } else if self.who.face(now).is_some() && !seen {
            Some(View::whole(SHRINK))
        } else {
            None
        };
        let coarse = match &wide {
            Some(view) if view.shrink == SHRINK => Some(whole(&mut self.small, picture)?.to_vec()),
            Some(view) => Some(grey(view, picture)?),
            None => None,
        };
        if !seen {
            // The body is looked for after the faces: that of the face found, or of who is turned away.
            whole(&mut self.small, picture)?;
        }
        let mut faces = Vec::new();
        if let Some((view, grey)) = part.as_ref().zip(fine) {
            faces = only_faces(&self.detect(view, &grey)?);
        }
        let mut others = match wide.as_ref().zip(coarse) {
            Some((view, grey)) => only_faces(&self.detect(view, &grey)?),
            None => {
                // Whoever was seen in the other parts a moment ago is still there.
                let (before, followed) = self.who.faces(now);
                let inside = |f: &Face| part.is_some_and(|view| view.contains(f.x, f.y));
                let others = before.iter().enumerate();
                let others = others.filter(|(i, f)| Some(*i) != followed && !inside(f));
                others.map(|(_, f)| *f).collect()
            }
        };
        others.retain(|other| faces.iter().all(|f| f.shared(other) < SAME));
        faces.extend(others);
        if seen
            && !faces
                .iter()
                .any(|f| place.is_some_and(|p| f.shared(&p) > 0.0))
        {
            // They are gone from there, so everybody counts.
            let grey = grey(&View::whole(WIDE_SHRINK), picture)?;
            whole(&mut self.small, picture)?;
            self.wide = Some(now);
            return Ok(only_faces(&self.detect(&View::whole(WIDE_SHRINK), &grey)?));
        }
        Ok(faces)
    }

    /// Whether to look for small faces in the whole picture again.
    fn is_time_for_all(&mut self, now: u64) -> bool {
        if self.who.face(now).is_some() {
            return false;
        }
        let since = *self.missing.get_or_insert(now);
        let rare = self.who.has_body() || now.saturating_sub(since) > LATER_MS;
        let every = match rare {
            _ if !self.budget.allows() => WIDE_SPARING_MS,
            true => WIDE_LATER_MS,
            false => WIDE_EVERY_MS,
        };
        self.wide
            .is_none_or(|at| now < at || now - at + FIND_EVERY_MS / 2 >= every)
    }

    /// Cut out the face that has to be known, and give it to the recogniser.
    fn look_closely(&mut self, now: u64, picture: &mut impl Picture) -> Result<(), String> {
        let soon = now < self.next_look && self.next_look - now <= FIND_EVERY_MS;
        let waits = self.broke.is_some_and(|at| at.elapsed() < START_AGAIN);
        if soon || waits && self.asker.is_none() || self.asker.as_ref().is_some_and(Asker::is_busy)
        {
            return Ok(());
        }
        let Some((track, face)) = self.who.wants(now) else {
            return Ok(());
        };
        self.next_look = now + FIND_EVERY_MS;
        self.count_time(now);
        if !self.budget.allows() {
            return Ok(());
        }
        // Found once more, as finely as possible: eyes, nose and mouth have to be exact.
        let view = View::around(&face);
        let found = self.detect(&view, &grey(&view, picture)?)?;
        let shared = |f: &Found| f.face.shared(&face);
        let found = found
            .into_iter()
            .filter(|f| shared(f) > SAME)
            .max_by(|a, b| shared(a).total_cmp(&shared(b)));
        let Some(mut cut) = found.and_then(|found| Cut::new(found, WIDTH, HEIGHT)) else {
            self.who.told(now, track, None);
            return Ok(());
        };
        picture.copy(cut.region, &mut cut.luma)?;
        if !self.who.knows_them() && !cut.is_clear() {
            // It would not be remembered, and the next look may be the first clear one.
            return Ok(());
        }
        if self.asker.is_none() {
            self.asker = Some(Asker::new()?);
        }
        if let Some(asker) = &mut self.asker {
            spend(&self.replay, LOOK_MS);
            let due = self.replay.is_some().then_some(now + self.answer_ms);
            asker.ask(track, cut, due);
            self.who.asked(track);
        }
        Ok(())
    }

    /// Tie the body to the face.
    fn tie(&mut self, now: u64, face: &Face, picture: &mut impl Picture) -> Result<(), String> {
        // Only to learn how much head and shoulders are worth: when the picture is overwritten by now,
        // another one will do.
        let sharp = self.who.region(now);
        let sharp = sharp.and_then(|region| self.measure(picture, region).ok().flatten());
        let outer = shoulders(face);
        let outer = outer.and_then(|around| self.measure(picture, around).ok().flatten());
        spend(&self.replay, BODIES_MS);
        let people = find_people(&self.people, whole(&mut self.small, picture)?)?;
        if !self.who.tie(now, face, &people) {
            return Ok(());
        }
        // Side by side: how much the sharpness of head and shoulders is worth.
        if let (Some((sharp, _)), Some((outer, _))) = (sharp, outer)
            && sharp > LEARN_FROM
        {
            let worth = (sharp / (outer - OUTLINE).max(1.0)).clamp(0.5, 4.0);
            self.face_worth += 0.2 * (worth - self.face_worth);
        }
        Ok(())
    }

    /// The person is turned away: measure head and shoulders as if they were the face.
    fn back(&mut self, now: u64, picture: &mut impl Picture) -> Result<Option<Sight>, String> {
        let Some(head) = self.who.head(now) else {
            return Ok(None);
        };
        let Some(region) = shoulders(&head) else {
            return Ok(None);
        };
        self.place = Some(region);
        let measured = self.measure(picture, region)?;
        Ok(measured.map(|(sharpness, brightness)| {
            Sight::Back(Frame {
                sharpness: (sharpness - OUTLINE).max(0.0) * self.face_worth,
                brightness,
                size: Some((head.width * head.height).sqrt()),
                zoom: None,
                zooming: false,
                across: 0.0,
            })
        }))
    }

    fn show(&self, now: u64) {
        let (faces, followed) = self.who.faces(now);
        let held = self.who.face(now).map(Held::Face).or_else(|| {
            let head = self.who.head(now).filter(|_| self.who.is_turned())?;
            let r = shoulders(&head)?;
            let (width, height) = (r.width as f64, r.height as f64);
            Some(Held::Back(Face {
                x: r.x as f64 + width / 2.0,
                y: r.y as f64 + height / 2.0,
                width,
                height,
            }))
        });
        self.faces.found(now, faces, followed, held);
    }
}

fn spend(replay: &Option<Rc<Cell<u64>>>, ms: u64) {
    if let Some(used) = replay {
        used.set(used.get() + ms);
    }
}

/// The whole picture, small enough for the person detector. Made once for each picture.
fn whole<'a>(
    small: &'a mut Option<Vec<u8>>,
    picture: &mut impl Picture,
) -> Result<&'a [u8], String> {
    if small.is_none() {
        *small = Some(grey(&View::whole(SHRINK), picture)?);
    }
    Ok(small.as_deref().unwrap_or_default())
}

/// The picture of a view.
pub fn grey(view: &View, picture: &mut impl Picture) -> Result<Vec<u8>, String> {
    let (width, height) = view.size();
    // Of six rows two are enough and save memory traffic.
    let used = if view.shrink == SHRINK {
        2
    } else {
        view.shrink
    };
    let first = (view.shrink - used) / 2;
    let (mut luma, mut small) = (Vec::new(), Vec::with_capacity(width * height));
    let mut sums = vec![0_u32; width];
    for row in 0..height {
        let rows = Region {
            y: view.region.y + row * view.shrink + first,
            height: used,
            ..view.region
        };
        picture.copy(rows, &mut luma)?;
        sums.fill(0);
        for line in luma.chunks(view.region.width) {
            for (sum, pixels) in sums.iter_mut().zip(line.chunks_exact(view.shrink)) {
                *sum += pixels.iter().map(|&p| u32::from(p)).sum::<u32>();
            }
        }
        let count = (used * view.shrink) as u32;
        small.extend(sums.iter().map(|sum| (sum / count) as u8));
    }
    Ok(small)
}

fn only_faces(found: &[Found]) -> Vec<Face> {
    found.iter().map(|f| f.face).collect()
}

/// The people in the small picture and how they look.
pub fn find_people(people: &People, small: &[u8]) -> Result<Vec<(Face, Look)>, String> {
    let found = people.find(small)?;
    Ok(found.iter().map(|p| (*p, look(small, p))).collect())
}

/// Head and shoulders around this face, inside the picture.
fn shoulders(face: &Face) -> Option<Region> {
    let side = SHOULDERS * face.width;
    let part = |middle: f64, limit: usize| {
        let at = |v: f64| v.clamp(0.0, limit as f64) as usize;
        let start = at(middle - side / 2.0);
        (start, at(middle + side / 2.0) - start)
    };
    let (x, width) = part(face.x, WIDTH);
    let (y, height) = part(face.y + BELOW * face.width, HEIGHT);
    (width >= 24 && height >= 24).then_some(Region {
        x,
        y,
        width,
        height,
    })
}

/// The chest below this face, `None` when it is not whole in the picture.
fn chest(face: &Face) -> Option<Region> {
    let (width, height) = (CHEST.0 * face.width, CHEST.1 * face.height);
    let x = face.x - width / 2.0;
    let y = face.y + CHEST_BELOW * face.height - height / 2.0;
    let inside = x >= 0.0 && y >= 0.0 && x + width <= WIDTH as f64 && y + height <= HEIGHT as f64;
    (inside && width >= 24.0 && height >= 24.0).then_some(Region {
        x: x as usize,
        y: y as usize,
        width: width as usize,
        height: height as usize,
    })
}

/// The brightness of the upper part of a body in the small picture.
fn look(small: &[u8], body: &Face) -> Look {
    let shrink = SHRINK as f64;
    let (columns, rows) = (WIDTH / SHRINK, HEIGHT / SHRINK);
    let span = |from: f64, to: f64, limit: usize| {
        let at = |v: f64| (v / shrink).clamp(0.0, limit as f64) as usize;
        at(from)..at(to)
    };
    let top = body.y - body.height / 2.0;
    let mut counts = [0.0; BINS];
    for y in span(top + 0.2 * body.height, top + 0.6 * body.height, rows) {
        for x in span(
            body.x - 0.3 * body.width,
            body.x + 0.3 * body.width,
            columns,
        ) {
            counts[usize::from(small[y * columns + x]) * BINS / 256] += 1.0;
        }
    }
    let all: f64 = counts.iter().sum();
    counts.map(|c| c / all.max(1.0))
}

/// The region with half of its size more on each side, inside the picture.
fn around(r: Region) -> Region {
    let side = |start: usize, size: usize, limit: usize| {
        let from = start.saturating_sub(size / 2);
        (from, (start + size + size / 2).min(limit) - from)
    };
    let (x, width) = side(r.x, r.width, WIDTH);
    let (y, height) = side(r.y, r.height, HEIGHT);
    Region {
        x,
        y,
        width,
        height,
    }
}
