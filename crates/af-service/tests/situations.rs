//! Every situation that went wrong or right at the cameras from 20.12.2026 to 27.12.2026, against
//! the whole engine with a simulated lens. A version has to pass all of them: what helps in one
//! may not break another. Each one says how far the lens may go and how long the picture may be
//! soft. Who is followed is decided by the real [`Who`]; only the detectors are played here. The
//! zoom and the lenses are in `zoom.rs`.

use af_core::body::Look;
use af_core::controller::{Config, Frame, OnAir};
use af_core::lens::{self, Zoom};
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
            width: 4.3 * face.width,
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
    }
}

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
        }
    }

    fn detect(&mut self) {
        self.detected = self.now;
        let by = self.mm / 150.0;
        let shown = self.shown();
        let found = |p: &&Person| self.away_from(p, shown) < self.vanishes;
        let faces: Vec<Face> = self
            .people
            .iter()
            .filter(found)
            .filter(|p| p.seen == Seen::Face)
            .map(|p| {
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
            .filter(|p| p.seen != Seen::Nobody)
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
        let sight = match (self.who.face(now), self.who.head(now)) {
            (Some(face), _) => Sight::Measured(measured(&face)),
            (_, Some(head)) => Sight::Back(measured(&head)),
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
    let (mut back_after, mut steps) = (None, 0);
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
