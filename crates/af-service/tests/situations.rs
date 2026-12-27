//! Every situation that went wrong or right at the cameras from 20.12.2026 to 27.12.2026, against
//! the whole engine with a simulated lens. A version has to pass all of them: what helps in one
//! may not break another. Each one says how far the lens may go and how long the picture may be
//! soft. The zoom and the lenses are in `zoom.rs`, who is followed is in `body.rs` of af-core.

use af_core::controller::{Config, Frame, OnAir};
use af_core::lens::{self, Zoom};
use af_core::target::{Face, Target};
use af_service::engine::{Engine, Lens};
use af_service::eye::Sight;
use std::cell::Cell;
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
}

struct Handle(Rc<Camera>);

impl Lens for Handle {
    fn position(&self) -> Result<f64, String> {
        if self.0.silent.get() {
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

#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Face,
    Back,
    Nobody,
}

/// The detector looks this often.
const DETECTION_MS: u64 = 260;

struct Scene {
    engine: Engine<Handle>,
    target: Target,
    detected: u64,
    camera: Rc<Camera>,
    now: u64,
    /// Where the person is sharp, apart from what their distance does.
    best: f64,
    /// How big the face really is, and how much of it the detector sees.
    size: f64,
    looks: f64,
    detail: f64,
    brightness: f64,
    seen: Seen,
    /// The focal length, what it does to the sharp place, and when it moved last.
    mm: f64,
    zoom: Zoom,
    zoomed_at: Option<u64>,
    /// Farther out of focus than this, in widths, no face is found.
    vanishes: f64,
    past: Vec<f64>,
}

/// What a stretch of time looked like.
#[derive(Debug, Default)]
struct Watched {
    /// How far the lens went from where it stood at the beginning.
    way: f64,
    /// The longest time with less than half of the sharpness, in milliseconds.
    soft: u64,
    moves: u32,
}

impl Scene {
    fn new(on_air: OnAir) -> Self {
        let mut scene = Self::off(on_air);
        scene.engine.set_on(true);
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
            target: Target::new(1920, 1080, 600),
            detected: 0,
            camera,
            now: 10_000,
            best: SHARP,
            size: 1.0,
            looks: 1.0,
            detail: 1.0,
            brightness: 60.0,
            seen: Seen::Face,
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

    /// A nearer person is sharp at a lower position (measured on cam5).
    fn sharp_at(&self) -> f64 {
        self.best + self.zoom.focus()
            - 0.095 * (self.size - 1.0) / (1.0 + 0.73 * (self.size - 1.0).max(0.0))
    }

    fn away(&self) -> f64 {
        self.away_at(self.focus())
    }

    fn away_at(&self, focus: f64) -> f64 {
        ((focus - self.sharp_at()) / (WIDTH * self.zoom.width())).abs()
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
        let shown = self.past[self.past.len().saturating_sub(3)];
        let away = self.away_at(shown);
        let zooming = self.zoomed_at.is_some_and(|at| self.now < at + 1200);
        // A real face wanders a little, the same in every run.
        let wander = 1.0 + 0.06 * (self.now as f64 / 700.0).sin();
        let sharpest = 20.0 * self.detail * wander / self.zoom.coarser();
        let sharpness = sharpest / (1.0 + away * away);
        // The noise is taken off, so little is nothing.
        let sharpness = if sharpness < 1.5 { 0.0 } else { sharpness };
        if self.now >= self.detected + DETECTION_MS {
            self.detected = self.now;
            let side = 200.0 * self.size * self.looks;
            let face = Face {
                x: 960.0,
                y: 400.0,
                width: side,
                height: side,
            };
            self.target.found_by_body(self.now, &[face], Some(face));
        }
        let size = self
            .target
            .face(self.now)
            .map(|face| 1.3 * face.width / 200.0);
        let frame = Frame {
            sharpness,
            brightness: self.brightness,
            size,
            zoom: Some(self.mm),
            zooming,
        };
        let sight = match self.seen {
            Seen::Face if away < self.vanishes => Sight::Measured(frame),
            Seen::Back if away < self.vanishes => Sight::Back(frame),
            _ => Sight::NoFace {
                detail: Some(if self.seen == Seen::Nobody {
                    0.0
                } else {
                    sharpness
                }),
                zoom: Some(self.mm),
                zooming,
            },
        };
        self.engine.on_frame(self.now, sight);
    }

    fn watch(&mut self, ms: u64, mut change: impl FnMut(&mut Self, u64)) -> Watched {
        let (from, moves) = (self.focus(), self.camera.moves.get());
        let (mut watched, mut soft) = (Watched::default(), 0);
        for i in 0..ms / 33 {
            change(self, i * 33);
            self.frame();
            watched.way = watched.way.max((self.focus() - from).abs());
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
        scene.engine.set_on(true);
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
                scene.size = 1.0 + 0.25 * (1.0 - (at as f64 / 1600.0).cos());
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
            scene.engine.look_again();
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
            scene.engine.set_on(true);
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
        scene.engine.set_on(true);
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
        scene.engine.look_again();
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
            (scene.size, scene.detail) = (size, detail);
            (scene.target, scene.detected) = (Target::new(1920, 1080, 600), 0);
            scene.engine.another_person();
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
