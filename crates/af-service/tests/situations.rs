//! Every situation that went wrong or right at the cameras from 20.12.2026 to 27.12.2026, against
//! the whole engine with a simulated lens. A version has to pass all of them: what helps in one
//! may not break another. Each one says how far the lens may go and how long the picture may be
//! soft. Who is followed is decided by the real [`Who`]; only the detectors are played here. The
//! zoom and the lenses are in `zoom.rs`.

use af_core::body::Look;
use af_core::controller::{Config, Frame, OnAir};
use af_core::lens::{self, Zoom};
use af_core::memory::{Portrait, Print};
use af_core::target::Face;
use af_service::engine::{Engine, Lens};
use af_service::eye::Sight;
use af_service::who::Who;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

/// Where the person is sharp at first, and how far beside half of the sharpness is lost.
const SHARP: f64 = 0.88;
const WIDTH: f64 = 0.015;
/// A lens that goes no farther than this from where it stood rests.
const RESTS: f64 = 0.004;
/// The way of a small search to one side, with the way back.
const SMALL: f64 = 0.034;
const EVERYWHERE: [OnAir; 4] = [OnAir::Program, OnAir::Preview, OnAir::No, OnAir::Unknown];

#[derive(Default)]
struct Camera {
    focus: Cell<f64>,
    silent: Cell<bool>,
    moves: Cell<u32>,
    /// So many of the next readings of the position fail.
    failures: Cell<u32>,
}

struct Handle(Rc<Camera>);

impl Lens for Handle {
    fn position(&self) -> Result<f64, String> {
        let failures = self.0.failures.get();
        self.0.failures.set(failures.saturating_sub(1));
        if self.0.silent.get() || failures > 0 {
            return Err("the relay does not answer".to_owned());
        }
        Ok(self.0.focus.get())
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        if self.0.silent.get() {
            return Err("the relay does not answer".to_owned());
        }
        self.0.focus.set(focus);
        self.0.moves.set(self.0.moves.get() + 1);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    Face,
    Back,
    Nobody,
}

/// The detector looks this often.
const DETECTION_MS: u64 = 260;

const WHITE: Look = [0.1, 0.1, 0.0, 0.0, 0.1, 0.3, 0.4, 0.0];
const DARK: Look = [0.6, 0.3, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0];

#[derive(Clone, Copy)]
struct Person {
    /// Where the face is at 150 mm.
    x: f64,
    y: f64,
    clothes: Look,
    /// Where they are sharp, apart from what their distance does.
    best: f64,
    /// How big the face really is, and how much of it the detector sees.
    size: f64,
    looks: f64,
    detail: f64,
    seen: Seen,
    /// Somebody stands in front of the body, and only the head may be seen.
    covered: bool,
    /// This part of the looks misses the face, and how wide the body looks (sideways less).
    missed: f64,
    wide: f64,
    /// How much of the face shows who it is: 1 from the front, 0.4 in profile.
    shows: f64,
    /// How much they resemble the first person: 0.5 is a brother or sister.
    kin: f64,
}

impl Person {
    /// A nearer person is sharp at a lower position (measured on cam5).
    fn sharp_at(&self) -> f64 {
        self.best - 0.095 * (self.size - 1.0) / (1.0 + 0.73 * (self.size - 1.0).max(0.0))
    }

    /// The face, `by` times as big as at 150 mm.
    fn face(&self, by: f64) -> Face {
        let width = 170.0 * self.size * by;
        Face {
            x: 960.0 + (self.x - 960.0) * by,
            y: 540.0 + (self.y - 540.0) * by,
            width,
            height: 1.32 * width,
        }
    }

    fn body(&self, by: f64) -> Face {
        let face = self.face(by);
        let height = 6.9 * face.width;
        Face {
            y: face.y - 0.9 * face.width + height / 2.0,
            width: 4.3 * self.wide * face.width,
            height,
            ..face
        }
    }
}

/// Everything about a person means the wanted one: `scene.size` is the size of their face.
struct Scene {
    engine: Engine<Handle>,
    who: Who,
    detected: u64,
    camera: Rc<Camera>,
    now: u64,
    people: Vec<Person>,
    wanted: usize,
    brightness: f64,
    /// What is measured at the last place when nobody is there.
    background: f64,
    /// The focal length, what it does to the sharp place, and when it moved last.
    mm: f64,
    zoom: Zoom,
    zoomed_at: Option<u64>,
    /// Farther out of focus than this, in widths, nobody is found.
    vanishes: f64,
    past: Vec<f64>,
    chance: u64,
    /// The face that is looked at, whose it is, and when the answer is there.
    looks_at: Option<(u32, Option<Portrait>, u64)>,
}

impl Deref for Scene {
    type Target = Person;

    fn deref(&self) -> &Person {
        &self.people[self.wanted]
    }
}

impl DerefMut for Scene {
    fn deref_mut(&mut self) -> &mut Person {
        &mut self.people[self.wanted]
    }
}

/// What a stretch of time looked like.
#[derive(Debug, Default)]
struct Watched {
    /// How far the lens went from where it stood at the beginning, apart from what the zoom does.
    way: f64,
    /// The longest time with less than half of the sharpness, in milliseconds.
    soft: u64,
    moves: u32,
}

/// Somebody of the usual size with the face to the camera.
fn person(x: f64, clothes: Look) -> Person {
    Person {
        x,
        y: 340.0,
        clothes,
        best: SHARP,
        size: 1.0,
        looks: 1.0,
        detail: 1.0,
        seen: Seen::Face,
        covered: false,
        missed: 0.0,
        wide: 1.0,
        shows: 1.0,
        kin: 0.0,
    }
}

/// The face of a person takes this long to be looked at: 0.31 s on an N100, and the picture.
const LOOK_MS: u64 = 400;

impl Scene {
    fn new(on_air: OnAir) -> Self {
        let mut scene = Self::off(on_air);
        scene.switch(true);
        scene.run(8000);
        assert!(
            scene.away() < 0.4,
            "not sharp at the start: {}",
            scene.away()
        );
        scene
    }

    fn off(on_air: OnAir) -> Self {
        let camera = Rc::new(Camera::default());
        camera.focus.set(SHARP);
        let mut engine = Engine::new(Handle(camera.clone()), Config::default());
        engine.set_on_air(on_air);
        let mut zoom = Zoom::new(lens::Lens::default());
        zoom.read(150.0);
        Self {
            engine,
            who: Who::new(1920, 1080),
            detected: 0,
            camera,
            now: 10_000,
            people: vec![person(960.0, WHITE)],
            wanted: 0,
            brightness: 60.0,
            background: 0.0,
            mm: 150.0,
            zoom,
            zoomed_at: None,
            vanishes: f64::INFINITY,
            past: Vec::new(),
            chance: 7,
            looks_at: None,
        }
    }

    fn focus(&self) -> f64 {
        self.camera.focus.get()
    }

    fn away(&self) -> f64 {
        self.away_from(self, self.focus())
    }

    /// How far from a person this focus is, in widths.
    fn away_from(&self, person: &Person, focus: f64) -> f64 {
        let sharp_at = person.sharp_at() + self.zoom.focus();
        ((focus - sharp_at) / (WIDTH * self.zoom.width())).abs()
    }

    /// Who stands at this face, if anybody.
    fn at(&self, place: &Face) -> Option<usize> {
        let by = self.mm / 150.0;
        let off = |p: &Person| (p.face(by).x - place.x).abs();
        let there = |p: &Person| p.seen != Seen::Nobody && off(p) < 0.6 * p.face(by).width;
        (0..self.people.len())
            .filter(|i| there(&self.people[*i]))
            .min_by(|a, b| off(&self.people[*a]).total_cmp(&off(&self.people[*b])))
    }

    /// Who is measured now.
    fn followed(&self) -> Option<usize> {
        let place = self.who.face(self.now).or(self.who.head(self.now))?;
        self.at(&place)
    }

    /// The HFR button, as the eye takes it.
    fn press(&mut self) {
        self.who.look_everywhere();
        self.detect();
        if self.who.next(self.now) {
            self.engine.another_person();
        } else {
            self.engine.look_again();
        }
    }

    fn switch(&mut self, on: bool) {
        self.engine.set_on(on);
        if on {
            self.who.switched_on(self.now);
        } else {
            self.who.switched_off();
        }
    }

    /// The next number by chance, `0..1`, the same ones in every run.
    fn chance(&mut self) -> f64 {
        self.chance ^= self.chance << 13;
        self.chance ^= self.chance >> 7;
        self.chance ^= self.chance << 17;
        (self.chance >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// What a look at this person's face says: more or less of who they are, and something else
    /// every time. Out of focus and in the dark it says little.
    fn portrait(&mut self, who: usize) -> Portrait {
        let person = self.people[who];
        let away = self.away_from(&person, self.shown());
        let clear = away < 1.0 && person.detail > 0.3 && self.brightness > 35.0;
        // On the recording of 27.12.2026 only clearly blurred faces were unknown.
        let shown = if person.detail > 0.3 && self.brightness > 35.0 {
            (1.6 - 0.6 * away.max(1.0)).max(0.2)
        } else {
            0.25
        };
        let shows = 0.87 * person.shows * shown;
        let mut print: Print = [0.0; 128];
        print[who] = (shows * (1.0 - person.kin * person.kin).sqrt()) as f32;
        print[0] += (shows * person.kin) as f32;
        for value in &mut print[64..] {
            *value = (self.chance() - 0.5) as f32;
        }
        let rest = (1.0 - shows * shows).sqrt() as f32;
        let length = print[64..].iter().map(|v| v * v).sum::<f32>().sqrt();
        print[64..].iter_mut().for_each(|v| *v *= rest / length);
        Portrait {
            print,
            sharp: clear,
            good: clear && person.shows > 0.8,
            turned: clear && (0.7..=0.8).contains(&person.shows),
        }
    }

    /// The recogniser: one face at a time, and the answer comes later.
    fn look_closely(&mut self) {
        if let Some((track, portrait, _)) = self.looks_at.take_if(|l| l.2 <= self.now) {
            self.who.told(self.now, track, portrait);
        }
        if self.looks_at.is_none()
            && let Some((track, face)) = self.who.wants(self.now)
        {
            let portrait = self.at(&face).map(|who| self.portrait(who));
            self.looks_at = Some((track, portrait, self.now + LOOK_MS));
            self.who.asked(track);
        }
    }

    fn detect(&mut self) {
        self.detected = self.now;
        let by = self.mm / 150.0;
        let shown = self.shown();
        let missed: Vec<bool> = (0..self.people.len())
            .map(|i| self.people[i].missed > 0.0 && self.chance() < self.people[i].missed)
            .collect();
        let found = |p: &&Person| self.away_from(p, shown) < self.vanishes;
        let faces: Vec<Face> = self
            .people
            .iter()
            .zip(&missed)
            .filter(|(p, missed)| found(p) && !**missed && p.seen == Seen::Face)
            .map(|(p, _)| {
                let face = p.face(by);
                Face {
                    width: face.width * p.looks,
                    height: face.height * p.looks,
                    ..face
                }
            })
            .collect();
        let people: Vec<(Face, Look)> = self
            .people
            .iter()
            .filter(found)
            .filter(|p| p.seen != Seen::Nobody && !p.covered)
            .map(|p| (p.body(by), p.clothes))
            .collect();
        self.who.zoomed(Some(self.mm));
        let all = || Ok::<_, ()>(people.clone());
        if let Some(face) = self
            .who
            .found(self.now, &faces, (960.0, 540.0), all)
            .unwrap()
        {
            self.who.tie(self.now, &face, &people);
        }
    }

    /// Who is followed in each picture of this time.
    fn follows(&mut self, ms: u64, mut change: impl FnMut(&mut Self, u64)) -> Vec<Option<usize>> {
        let look = |i| {
            change(self, i * 33);
            self.frame();
            self.followed()
        };
        (0..ms / 33).map(look).collect()
    }

    /// The focus that the picture of now was taken with.
    fn shown(&self) -> f64 {
        let past = &self.past;
        past.get(past.len().saturating_sub(3))
            .copied()
            .unwrap_or(self.focus())
    }

    fn zoom_to(&mut self, mm: f64, ms: u64) {
        let (from, frames) = (self.mm, ms / 33);
        for i in 1..=frames {
            self.mm = from + (mm - from) * i as f64 / frames as f64;
            self.zoom.read(self.mm);
            self.zoomed_at = Some(self.now);
            self.frame();
        }
    }

    fn frame(&mut self) {
        self.now += 33;
        self.past.push(self.focus());
        if self.now >= self.detected + DETECTION_MS {
            self.detect();
        }
        self.look_closely();
        let (now, zooming) = (
            self.now,
            self.zoomed_at.is_some_and(|at| self.now < at + 1200),
        );
        // A real face wanders a little, the same in every run.
        let wander = 1.0 + 0.06 * (now as f64 / 700.0).sin();
        let measured = |place: &Face| {
            let sharpness = self.at(place).map_or(0.0, |i| {
                let person = &self.people[i];
                let away = self.away_from(person, self.shown());
                20.0 * person.detail * wander / self.zoom.coarser() / (1.0 + away * away)
            });
            Frame {
                // The noise is taken off, so little is nothing.
                sharpness: if sharpness < 1.5 { 0.0 } else { sharpness },
                brightness: self.brightness,
                size: Some((place.width * place.height).sqrt() / self.mm),
                zoom: Some(self.mm),
                zooming,
            }
        };
        let guess = self.who.guess(now);
        let sight = match (self.who.face(now), self.who.head(now)) {
            (Some(face), _) => Sight::Measured(measured(&face)),
            (_, Some(head)) => Sight::Back(measured(&head)),
            _ if guess.is_some() => Sight::Guess {
                size: guess.map_or(0.0, |f| (f.width * f.height).sqrt()) / self.mm,
                zoom: Some(self.mm),
                zooming,
            },
            _ => Sight::NoFace {
                detail: Some(self.background),
                zoom: Some(self.mm),
                zooming,
            },
        };
        self.engine.on_frame(now, sight);
    }

    /// The lens without what the zoom does.
    fn place(&self) -> f64 {
        self.focus() - self.zoom.focus()
    }

    fn watch(&mut self, ms: u64, mut change: impl FnMut(&mut Self, u64)) -> Watched {
        let (from, moves) = (self.place(), self.camera.moves.get());
        let (mut watched, mut soft) = (Watched::default(), 0);
        for i in 0..ms / 33 {
            change(self, i * 33);
            self.frame();
            watched.way = watched.way.max((self.place() - from).abs());
            soft = if self.away() > 1.0 { soft + 33 } else { 0 };
            watched.soft = watched.soft.max(soft);
        }
        watched.moves = self.camera.moves.get() - moves;
        watched
    }

    fn run(&mut self, ms: u64) -> Watched {
        self.watch(ms, |_, _| {})
    }

    /// The time until the picture is sharp and stays so.
    fn sharp_after(&mut self, ms: u64) -> u64 {
        let mut last = 0;
        for i in 0..ms / 33 {
            self.frame();
            if self.away() > 0.6 {
                last = (i + 1) * 33;
            }
        }
        last
    }

    /// The hand of the operator goes there within half a second.
    fn hand(&mut self, to: f64) {
        let from = self.focus();
        for i in 1..=15 {
            self.camera
                .focus
                .set(from + (to - from) * f64::from(i) / 15.0);
            self.frame();
        }
    }
}

/// 27.12.2026, 10:41 on cam5: for nine seconds the measured place showed nobody.
#[test]
fn a_place_that_shows_nothing_moves_nothing() {
    for on_air in EVERYWHERE {
        for seen in [Seen::Face, Seen::Back] {
            let mut scene = Scene::new(on_air);
            scene.seen = seen;
            scene.detail = 0.0;
            let watched = scene.run(9000);
            assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
            scene.detail = 1.0;
            assert!(scene.sharp_after(5000) < 500, "{on_air:?}");
        }
    }
}

/// 27.12.2026, 10:47 on cam5: switched on on air, the right face, nothing measured anywhere. The
/// lens went over the whole range three times.
#[test]
fn switched_on_one_search_that_finds_nothing_is_the_only_one() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::off(on_air);
        scene.detail = 0.0;
        scene.switch(true);
        let first = scene.run(8000);
        assert!(first.moves < 25, "{on_air:?}: {first:?}");
        let watched = scene.run(60_000);
        assert!(watched.moves <= 1, "{on_air:?}: {watched:?}");
        assert!(
            scene.away() < 0.5,
            "{on_air:?}: it stays where it was, {}",
            scene.away()
        );
    }
}

/// 27.12.2026, 11:24:29 on cam5: the face is back after a gap and shows nothing at first.
#[test]
fn a_face_that_is_back_with_nothing_to_measure_moves_nothing() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        let watched = scene.watch(30_000, |scene, at| {
            let at = at % 6000;
            scene.seen = if at < 3000 { Seen::Face } else { Seen::Nobody };
            scene.detail = if (600..=2600).contains(&at) { 1.0 } else { 0.0 };
        });
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// 27.12.2026, 11:24:37 on cam5: the face goes during a search, and the lens stayed there for 4 s.
#[test]
fn a_face_that_goes_during_a_search_leaves_the_lens_at_the_sharp_place() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        let sharp = scene.focus();
        // Half of the detail is gone for a moment, so it looks beside.
        scene.detail = 0.3;
        let mut left = false;
        for _ in 0..400 {
            scene.frame();
            left |= (scene.focus() - sharp).abs() > 0.7 * WIDTH;
            if left {
                break;
            }
        }
        assert!(left, "{on_air:?}: no search");
        scene.seen = Seen::Nobody;
        scene.run(700);
        let watched = scene.run(10_000);
        assert!(
            (scene.focus() - sharp).abs() < RESTS,
            "{on_air:?}: {}",
            scene.focus()
        );
        assert!(watched.moves == 0, "{on_air:?}: {watched:?}");
    }
}

/// 27.12.2026, 11:26:53 on cam5: one look shows the face much smaller, the next ones do not.
#[test]
fn one_odd_look_at_the_size_leaves_the_picture_sharp() {
    for odd in [0.8, 1.25] {
        let mut scene = Scene::new(OnAir::Program);
        let watched = scene.watch(12_000, |scene, at| {
            scene.looks = if at % 3000 < 250 { odd } else { 1.0 };
        });
        // Four fifths of the sharpness are left at this distance.
        assert!(watched.way < 0.55 * WIDTH, "{odd}: {watched:?}");
    }
}

/// 27.12.2026, 11:41 on cam3: a small face is found now and then, sharp each time, and the place
/// between shows nothing. The lens went over the whole range again and again, in preview.
#[test]
fn a_face_that_comes_and_goes_moves_nothing() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        let watched = scene.watch(90_000, |scene, at| {
            // Seen for one second of eight, and after a minute no more.
            let there = at % 8000 < 1000 && at < 60_000;
            scene.seen = if there { Seen::Face } else { Seen::Nobody };
        });
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

#[test]
fn a_person_who_stands_still_moves_nothing() {
    let mut scene = Scene::new(OnAir::Program);
    let watched = scene.run(60_000);
    assert!(watched.way < RESTS && watched.moves < 6, "{watched:?}");
}

/// 20.12.2026: somebody comes nearer and goes back, within a few seconds.
#[test]
fn a_person_who_walks_stays_sharp() {
    for on_air in EVERYWHERE {
        for seen in [Seen::Face, Seen::Back] {
            let mut scene = Scene::new(on_air);
            scene.seen = seen;
            let watched = scene.watch(40_000, |scene, at| {
                // At most 10 % a second, a quick walk.
                scene.size = 1.0 + 0.25 * (1.0 - (at as f64 / 2500.0).cos());
            });
            assert!(watched.soft < 1200, "{on_air:?}: {watched:?}");
        }
    }
}

/// The picture is soft and can be measured: that is repaired, also on air.
#[test]
fn a_measured_blur_is_repaired_with_a_small_search() {
    for on_air in EVERYWHERE {
        for off in [-1.7, 1.7] {
            let mut scene = Scene::new(on_air);
            scene.best += off * WIDTH;
            let from = scene.focus();
            let after = scene.sharp_after(12_000);
            assert!(after < 6000, "{on_air:?} {off}: {after}");
            assert!((scene.focus() - from).abs() < SMALL, "{on_air:?} {off}");
        }
    }
}

/// Everything is blurred and nobody asked: the lens rests. Asked, it finds the person.
#[test]
fn a_complete_blur_waits_for_the_operator() {
    for on_air in EVERYWHERE {
        for off in [-2.9, 2.9] {
            let mut scene = Scene::new(on_air);
            scene.best += off * WIDTH;
            let watched = scene.run(30_000);
            assert!(watched.way < RESTS, "{on_air:?} {off}: {watched:?}");
            scene.press();
            let after = scene.sharp_after(12_000);
            assert!(after < 5000, "{on_air:?} {off}: {after}");
        }
    }
}

/// 22.12.2026: switched on far out of focus, also so far that no face is found.
#[test]
fn switched_on_far_out_of_focus_it_finds_the_person() {
    for on_air in EVERYWHERE {
        for (off, vanishes) in [
            (-4.0, f64::INFINITY),
            (4.0, f64::INFINITY),
            (4.0, 3.0),
            (-4.0, 3.0),
        ] {
            let mut scene = Scene::off(on_air);
            scene.vanishes = vanishes;
            scene.camera.focus.set(SHARP + off * WIDTH);
            scene.switch(true);
            let after = scene.sharp_after(20_000);
            assert!(after < 9000, "{on_air:?} {off} {vanishes}: {after}");
        }
    }
}

/// Switched on with nobody there: once over the usual places, then the lens rests.
#[test]
fn switched_on_without_anybody_it_looks_around_once_at_most() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::off(on_air);
        scene.seen = Seen::Nobody;
        scene.switch(true);
        scene.run(30_000);
        let watched = scene.run(120_000);
        assert!(watched.moves == 0, "{on_air:?}: {watched:?}");
    }
}

/// The hand of the operator always wins, and a focus they chose stays.
#[test]
fn the_focus_of_the_operator_is_kept() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        let chosen = SHARP + 0.8 * WIDTH;
        scene.hand(chosen);
        let watched = scene.run(15_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// The person can be measured at the focus of the operator, and then turns round: that does not
/// make the focus wrong.
#[test]
fn the_focus_of_the_operator_is_kept_when_nothing_can_be_measured_any_more() {
    for on_air in EVERYWHERE {
        for seen in [Seen::Face, Seen::Back, Seen::Nobody] {
            let mut scene = Scene::new(on_air);
            scene.hand(SHARP + 0.8 * WIDTH);
            scene.run(8000);
            (scene.seen, scene.detail) = (seen, 0.0);
            let watched = scene.run(30_000);
            assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
        }
    }
}

/// The operator zooms: the focus goes along, and what is left is repaired soon after.
#[test]
fn after_a_zoom_the_person_is_sharp() {
    for on_air in EVERYWHERE {
        for mm in [105.0, 200.0, 280.0] {
            let mut scene = Scene::new(on_air);
            scene.zoom_to(mm, 1500);
            let after = scene.sharp_after(12_000);
            assert!(after < 4000, "{on_air:?} {mm}: {after}");
            let watched = scene.run(20_000);
            assert!(watched.way < 1.5 * RESTS, "{on_air:?} {mm}: {watched:?}");
            scene.zoom_to(150.0, 1500);
            assert!(scene.sharp_after(12_000) < 4000, "{on_air:?} {mm} and back");
        }
    }
}

/// 22.12.2026: "so blurred that no face is found, autofocus never comes back". Now it does, with
/// one move and not with a walk over all places.
#[test]
fn a_complete_blur_by_hand_ends_at_the_last_sharp_place() {
    for on_air in EVERYWHERE {
        for vanishes in [f64::INFINITY, 3.0] {
            let mut scene = Scene::new(on_air);
            scene.vanishes = vanishes;
            scene.hand(0.96);
            let moves = scene.camera.moves.get();
            let after = scene.sharp_after(20_000);
            assert!(after < 8000, "{on_air:?} {vanishes}: {after}");
            let moves = scene.camera.moves.get() - moves;
            assert!(moves < 8, "{on_air:?} {vanishes}: {moves} moves");
        }
    }
}

/// HFR with one person: they are looked at again, once.
#[test]
fn asked_again_for_the_same_person_it_ends_sharp() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.press();
        let watched = scene.run(4000);
        assert!(watched.way < 2.0 * SMALL, "{on_air:?}: {watched:?}");
        assert!(scene.away() < 0.5, "{on_air:?}: {}", scene.away());
        let watched = scene.run(20_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// HFR with several people: the next one stands farther away and has less detail.
#[test]
fn another_person_gets_sharp_and_then_the_lens_rests() {
    for on_air in EVERYWHERE {
        for (size, detail) in [(0.8, 0.6), (1.3, 1.2), (1.0, 0.5)] {
            let mut scene = Scene::new(on_air);
            scene.people.push(Person {
                size,
                detail,
                ..person(1500.0, DARK)
            });
            scene.run(1000);
            scene.press();
            scene.wanted = 1;
            let after = scene.sharp_after(10_000);
            assert!(after < 4000, "{on_air:?} {size} {detail}: {after}");
            let watched = scene.run(20_000);
            assert!(
                watched.way < 1.5 * RESTS,
                "{on_air:?} {size} {detail}: {watched:?}"
            );
        }
    }
}

/// 27.12.2026 on cam3: the relay is away for a while, and the face too when it comes back.
#[test]
fn a_break_of_the_relay_starts_no_search() {
    for on_air in EVERYWHERE {
        for silent in [2000, 15_000, 90_000] {
            for seen in [Seen::Face, Seen::Nobody] {
                let mut scene = Scene::new(on_air);
                scene.camera.silent.set(true);
                scene.run(silent);
                scene.camera.silent.set(false);
                scene.seen = seen;
                let watched = scene.run(30_000);
                assert!(
                    watched.way < 1.5 * RESTS,
                    "{on_air:?} {silent}: {watched:?}"
                );
            }
        }
    }
}

/// A dark spell: the lens goes on with the size, and nothing is searched.
#[test]
fn in_the_dark_nothing_is_searched() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        (scene.brightness, scene.detail) = (15.0, 0.2);
        let watched = scene.run(20_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// 27.12.2026 under the moving lights: the detail goes to nothing and comes back all the time.
#[test]
fn a_light_that_comes_and_goes_moves_little() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        let watched = scene.watch(60_000, |scene, at| {
            scene.detail = if at % 1700 < 700 { 0.0 } else { 1.0 };
        });
        assert!(watched.way < 1.5 * RESTS, "{on_air:?}: {watched:?}");
    }
}

// ---- What the review of 27.12.2026 found (#1).

/// Zoomed while nothing can be measured: the focus goes along, and nothing is searched.
#[test]
fn a_zoom_while_nothing_can_be_measured_starts_no_search() {
    for on_air in EVERYWHERE {
        for mm in [120.0, 156.0, 200.0] {
            let mut scene = Scene::new(on_air);
            scene.detail = 0.0;
            scene.run(5000);
            scene.zoom_to(mm, 1000);
            // The zoom has play, so the way counts from here.
            let watched = scene.run(20_000);
            assert!(watched.way < RESTS, "{on_air:?} {mm}: {watched:?}");
        }
    }
}

/// Turned away in the middle of a zoom: the zoom is not the wish for a search.
#[test]
fn turned_away_while_zooming_nothing_is_searched() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.zoom_to(170.0, 500);
        scene.detail = 0.0;
        scene.zoom_to(190.0, 500);
        let watched = scene.run(20_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// Switched on with the person turned away and sharp for minutes: that has used the permission.
#[test]
fn the_permission_ends_when_the_person_is_seen_sharp() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.press();
        scene.seen = Seen::Back;
        scene.run(60_000);
        scene.detail = 0.0;
        let watched = scene.run(30_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
        scene.seen = Seen::Nobody;
        let watched = scene.run(30_000);
        assert!(watched.way < RESTS, "{on_air:?}, gone: {watched:?}");
    }
}

/// HFR with nobody there, and a minute later somebody comes who shows nothing.
#[test]
fn the_permission_ends_after_a_while() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.seen = Seen::Nobody;
        scene.run(5000);
        scene.press();
        scene.run(60_000);
        (scene.seen, scene.detail) = (Seen::Face, 0.0);
        let watched = scene.run(30_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// The same after a break of the relay.
#[test]
fn the_permission_ends_with_a_break_of_the_relay() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.seen = Seen::Nobody;
        scene.run(5000);
        scene.press();
        scene.run(1000);
        scene.camera.silent.set(true);
        scene.run(5000);
        scene.camera.silent.set(false);
        (scene.seen, scene.detail) = (Seen::Face, 0.0);
        let watched = scene.run(30_000);
        assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
    }
}

/// The face goes during a whole search, and what is behind is full of detail.
#[test]
fn a_whole_search_that_breaks_ends_where_it_began_whoever_sees_it() {
    for on_air in EVERYWHERE {
        for seen in [Seen::Nobody, Seen::Back] {
            let mut scene = Scene::new(on_air);
            let sharp = scene.focus();
            scene.detail = 0.0;
            scene.press();
            let mut left = false;
            for _ in 0..400 {
                scene.frame();
                left |= (scene.focus() - sharp).abs() > 1.5 * WIDTH;
                if left {
                    break;
                }
            }
            assert!(left, "{on_air:?}: no search");
            (scene.seen, scene.background) = (seen, 18.0);
            scene.run(3000);
            let off = (scene.focus() - sharp).abs();
            assert!(off < RESTS, "{on_air:?} {seen:?}: {off}");
            let watched = scene.run(120_000);
            assert!(watched.moves == 0, "{on_air:?} {seen:?}: {watched:?}");
            // The cut shows no jump.
            scene.engine.set_on_air(OnAir::Program);
            let watched = scene.run(3000);
            assert!(watched.moves == 0, "{on_air:?} {seen:?}, cut: {watched:?}");
        }
    }
}

/// A dim face that can be measured, just: one small search, and then the lens rests.
#[test]
fn a_dim_face_is_searched_once_and_then_the_lens_rests() {
    for on_air in EVERYWHERE {
        for detail in [0.25, 0.22, 0.2, 0.18, 0.15, 0.13] {
            let mut scene = Scene::new(on_air);
            scene.detail = detail;
            let first = scene.run(8000);
            assert!(first.way < SMALL, "{on_air:?} {detail}: {first:?}");
            assert!(first.moves < 12, "{on_air:?} {detail}: {first:?}");
            let watched = scene.run(180_000);
            assert!(watched.moves <= 1, "{on_air:?} {detail}: {watched:?}");
            assert!(scene.away() < 0.5, "{on_air:?} {detail}: {}", scene.away());
        }
    }
}

/// The light returns after a dim spell, and the person has moved in it.
#[test]
fn when_the_light_returns_the_person_gets_sharp_again() {
    for on_air in EVERYWHERE {
        for detail in [0.0, 0.15, 0.25] {
            for off in [-1.2, 0.0, 1.2] {
                let mut scene = Scene::new(on_air);
                scene.detail = detail;
                scene.run(30_000);
                scene.best += off * WIDTH;
                scene.detail = 1.0;
                // A small search may still look beside it after that.
                scene.run(6000);
                let watched = scene.run(12_000);
                assert!(watched.soft < 400, "{on_air:?} {detail} {off}: {watched:?}");
                assert!(
                    scene.away() < 0.6,
                    "{on_air:?} {detail} {off}: {}",
                    scene.away()
                );
            }
        }
    }
}

/// The light goes for a moment in every part of a small search.
#[test]
fn a_blink_of_the_light_during_a_search_leaves_no_soft_focus() {
    for on_air in EVERYWHERE {
        for (detail, off) in [(0.5, 0.0), (0.55, 0.0), (1.0, 1.4), (1.0, -1.4)] {
            for blink in [100, 200, 400, 1500] {
                for lead in 0..20 {
                    let mut scene = Scene::new(on_air);
                    scene.detail = detail;
                    scene.best += off * WIDTH;
                    let searching = |scene: &Scene| {
                        scene.engine.report().activity == af_api::Activity::Searching
                    };
                    let mut waited = 0;
                    while !searching(&scene) && waited < 1000 {
                        scene.frame();
                        waited += 1;
                    }
                    scene.run(33 * lead);
                    scene.detail = 0.0;
                    scene.run(blink);
                    scene.detail = detail;
                    scene.run(25_000);
                    // Not in the middle of one more look.
                    for _ in 0..60 {
                        if searching(&scene) {
                            scene.frame();
                        }
                    }
                    let case = format!("{on_air:?} {detail} {off} out {blink} after {lead}");
                    assert!(scene.away() < 0.58, "{case}: {:.2}", scene.away());
                }
            }
        }
    }
}

/// HFR after the operator has turned the focus: the last word is HFR, at any moment.
#[test]
fn hfr_after_focusing_by_hand_finds_the_person() {
    for on_air in EVERYWHERE {
        for vanishes in [f64::INFINITY, 3.0] {
            for wait in [0, 300, 700, 1000, 1400, 3000, 10_000] {
                let mut scene = Scene::new(on_air);
                scene.vanishes = vanishes;
                scene.hand(0.94);
                scene.run(wait);
                scene.press();
                let after = scene.sharp_after(25_000);
                assert!(after < 13_000, "{on_air:?} {vanishes} {wait}: {after}");
            }
        }
    }
}

/// HFR while the relay does not answer counts when it is back.
#[test]
fn hfr_during_a_break_of_the_relay_is_not_lost() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.camera.silent.set(true);
        scene.run(4000);
        // As far as a face of the same size can be sharp.
        scene.best += 2.9 * WIDTH;
        scene.press();
        scene.run(1000);
        scene.camera.silent.set(false);
        let after = scene.sharp_after(12_000);
        assert!(after < 8000, "{on_air:?}: {after}");
    }
}

/// One reading of the position that fails is not the end of what the operator chose.
#[test]
fn one_failed_reading_does_not_cost_the_focus_of_the_operator() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::new(on_air);
        scene.hand(SHARP + 0.8 * WIDTH);
        scene.run(5000);
        for _ in 0..5 {
            scene.camera.failures.set(1);
            let watched = scene.run(6000);
            assert!(watched.way < RESTS, "{on_air:?}: {watched:?}");
        }
    }
}

/// The preacher and two who listen, one near and one far away.
fn among_others(on_air: OnAir) -> Scene {
    let mut scene = Scene::new(on_air);
    scene.people.push(Person {
        best: SHARP - 0.05,
        ..person(1500.0, DARK)
    });
    scene.people.push(Person {
        size: 0.7,
        ..person(100.0, DARK)
    });
    scene.run(2000);
    assert_eq!(scene.followed(), Some(0));
    scene
}

/// 27.12.2026 on cam5: "it focuses on the people who stand there all the time". The preacher walks
/// turned away, and the others are missed now and then.
#[test]
fn a_turned_preacher_is_followed_although_others_are_missed() {
    for on_air in EVERYWHERE {
        for missed in [1, 2] {
            let mut scene = among_others(on_air);
            scene.seen = Seen::Back;
            let mut lost = 0;
            let watched = scene.watch(20_000, |scene, at| {
                scene.x = 960.0 - 250.0 * (at as f64 / 3000.0).sin().abs();
                // The far one is missed for good, the near one for a moment.
                let gone = if missed == 2 { true } else { at % 4000 < 300 };
                let far = if gone { Seen::Nobody } else { Seen::Face };
                scene.people[2].seen = far;
                match scene.followed() {
                    Some(0) => {}
                    None => lost += 33,
                    other => panic!("{on_air:?} {missed}: follows {other:?} at {at}"),
                }
            });
            assert!(lost < 1500, "{on_air:?} {missed}: lost for {lost} ms");
            assert!(watched.way < RESTS, "{on_air:?} {missed}: {watched:?}");
        }
    }
}

/// The preacher is gone, and somebody who stood beside looks at the camera again later.
#[test]
fn a_neighbour_is_never_taken_for_the_preacher() {
    for on_air in EVERYWHERE {
        for away in [500, 1000, 1500, 2000, 4000, 20_000] {
            for turned in [0, 1000] {
                let mut scene = among_others(on_air);
                scene.seen = Seen::Back;
                scene.people[1].seen = Seen::Back;
                scene.run(turned);
                scene.seen = Seen::Nobody;
                scene.run(away);
                scene.people[1].seen = Seen::Face;
                let watched = scene.watch(30_000, |scene, at| {
                    let who = scene.followed();
                    assert!(who.is_none(), "{on_air:?} {away} {turned}: {who:?} at {at}");
                });
                assert!(watched.way < RESTS, "{on_air:?} {away}: {watched:?}");
            }
        }
    }
}

/// 27.12.2026, 12:21:17 on cam3: after 3 s without the speaker, somebody in the front row was
/// taken, more than twice as big. The speaker was soft then.
#[test]
fn nobody_else_is_taken_when_the_speaker_is_lost() {
    let front = Person {
        size: 2.6,
        ..person(1000.0, DARK)
    };
    let alike = person(1500.0, DARK);
    for on_air in EVERYWHERE {
        for other in [front, alike] {
            for away in [2000, 10_000, 120_000] {
                let mut scene = Scene::new(on_air);
                scene.seen = Seen::Nobody;
                scene.run(700);
                scene.people.push(other);
                let watched = scene.watch(away, |scene, at| {
                    let who = scene.followed();
                    assert!(who != Some(1), "{on_air:?} {away}: taken at {at}");
                });
                assert!(watched.way < RESTS, "{on_air:?} {away}: {watched:?}");
                // They are back near the same place, however long it took.
                scene.seen = Seen::Face;
                scene.x += 60.0;
                let after = scene.sharp_after(5000);
                assert_eq!(scene.followed(), Some(0), "{on_air:?} {away}");
                assert!(after < 1000, "{on_air:?} {away}: {after}");
            }
        }
    }
}

/// Only the operator goes over to somebody else: with HFR, or off and on.
#[test]
fn the_operator_takes_somebody_else_when_the_speaker_has_left() {
    for on_air in EVERYWHERE {
        for by_button in [true, false] {
            let mut scene = Scene::new(on_air);
            scene.people.push(Person {
                size: 1.4,
                ..person(1500.0, DARK)
            });
            scene.seen = Seen::Nobody;
            scene.run(20_000);
            assert_eq!(scene.followed(), None, "{on_air:?}");
            if by_button {
                scene.press();
            } else {
                scene.switch(false);
                scene.run(1000);
                scene.switch(true);
            }
            scene.wanted = 1;
            let after = scene.sharp_after(12_000);
            assert_eq!(scene.followed(), Some(1), "{on_air:?} {by_button}");
            assert!(after < 5000, "{on_air:?} {by_button}: {after}");
        }
    }
}

/// The speaker is away while the operator zooms: the size and the place go with the zoom.
#[test]
fn after_a_zoom_the_returning_person_is_known() {
    for on_air in EVERYWHERE {
        for (mm, x) in [
            (110.0, 960.0),
            (110.0, 1200.0),
            (210.0, 960.0),
            (210.0, 1150.0),
        ] {
            let mut scene = Scene::new(on_air);
            scene.watch(2000, |scene, at| {
                scene.x = 960.0 + (x - 960.0) * at as f64 / 1980.0
            });
            scene.run(1000);
            scene.seen = Seen::Nobody;
            scene.run(3000);
            scene.zoom_to(mm, 1500);
            scene.run(10_000);
            scene.seen = Seen::Face;
            let after = scene.sharp_after(6000);
            assert_eq!(scene.followed(), Some(0), "{on_air:?} {mm} {x}");
            assert!(after < 3000, "{on_air:?} {mm} {x}: {after}");
        }
    }
}

/// 27.12.2026 on cam5, 12:34:54 to 12:35:18, from the log: seconds, place and size of the faces. The
/// speaker (`true`) leaves the picture, somebody walks to the camera, and the speaker is back.
const CAM5: [(f64, bool, [f64; 4]); 20] = [
    (0.0, true, [566.0, 169.0, 173.0, 231.0]),
    (1.0, true, [701.0, 150.0, 157.0, 209.0]),
    (2.1, true, [1005.0, 118.0, 159.0, 207.0]),
    (5.2, false, [738.0, 355.0, 191.0, 246.0]),
    (6.3, false, [1091.0, 325.0, 195.0, 261.0]),
    (7.3, false, [1414.0, 380.0, 200.0, 267.0]),
    (8.3, false, [1221.0, 381.0, 247.0, 329.0]),
    (9.3, false, [849.0, 418.0, 292.0, 378.0]),
    (10.4, false, [1054.0, 588.0, 366.0, 480.0]),
    (11.4, false, [1080.0, 406.0, 164.0, 210.0]),
    (12.5, false, [448.0, 321.0, 149.0, 199.0]),
    (17.3, true, [630.0, 138.0, 159.0, 220.0]),
    (18.4, true, [632.0, 119.0, 147.0, 214.0]),
    (19.4, true, [835.0, 200.0, 199.0, 259.0]),
    (20.4, true, [942.0, 177.0, 196.0, 267.0]),
    (21.5, true, [1013.0, 157.0, 198.0, 263.0]),
    (22.5, true, [852.0, 160.0, 200.0, 261.0]),
    (23.5, true, [791.0, 165.0, 193.0, 250.0]),
    (24.6, true, [748.0, 163.0, 190.0, 257.0]),
    (25.6, true, [898.0, 150.0, 199.0, 265.0]),
];

/// Marked by the owner: "somebody walked towards the camera and autofocus went over to them".
#[test]
fn on_cam5_the_one_who_walks_to_the_camera_is_not_taken_and_the_speaker_is_again() {
    let mut who = Who::new(1920, 1080);
    let (mut back_after, mut steps, mut looked) = (None, 0, None);
    for now in (0..25_600).step_by(260) {
        let at = now as f64 / 1000.0;
        let next = CAM5.iter().position(|s| s.0 > at).unwrap();
        let (from, to) = (CAM5[next - 1], CAM5[next]);
        // Between two samples of the same person they are on the way, else nobody is there.
        let share = (at - from.0) / (to.0 - from.0);
        let face = |[x, y, width, height]: [f64; 4]| Face {
            x,
            y,
            width,
            height,
        };
        let shown = if from.1 == to.1 && to.0 - from.0 < 2.0 {
            let on = |i: usize| from.2[i] + share * (to.2[i] - from.2[i]);
            vec![face([on(0), on(1), on(2), on(3)])]
        } else {
            Vec::new()
        };
        let nobody = || Ok::<_, ()>(Vec::new());
        who.found(now, &shown, (960.0, 540.0), nobody).unwrap();
        // The look at a face takes longer than one detection.
        if let Some((track, speaker)) = looked.take() {
            let mut print: Print = [0.0; 128];
            print[usize::from(speaker)] = 1.0;
            who.told(
                now,
                track,
                Some(Portrait {
                    print,
                    sharp: true,
                    good: true,
                    turned: false,
                }),
            );
        }
        looked = who.wants(now).map(|(track, _)| (track, from.1));
        let taken = who.faces(now).1.is_some();
        if from.1 && at > 17.0 {
            if taken {
                back_after.get_or_insert(at - 17.3);
            }
        } else if at > 2.1 {
            assert!(!taken, "somebody else is taken at {at}: {shown:?}");
            steps += 1;
        }
    }
    assert!(steps > 40, "{steps}");
    assert!(back_after.is_some_and(|s| s < 1.5), "{back_after:?}");
}

/// Slower, at the height of the speaker and in the same clothes, nobody can tell them apart at first.
/// When they have grown, it was somebody else.
#[test]
fn whoever_grows_after_they_were_taken_for_the_lost_speaker_is_let_go() {
    for on_air in EVERYWHERE {
        for faces_only in [false, true] {
            let mut scene = Scene::new(on_air);
            scene.seen = Seen::Nobody;
            scene.run(3000);
            scene.people.push(Person {
                size: 1.1,
                ..person(1050.0, scene.clothes)
            });
            scene.watch(8000, |scene, at| {
                scene.people[1].size = 1.1 * 1.06_f64.powf(at as f64 / 1000.0);
                let turns = !faces_only && at > 6000;
                scene.people[1].seen = if turns { Seen::Back } else { Seen::Face };
            });
            assert_eq!(scene.followed(), None, "{on_air:?} {faces_only}");
            scene.people.truncate(1);
            scene.seen = Seen::Face;
            let after = scene.sharp_after(8000);
            assert_eq!(scene.followed(), Some(0), "{on_air:?} {faces_only}");
            assert!(after < 2000, "{on_air:?} {faces_only}: {after}");
        }
    }
}

/// The same with bodies: the stranger has other clothes or the same, and grows from about the size
/// of the speaker. They come at another height in the picture, or at the same one.
#[test]
fn somebody_who_walks_to_the_camera_is_not_followed_for_the_lost_speaker() {
    for on_air in EVERYWHERE {
        for (clothes, lower) in [(WHITE, 170.0), (DARK, 170.0), (DARK, 0.0)] {
            let mut scene = Scene::new(on_air);
            scene.seen = Seen::Nobody;
            scene.run(3000);
            scene.people.push(Person {
                y: scene.y + lower,
                size: 1.15,
                ..person(1050.0, clothes)
            });
            let watched = scene.watch(6000, |scene, at| {
                scene.people[1].size = 1.15 * 1.17_f64.powf(at as f64 / 1000.0);
                let who = scene.followed();
                assert!(who.is_none(), "{on_air:?} {lower}: {who:?} at {at}");
            });
            assert!(watched.way < RESTS, "{on_air:?} {lower}: {watched:?}");
            scene.people.truncate(1);
            // The camera has turned meanwhile.
            (scene.seen, scene.x) = (Seen::Face, 960.0 - 300.0);
            let after = scene.sharp_after(6000);
            assert_eq!(scene.followed(), Some(0), "{on_air:?} {lower}");
            assert!(after < 2000, "{on_air:?} {lower}: {after}");
        }
    }
}

/// A dim spell in which nothing was wrong with the focus: the light returns and the lens stays.
#[test]
fn when_the_light_returns_a_sharp_place_is_not_left() {
    for on_air in EVERYWHERE {
        for detail in [0.13, 0.2, 0.4, 0.5, 0.55, 0.6] {
            for steps in [1, 60] {
                let mut scene = Scene::new(on_air);
                scene.detail = detail;
                scene.run(50_000);
                let before = scene.away();
                for i in 1..=steps {
                    scene.detail = detail + (1.0 - detail) * f64::from(i) / f64::from(steps);
                    scene.run(33);
                }
                let watched = scene.run(20_000);
                let case = format!("{on_air:?} {detail} in {steps}");
                assert!(
                    watched.way < RESTS,
                    "{case}, before {before:.2}: {watched:?}"
                );
            }
        }
    }
}

/// The light goes up and down while somebody stands still. The focus changes only when the person
/// moves, so a few tries are enough. Second review of 27.12.2026: 20 to 93 moves a minute.
#[test]
fn a_light_that_changes_slowly_moves_little() {
    for on_air in EVERYWHERE {
        for depth in [0.5, 0.7, 0.9] {
            for period in [1500.0, 4000.0, 8000.0, 15_000.0] {
                let mut scene = Scene::new(on_air);
                let watched = scene.watch(120_000, |scene, at| {
                    let turn = at as f64 / period * std::f64::consts::TAU;
                    scene.detail = 1.0 - depth * (0.5 - 0.5 * turn.cos());
                });
                let case = format!("{on_air:?} {depth} every {period}: {watched:?}");
                assert!(watched.moves <= 50, "{case}");
                assert!(watched.soft < 3000, "{case}");
            }
        }
    }
}

/// The same with the size as noisy as on cam5 (5 %, now and then 15 %): the noise is no walking.
#[test]
fn a_light_that_changes_slowly_moves_little_with_a_noisy_size() {
    for on_air in EVERYWHERE {
        for period in [4000.0, 8000.0] {
            let mut moves = 0;
            for seed in 1..=3_u64 {
                let mut scene = Scene::new(on_air);
                let (mut random, mut detected) = (seed * 7919, 0);
                let mut next = || {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    (random % 1_000_000) as f64 / 1e6
                };
                let watched = scene.watch(120_000, |scene, at| {
                    if scene.detected != detected {
                        detected = scene.detected;
                        let most = if next() < 0.1 { 0.15 } else { 0.05 };
                        scene.looks = 1.0 + (2.0 * next() - 1.0) * most;
                    }
                    let turn = at as f64 / period * std::f64::consts::TAU;
                    scene.detail = 1.0 - 0.7 * (0.5 - 0.5 * turn.cos());
                });
                moves += watched.moves;
            }
            let a_minute = moves / 6;
            assert!(a_minute < 40, "{on_air:?} every {period}: {a_minute}");
        }
    }
}

/// The other side of it: what the light did is forgotten when the picture was sharp for a while.
#[test]
fn a_blur_after_changing_light_is_still_repaired() {
    for on_air in EVERYWHERE {
        for off in [-1.6, 1.6] {
            let mut scene = Scene::new(on_air);
            scene.watch(60_000, |scene, at| {
                let turn = at as f64 / 8000.0 * std::f64::consts::TAU;
                scene.detail = 1.0 - 0.7 * (0.5 - 0.5 * turn.cos());
            });
            scene.detail = 1.0;
            scene.run(25_000);
            scene.best += off * WIDTH;
            let after = scene.sharp_after(20_000);
            assert!(after < 10_000, "{on_air:?} {off}: {after}");
        }
    }
}

/// Switched on, and at once the relay is away for a moment: the operator still wants the person
/// sharp. Second review of 27.12.2026: equally blurred a minute later.
#[test]
fn a_short_break_right_after_switching_on_does_not_lose_the_search() {
    for on_air in EVERYWHERE {
        for off in [-3.3, 3.0, 3.3, 4.0] {
            for cut in [100, 400, 700, 1000, 1300, 1600] {
                let mut scene = Scene::off(on_air);
                scene.camera.focus.set(SHARP + off * WIDTH);
                scene.switch(true);
                scene.run(cut);
                scene.camera.silent.set(true);
                scene.run(1500);
                scene.camera.silent.set(false);
                let after = scene.sharp_after(20_000);
                assert!(after < 12_000, "{on_air:?} {off} {cut}: {after}");
            }
        }
    }
}

/// How long somebody else was followed, in milliseconds: the longest time.
fn wrong(followed: &[Option<usize>]) -> u64 {
    let (mut longest, mut now) = (0, 0);
    for who in followed {
        now = if who.is_some_and(|who| who != 0) {
            now + 33
        } else {
            0
        };
        longest = longest.max(now);
    }
    longest
}

/// The part of the pictures in which the first person was followed.
fn held(followed: &[Option<usize>]) -> f64 {
    followed.iter().filter(|who| **who == Some(0)).count() as f64 / followed.len() as f64
}

/// Second review of 27.12.2026: two people stand beside each other, and faces are missed as on cam5.
/// By place and size alone the other one was taken in 20 of 20 runs.
#[test]
fn side_by_side_nobody_is_mistaken() {
    for apart in [1.2, 1.45, 1.8, 2.5] {
        for missed in [0.1, 0.2, 0.3, 0.5] {
            for clothes in [WHITE, DARK] {
                let mut scene = Scene::new(OnAir::Program);
                let mut other = person(960.0 + apart * 170.0, clothes);
                (other.size, other.missed) = (1.1, missed);
                scene.people.push(other);
                scene.missed = missed;
                let followed = scene.follows(120_000, |_, _| {});
                let case = format!("{apart} apart, {missed} missed");
                assert_eq!(wrong(&followed), 0, "{case}");
                // Missed several times in a row, they have to be looked at again.
                let least = if missed < 0.5 { 0.9 } else { 0.7 };
                assert!(held(&followed) > least, "{case}: {}", held(&followed));
            }
        }
    }
}

/// Somebody walks past at the same height, in front of the speaker or behind.
#[test]
fn whoever_walks_past_is_not_followed() {
    for on_air in [OnAir::Program, OnAir::Preview] {
        for size in [0.8, 1.0, 1.3] {
            for speed in [150.0, 300.0, 600.0] {
                for missed in [0.0, 0.3] {
                    let mut scene = Scene::new(on_air);
                    let mut other = person(-200.0, WHITE);
                    (other.size, other.missed) = (size, missed);
                    scene.people.push(other);
                    scene.missed = missed;
                    let ms = (2300.0 / speed * 1000.0) as u64;
                    let mut followed = scene.follows(ms, |scene, at| {
                        scene.people[1].x = -200.0 + speed * at as f64 / 1000.0;
                        // The nearer one hides the other.
                        let near = (scene.people[1].x - 960.0).abs() < 110.0;
                        let hidden = usize::from(size <= 1.0);
                        for (i, person) in scene.people.iter_mut().enumerate() {
                            let gone = near && i == hidden;
                            person.seen = if gone { Seen::Nobody } else { Seen::Face };
                        }
                    });
                    let case = format!("{on_air:?} {size} {speed} {missed}");
                    let after = scene.follows(8000, |_, _| {});
                    followed.extend(&after);
                    assert!(wrong(&followed) <= 700, "{case}: {}", wrong(&followed));
                    assert!(held(&after[90..]) > 0.95, "{case}: {}", held(&after[90..]));
                    assert!(scene.away() < 0.6, "{case}: {}", scene.away());
                }
            }
        }
    }
}

/// The speaker is away for a while and comes back somewhere else: it is them, wherever that is.
#[test]
fn the_speaker_is_known_again_anywhere() {
    for (x, y, size) in [
        (960.0, 340.0, 1.0),
        (1640.0, 340.0, 1.0),
        (300.0, 480.0, 1.0),
        (1100.0, 300.0, 1.25),
        (900.0, 380.0, 0.8),
    ] {
        for (away, missed) in [(3000, 0.0), (8000, 0.3), (60_000, 0.5)] {
            let mut scene = Scene::new(OnAir::Program);
            scene.people.push(person(1300.0, WHITE));
            scene.run(3000);
            scene.seen = Seen::Nobody;
            let followed = scene.follows(away, |_, _| {});
            assert_eq!(wrong(&followed), 0, "{x} {y} {size} {away}");
            (scene.x, scene.y, scene.size, scene.missed) = (x, y, size, missed);
            scene.seen = Seen::Face;
            scene.people[1].x = 100.0;
            let followed = scene.follows(12_000, |_, _| {});
            let first = followed.iter().position(|who| *who == Some(0));
            let case = format!("{x} {y} {size} {away} {missed}: {first:?}");
            assert!(first.is_some_and(|i| i * 33 < 3500), "{case}");
            assert_eq!(wrong(&followed), 0, "{case}");
        }
    }
}

/// Back so much nearer that they are completely blurred, nobody can know them. The lens rests, and HFR
/// makes them sharp.
#[test]
fn too_blurred_to_be_known_the_speaker_waits_for_hfr() {
    let mut scene = Scene::new(OnAir::Program);
    scene.seen = Seen::Nobody;
    scene.run(6000);
    (scene.seen, scene.size) = (Seen::Face, 1.8);
    let watched = scene.run(10_000);
    assert!(watched.way < RESTS, "{watched:?}");
    scene.press();
    assert!(scene.sharp_after(10_000) < 6000, "{}", scene.away());
    assert_eq!(scene.followed(), Some(0));
}

/// 27.12.2026, 10:37 on cam5, replayed: in the first seconds the speaker walked and never looked quite
/// at the camera. Nothing was remembered, so after the first gap nobody was followed any more.
#[test]
fn whoever_never_looked_quite_at_the_camera_is_known_again_too() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::off(on_air);
        scene.shows = 0.75;
        scene.switch(true);
        scene.run(4000);
        scene.seen = Seen::Nobody;
        scene.run(3000);
        (scene.seen, scene.x) = (Seen::Face, 1400.0);
        scene.people.push(person(960.0, DARK));
        let followed = scene.follows(6000, |_, _| {});
        assert!(held(&followed[90..]) > 0.95, "{on_air:?}");
        assert_eq!(wrong(&followed), 0, "{on_air:?}");
    }
}

/// Second review: lost for a moment, taken again and then nearer, they were let go for good.
#[test]
fn the_speaker_may_come_nearer_after_a_gap() {
    let mut scene = Scene::new(OnAir::Program);
    scene.seen = Seen::Nobody;
    scene.run(3000);
    scene.seen = Seen::Face;
    scene.run(1500);
    let followed = scene.follows(15_000, |scene, at| {
        scene.size = 1.0 + 0.05 * at as f64 / 1000.0;
    });
    assert!(held(&followed) > 0.95, "{}", held(&followed));
    assert!(scene.away() < 0.6, "{}", scene.away());
}

/// Second review: sideways for a while, then away for 2 s, and never taken again.
#[test]
fn after_standing_sideways_the_speaker_is_known_again() {
    for wide in [0.6, 0.8] {
        let mut scene = Scene::new(OnAir::Program);
        (scene.seen, scene.wide) = (Seen::Back, wide);
        scene.run(6000);
        scene.seen = Seen::Nobody;
        scene.run(2000);
        (scene.seen, scene.wide) = (Seen::Face, 1.0);
        // When they left in the middle of a search, the lens is back at the sharp place only 4 s
        // after that, and a blurred face is not known before.
        let followed = scene.follows(8000, |_, _| {});
        assert!(held(&followed[120..]) > 0.95, "{wide}");
        assert!(scene.away() < 0.6, "{wide}: {}", scene.away());
    }
}

/// In profile nobody can be known. While it goes on without a gap it is the same person, also with
/// somebody beside them; after a gap the lens rests until they look at the camera.
#[test]
fn in_profile_the_speaker_is_held_and_nobody_is_guessed() {
    let mut scene = Scene::new(OnAir::Program);
    scene.people.push(person(1400.0, WHITE));
    scene.shows = 0.4;
    let followed = scene.follows(30_000, |_, _| {});
    assert!(held(&followed) > 0.95, "{}", held(&followed));
    assert_eq!(wrong(&followed), 0);
    scene.seen = Seen::Nobody;
    scene.run(4000);
    (scene.seen, scene.x) = (Seen::Face, 700.0);
    let watched = scene.run(5000);
    assert!(watched.way < RESTS, "{watched:?}");
    assert_eq!(scene.followed(), None);
    scene.shows = 1.0;
    let followed = scene.follows(3000, |_, _| {});
    assert_eq!(followed.last(), Some(&Some(0)));
}

/// Somebody who resembles the speaker, but not enough: unknown is not the speaker.
#[test]
fn somebody_alike_is_not_taken_for_the_speaker() {
    let mut scene = Scene::new(OnAir::Program);
    scene.seen = Seen::Nobody;
    scene.run(3000);
    let mut sister = person(1000.0, WHITE);
    sister.kin = 0.45;
    scene.people.push(sister);
    let followed = scene.follows(60_000, |_, _| {});
    assert_eq!(wrong(&followed), 0);
    (scene.seen, scene.x) = (Seen::Face, 500.0);
    let followed = scene.follows(4000, |_, _| {});
    assert_eq!(followed.last(), Some(&Some(0)));
}

/// In the dark nobody can be known: the held one stays held, and nobody new is taken.
#[test]
fn in_the_dark_the_held_one_stays_and_nobody_new_is_taken() {
    let mut scene = Scene::new(OnAir::Program);
    scene.people.push(person(1400.0, WHITE));
    scene.brightness = 25.0;
    let followed = scene.follows(20_000, |_, _| {});
    assert!(held(&followed) > 0.95 && wrong(&followed) == 0);
    scene.seen = Seen::Nobody;
    let followed = scene.follows(10_000, |scene, at| {
        scene.people[1].x = 1400.0 - 440.0 * (at as f64 / 5000.0).min(1.0);
    });
    assert_eq!(wrong(&followed), 0);
}

/// Second review: a break in the pictures chose a new person. Somebody else is in the middle after it.
#[test]
fn after_a_break_of_the_pictures_it_is_the_same_person() {
    for ms in [2500, 20_000] {
        let mut scene = Scene::new(OnAir::Program);
        scene.now += ms;
        scene.x = 500.0;
        scene.people.push(person(960.0, WHITE));
        let followed = scene.follows(4000, |_, _| {});
        assert_eq!(wrong(&followed), 0, "{ms}");
        assert_eq!(followed.last(), Some(&Some(0)), "{ms}");
    }
}

/// HFR goes over to another person, and from then on it is their face that is known.
#[test]
fn after_hfr_the_other_person_is_the_known_one() {
    let mut scene = Scene::new(OnAir::Program);
    scene.people.push(person(1400.0, WHITE));
    scene.run(1000);
    scene.press();
    scene.run(8000);
    assert_eq!(scene.followed(), Some(1));
    scene.people.iter_mut().for_each(|p| p.seen = Seen::Nobody);
    scene.run(4000);
    // They have changed their places.
    (scene.people[0].x, scene.people[1].x) = (1400.0, 960.0);
    scene.people.iter_mut().for_each(|p| p.seen = Seen::Face);
    let followed = scene.follows(4000, |_, _| {});
    assert!(!followed.contains(&Some(0)), "the first one again");
    assert_eq!(followed.last(), Some(&Some(1)));
}

/// Nobody's face is remembered after autofocus was switched off.
#[test]
fn switched_off_it_forgets_the_face() {
    let mut scene = Scene::new(OnAir::Program);
    scene.seen = Seen::Nobody;
    scene.run(4000);
    scene.switch(false);
    scene.run(4000);
    scene.people.push(person(1000.0, WHITE));
    scene.switch(true);
    scene.run(4000);
    assert_eq!(scene.followed(), Some(1));
    (scene.seen, scene.x) = (Seen::Face, 400.0);
    let followed = scene.follows(4000, |_, _| {});
    assert!(!followed.contains(&Some(0)), "the first one is still known");
}

/// Marked by the owner on 27.12.2026, 11:22:32: the face came and went for six seconds, and then the
/// lens made three test moves in front of a picture that was as sharp as before. At a long zoom, with
/// a detail that changes with the pose. In preview a soft picture is looked at, so not there.
#[test]
fn a_face_that_comes_and_goes_is_no_reason_for_a_test_move() {
    for on_air in [OnAir::Program, OnAir::No] {
        for between in [Seen::Back, Seen::Nobody] {
            for (there, gone) in [(1000, 400), (700, 1500), (600, 800), (2000, 3000)] {
                let mut scene = Scene::new(on_air);
                scene.zoom_to(220.0, 2000);
                scene.run(15_000);
                let watched = scene.watch(40_000, |scene, at| {
                    let seen = at % (there + gone) >= gone;
                    scene.seen = if seen { Seen::Face } else { between };
                    scene.detail = 1.0 + 0.12 * (at as f64 / 900.0).sin();
                    scene.looks = 1.0 + 0.02 * (at as f64 / 170.0).sin();
                });
                let case = format!("{on_air:?} {between:?} {there}/{gone}");
                assert!(watched.moves <= 1, "{case}: {watched:?}");
            }
        }
    }
}

/// cam5, 27.12.2026, 11:24:35.8: a boy moves in front of the held person, stays a little aside and
/// nearer, and looks past the camera. He was held for 5.7 s, and the lens went to him.
#[test]
fn whoever_moves_in_front_does_not_get_the_focus() {
    for on_air in EVERYWHERE {
        for off in [1.5, 2.0, 2.5] {
            for comes in [500, 1000, 2000] {
                let mut scene = Scene::new(on_air);
                scene.run(25_000);
                scene.people.push(Person {
                    best: SHARP - off * WIDTH,
                    shows: 0.4,
                    ..person(1400.0, DARK)
                });
                let followed = scene.follows(5700 + comes, |scene, at| {
                    let left = 1.0 - (at as f64 / comes as f64).min(1.0);
                    scene.people[1].x = 995.0 + 405.0 * left;
                    if scene.people[1].x < 1080.0 {
                        scene.people[0].seen = Seen::Nobody;
                    }
                });
                let case = format!("{on_air:?} {off} in {comes}");
                let wrong = wrong(&followed);
                assert!(wrong < 3000, "{case}: {wrong}");
                assert!(scene.away() < 0.7, "{case}: {}", scene.away());
                scene.people[1].seen = Seen::Nobody;
                scene.people[0].seen = Seen::Face;
                let after = scene.sharp_after(20_000);
                assert!(after < 3000, "{case}: {after}");
            }
        }
    }
}

/// Third review: standing sideways the body is narrower, and the lens went 4.7 half widths away.
#[test]
fn turned_and_sideways_they_stay_sharp() {
    for on_air in EVERYWHERE {
        for wide in [0.5, 0.6, 0.75] {
            let mut scene = Scene::new(on_air);
            scene.run(20_000);
            (scene.seen, scene.wide) = (Seen::Back, wide);
            let watched = scene.run(10_000);
            assert!(watched.way < RESTS, "{on_air:?} {wide}: {watched:?}");
        }
    }
}

/// Third review: the light goes up and down, faces are missed, and in one run of six the lens rested
/// for 24 s where nothing was sharp.
#[test]
fn a_rest_in_changing_light_is_not_where_it_is_blurred() {
    for on_air in [OnAir::Program, OnAir::Preview] {
        for speed in [0.5, 0.9, 1.3, 2.0] {
            for seed in 1..=6_u64 {
                let mut scene = Scene::new(on_air);
                scene.chance = seed * 7919 + (speed * 1000.0) as u64;
                scene.missed = 0.2;
                let (mut random, mut detected) = (seed * 104_729, 0);
                let watched = scene.watch(120_000, |scene, at| {
                    scene.detail = 0.55 + 0.45 * (at as f64 / 1000.0 * speed).sin();
                    scene.brightness = 25.0 + 45.0 * scene.detail;
                    if scene.detected != detected {
                        detected = scene.detected;
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        scene.looks = 1.0 + 0.08 * ((random % 1000) as f64 / 500.0 - 1.0);
                    }
                });
                let case = format!("{on_air:?} {speed} {seed}: {watched:?}");
                assert!(watched.soft < 10_000, "{case}");
            }
        }
    }
}

/// Fourth review of 27.12.2026: the speaker looks down and walks nearer or farther meanwhile. Unlike
/// themselves they are let go, and back up they were too blurred to be known: soft until HFR.
#[test]
fn whoever_looks_down_and_walks_gets_sharp_again() {
    for beside in [Seen::Nobody, Seen::Back, Seen::Face] {
        for to in [0.7, 1.4] {
            for ms in [4000, 10_000] {
                for seed in 1..=10_u64 {
                    let mut scene = Scene::new(OnAir::Program);
                    scene.chance = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    if beside != Seen::Nobody {
                        scene.people.push(Person {
                            seen: beside,
                            shows: 0.4,
                            ..person(1200.0, DARK)
                        });
                    }
                    scene.run(12_000);
                    scene.shows = 0.3;
                    let followed = scene.follows(ms, |scene, at| {
                        scene.size = 1.0 + (to - 1.0) * at as f64 / ms as f64;
                    });
                    assert_eq!(wrong(&followed), 0);
                    (scene.size, scene.shows) = (to, 1.0);
                    let after = scene.sharp_after(20_000);
                    let case = format!("{beside:?} {to} in {ms} ms, run {seed}");
                    assert!(after < 8000, "{case}: {after} ms, {}", scene.away());
                }
            }
        }
    }
}

/// The other side of it: a blurred stranger where the speaker was. The lens looks once and comes back,
/// and whoever is told to be somebody else is not looked at in this way at all.
#[test]
fn a_blurred_stranger_gets_one_look_and_no_focus() {
    let mut looked = 0;
    for on_air in EVERYWHERE {
        for (size, kin) in [
            (1.4, 0.0),
            (1.4, 0.45),
            (1.2, 0.45),
            (0.83, 0.45),
            (1.0, 0.45),
        ] {
            let mut scene = Scene::new(on_air);
            scene.run(12_000);
            scene.seen = Seen::Nobody;
            scene.run(3000);
            let from = scene.place();
            scene.people.push(Person {
                size,
                kin,
                ..person(970.0, DARK)
            });
            let mut away = 0;
            let watched = scene.watch(120_000, |scene, _| {
                away += u32::from((scene.place() - from).abs() > RESTS);
            });
            let case = format!("{on_air:?} {size} {kin}: {watched:?}, {away} pictures");
            looked += u32::from(watched.moves > 0);
            assert!(watched.moves <= 2 && away * 33 < 3500, "{case}");
            assert!((scene.place() - from).abs() < RESTS, "{case}");
            assert_eq!(scene.followed(), None, "{case}");
        }
    }
    assert!(looked > 0, "no blurred face was looked at");
}

/// Fourth review: alone in profile after a gap, so not proven for a while. Somebody passed behind, and
/// the hold ended at once.
#[test]
fn somebody_who_passes_behind_ends_no_hold_at_once() {
    let mut scene = Scene::new(OnAir::Program);
    scene.run(10_000);
    scene.shows = 0.45;
    scene.seen = Seen::Nobody;
    scene.run(1000);
    scene.seen = Seen::Face;
    scene.run(15_000);
    assert_eq!(scene.followed(), Some(0));
    scene.people.push(Person {
        seen: Seen::Back,
        ..person(1900.0, DARK)
    });
    let followed = scene.follows(8000, |scene, at| {
        scene.people[1].x = 1900.0 - 240.0 * at as f64 / 1000.0;
    });
    let first = followed.iter().position(Option::is_none).unwrap_or(999);
    let near = (1900.0 - 960.0 - 2.0 * 170.0) / 240.0 * 1000.0 / 33.0;
    assert!(first as f64 * 33.0 > near * 33.0 + 1500.0, "{first}");
}

/// cam5, 27.12.2026, 10:38: the preacher moved from the first moment on. Every answer came when his
/// face had a new number, so nobody knew him, and for 27 s he was not found again.
#[test]
fn whoever_moves_from_the_start_is_known_by_the_first_look() {
    for on_air in EVERYWHERE {
        let mut scene = Scene::off(on_air);
        scene.switch(true);
        // To and fro by more than half a face from one detection to the next.
        let moves = |scene: &mut Scene, at: u64| {
            scene.x = if at / DETECTION_MS % 2 == 0 {
                900.0
            } else {
                1020.0
            };
        };
        scene.follows(4000, moves);
        scene.seen = Seen::Nobody;
        scene.follows(5000, |_, _| {});
        scene.seen = Seen::Face;
        scene.x = 1500.0;
        let followed = scene.follows(5000, |_, _| {});
        let held = held(&followed[90..]);
        assert!(held > 0.95, "{on_air:?}: {held}");
    }
}

/// cam5, 27.12.2026, 10:03:29: the camera turned from one singer to the next, who then stood where
/// the first one had been, and was held for 3 s.
#[test]
fn after_a_turn_of_the_camera_the_next_one_is_not_the_held_one() {
    for on_air in EVERYWHERE {
        for apart in [600.0, 750.0] {
            let mut scene = Scene::new(on_air);
            scene.people.push(Person {
                best: SHARP - 0.03,
                ..person(960.0 - 2.0 * apart, DARK)
            });
            scene.run(1000);
            let followed = scene.follows(4000, |scene, at| {
                // One detection on the way, and then the next one is in the middle.
                let turned = if at < 300 { apart } else { 2.0 * apart };
                scene.people[0].x = 960.0 + turned;
                scene.people[1].x = 960.0 - 2.0 * apart + turned;
                for person in &mut scene.people {
                    let inside = (0.0..1920.0).contains(&person.x);
                    person.seen = if inside { Seen::Face } else { Seen::Nobody };
                }
            });
            let wrong = wrong(&followed);
            assert!(wrong <= 350, "{on_air:?} {apart}: {wrong}");
        }
    }
}

/// cam5, 27.12.2026, 11:24: a boy stood in front of the speaker. His body was the only one that was
/// found, so it was tied to her face, and when he hid that too, his head was measured.
#[test]
fn whoever_covers_the_speaker_is_not_measured() {
    for on_air in EVERYWHERE {
        for clothes in [DARK, WHITE] {
            let mut scene = Scene::new(on_air);
            scene.people.push(Person {
                best: SHARP - 0.03,
                size: 1.6,
                seen: Seen::Back,
                ..person(1400.0, clothes)
            });
            scene.run(1500);
            (scene.people[1].x, scene.covered) = (1060.0, true);
            scene.run(3000);
            scene.people[1].x = 1000.0;
            scene.seen = Seen::Nobody;
            let followed = scene.follows(6000, |_, _| {});
            let wrong = wrong(&followed);
            assert!(wrong <= 700, "{on_air:?}: {wrong}");
            assert!(scene.away() < 0.6, "{on_air:?}: {}", scene.away());
        }
    }
}

/// Fifth review of #31: the held face jumps beside a neighbour while autofocus is off. After switching
/// on nobody was ever known, and the neighbour who came to the place was held for 18 of 20 s. The same
/// after a press to the neighbour and one back.
#[test]
fn what_was_in_doubt_before_the_choice_is_known_after_it() {
    for on_air in EVERYWHERE {
        for pressed in [false, true] {
            let mut scene = Scene::off(on_air);
            scene.people.push(person(1260.0, DARK));
            if pressed {
                scene.switch(true);
            }
            scene.run(300);
            scene.x = 1080.0;
            scene.run(2 * DETECTION_MS);
            if pressed {
                scene.press();
                scene.run(500);
                scene.press();
            } else {
                scene.switch(true);
            }
            scene.run(6000);
            assert!(scene.who.knows_them(), "{on_air:?} {pressed}: not known");
            scene.seen = Seen::Nobody;
            scene.follows(2000, |scene, at| {
                scene.people[1].x = 1260.0 - 0.09 * at as f64;
            });
            let wrong = wrong(&scene.follows(20_000, |_, _| {}));
            assert!(wrong <= 1000, "{on_air:?} {pressed}: {wrong}");
        }
    }
}

/// Fifth review of #31: the speaker, seen from the side, is hidden for 3 s and comes back behind a boy
/// whose body is the only one found. When he hides the face too, the square stayed on him.
#[test]
fn whoever_covers_the_speaker_after_a_gap_is_not_measured() {
    for on_air in EVERYWHERE {
        for (size, clothes) in [(1.25, DARK), (1.25, WHITE), (1.6, DARK), (1.6, WHITE)] {
            let mut scene = Scene::off(on_air);
            scene.wide = 0.55;
            scene.switch(true);
            scene.run(10_000);
            scene.people.push(Person {
                best: SHARP - 0.02,
                size,
                seen: Seen::Back,
                ..person(960.0, clothes)
            });
            scene.seen = Seen::Nobody;
            scene.run(3000);
            (scene.seen, scene.covered) = (Seen::Face, true);
            scene.run(5000);
            scene.seen = Seen::Nobody;
            let wrong = wrong(&scene.follows(8000, |_, _| {}));
            assert!(wrong <= 700, "{on_air:?} {size} {clothes:?}: {wrong}");
        }
    }
}

/// Sixth review: the speaker was tied from the side first, and is then seen from the front, wider than
/// five faces or in other light. Turned away later, they were lost at once, also when alone.
#[test]
fn who_was_seen_from_the_side_first_is_held_when_they_turn_away() {
    for alone in [true, false] {
        for (first, wide) in [(0.55, 1.0), (0.55, 1.2), (0.7, 1.2)] {
            for before in [WHITE, DARK] {
                let mut scene = Scene::off(OnAir::No);
                (scene.wide, scene.people[0].clothes) = (first, before);
                if !alone {
                    scene.people.push(Person {
                        seen: Seen::Back,
                        ..person(1700.0, DARK)
                    });
                }
                scene.switch(true);
                scene.run(8000);
                (scene.wide, scene.people[0].clothes) = (wide, WHITE);
                scene.run(30_000);
                scene.seen = Seen::Back;
                let held = held(&scene.follows(8000, |_, _| {}));
                assert!(held > 0.95, "{alone} {first} {wide} {before:?}: {held}");
            }
        }
    }
}

/// Sixth review: switched on while the speaker looks down, with singers behind whose faces come and go.
/// In nine of twenty runs they were never learnt.
#[test]
fn the_speaker_is_learnt_with_a_choir_behind() {
    for singers in [1, 3] {
        for seed in 0..20 {
            let mut scene = Scene::off(OnAir::No);
            scene.chance = 1000 + seed * 7919;
            for x in [500.0, 1420.0, 1750.0].into_iter().take(singers) {
                scene.people.push(Person {
                    size: 0.85,
                    missed: 0.6,
                    y: 300.0,
                    ..person(x, DARK)
                });
            }
            (scene.missed, scene.shows) = (0.3, 0.4);
            scene.switch(true);
            scene.run(3000);
            scene.shows = 1.0;
            scene.run(5000);
            assert!(scene.who.knows_them(), "{singers} singers, run {seed}");
        }
    }
}

/// Sixth review: somebody in the same clothes stands in front for a while and the face is seen above them.
/// Four looks were enough to take their body for the speaker's.
#[test]
fn whoever_stands_in_front_for_some_seconds_is_not_measured() {
    for size in [1.0, 1.1, 1.3] {
        for clothes in [WHITE, DARK] {
            for stays in [3000, 5000, 8000] {
                let mut scene = Scene::off(OnAir::No);
                scene.wide = 0.55;
                scene.switch(true);
                scene.run(10_000);
                scene.people.push(Person {
                    best: SHARP + 0.02,
                    size,
                    seen: Seen::Back,
                    ..person(990.0, clothes)
                });
                scene.covered = true;
                scene.run(stays);
                scene.seen = Seen::Nobody;
                let wrong = wrong(&scene.follows(8000, |_, _| {}));
                assert!(wrong <= 700, "{size} {clothes:?} {stays}: {wrong}");
            }
        }
    }
}

/// cam5, 29.12.2026, 11:24:21 to 11:25:23: a moving, bowed head, measured where the lens was sharp:
/// the sharpness, the width and the height of the face, about twice a second.
const BOWED: [(f64, f64, f64); 22] = [
    (8.9, 175.0, 235.0),
    (10.3, 172.0, 216.0),
    (0.4, 175.0, 238.0),
    (0.0, 180.0, 240.0),
    (8.2, 174.0, 232.0),
    (8.7, 176.0, 232.0),
    (0.8, 174.0, 241.0),
    (5.1, 185.0, 246.0),
    (2.0, 176.0, 234.0),
    (5.8, 170.0, 227.0),
    (0.0, 173.0, 234.0),
    (2.6, 175.0, 229.0),
    (4.6, 187.0, 214.0),
    (6.3, 203.0, 218.0),
    (5.7, 195.0, 224.0),
    (0.6, 174.0, 192.0),
    (2.9, 198.0, 237.0),
    (7.0, 209.0, 240.0),
    (8.2, 195.0, 229.0),
    (13.8, 173.0, 232.0),
    (0.1, 174.0, 233.0),
    (12.2, 173.0, 225.0),
];
const BOWED_MS: u64 = 460;

impl Scene {
    /// The head as it was `at` this time of that minute.
    fn bow(&mut self, at: u64) {
        let (sharpness, width, height) = BOWED[(at / BOWED_MS) as usize % BOWED.len()];
        // Before it the sharpness was 17 and the face 174 to 229 pixels.
        self.detail = sharpness / 17.0;
        self.looks = (width * height / (174.0 * 229.0)).sqrt();
    }

    fn unbow(&mut self) {
        (self.detail, self.looks) = (1.0, 1.0);
    }
}

/// 29.12.2026 on cam5, on air: 53 moves in a minute and a blurred picture, although the lens stood
/// right. A sharpness that jumps at the same size is no blur of the lens. Until it has jumped twice
/// nobody can tell, so one try is allowed.
#[test]
fn a_bowed_head_moves_little_and_ends_sharp() {
    for on_air in EVERYWHERE {
        for from in 0..BOWED.len() as u64 {
            let mut scene = Scene::new(on_air);
            scene.run(17_000);
            let watched = scene.watch(62_000, |scene, at| scene.bow(at + from * BOWED_MS));
            let case = format!("{on_air:?} {from}: {watched:?}");
            assert!(watched.moves <= 20 && watched.soft < 6000, "{case}");
            assert!(scene.away() < 0.5, "{case}: {}", scene.away());
            scene.unbow();
            let after = scene.run(10_000);
            assert!(after.soft == 0 && after.moves <= 2, "{case}, up: {after:?}");
        }
    }
}

/// The same head, but between two readings half a second apart the sharpness goes evenly instead of
/// jumping: what cam5 noted tells not which it was.
#[test]
fn a_head_that_moves_evenly_moves_the_lens_little() {
    for on_air in EVERYWHERE {
        let mut moves = 0;
        for from in 0..BOWED.len() as u64 {
            let mut scene = Scene::new(on_air);
            scene.run(17_000);
            let watched = scene.watch(62_000, |scene, at| {
                let at = at + from * BOWED_MS;
                let part = (at % BOWED_MS) as f64 / BOWED_MS as f64;
                scene.bow(at);
                let (detail, looks) = (scene.detail, scene.looks);
                scene.bow(at + BOWED_MS);
                scene.detail = detail + (scene.detail - detail) * part;
                scene.looks = looks + (scene.looks - looks) * part;
            });
            let case = format!("{on_air:?} {from}: {watched:?}");
            assert!(watched.moves <= 50 && watched.soft < 6000, "{case}");
            assert!(scene.away() < 0.5, "{case}: {}", scene.away());
            moves += watched.moves;
        }
        // One bad start of 22 may be there, many may not.
        assert!(moves <= 15 * BOWED.len() as u32, "{on_air:?}: {moves}");
    }
}

/// The same head while the person really is out of focus: as soon as it is up, that is repaired.
#[test]
fn a_blur_under_a_bowed_head_is_repaired_when_it_is_up() {
    for on_air in EVERYWHERE {
        for off in [-1.7, 1.7] {
            let mut scene = Scene::new(on_air);
            scene.run(17_000);
            scene.best += off * WIDTH;
            scene.watch(10_000, |scene, at| scene.bow(at));
            scene.unbow();
            let after = scene.sharp_after(20_000);
            assert!(after < 10_000, "{on_air:?} {off}: {after}");
        }
    }
}

/// How the head moves while it is on the picture.
#[derive(Debug, Clone, Copy)]
enum Head {
    /// That minute of 29.12.2026.
    Bowed,
    /// Every so many ms the sharpness falls to this part for so many ms: a nod, or a hand.
    Nods(u64, f64, u64),
}

const NODS: [Head; 4] = [
    Head::Nods(2500, 0.2, 700),
    Head::Nods(3200, 0.3, 500),
    Head::Nods(1500, 0.3, 500),
    Head::Nods(1500, 0.5, 500),
];

impl Scene {
    fn head(&mut self, head: Head, at: u64) {
        match head {
            Head::Bowed => self.bow(at),
            Head::Nods(every, part, ms) => self.detail = if at % every < ms { part } else { 1.0 },
        }
    }
}

/// What two minutes with a moving head were like, over all their starts.
#[derive(Debug, Default)]
struct Minutes {
    starts: u32,
    /// Seconds with the lens more than one width off, the longest time of it, and how often it still
    /// was at the end.
    blurred: f64,
    longest: f64,
    at_the_end: u32,
    moves: u32,
    most_moves: u32,
    /// The longest time in which the page said meanwhile that all is well.
    praised: f64,
}

impl Minutes {
    fn watch(mut prepare: impl FnMut(&mut Scene, u64), change: impl Fn(&mut Scene, u64)) -> Self {
        let mut all = Self::default();
        for on_air in [OnAir::Program, OnAir::No] {
            for start in 0..6 {
                let from = start * 530;
                let mut scene = Scene::new(on_air);
                scene.run(17_000);
                prepare(&mut scene, from);
                let (mut blurred, mut long, mut praised) = (0, 0, 0);
                let watched = scene.watch(120_000, |scene, at| {
                    change(scene, at + from);
                    let holds = scene.engine.report().activity == af_api::Activity::Holding;
                    let off = scene.away() > 1.0;
                    (blurred, long) = if off {
                        (blurred + 33, long + 33)
                    } else {
                        (blurred, 0)
                    };
                    praised = if off && holds { praised + 33 } else { 0 };
                    all.longest = all.longest.max(f64::from(long) / 1000.0);
                    all.praised = all.praised.max(f64::from(praised) / 1000.0);
                });
                all.starts += 1;
                all.blurred += f64::from(blurred) / 1000.0;
                all.at_the_end += u32::from(scene.away() > 1.0);
                all.moves += watched.moves;
                all.most_moves = all.most_moves.max(watched.moves);
            }
        }
        all
    }

    fn mean(&self) -> f64 {
        self.blurred / f64::from(self.starts)
    }

    fn mean_moves(&self) -> u32 {
        self.moves / self.starts
    }

    /// No start may stay blurred, none for longer than this, and all together not longer than the mean.
    fn ends_sharp(&self, longest: f64, mean: f64, case: &str) {
        assert!(self.at_the_end == 0, "{case}: {self:?}");
        assert!(self.longest < longest, "{case}: {self:?}");
        assert!(self.mean() < mean, "{case}: {self:?}");
        assert!(self.mean_moves() <= 20, "{case}: {self:?}");
        assert!(self.praised < 7.0, "{case}: {self:?}");
    }
}

/// Review of 29.12.2026: 1.2 widths off and a nod every 3 seconds, and the lens rested for two minutes.
#[test]
fn a_blur_while_the_head_nods_is_repaired() {
    for head in NODS {
        for off in [-2.5, -1.7, -1.2, 1.2, 1.7, 2.5] {
            let all = Minutes::watch(
                |scene, from| {
                    scene.watch(6000, |scene, at| scene.head(head, at + from));
                    scene.best += off * WIDTH;
                },
                |scene, at| scene.head(head, at),
            );
            all.ends_sharp(30.0, 17.0, &format!("{head:?} {off}"));
        }
    }
}

#[test]
fn a_person_who_drifts_away_nodding_is_followed() {
    for head in NODS {
        for off in [-2.0, 2.0] {
            let all = Minutes::watch(
                |_, _| {},
                |scene, at| {
                    scene.head(head, at);
                    scene.best = SHARP + off * WIDTH * (at as f64 / 40_000.0).min(1.0);
                },
            );
            all.ends_sharp(15.0, 10.0, &format!("{head:?} {off}"));
        }
    }
}

/// The focus goes by the size other than expected.
#[test]
fn a_person_who_walks_nodding_is_followed_with_a_wrong_rule_of_size() {
    for head in NODS {
        for (to, error) in [
            (1.3, -1.5),
            (1.3, 0.0),
            (1.3, 1.5),
            (0.75, -1.5),
            (0.75, 1.5),
        ] {
            for ms in [3000.0, 10_000.0] {
                let all = Minutes::watch(
                    |_, _| {},
                    |scene, at| {
                        scene.head(head, at);
                        let part = (at as f64 / ms).min(1.0);
                        scene.size = 1.0 + (to - 1.0) * part;
                        scene.best = SHARP + error * WIDTH * part;
                    },
                );
                all.ends_sharp(20.0, 10.0, &format!("{head:?} {to} {error} {ms}"));
            }
        }
    }
}

#[test]
fn a_zoom_while_the_head_nods_ends_sharp() {
    for head in NODS {
        for (mm, off) in [(250.0, 0.0), (250.0, 1.5), (250.0, -1.5), (110.0, 1.5)] {
            let all = Minutes::watch(
                |scene, from| {
                    scene.watch(6000, |scene, at| scene.head(head, at + from));
                    scene.zoom_to(mm, 2000);
                    scene.best += off * WIDTH * scene.zoom.width();
                },
                |scene, at| scene.head(head, at),
            );
            all.ends_sharp(12.0, 9.0, &format!("{head:?} {mm} {off}"));
        }
    }
}

/// Review of 29.12.2026: a calm repair with a little less detail, then a nod, and the lens went back to
/// where the face had been sharper once.
#[test]
fn a_nod_does_not_undo_a_repair() {
    for detail in [1.0, 0.7, 0.6] {
        for off in [-2.0, -1.5, 1.5, 2.0] {
            let all = Minutes::watch(
                |scene, _| {
                    scene.best += off * WIDTH;
                    scene.detail = detail;
                    scene.run(60_000);
                },
                |scene, at| {
                    scene.head(Head::Nods(2500, 0.2, 500), at);
                    scene.detail *= detail;
                },
            );
            all.ends_sharp(6.0, 2.0, &format!("{detail} {off}"));
        }
    }
}

/// HFR on somebody else, whose face is not known yet, while they nod.
#[test]
fn a_search_that_a_nod_misled_is_repeated() {
    for head in NODS {
        for off in [-1.5, 0.0, 1.5, 2.5] {
            let all = Minutes::watch(
                |scene, from| {
                    scene.people.push(Person {
                        best: SHARP + off * WIDTH,
                        ..person(1400.0, DARK)
                    });
                    scene.run(3000);
                    scene.watch(3000, |scene, at| scene.head(head, at + from));
                    scene.press();
                    if let Some(who) = scene.followed() {
                        scene.wanted = who;
                    }
                },
                |scene, at| scene.head(head, at),
            );
            all.ends_sharp(8.0, 7.0, &format!("{head:?} {off}"));
        }
    }
}

/// The lens stood right, at every zoom.
#[test]
fn a_bowed_head_moves_little_at_every_zoom() {
    for mm in [110.0, 150.0, 200.0, 250.0, 300.0] {
        let all = Minutes::watch(
            |scene, _| {
                scene.zoom_to(mm, 2000);
                scene.run(8000);
            },
            |scene, at| scene.head(Head::Bowed, at),
        );
        all.ends_sharp(5.0, 4.0, &format!("{mm} mm"));
        assert!(
            all.mean_moves() <= 5 && all.most_moves <= 20,
            "{mm} mm: {all:?}"
        );
    }
}

/// The same head while the person really is out of focus. It is up for a moment every few seconds, so
/// the search takes long, and one start in 36 is still in it at the end.
#[test]
fn a_blur_under_a_bowed_head_does_not_stay() {
    for off in [-2.5, -1.7, -1.2, 1.2, 1.7, 2.5] {
        let all = Minutes::watch(
            |scene, from| {
                scene.watch(6000, |scene, at| scene.head(Head::Bowed, at + from));
                scene.best += off * WIDTH;
            },
            |scene, at| scene.head(Head::Bowed, at),
        );
        let case = format!("{off}: {all:?}");
        assert!(all.longest < 60.0 && all.mean() < 38.0, "{case}");
        assert!(all.mean_moves() <= 20 && all.praised < 3.0, "{case}");
    }
}
