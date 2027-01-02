//! The whole engine on a lens that loses the focus when it is zoomed, with the play that was
//! measured on cam5, read as slowly as the relay does.

use af_core::controller::{Config, Frame, OnAir};
use af_core::lens::{self, Zoom};
use af_service::engine::{Engine, Lens};
use af_service::eye::Sight;
use std::cell::Cell;
use std::rc::Rc;

/// The sharp position at the start, as on cam5.
const START: f64 = 0.89;
/// Where the 70-200 of cam6 and cam7 is sharp on the stage (30.12.2026).
const LONG_START: f64 = 0.78;
/// The same for the 16-35 of cam1 (30.12.2026).
const WIDE_START: f64 = 0.91;

/// The real lens (LUMIX 100-300 II, measured on 20.12.2026): while the zoom moves and for a
/// moment after, it ignores commands without an error and moves the focus by itself.
#[derive(Default)]
struct Focus {
    position: Cell<f64>,
    now: Cell<u64>,
    deaf_until: Cell<u64>,
    /// How long it stays deaf after the last movement of the zoom, in milliseconds.
    deaf: Cell<u64>,
    /// Its own focus movement for each millimetre of zooming.
    drift: Cell<f64>,
    /// So long the answer with the position takes, in milliseconds.
    slow: Cell<u64>,
    /// The next reading of the position fails.
    lost: Cell<bool>,
    /// Afterwards it carries out only every other command for this long.
    moody: Cell<u64>,
    asked: Cell<u32>,
    /// How many commands it carried out.
    taken: Cell<u32>,
}

impl Focus {
    fn get(&self) -> f64 {
        self.position.get()
    }

    fn set(&self, focus: f64) {
        self.position.set(focus);
    }
}

struct Handle(Rc<Focus>);

impl Lens for Handle {
    fn position(&self) -> Result<f64, String> {
        std::thread::sleep(std::time::Duration::from_millis(self.0.slow.get()));
        if self.0.lost.take() {
            return Err("no answer".to_owned());
        }
        Ok(self.0.get())
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        let (now, deaf_until) = (self.0.now.get(), self.0.deaf_until.get());
        self.0.asked.set(self.0.asked.get() + 1);
        let moody = now < deaf_until + self.0.moody.get() && self.0.asked.get().is_multiple_of(2);
        if now >= deaf_until && !moody {
            self.0.set(focus);
            self.0.taken.set(self.0.taken.get() + 1);
        }
        Ok(())
    }
}

struct Rig {
    engine: Engine<Handle>,
    lens: Rc<Focus>,
    now: u64,
    mm: f64,
    /// The real lens: the measured curves and an error on top.
    real: Zoom,
    error: f64,
    /// What the relay told last, when, and when it changed.
    read: (f64, u64, Option<u64>),
    /// How much nearer the person is, 0 = as far as at the start.
    nearer: f64,
    /// Zooming in makes the detail coarser with this power. Nobody has measured it on a face: 0 =
    /// not at all, 1.5 = as much as when the person comes nearer.
    coarser: f64,
    /// How much detail the face has, 1 = as usual.
    detail: f64,
    /// How big the head is, 1 = as the one at the start.
    head: f64,
    face: bool,
    /// The face is not found when it is farther out of focus than this, in widths.
    vanishes: f64,
    /// The sharp range is this much of the one of 20.12.2026. With the aperture open it was 0.6
    /// on 22.12.2026.
    narrow: f64,
    brightness: f64,
    /// How fast the face goes sideways, in pixels a second.
    across: f64,
    /// The lens is sharp this far from where it usually is.
    offset: f64,
    /// Turned away: the size is that of the body and wrong by this part.
    back: Option<f64>,
    /// The picture shows the lens as it was so many pictures ago (cam5: 65 to 104 ms).
    late: usize,
    past: Vec<f64>,
    /// The lens that really is on the camera, whatever the service was told.
    on_camera: lens::Lens,
}

impl Rig {
    fn new(mm: f64, error: f64) -> Self {
        Self::with(mm, error, Config::default(), 0)
    }

    /// A camera whose picture is so many pictures late, and a service that is told so. A command
    /// goes out after one picture was measured, so the first that shows it comes one later.
    fn far_away(mm: f64, late: usize) -> Self {
        let told = format!(r#"{{"picture_delay_ms": {}}}"#, (late + 1) * 33);
        let config: af_api::config::Config = serde_json::from_str(&told).unwrap();
        config.check().unwrap();
        Self::with(mm, 0.0, config.controller(), late)
    }

    fn with(mm: f64, error: f64, config: Config, late: usize) -> Self {
        Self::on(lens::Lens::Lumix100To300, mm, error, config, late)
    }

    /// cam3: the Canon 24-105, and a service that is told so or not.
    fn canon(mm: f64, error: f64, told: bool) -> Self {
        let mut config = Config::default();
        if told {
            config.lens = lens::Lens::Canon24To105;
        }
        Self::on(lens::Lens::Canon24To105, mm, error, config, 0)
    }

    fn on(on_camera: lens::Lens, mm: f64, error: f64, config: Config, late: usize) -> Self {
        let mut real = Zoom::new(on_camera);
        real.read(mm);
        let lens = Rc::new(Focus::default());
        lens.set(match on_camera {
            lens::Lens::Canon24To105Reduced if mm > 45.0 => 0.986,
            lens::Lens::Canon24To105Reduced => 1.0,
            lens::Lens::Canon70To200 => LONG_START,
            lens::Lens::Canon16To35 => WIDE_START,
            _ => START,
        });
        lens.deaf.set(600);
        lens.drift.set(0.00024);
        let mut engine = Engine::new(Handle(lens.clone()), config);
        engine.set_on(true);
        let mut rig = Self {
            engine,
            lens,
            now: 10_000,
            mm,
            real,
            error,
            read: (mm, 0, None),
            nearer: 0.0,
            coarser: 0.0,
            detail: 1.0,
            head: 1.0,
            face: true,
            vanishes: f64::INFINITY,
            narrow: 1.0,
            brightness: 60.0,
            across: 0.0,
            offset: 0.0,
            back: None,
            late,
            past: Vec::new(),
            on_camera,
        };
        rig.run(4000);
        rig
    }

    /// Half of the sharpness is lost this far from the best position.
    fn width(&self) -> f64 {
        self.narrow
            * match self.on_camera {
                lens::Lens::Lumix100To300 => 0.015 * (150.0 / self.mm).powf(1.8),
                lens::Lens::Canon24To105 => 0.0083 * (105.0 / self.mm).powf(1.8),
                lens::Lens::Canon24To105Reduced => 0.0113 * (67.0 / self.mm).powf(1.8),
                lens::Lens::Canon70To200 => 0.0065 * (200.0 / self.mm).powf(1.8),
                lens::Lens::Canon16To35 => 0.0375 * 35.0 / self.mm,
            }
    }

    /// The Canon needs 0.005 more at its long end than the service knows: the curve was measured no
    /// better than that.
    fn curve_error(&self) -> f64 {
        match self.on_camera {
            lens::Lens::Lumix100To300
            | lens::Lens::Canon24To105Reduced
            | lens::Lens::Canon70To200
            | lens::Lens::Canon16To35 => 0.0,
            lens::Lens::Canon24To105 => 0.005 * ((self.mm - 70.0) / 35.0).max(0.0),
        }
    }

    /// How far the focus goes for a person who comes nearer.
    fn reach(&self) -> f64 {
        match self.on_camera {
            lens::Lens::Lumix100To300 => 0.095,
            lens::Lens::Canon24To105
            | lens::Lens::Canon24To105Reduced
            | lens::Lens::Canon16To35 => 0.057,
            // Measured on a person on cam6, 30.12.2026: 0.12 to 0.20.
            lens::Lens::Canon70To200 => 0.16,
        }
    }

    fn best(&self) -> f64 {
        if self.on_camera == lens::Lens::Canon24To105Reduced {
            // Measured down to 45 mm, at 32 mm estimated from how it rose up to the end. This is
            // beyond the end of the lens.
            let far = match self.mm {
                mm if mm > 45.0 => 1.0 - 0.014 * (mm - 45.0) / 22.0,
                mm => 1.0 + 0.0023 * (45.0 - mm),
            };
            let near = self.reach() * self.nearer / (1.0 + 0.73 * self.nearer.max(0.0));
            return far + self.offset - near;
        }
        // The error grows with the way from 150 mm.
        let start = match self.on_camera {
            lens::Lens::Canon70To200 => LONG_START,
            lens::Lens::Canon16To35 => WIDE_START,
            _ => START,
        };
        start + self.offset + self.real.focus() + self.curve_error()
            - self.reach() * self.nearer / (1.0 + 0.73 * self.nearer.max(0.0))
            + self.error * (self.mm - 150.0) / 100.0
    }

    /// Out of focus, in widths of the sharp range, against the sharpest place the lens can reach.
    fn away(&self) -> f64 {
        ((self.lens.get() - self.best().min(1.0)) / self.width()).abs()
    }

    /// The same in the picture that is measured now.
    fn away_in_picture(&self) -> f64 {
        let lens = self.past.iter().rev().nth(self.late);
        ((lens.unwrap_or(&self.lens.get()) - self.best()) / self.width()).abs()
    }

    fn frame(&mut self) {
        self.past.push(self.lens.get());
        self.now += 33;
        self.lens.now.set(self.now);
        self.real.read(self.mm.round());
        if self.now >= self.read.1 + 500 {
            let mm = self.mm.round();
            let changed = if mm == self.read.0 {
                self.read.2
            } else {
                Some(self.now)
            };
            self.read = (mm, self.now, changed);
        }
        let usual = match self.on_camera {
            lens::Lens::Lumix100To300 | lens::Lens::Canon24To105Reduced => 1.3,
            // The sensor is wider.
            lens::Lens::Canon24To105 | lens::Lens::Canon70To200 | lens::Lens::Canon16To35 => {
                1.3 / 1.22
            }
        };
        let size = usual * self.head * (1.0 + self.nearer) * self.mm / self.read.0;
        let frame = Frame {
            sharpness: 20.0 * self.detail * (self.mm / 150.0).powf(-self.coarser)
                / (1.0 + self.away_in_picture().powi(2)),
            brightness: self.brightness,
            size: Some(size),
            zoom: Some(self.read.0),
            zooming: self.read.2.is_some_and(|at| self.now < at + 1200),
            across: self.across,
        };
        let found = self.away_in_picture() < self.vanishes;
        let sight = if let Some(wrong) = self.back.filter(|_| found) {
            Sight::Back(Frame {
                size: Some(size * (1.0 + wrong)),
                ..frame
            })
        } else if self.face && found {
            Sight::Measured(frame)
        } else {
            Sight::NoFace {
                detail: Some(frame.sharpness),
                zoom: frame.zoom,
                zooming: frame.zooming,
            }
        };
        self.engine.on_frame(self.now, sight);
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 33 {
            self.frame();
        }
    }

    fn zoom_to(&mut self, mm: f64, ms: u64) {
        let (from, frames) = (self.mm, ms / 33);
        for i in 1..=frames {
            let before = self.mm;
            self.mm = from + (mm - from) * i as f64 / frames as f64;
            self.lens
                .set((self.lens.get() + self.lens.drift.get() * (self.mm - before)).min(1.0));
            self.lens.deaf_until.set(self.now + self.lens.deaf.get());
            self.frame();
        }
    }
}

/// The share of pictures with at least 80 % of the sharpness, of a person who walks to and fro
/// while the Canon is zoomed, and the lowest and highest position of the lens.
fn walks_before_the_canon(told: bool) -> (f64, f64, f64) {
    let (mut sharp, mut all, mut low, mut high) = (0, 0, 1.0_f64, 0.0_f64);
    for (from, to) in [(105.0, 70.0), (70.0, 105.0), (50.0, 105.0), (105.0, 24.0)] {
        for phase in 0..8 {
            let mut rig = Rig::canon(from, 0.004 * f64::from(phase % 3 - 1), told);
            rig.run(phase as u64 * 66);
            for go in 0..240 {
                rig.nearer = 0.25 * (f64::from(go) / 20.0).sin();
                if go == 120 {
                    rig.zoom_to(to, 1500);
                }
                rig.run(66);
                (low, high) = (low.min(rig.lens.get()), high.max(rig.lens.get()));
                all += 1;
                sharp += i32::from(rig.away() < 0.5);
            }
        }
    }
    (f64::from(sharp) / f64::from(all), low, high)
}

#[test]
fn a_person_stays_sharp_with_the_canon_of_cam3() {
    let (share, low, high) = walks_before_the_canon(true);
    let (wrong, ..) = walks_before_the_canon(false);
    // The rig takes the curve from the same table, so look at it here: the middle of the picture on
    // 23.12.2026.
    let mut zoom = Zoom::new(lens::Lens::Canon24To105);
    for (mm, way) in [(50.0, 0.0), (70.0, 0.002), (105.0, 0.013), (24.0, 0.002)] {
        zoom.read(mm);
        let off = zoom.focus() - way;
        assert!(off.abs() < 0.004, "{mm} mm: {off:.4}");
    }
    println!("Canon {share:.3}, told the wrong lens {wrong:.3}, lens {low:.3} to {high:.3}");
    // 0.92 with a curve that is right.
    assert!(share > 0.85, "{share:.3}");
    assert!(share > wrong + 0.05, "{share:.3} against {wrong:.3}");
}

#[test]
fn zoomed_in_from_a_wide_picture_the_canon_gets_sharp() {
    // At 24 mm a focus that is off by 0.08 is still quite sharp, at 105 mm it is 10 half widths.
    let mut blurred = Vec::new();
    for (from, to, most) in [(24.0, 105.0, 0.08), (35.0, 105.0, 0.04), (24.0, 70.0, 0.08)] {
        for part in [-1.0, -0.75, -0.5, 0.0, 0.5, 0.75, 1.0] {
            for (by_hand, stay) in [(true, 5000), (true, 60_000), (false, 5000), (false, 60_000)] {
                let mut rig = Rig::canon(from, 0.0, true);
                // By hand, or switched on where the lens stands: both look sharp enough.
                rig.engine.set_on(by_hand);
                rig.lens.set(rig.best() + part * most);
                rig.run(300);
                rig.engine.set_on(true);
                rig.run(stay);
                rig.zoom_to(to, 1500);
                rig.run(12_000);
                // And it stays there.
                let mut worst = 0.0_f64;
                for _ in 0..240 {
                    rig.run(200);
                    worst = worst.max(rig.away());
                }
                if worst > 1.0 {
                    let off = part * most;
                    blurred.push(format!(
                        "{from}-{to} {off} by hand {by_hand}, {stay} ms: {worst:.1}"
                    ));
                }
            }
        }
    }
    assert!(blurred.is_empty(), "{} {blurred:#?}", blurred.len());
}

#[test]
fn once_the_place_is_known_a_long_zoom_is_searched_no_farther_than_usual() {
    let mut rig = Rig::canon(24.0, 0.0, true);
    rig.zoom_to(105.0, 1500);
    rig.run(120_000);
    let from = rig.lens.get();
    // The face shows no detail anywhere, and the operator asks for them.
    rig.detail = 0.05;
    rig.engine.look_again();
    let mut farthest = 0.0_f64;
    for _ in 0..200 {
        rig.run(100);
        farthest = farthest.max((rig.lens.get() - from).abs());
    }
    assert!((0.02..0.05).contains(&farthest), "{farthest:.3}");
}

#[test]
fn from_the_end_of_the_lens_the_reduced_canon_zooms_in_sharp() {
    // In a wide picture the sharp place is beyond the end. Nothing can be learnt there.
    let config = Config {
        lens: lens::Lens::Canon24To105Reduced,
        ..Config::default()
    };
    let mut wrong = Vec::new();
    for from in [15.0, 22.0, 32.0, 45.0] {
        for phase in 0..8 {
            let mut rig = Rig::on(lens::Lens::Canon24To105Reduced, from, 0.0, config, 0);
            rig.run(10_000 + phase * 66);
            let mut lowest = 1.0_f64;
            for _ in 0..600 {
                rig.run(66);
                lowest = lowest.min(rig.lens.get());
            }
            rig.zoom_to(67.0, 1500);
            rig.run(20_000);
            if lowest < 0.99 || rig.away() > 0.5 {
                wrong.push(format!(
                    "{from}: down to {lowest:.3}, then {:.1}",
                    rig.away()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
}

#[test]
fn turned_away_while_the_canon_zooms_in_the_face_is_sharp_when_it_returns() {
    let mut blurred = Vec::new();
    for (to, detail) in [(105.0, 1.0), (70.0, 1.0), (105.0, 0.7), (70.0, 0.7)] {
        for by_hand in [true, false] {
            for turned in [5, 15, 40] {
                for off in [-0.08, -0.06, -0.05, -0.03, 0.0, 0.03, 0.05, 0.06, 0.08] {
                    let mut rig = Rig::canon(24.0, 0.0, true);
                    rig.detail = detail;
                    rig.engine.set_on(by_hand);
                    rig.lens.set(rig.best() + off);
                    rig.run(300);
                    rig.engine.set_on(true);
                    rig.run(20_000);
                    rig.back = Some(0.0);
                    rig.zoom_to(to, 1500);
                    rig.run(turned * 1000);
                    rig.back = None;
                    rig.run(20_000);
                    if rig.away() > 1.0 {
                        let away = rig.away();
                        blurred.push(format!(
                            "{to} {detail} {off} {by_hand} {turned} s: {away:.1}"
                        ));
                    }
                }
            }
        }
    }
    assert!(blurred.is_empty(), "{} {blurred:#?}", blurred.len());
}

#[test]
fn a_person_stays_sharp_with_the_reduced_canon_of_cam2() {
    let config = Config {
        lens: lens::Lens::Canon24To105Reduced,
        ..Config::default()
    };
    let (mut sharp, mut all, mut high) = (0, 0, 0.0_f64);
    let mut blurred = Vec::new();
    for (from, to) in [
        (67.0, 45.0),
        (45.0, 67.0),
        (32.0, 67.0),
        (67.0, 15.0),
        (15.0, 67.0),
    ] {
        for phase in 0..8 {
            let nearer = 0.1 * f64::from(phase % 4);
            let mut rig = Rig::on(lens::Lens::Canon24To105Reduced, from, 0.0, config, 0);
            rig.run(phase as u64 * 66);
            for go in 0..240 {
                rig.nearer = nearer + 0.2 * (f64::from(go) / 20.0).sin();
                if go == 120 {
                    rig.zoom_to(to, 1500);
                }
                rig.run(66);
                high = high.max(rig.lens.get());
                all += 1;
                sharp += i32::from(rig.away() < 0.5);
            }
            rig.nearer = nearer;
            rig.run(8000);
            if rig.away() > 0.5 {
                blurred.push(format!("{from}-{to} {nearer}: {:.1}", rig.away()));
            }
        }
    }
    let share = f64::from(sharp) / f64::from(all);
    println!("reduced Canon {share:.3}, lens up to {high:.3}");
    assert!(blurred.is_empty(), "{blurred:#?}");
    assert!(share > 0.85, "{share:.3}");
    assert!((0.99..=1.0).contains(&high), "{high}");
}

#[test]
fn a_person_who_comes_nearer_stays_sharp_with_the_canon_of_poprad() {
    // cam6, 30.12.2026, 19:43: the size went up by a fifth and back within seconds, at 130 mm.
    let config = Config {
        lens: lens::Lens::Canon70To200,
        ..Config::default()
    };
    let (mut sharp, mut all) = (0, 0);
    for phase in 0..8 {
        let mut rig = Rig::on(lens::Lens::Canon70To200, 130.0, 0.0, config, 0);
        rig.run(phase * 66);
        for go in 0..400 {
            rig.nearer = 0.1 - 0.1 * (f64::from(go) / 15.0).cos();
            rig.run(66);
            all += 1;
            sharp += i32::from(rig.away() < 0.5);
        }
    }
    let share = f64::from(sharp) / f64::from(all);
    println!("70-200 at 130 mm {share:.3}");
    assert!(share > 0.95, "{share:.3}");
}

#[test]
fn a_face_that_moves_sideways_fast_does_not_start_a_search() {
    // cam5, 31.12.2026, 23:16, at 188 mm: sharp for 16 s, then the head went at 300 to 670 pixels a
    // second. That took half of the sharpness and more, and the lens searched for 11 s.
    let (mut all, mut blurred, mut pictures) = (0, 0, 0);
    for mm in [120.0, 188.0] {
        for mut rig in [
            Rig::new(mm, 0.0),
            Rig::on(
                lens::Lens::Canon70To200,
                mm,
                0.0,
                Config {
                    lens: lens::Lens::Canon70To200,
                    ..Config::default()
                },
                0,
            ),
        ] {
            rig.run(20_000);
            let (mut moves, mut worst, mut last) = (0, 0.0_f64, rig.lens.get());
            for _ in 0..8 {
                // Speed and detail every 0.3 s from 23:16:53.2, and then 3 s of calm.
                let fast = [
                    (110.0, 0.46),
                    (294.0, 0.25),
                    (666.0, 0.35),
                    (209.0, 0.8),
                    (94.0, 0.7),
                    (181.0, 0.4),
                    (576.0, 0.25),
                    (332.0, 0.22),
                    (249.0, 0.02),
                    (462.0, 0.02),
                    (557.0, 0.02),
                    (130.0, 0.1),
                    (260.0, 0.5),
                    (315.0, 0.8),
                ];
                for (across, detail) in fast.into_iter().chain([(20.0, 1.0); 10]) {
                    (rig.across, rig.detail) = (across, detail);
                    for _ in 0..9 {
                        rig.frame();
                        moves += i32::from(rig.lens.get() != last);
                        last = rig.lens.get();
                        worst = worst.max(rig.away());
                        pictures += 1;
                        blurred += i32::from(rig.away() > 0.5);
                    }
                }
            }
            println!("sideways, {mm} mm: {moves} moves in a minute, worst {worst:.2}");
            all += moves;
        }
    }
    println!("sideways, {blurred} of {pictures} pictures more than half a width away");
    // Without the rule 70 moves and 199 pictures. Slow soft pictures still move the lens.
    assert!(blurred < 50, "{blurred} of {pictures}");
    assert!(all < 40, "{all} moves in four minutes");
}

#[test]
fn a_true_blur_is_repaired_also_while_the_face_goes_to_and_fro() {
    // Never slow: then the speed is no excuse for ever.
    for (mm, off) in [(120.0, 1.5), (120.0, -1.5), (188.0, 1.5), (188.0, -1.5)] {
        let mut rig = Rig::new(mm, 0.0);
        rig.run(20_000);
        rig.across = 400.0;
        rig.offset = off * rig.width();
        rig.run(12_000);
        println!("to and fro, {mm} mm, {off}: {:.2} away", rig.away());
        assert!(rig.away() < 0.6, "{mm}, {off}: {:.2}", rig.away());
    }
}

#[test]
fn a_true_blur_is_repaired_while_fast_and_slow_moments_change() {
    // Every slow moment is too short to be sure of a blur, so the fast ones must not put it off
    // for ever.
    for mm in [120.0, 188.0] {
        let mut rig = Rig::new(mm, 0.0);
        rig.run(20_000);
        rig.offset = 1.5 * rig.width();
        for _ in 0..6 {
            for (across, ms) in [(400.0, 1000), (20.0, 400)] {
                rig.across = across;
                rig.run(ms);
            }
        }
        println!("fast and slow, {mm} mm: {:.2} away", rig.away());
        assert!(rig.away() < 0.6, "{mm}: {:.2}", rig.away());
    }
}

#[test]
fn a_look_beside_ends_when_the_camera_goes_on_air_also_with_a_fast_face() {
    let mut rig = soft(OnAir::Preview, 0.7);
    let from = rig.lens.get();
    while (rig.lens.get() - from).abs() < 0.5 * rig.width() {
        rig.frame();
        assert!(rig.now < 30_000, "it never looks");
    }
    rig.across = 400.0;
    rig.run(66);
    rig.engine.set_on_air(OnAir::Program);
    rig.run(200);
    for _ in 0..30 {
        rig.frame();
        assert!(rig.away() < 0.5, "{:.2} away", rig.away());
    }
}

#[test]
fn the_first_look_at_another_person_does_not_wait_for_a_fast_face() {
    let sharp_after = |across| {
        let mut rig = Rig::new(150.0, 0.0);
        rig.run(10_000);
        rig.offset = 1.5 * rig.width();
        rig.engine.another_person();
        rig.frame();
        rig.across = across;
        let (from, mut blurred) = (rig.now, 0);
        for _ in 0..150 {
            rig.frame();
            if rig.away() > 0.5 {
                blurred = rig.now - from;
            }
        }
        assert!(blurred < 4000, "never sharp at {across}");
        blurred
    };
    let (still, fast) = (sharp_after(0.0), sharp_after(400.0));
    assert!(fast <= still + 100, "{fast} ms, standing {still} ms");
}

#[test]
fn a_smeared_face_does_not_teach_the_panel_what_is_sharp() {
    // Also when it is fast for so long that the pictures are believed again.
    for ms in [1400, 6000] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.run(20_000);
        let quality = |rig: &Rig| rig.engine.report().quality.unwrap();
        assert!(quality(&rig) > 0.95);
        (rig.across, rig.detail) = (400.0, 0.25);
        rig.run(ms);
        (rig.across, rig.detail) = (0.0, 0.5);
        rig.run(1000);
        println!("half as sharp as before, {ms} ms: {:.2}", quality(&rig));
        assert!(quality(&rig) < 0.65, "{ms}: {:.2}", quality(&rig));
    }
}

#[test]
fn a_search_does_not_stand_at_a_blurred_place_while_the_face_is_fast() {
    for (mm, off) in [(120.0, 1.2), (120.0, -1.2), (188.0, 1.2), (188.0, -1.2)] {
        let mut rig = Rig::new(mm, 0.0);
        rig.run(20_000);
        rig.engine.set_on_air(OnAir::Program);
        rig.offset = off * rig.width();
        let (from, blurred) = (rig.lens.get(), rig.away());
        // The search begins on the wrong side or on the right one, and then the face goes.
        while (rig.lens.get() - from).abs() < 0.5 * rig.width() {
            rig.frame();
            assert!(rig.now < 60_000, "it never searches");
        }
        rig.across = 400.0;
        rig.run(200);
        for _ in 0..30 {
            rig.frame();
            let away = rig.away();
            assert!(
                away < blurred + 0.1,
                "{mm}, {off}: {away:.2} instead of {blurred:.2}"
            );
        }
    }
}

#[test]
fn what_a_fast_face_shows_before_its_speed_is_known_starts_no_look() {
    // The speed comes with the next detection, up to 264 ms after the head has gone.
    let mut moves = 0;
    for phase in 0..8 {
        let mut rig = Rig::new(150.0, 0.0);
        rig.engine.set_on_air(OnAir::Preview);
        rig.run(20_000 + phase * 33);
        let taken = rig.lens.taken.get();
        for _ in 0..6 {
            for (across, detail, ms) in [(0.0, 0.08, 264), (400.0, 0.08, 400), (0.0, 1.0, 2500)] {
                (rig.across, rig.detail) = (across, detail);
                rig.run(ms);
            }
        }
        moves += rig.lens.taken.get() - taken;
    }
    println!("unknown speed: {moves} moves for 48 heads");
    assert!(moves < 10, "{moves}");
}

#[test]
fn pictures_whose_clock_begins_anew_are_believed() {
    let repaired = |fast| {
        let mut rig = Rig::new(150.0, 0.0);
        rig.now = 3_600_000;
        rig.run(20_000);
        rig.across = if fast { 400.0 } else { 0.0 };
        rig.run(300);
        rig.across = 0.0;
        rig.now = 1000;
        rig.read = (rig.mm, 0, None);
        rig.run(20_000);
        rig.offset = 1.5 * rig.width();
        let from = rig.now;
        while rig.away() > 0.6 {
            rig.frame();
            assert!(rig.now < from + 20_000, "never sharp");
        }
        rig.now - from
    };
    let (still, fast) = (repaired(false), repaired(true));
    assert!(fast <= still + 300, "{fast} ms instead of {still}");
}

#[test]
fn a_fast_moment_does_not_call_a_test_move_back() {
    let moves = |across| {
        let mut all = 0;
        for phase in 0..12 {
            let mut rig = Rig::new(150.0, 0.0);
            rig.run(10_000);
            // So it is not sure any more, and makes test moves.
            rig.offset = 0.85 * rig.width();
            rig.run(phase * 66);
            let taken = rig.lens.taken.get();
            for _ in 0..8 {
                rig.across = across;
                rig.run(200);
                rig.across = 0.0;
                rig.run(300);
            }
            all += rig.lens.taken.get() - taken;
        }
        all
    };
    let (still, fast) = (moves(0.0), moves(400.0));
    println!("test moves: {fast}, standing {still}");
    assert!(still > 9 && fast <= still + 6, "{fast}, standing {still}");
}

#[test]
fn after_a_zoom_a_fast_face_is_not_learnt_from_either() {
    let mut worst = 0.0_f64;
    for phase in 0..8 {
        let mut rig = Rig::new(120.0, 0.0);
        rig.run(10_000 + phase * 66);
        rig.across = 400.0;
        rig.detail = 0.3;
        rig.zoom_to(180.0, 1500);
        // Until the end of the zoom is known, and then for as long as the rule holds.
        rig.run(1300);
        for _ in 0..40 {
            rig.frame();
            worst = worst.max(rig.away());
        }
    }
    println!("fast after a zoom: {worst:.2} away");
    assert!(worst < 0.5, "{worst:.2}");
}

#[test]
fn the_jitter_of_the_size_does_not_move_the_long_canon() {
    // Somebody stands still, and the detector sees them 2.5 % bigger or smaller every 130 ms.
    let config = Config {
        lens: lens::Lens::Canon70To200,
        ..Config::default()
    };
    for mm in [130.0, 200.0] {
        let mut random = 7_u32;
        let mut rig = Rig::on(lens::Lens::Canon70To200, mm, 0.0, config, 0);
        let (mut way, mut worst, mut last) = (0.0, 0.0_f64, rig.lens.get());
        let mut moves = 0;
        for _ in 0..900 {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            rig.head = 1.0 + 0.025 * (f64::from(random >> 16) / 32_768.0 - 1.0) * 1.73;
            rig.run(132);
            let by = (rig.lens.get() - last).abs();
            (way, last) = (way + by, rig.lens.get());
            moves += i32::from(by > 0.0);
            worst = worst.max(rig.away());
        }
        println!("jitter {mm}: {moves} moves in 2 minutes, way {way:.3}, worst {worst:.2}");
        assert!(moves < 30 && worst < 0.7, "{mm}: {moves}, {worst:.2}");
    }
}

#[test]
fn switched_on_far_out_of_focus_before_a_visible_person_the_long_canon_comes_back() {
    let config = Config {
        lens: lens::Lens::Canon70To200,
        ..Config::default()
    };
    let mut lost = Vec::new();
    for mm in [70.0, 85.0, 100.0, 140.0] {
        for start in [0.56, 0.58, 0.60, 0.62] {
            let mut rig = Rig::on(lens::Lens::Canon70To200, mm, 0.0, config, 0);
            rig.engine.set_on(false);
            rig.vanishes = 12.0;
            rig.lens.set(start);
            rig.run(3000);
            rig.engine.set_on(true);
            rig.run(20_000);
            if rig.away() > 0.7 {
                lost.push(format!("{mm} from {start}: {:.1}", rig.away()));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// Poprad, 30.12.2026: switched on at 140 mm with the lens at 0.64 to 0.66 it never came back.
#[test]
fn switched_on_in_a_complete_blur_it_goes_where_somebody_can_be_sharp() {
    let (canon, lumix) = (lens::Lens::Canon70To200, lens::Lens::Lumix100To300);
    let mut slow = Vec::new();
    for (on, mms, starts) in [
        (canon, [100.0, 140.0, 200.0], [0.56, 0.65, 0.70, 0.86, 0.95]),
        (lumix, [120.0, 188.0, 290.0], [0.70, 0.75, 0.80, 0.95, 0.98]),
    ] {
        let config = Config {
            lens: on,
            ..Config::default()
        };
        for (mm, start) in mms.into_iter().flat_map(|mm| starts.map(|s| (mm, s))) {
            // The face is found in every blur, or only near the sharp place. And somebody was sharp
            // before, or nobody yet.
            for (vanishes, ms) in [(f64::INFINITY, 2500), (12.0, 6000)] {
                for known in [true, false] {
                    let mut rig = Rig::on(on, mm, 0.0, config, 0);
                    rig.engine.set_on(false);
                    if !known {
                        rig.engine = Engine::new(Handle(rig.lens.clone()), config);
                    }
                    rig.vanishes = vanishes;
                    rig.lens.set(start);
                    rig.run(3000);
                    rig.engine.set_on(true);
                    rig.run(ms);
                    if rig.away() > 0.7 {
                        slow.push(format!("{mm} from {start}, {vanishes}, {known}"));
                    }
                }
            }
        }
    }
    assert!(slow.is_empty(), "{} of 60: {slow:#?}", slow.len());
}

/// Third review of pull request 44: somebody who stands much nearer than usual was not found any more.
#[test]
fn switched_on_in_a_complete_blur_it_finds_somebody_far_from_the_usual_place_too() {
    let mut lost = Vec::new();
    let all = [
        (lens::Lens::Canon70To200, 140.0),
        (lens::Lens::Canon70To200, 100.0),
        (lens::Lens::Canon24To105, 105.0),
    ];
    for (on, mm) in all {
        let config = Config {
            lens: on,
            ..Config::default()
        };
        for nearer in [0.08, 0.12, 0.16] {
            // From before them, where the lens stands before everything that is usual, it gets only as
            // near as 0.09 before the usual place: that limit is older.
            let starts: &[f64] = if nearer < 0.1 {
                &[-8.0, -5.0, 5.0, 8.0]
            } else {
                &[5.0, 8.0]
            };
            for widths in starts {
                let mut rig = Rig::on(on, mm, 0.0, config, 0);
                rig.engine.set_on(false);
                rig.engine = Engine::new(Handle(rig.lens.clone()), config);
                rig.offset = -nearer;
                rig.lens.set(rig.best() + widths * rig.width());
                rig.run(3000);
                rig.engine.set_on(true);
                rig.run(16_000);
                if rig.away() > 0.7 {
                    lost.push(format!("{mm} mm, {nearer}, {widths}: {:.0}", rig.away()));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} of 24: {lost:#?}", lost.len());
}

/// Fourth review of pull request 44: the face is found only near the sharp place, and the lens left it
/// for the usual place.
#[test]
fn a_face_that_goes_on_the_way_to_the_usual_place_brings_the_lens_back() {
    let mut lost = Vec::new();
    for (on, mm) in [
        (lens::Lens::Lumix100To300, 290.0),
        (lens::Lens::Lumix100To300, 200.0),
        (lens::Lens::Canon70To200, 200.0),
        (lens::Lens::Canon70To200, 140.0),
    ] {
        let config = Config {
            lens: on,
            ..Config::default()
        };
        for off in [-0.04, 0.04] {
            for widths in [-8.0, -4.0, 4.0, 8.0] {
                if mm == 290.0 && f64::abs(widths) > 5.0 {
                    // It was never found there: eight widths are 0.03 of the travel, and the face is lost
                    // at once.
                    continue;
                }
                for again in [false, true] {
                    let mut rig = Rig::on(on, mm, 0.0, config, 0);
                    rig.engine.set_on(false);
                    rig.engine = Engine::new(Handle(rig.lens.clone()), config);
                    rig.vanishes = 12.0;
                    rig.offset = off;
                    rig.lens.set(rig.best() + widths * rig.width());
                    rig.run(3000);
                    rig.engine.set_on(true);
                    rig.run(1600);
                    if again {
                        // HFR in the middle of the search.
                        rig.engine.look_again();
                    }
                    rig.run(18_000);
                    if rig.away() > 0.7 {
                        lost.push(format!("{on:?} {mm}, {off}, {widths}, {again}"));
                    }
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} of 56: {lost:#?}", lost.len());
}

#[test]
fn a_lens_that_is_recognised_right_after_switching_on_still_may_search() {
    // Switching on allows one search over the whole way, and only the operator can allow another.
    let (wide, long) = (lens::Lens::Canon16To35, lens::Lens::Canon24To105);
    let set = |lens| Config {
        lens,
        ..Config::default()
    };
    let mut lost = Vec::new();
    for (on_camera, told, mm) in [(long, wide, 50.0), (long, wide, 105.0)] {
        for away in [-4.0, 4.0] {
            for after in [33, 500, 1000] {
                let mut rig = Rig::on(on_camera, mm, 0.0, set(told), 0);
                rig.engine.set_on(false);
                let start = rig.best() + away * rig.width();
                rig.lens.set(start.clamp(0.1, 0.97));
                rig.run(1000);
                rig.engine.set_on(true);
                rig.run(after);
                rig.engine.set_config(set(on_camera));
                rig.run(12_000);
                if rig.away() > 0.7 {
                    lost.push(format!("{mm} mm, {away}, {after} ms: {:.1}", rig.away()));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

#[test]
fn a_recognised_lens_leaves_the_focus_that_the_operator_chose() {
    let (wide, long) = (lens::Lens::Canon16To35, lens::Lens::Canon24To105);
    let set = |lens| Config {
        lens,
        ..Config::default()
    };
    let mut stayed = 0;
    for (on_camera, told, to) in [(wide, long, 18.0), (long, wide, 45.0)] {
        for face in [true, false] {
            // The hand rests so long before the zoom, and the lens is recognised so long after it.
            for (rests, after) in [(600, 1400), (3000, 300), (3000, 1400), (6000, 1000)] {
                // With and without the change of the lens.
                let moved = [true, false].map(|seen| {
                    let mut rig = Rig::on(on_camera, 30.0, 0.0, set(told), 0);
                    rig.face = face;
                    rig.run(3000);
                    rig.lens.set(rig.lens.get() - rig.width());
                    rig.run(rests);
                    rig.zoom_to(to, 600);
                    rig.run(after);
                    let hand = rig.lens.get();
                    if seen {
                        rig.engine.set_config(set(on_camera));
                    }
                    rig.run(8000);
                    (rig.lens.get() - hand).abs() / rig.width()
                });
                let case = format!("{to} mm, {face}, {rests}, {after} ms: {moved:.2?} widths");
                // After a long zoom right after the hand nobody knows what they chose.
                assert!(moved[0] < 0.3 || moved[1] > 0.3, "{case}");
                stayed += u32::from(moved[1] < 0.3);
            }
        }
    }
    assert!(stayed >= 8, "only {stayed} of 16 tell something");
}

#[test]
fn the_canon_is_never_sent_to_an_end() {
    // At an end the scale of the lens shifts. Here the person walks until they would be sharp there.
    for (start, nearer) in [(0.96, -0.8), (0.05, 4.0)] {
        let mut rig = Rig::canon(105.0, 0.0, true);
        rig.offset = start - START;
        rig.lens.set(start);
        rig.run(3000);
        let (mut low, mut high) = (1.0_f64, 0.0_f64);
        for i in 0..=300 {
            rig.nearer = nearer * f64::from(i) / 300.0;
            rig.run(66);
            (low, high) = (low.min(rig.lens.get()), high.max(rig.lens.get()));
        }
        assert!(low >= 0.0199 && high <= 0.9801, "{low:.4} to {high:.4}");
        // It did go there, as far as it may.
        assert!(low < 0.021 || high > 0.979, "{low:.4} to {high:.4}");
    }
}

#[test]
fn after_a_zoom_the_person_is_sharp_again() {
    for error in [-0.003, 0.0, 0.003] {
        let mut rig = Rig::new(150.0, error);
        for mm in [230.0, 120.0, 200.0, 280.0, 180.0, 110.0] {
            rig.zoom_to(mm, 2500);
            rig.run(4000);
            assert!(
                rig.away() < 0.8,
                "error {error}, {mm} mm: {:.2}",
                rig.away()
            );
            rig.run(5000);
            assert!(
                rig.away() < 0.7,
                "error {error}, {mm} mm: {:.2} later",
                rig.away()
            );
        }
    }
}

#[test]
fn soon_after_the_zoom_rests_the_picture_is_sharp() {
    // The usual lens, and ones that drift less, more, or stay deaf for longer.
    for (deaf, drift) in [
        (600, 0.00024),
        (600, 0.0001),
        (600, 0.0005),
        (1000, 0.0),
        (1500, 0.00024),
        (2000, 0.0001),
    ] {
        for (from, to) in [
            (110.0, 200.0),
            (200.0, 110.0),
            (150.0, 280.0),
            (280.0, 150.0),
        ] {
            for ms in [600, 1500, 5000] {
                let mut rig = Rig::new(from, 0.0);
                rig.lens.deaf.set(deaf);
                rig.lens.drift.set(drift);
                rig.zoom_to(to, ms);
                // The last zoom reading is up to 0.5 s old.
                rig.run(deaf + 900);
                let case = format!("deaf {deaf}, drift {drift}, {from} to {to} in {ms} ms");
                // At least 70 % sharp.
                assert!(rig.away() < 0.65, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn many_short_zooms_do_not_make_it_give_up() {
    let mut rig = Rig::new(150.0, 0.0);
    for mm in [170.0, 160.0, 190.0, 175.0, 210.0, 180.0] {
        rig.zoom_to(mm, 400);
        rig.run(500);
    }
    rig.run(3000);
    assert!(rig.away() < 0.7, "{:.2}", rig.away());
}

#[test]
fn zooming_and_walking_at_once_ends_sharp() {
    let mut rig = Rig::new(150.0, 0.002);
    rig.nearer = 0.15;
    rig.zoom_to(220.0, 2500);
    rig.run(6000);
    assert!(rig.away() < 0.8, "{:.2}", rig.away());
    rig.nearer = -0.1;
    rig.zoom_to(130.0, 2500);
    rig.run(6000);
    assert!(rig.away() < 0.8, "{:.2}", rig.away());
}

#[test]
fn the_focus_of_the_operator_after_a_zoom_stays() {
    // Without a face, and with the face in the picture all the time.
    for face in [false, true] {
        for (from, to) in [(150.0, 231.0), (290.0, 200.0), (200.0, 120.0)] {
            let mut rig = Rig::new(from, 0.0);
            rig.face = face;
            rig.zoom_to(to, 1500);
            // The operator turns the focus for a second, the last time right after the zoom.
            for i in 0..10 {
                rig.lens.set(rig.best() + 0.02 - 0.002 * f64::from(i + 1));
                rig.run(100);
            }
            rig.run(3000);
            rig.face = true;
            for _ in 0..20 {
                rig.run(300);
                assert!(
                    rig.away() < 0.5,
                    "{from} to {to}, face {face}: {:.2}",
                    rig.away()
                );
            }
        }
    }
}

#[test]
fn without_a_face_the_focus_goes_along_with_the_zoom() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.face = false;
    rig.run(500);
    rig.zoom_to(231.0, 2500);
    rig.run(800);
    assert!(rig.away() < 0.5, "{:.2}", rig.away());
}

#[test]
fn switched_on_with_unknown_play_a_small_zoom_moves_little() {
    for (reached_from, on) in [(290.0, 197.0), (103.0, 203.0)] {
        let mut rig = Rig::new(reached_from, 0.0);
        rig.zoom_to(200.0, 2500);
        rig.run(5000);
        rig.engine.set_on(false);
        rig.engine.set_on(true);
        rig.run(4000);
        rig.zoom_to(on, 600);
        for _ in 0..20 {
            rig.run(300);
            assert!(rig.away() < 0.8, "from {reached_from}: {:.2}", rig.away());
        }
    }
}

#[test]
fn zoomed_while_off_it_starts_from_the_lens() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.engine.set_on(false);
    rig.zoom_to(231.0, 1500);
    rig.lens.set(rig.best());
    rig.engine.set_on(true);
    for _ in 0..20 {
        rig.run(300);
        assert!(rig.away() < 0.8, "{:.2}", rig.away());
    }
}

#[test]
fn a_focus_chosen_just_before_a_zoom_is_kept() {
    for gap in [300, 500, 700, 1000, 1300, 1600, 2500] {
        for phase in 0..5 {
            // Not so far off that the person is lost in the narrower range of the longer zoom.
            for (mm, step, most) in [(160.0, 0.003, 0.004), (231.0, 0.0004, 0.003)] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.run(phase * 100);
                for i in 1..=10 {
                    rig.lens.set(rig.best() - step * f64::from(i));
                    rig.run(100);
                }
                rig.run(gap);
                let chosen = rig.lens.get() - rig.real.focus();
                if mm > 200.0 && gap < 1300 {
                    // The zoom is read too late to tell which of the two moved the lens.
                    continue;
                }
                rig.zoom_to(mm, 600);
                for ms in [1500, 5000] {
                    rig.run(ms);
                    let off = rig.lens.get() - rig.real.focus() - chosen;
                    assert!(
                        // Zoomed far soon after, it may look for the person by itself.
                        off.abs() < most || (mm > 200.0 && rig.away() < 1.0),
                        "{mm} mm, gap {gap}, phase {phase}: {off:.4}"
                    );
                }
            }
        }
    }
}

#[test]
fn nobody_pulls_the_lens_out_of_a_hand_that_also_touches_the_zoom() {
    for mm in [153.0, 190.0] {
        for (at, phase) in (0..32).map(|n| (15 + n % 2 * 5, n / 2)) {
            let mut rig = Rig::new(150.0, 0.0);
            rig.run(u64::from(phase) * 33);
            for i in 1..=40_u32 {
                rig.lens.set(START - 0.001 * f64::from(i));
                if i == at {
                    rig.mm = mm;
                }
                let before = rig.lens.taken.get();
                rig.run(100);
                let pulled = rig.lens.taken.get() != before;
                assert!(i < 5 || !pulled, "{mm} mm at {at}, phase {phase}: step {i}");
            }
        }
    }
}

#[test]
fn a_lens_that_obeys_only_now_and_then_is_not_a_hand() {
    for (from, to) in [
        (110.0, 200.0),
        (200.0, 110.0),
        (150.0, 280.0),
        (280.0, 150.0),
    ] {
        for phase in 0..8 {
            let mut rig = Rig::new(from, 0.002);
            rig.lens.moody.set(1500);
            rig.run(phase * 66);
            rig.nearer = 0.05;
            rig.zoom_to(to, 1500);
            rig.run(2500);
            assert!(
                rig.away() < 0.8,
                "{from} to {to}, phase {phase}: {:.2}",
                rig.away()
            );
        }
    }
}

#[test]
fn a_hand_on_the_focus_after_a_zoom_is_noticed() {
    // One quick turn, and slow ones, at every time between two readings.
    // The zoom is read up to 0.5 s late, and the lens drifts. So any earlier nobody can tell.
    for after in [1000, 1400, 1800, 3000] {
        for phase in 0..8 {
            for steps in [1, 8, 15] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.zoom_to(200.0, 1500);
                rig.run(after + phase * 66);
                let from = rig.lens.get();
                let case = format!("{after} ms, phase {phase}, {steps} steps");
                for i in 1..=steps {
                    rig.lens.set(from - 0.03 * f64::from(i) / f64::from(steps));
                    let before = rig.lens.taken.get();
                    rig.run(100);
                    let pulled = rig.lens.taken.get() != before;
                    assert!(i < 4 || !pulled, "{case}: pulled at step {i}");
                }
                rig.lens.set(from - 0.03);
                rig.run(4000);
                let off = rig.lens.get() - (from - 0.03);
                assert!(off.abs() < 0.004, "{case}: {off:.4}");
            }
        }
    }
}

#[test]
fn a_zoom_while_it_was_off_does_not_hide_the_hand() {
    for after in [300, 600, 900] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.engine.set_on(false);
        rig.zoom_to(200.0, 1500);
        rig.run(5000);
        rig.lens.set(rig.best());
        rig.engine.set_on(true);
        rig.run(after);
        let from = rig.lens.get();
        for i in 1..=20 {
            rig.lens.set(from - 0.002 * f64::from(i));
            let before = rig.lens.taken.get();
            rig.run(100);
            let pulled = rig.lens.taken.get() != before;
            assert!(i < 5 || !pulled, "after {after} ms: pulled at step {i}");
        }
    }
}

/// It had to start over without knowing the sharp position: found again, if not at the very top.
const FOUND: f64 = 1.1;
const ZOOMS: [(f64, f64); 4] = [
    (110.0, 200.0),
    (200.0, 110.0),
    (150.0, 280.0),
    (280.0, 150.0),
];

#[test]
fn one_lost_reading_after_a_zoom_does_not_leave_it_blurred() {
    for deaf in [600, 1500, 2000] {
        for (from, to) in ZOOMS {
            for phase in 0..8 {
                let mut rig = Rig::new(from, 0.0);
                rig.lens.deaf.set(deaf);
                rig.run(phase * 66);
                rig.zoom_to(to, 1500);
                rig.run(300);
                rig.lens.lost.set(true);
                rig.run(8000);
                let case = format!("deaf {deaf}, {from} to {to}, phase {phase}");
                assert!(rig.away() < FOUND, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn switched_on_right_after_a_zoom_it_gets_sharp() {
    for (deaf, after) in [(600, 600), (1500, 600), (2000, 600), (2000, 1500)] {
        for (from, to) in ZOOMS {
            for phase in 0..8 {
                let mut rig = Rig::new(from, 0.0);
                rig.lens.deaf.set(deaf);
                rig.engine.set_on(false);
                rig.run(phase * 66);
                rig.zoom_to(to, 1500);
                rig.run(after);
                rig.engine.set_on(true);
                rig.run(8000);
                let case = format!("deaf {deaf}, on after {after}, {from} to {to}, phase {phase}");
                assert!(rig.away() < FOUND, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn a_second_zoom_after_a_walk_is_not_taken_for_a_hand() {
    for to in [210.0, 220.0, 235.0] {
        for phase in 0..16 {
            let mut rig = Rig::new(150.0, 0.0);
            rig.lens.drift.set(0.0006);
            rig.zoom_to(200.0, 1500);
            rig.run(3000);
            for i in 1..=20 {
                rig.nearer = 0.01 * f64::from(i);
                rig.run(100);
            }
            rig.run(1000 + phase * 66);
            rig.zoom_to(to, 1500);
            rig.run(8000);
            assert!(
                rig.away() < 0.8,
                "{to} mm, phase {phase}: {:.2}",
                rig.away()
            );
        }
    }
}

#[test]
fn a_second_turn_just_before_a_zoom_is_not_undone() {
    // The lens is read five times a second then, so an earlier zoom hides the second turn.
    for gap in [250, 400] {
        for phase in 0..8 {
            let mut rig = Rig::new(150.0, 0.0);
            rig.run(phase * 66);
            rig.lens.set(START - 0.03);
            rig.run(1400);
            rig.lens.set(START - 0.045);
            rig.run(gap);
            let chosen = rig.lens.get() - rig.real.focus();
            rig.zoom_to(155.0, 300);
            rig.run(5000);
            let off = rig.lens.get() - rig.real.focus() - chosen;
            assert!(off.abs() < 0.005, "gap {gap}, phase {phase}: {off:.4}");
        }
    }
}

#[test]
fn turned_sharp_and_then_zoomed_far_it_does_not_stay_blurred() {
    for (turn, pause) in [(10, 300), (10, 600), (20, 600)] {
        for phase in 0..16 {
            let mut rig = Rig::new(150.0, 0.0);
            rig.run(phase * 33);
            for i in (0..turn).rev() {
                let left = f64::from(i) / f64::from(turn);
                rig.lens.set(rig.best() + 0.03 * left);
                rig.run(100);
            }
            rig.run(pause);
            rig.zoom_to(260.0, 1500);
            rig.run(9000);
            let case = format!("{turn} steps, {pause} ms, phase {phase}");
            assert!(rig.away() < FOUND, "{case}: {:.2}", rig.away());
        }
    }
}

#[test]
fn a_zoom_that_drags_the_lens_along_is_not_the_operator() {
    // cam5 on 23.12.2026, 136 to 177 mm: the lens was found elsewhere again and again, and the
    // last of it was taken for the hand of the operator. It stayed blurred for a minute.
    for stops in [
        [150.0, 163.0, 177.0],
        [150.0, 177.0, 140.0],
        [160.0, 177.0, 136.0],
    ] {
        let mut seed = 7_u64;
        // A number from 0 to 1, the same ones every time.
        let mut any = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f64 / f64::from(1 << 24)
        };
        let mut blurred = Vec::new();
        for case in 0..800 {
            let mut rig = Rig::new(136.0, 0.06 * any() - 0.03);
            rig.run((any() * 500.0) as u64);
            // Turned in several goes, and the lens is not dragged along evenly.
            for stop in stops {
                // It starts with a jerk, sooner than the zoom is told.
                rig.lens.set(rig.lens.get() + 0.004 * any());
                rig.run((any() * 600.0) as u64);
                rig.lens.drift.set(0.0004 * any());
                rig.zoom_to(stop, 300 + (any() * 1200.0) as u64);
                rig.run((any() * 1200.0) as u64);
            }
            rig.run(6000);
            if rig.away() > 0.8 {
                blurred.push(case);
            }
        }
        // A long drag cannot be told from a hand. It was 10 when the zoom was counted in parts.
        assert!(blurred.len() <= 2, "{stops:?}: blurred {blurred:?}");
    }
}

#[test]
fn a_focus_turned_between_two_zooms_is_kept() {
    for wait in [900, 1200, 1800] {
        for hold in [100, 400, 800] {
            for phase in 0..16 {
                let mut rig = Rig::new(136.0, 0.0);
                rig.run(phase * 33);
                rig.zoom_to(177.0, 1500);
                rig.run(wait);
                for _ in 0..5 {
                    rig.lens.set(rig.lens.get() - 0.003);
                    rig.run(100);
                }
                rig.run(hold);
                let chosen = rig.lens.get() - rig.real.focus();
                rig.zoom_to(180.0, 300);
                rig.run(6000);
                let off = rig.lens.get() - rig.real.focus() - chosen;
                assert!(
                    off.abs() < 0.005,
                    "wait {wait}, hold {hold}, phase {phase}: {off:.4}"
                );
            }
        }
    }
}

#[test]
fn the_next_person_gets_sharp_wherever_they_stand() {
    // How big their head is nobody knows, so at a long zoom the lens has to search.
    for (mm, ms) in [(150.0, 2000), (230.0, 5000)] {
        for (nearer, head) in [
            (-0.25, 1.0),
            (-0.25, 0.85),
            (0.3, 1.15),
            (0.0, 0.85),
            (0.0, 1.15),
        ] {
            for phase in 0..8 {
                let mut rig = Rig::new(mm, 0.0);
                rig.run(phase * 66);
                (rig.nearer, rig.head) = (nearer, head);
                rig.run(ms);
                let case = format!("{mm} mm, {nearer} nearer, head {head}, phase {phase}");
                assert!(rig.away() < FOUND, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn the_next_person_with_an_unusual_head_does_not_stay_blurred() {
    // The size in the picture says the same distance or the wrong one.
    for (nearer, head) in [(0.3, 0.77), (-0.25, 1.3), (0.2, 0.85), (-0.2, 1.2)] {
        for mm in [230.0, 260.0, 290.0] {
            for phase in 0..8 {
                let mut rig = Rig::new(mm, 0.0);
                rig.run(phase * 66);
                (rig.nearer, rig.head) = (nearer, head);
                rig.engine.another_person();
                rig.run(9000);
                let case = format!("{mm} mm, {nearer} nearer, head {head}, phase {phase}");
                assert!(rig.away() < FOUND, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn the_shown_sharpness_tells_a_blurred_picture_from_a_sharp_one() {
    let mut rig = Rig::new(150.0, 0.0);
    let quality = |rig: &Rig| rig.engine.report().quality.unwrap();
    assert!(quality(&rig) > 0.85, "{}", quality(&rig));
    // Also while the zoom moves and autofocus only follows the curve.
    rig.lens.deaf.set(2000);
    rig.lens.drift.set(0.0005);
    rig.zoom_to(260.0, 1500);
    rig.run(500);
    assert!(
        rig.away() > 1.0 && quality(&rig) < 0.6,
        "{:.2} {}",
        rig.away(),
        quality(&rig)
    );
    rig.run(8000);
    assert!(quality(&rig) > 0.85, "{}", quality(&rig));
    rig.face = false;
    rig.run(100);
    assert_eq!(rig.engine.report().quality, None);
}

#[test]
fn after_a_search_the_shown_sharpness_does_not_stay_with_the_choice_of_the_operator() {
    // cam5 on 23.12.2026: turned by hand, later found sharp by itself, and it said 40 % ever since.
    let mut rig = Rig::new(150.0, 0.0);
    rig.lens.set(rig.lens.get() + 0.004);
    rig.run(5000);
    // The person is sharp elsewhere now, and the face shows less detail.
    (rig.offset, rig.detail) = (rig.offset + 0.03, 0.5);
    rig.run(20_000);
    let quality = rig.engine.report().quality.unwrap();
    assert!(rig.away() < 0.5, "{:.2}", rig.away());
    assert!(quality > 0.85, "{quality:.2}");
}

/// What the panel says and how sharp the picture really is, both `0..1`.
fn shown_and_real(rig: &Rig) -> (Option<f64>, f64) {
    (
        rig.engine.report().quality,
        1.0 / (1.0 + rig.away_in_picture().powi(2)),
    )
}

#[test]
fn the_shown_sharpness_follows_the_hand_of_the_operator() {
    let mut rig = Rig::new(150.0, 0.0);
    for i in 1..=30 {
        rig.lens.set(START + 0.001 * f64::from(i));
        rig.run(100);
        let (shown, real) = shown_and_real(&rig);
        assert!(
            (shown.unwrap() - real).abs() < 0.2,
            "step {i}: {shown:?} {real:.2}"
        );
    }
    // They let go, out of focus. As long as it stays there, nobody may call it sharp.
    for _ in 0..60 {
        rig.run(100);
        let (shown, real) = shown_and_real(&rig);
        assert!((shown.unwrap() - real).abs() < 0.25, "{shown:?} {real:.2}");
    }
}

#[test]
fn a_sharp_face_with_little_detail_is_not_called_blurred() {
    for detail in [0.5, 0.7] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.detail = detail;
        rig.engine.set_on(false);
        rig.engine.set_on(true);
        for i in 0..120 {
            rig.run(100);
            let (shown, real) = shown_and_real(&rig);
            let wrong = shown.is_some_and(|s| s < 0.7) && real > 0.9;
            assert!(!wrong, "{detail}, {i}: {shown:?} {real:.2}");
        }
        // With half of the usual detail autofocus itself is unsure for long, and says so.
        assert!(detail < 0.6 || shown_and_real(&rig).0.is_some(), "{detail}");
        // Another person with less detail: it may take a moment until that is known.
        rig.detail = detail * 0.6;
        rig.run(8000);
        let (shown, real) = shown_and_real(&rig);
        assert!(
            real < 0.9 || shown.is_none_or(|s| s > 0.7),
            "{detail}: {shown:?} {real:.2}"
        );
    }
}

#[test]
fn a_face_lost_under_the_hand_of_the_operator_is_told() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.lens.set(START + 0.02);
    rig.run(700);
    rig.face = false;
    rig.run(100);
    assert_eq!(rig.engine.report().activity, af_api::Activity::NoFace);
}

#[test]
fn a_blurred_focus_of_the_operator_does_not_turn_green_by_zooming() {
    for (from, to) in [
        (150.0, 190.0),
        (110.0, 130.0),
        (110.0, 150.0),
        (290.0, 200.0),
    ] {
        for off in [1.2, 1.5, 1.8] {
            let mut rig = Rig::new(from, 0.0);
            rig.lens.set(rig.best() + off * rig.width());
            rig.run(4000);
            rig.zoom_to(to, 1000);
            rig.run(1500);
            let mut wrong = 0;
            for _ in 0..200 {
                rig.run(100);
                let (shown, real) = shown_and_real(&rig);
                wrong += u32::from(shown.is_some_and(|s| s >= 0.75) && real < 0.5);
            }
            assert!(wrong < 15, "{from} to {to}, {off} off: {wrong}");
        }
    }
}

#[test]
fn a_sharp_face_stays_sharp_on_the_panel_when_it_is_zoomed() {
    for (from, to) in ZOOMS {
        let mut rig = Rig::new(from, 0.0);
        rig.zoom_to(to, 1500);
        rig.run(1800);
        for i in 0..80 {
            rig.run(100);
            let (shown, real) = shown_and_real(&rig);
            let wrong = shown.is_some_and(|s| s < 0.75) && real > 0.9;
            assert!(!wrong, "{from} to {to}, {i}: {shown:?} {real:.2}");
        }
    }
}

#[test]
fn while_walking_and_zooming_it_gets_sharp_if_the_zoom_changes_the_detail_or_not() {
    for coarser in [0.0, 0.75] {
        for (from, to) in ZOOMS {
            for phase in 0..8 {
                let mut rig = Rig::new(from, 0.001);
                rig.coarser = coarser;
                rig.run(4000 + phase * 66);
                rig.nearer = -0.1;
                rig.zoom_to(to, 1500);
                rig.run(8000);
                let case = format!("power {coarser}, {from} to {to}, phase {phase}");
                assert!(rig.away() < 0.8, "{case}: {:.2}", rig.away());
                // And it stays there, also when nobody is seen for a while.
                rig.face = false;
                rig.run(5000);
                assert!(rig.away() < FOUND, "{case}, no face: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn switched_on_at_a_long_zoom_it_settles_also_after_zooming_out() {
    for coarser in [0.0, 0.75] {
        for to in [110.0, 150.0, 180.0] {
            for phase in 0..8 {
                let mut rig = Rig::new(150.0, 0.0);
                rig.coarser = coarser;
                rig.engine.set_on(false);
                rig.zoom_to(290.0, 1500);
                rig.run(3000);
                rig.lens.set(rig.best());
                rig.engine.set_on(true);
                rig.run(3000 + phase * 66);
                rig.face = false;
                rig.nearer = 0.1;
                rig.zoom_to(to, 1500);
                rig.run(1000);
                rig.face = true;
                rig.run(6000);
                let mut blurred = 0;
                for _ in 0..50 {
                    rig.run(100);
                    blurred += u32::from(rig.away() > FOUND);
                }
                assert!(
                    blurred < 10,
                    "power {coarser}, to {to}, phase {phase}: {blurred}"
                );
            }
        }
    }
}

#[test]
fn focusing_by_hand_the_panel_learns_what_is_sharp_and_tells_it() {
    for detail in [0.6, 1.0, 2.0] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.engine = Engine::new(Handle(rig.lens.clone()), Config::default());
        rig.detail = detail;
        let taken = rig.lens.taken.get();
        let turn = |rig: &mut Rig, from: f64, to: f64| {
            for i in 1..=20 {
                let share = f64::from(i) / 20.0;
                rig.lens.set(START + from + (to - from) * share);
                rig.run(66);
            }
            rig.run(500);
        };
        rig.lens.set(START + 0.03);
        rig.run(2000);
        // Blurred all the time: nobody knows how sharp it could be.
        assert_eq!(rig.engine.report().quality, None);
        turn(&mut rig, 0.03, 0.0);
        turn(&mut rig, 0.0, -0.02);
        let (shown, real) = shown_and_real(&rig);
        assert!(
            (shown.unwrap() - real).abs() < 0.15,
            "{detail}: {shown:?} {real:.2}"
        );
        turn(&mut rig, -0.02, 0.0);
        assert!(shown_and_real(&rig).0.unwrap() > 0.85, "{detail}");
        // Out of focus, and a little to and fro there.
        turn(&mut rig, 0.0, 0.025);
        for _ in 0..4 {
            turn(&mut rig, 0.025, 0.035);
            turn(&mut rig, 0.035, 0.025);
        }
        let (shown, real) = shown_and_real(&rig);
        assert!(shown.unwrap() < 0.5, "{detail}: {shown:?} {real:.2}");
        assert_eq!(rig.lens.taken.get(), taken);
    }
}

#[test]
fn what_autofocus_found_sharp_counts_after_it_is_switched_off() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.engine.set_on(false);
    rig.lens.set(START + 0.02);
    rig.run(1000);
    let (shown, real) = shown_and_real(&rig);
    assert!((shown.unwrap() - real).abs() < 0.15, "{shown:?} {real:.2}");
    rig.face = false;
    rig.run(100);
    assert_eq!(rig.engine.report().quality, None);
}

/// Autofocus is off and the operator turns the focus by hand.
struct Hand(Rig);

impl Hand {
    /// `known`: autofocus was on before and had it sharp.
    fn new(known: bool, detail: f64) -> Self {
        let mut rig = Rig::new(150.0, 0.0);
        if known {
            rig.engine.set_on(false);
        } else {
            rig.engine = Engine::new(Handle(rig.lens.clone()), Config::default());
        }
        rig.detail = detail;
        rig.late = 3;
        Self(rig)
    }

    /// Turn to this far off the sharpest point in `ms`. Fails when the panel says sharp and it is
    /// clearly not.
    fn turn(&mut self, off: f64, ms: u32) {
        let from = self.0.lens.get();
        let steps = ms.div_ceil(33);
        for i in 1..=steps + 20 {
            let share = (f64::from(i) / f64::from(steps)).min(1.0);
            self.0.lens.set(from + (START + off - from) * share);
            self.0.frame();
            let (shown, real) = shown_and_real(&self.0);
            // While it moves the shown value is a moment behind.
            let limit = if i > steps + 10 { 0.6 } else { 0.4 };
            let wrong = shown.is_some_and(|s| s >= 0.75) && real < limit;
            assert!(
                !wrong,
                "to {off} in {ms} ms, picture {i}: {shown:?} {real:.2}"
            );
        }
    }
}

#[test]
fn turned_away_and_part_of_the_way_back_it_is_not_sharp() {
    for known in [false, true] {
        for far in [0.03, 0.05] {
            for ms in [600, 2000, 5000] {
                let mut hand = Hand::new(known, 1.0);
                if !known {
                    hand.turn(0.04, 1000);
                    hand.turn(0.0, ms);
                }
                hand.turn(-far, ms);
                hand.turn(-0.018, ms);
                hand.turn(0.0, ms);
                let (shown, _) = shown_and_real(&hand.0);
                assert!(shown.unwrap() > 0.75, "{known} {far} {ms}: {shown:?}");
            }
        }
    }
}

#[test]
fn turning_the_wrong_way_first_does_not_make_the_start_sharp() {
    for detail in [0.7, 1.0, 2.0] {
        let mut hand = Hand::new(false, detail);
        hand.turn(0.015, 300);
        hand.turn(0.025, 1500);
        hand.turn(0.015, 1500);
        hand.turn(0.011, 500);
    }
}

#[test]
fn to_and_fro_in_the_blur_does_not_become_sharp() {
    let mut hand = Hand::new(true, 1.0);
    for _ in 0..8 {
        hand.turn(0.02, 800);
        hand.turn(0.0125, 800);
    }
}

#[test]
fn a_noisy_blurred_picture_teaches_nothing() {
    for seed in 1..40_u32 {
        let mut hand = Hand::new(false, 1.0);
        hand.turn(0.05, 300);
        let mut random = seed.wrapping_mul(2_654_435_761);
        for _ in 0..300 {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            hand.0.detail = 1.0 + 0.6 * (f64::from(random) / f64::from(u32::MAX) - 0.5);
            hand.0.frame();
        }
        assert_eq!(hand.0.engine.report().quality, None, "seed {seed}");
    }
}

#[test]
fn another_person_with_less_detail_is_learnt_after_the_face_was_gone() {
    let mut hand = Hand::new(true, 1.0);
    hand.turn(0.0, 300);
    hand.0.face = false;
    hand.0.run(4000);
    hand.0.face = true;
    hand.0.detail = 0.5;
    hand.turn(0.03, 1000);
    hand.turn(-0.03, 2000);
    hand.turn(0.0, 1000);
    let (shown, _) = shown_and_real(&hand.0);
    assert!(shown.unwrap() > 0.75, "{shown:?}");
}

#[test]
fn turned_back_before_the_sharp_point_it_is_not_sharp_the_next_time() {
    for late in [2, 3] {
        for (from, to) in [(0.032, 0.018), (0.04, 0.018), (0.06, 0.0166)] {
            for ms in [300, 600, 1500, 3000] {
                for phase in 0..6 {
                    let mut hand = Hand::new(false, 1.0);
                    hand.0.late = late;
                    hand.turn(from, 1000 + phase * 33);
                    for _ in 0..3 {
                        hand.turn(to, ms);
                        hand.turn(from, ms);
                    }
                    let case = format!("{late} late, {from} to {to} in {ms} ms, phase {phase}");
                    assert_eq!(hand.0.engine.report().quality, None, "{case}");
                }
            }
        }
    }
}

#[test]
fn a_real_pass_is_learnt_also_a_quick_one_or_one_with_a_small_overshoot() {
    let passes = [
        (-0.03, 400),
        (-0.03, 600),
        (-0.03, 2000),
        (-0.01, 800),
        (-0.01, 2000),
    ];
    for late in [2, 3] {
        for from in [0.04, 0.06] {
            for (beyond, ms) in passes {
                for phase in 0..6 {
                    let mut hand = Hand::new(false, 1.0);
                    hand.0.late = late;
                    hand.turn(from, 1000 + phase * 33);
                    hand.turn(beyond, ms);
                    hand.turn(0.0, 800);
                    hand.turn(from, 1000);
                    hand.turn(0.0, 1500);
                    let (shown, _) = shown_and_real(&hand.0);
                    let case = format!("{late} late, {from} to {beyond} in {ms} ms, phase {phase}");
                    assert!(shown.is_some_and(|s| s > 0.75), "{case}: {shown:?}");
                }
            }
        }
    }
}

#[test]
fn a_person_who_left_while_it_was_on_is_forgotten_by_hand() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.face = false;
    rig.run(10_000);
    rig.engine.set_on(false);
    rig.face = true;
    rig.detail = 2.5;
    rig.lens.set(START + 0.018);
    rig.run(2000);
    assert_eq!(rig.engine.report().quality, None);
}

#[test]
fn what_is_sharp_stays_known_when_nobody_watches_for_a_moment() {
    for (away, known) in [(5000, true), (20_000, true), (60_000, false)] {
        let mut hand = Hand::new(true, 1.0);
        hand.turn(0.0, 300);
        hand.0.engine.unwatch();
        hand.0.now += away;
        hand.turn(0.02, 600);
        assert_eq!(hand.0.engine.report().quality.is_some(), known, "{away}");
    }
}

#[test]
fn a_pass_is_learnt_also_when_the_camera_answers_slowly() {
    let mut hand = Hand::new(false, 1.0);
    hand.0.lens.slow.set(30);
    hand.turn(0.04, 300);
    hand.turn(-0.03, 800);
    assert!(hand.0.engine.report().quality.is_some());
}

/// How often the lens turned round by more than half of the sharp range while `path` ran: what the
/// eye sees as jumping.
fn jumps(rig: &mut Rig, ms: u64, mut path: impl FnMut(&mut Rig, f64)) -> (u32, f64) {
    let (mut turns, mut last, mut way) = (0, rig.lens.get(), 0.0_f64);
    let (mut blurred, pictures) = (0.0, ms / 33);
    for i in 0..pictures {
        path(rig, i as f64 / pictures as f64);
        rig.frame();
        let by = rig.lens.get() - last;
        if by.abs() > 0.5 * rig.width() || by * way > 0.0 {
            turns += u32::from(by * way < 0.0);
            way = by;
        }
        last = rig.lens.get();
        blurred += f64::from(u8::from(rig.away() > 1.0)) * 0.033;
    }
    (turns, blurred)
}

#[test]
fn a_person_who_came_close_and_went_back_is_sharp_without_jumping() {
    // Owner, 22.12.2026: after that it searched like mad and called the sharp picture 25 %.
    for mm in [103.0, 150.0, 180.0] {
        let mut rig = Rig::new(mm, 0.0);
        jumps(&mut rig, 5000, |rig, t| rig.nearer = 2.5 * t);
        rig.run(3000);
        let (turns, blurred) = jumps(&mut rig, 5000, |rig, t| rig.nearer = 2.5 * (1.0 - t));
        assert!(turns <= 4 && blurred < 1.5, "{mm}: {turns} {blurred:.1}");
        rig.run(1500);
        let (shown, real) = shown_and_real(&rig);
        assert!(real > 0.7, "{mm}: {real:.2}");
        assert!(shown.is_none_or(|s| s > 0.6), "{mm}: {shown:?}");
    }
}

#[test]
fn from_the_far_end_of_the_scale_it_comes_back_and_never_calls_it_sharp() {
    for start in [0.5, 0.7, 0.80, 0.994, 1.0] {
        for mm in [103.0, 150.0, 205.0, 290.0] {
            for nearer in [0.0, 1.0, 2.0] {
                let mut rig = Rig::new(mm, 0.0);
                rig.engine.set_on(false);
                rig.nearer = nearer;
                rig.lens.set(start);
                rig.engine.set_on(true);
                let case = format!("{start} {mm} mm, {nearer} nearer");
                for i in 0..80 {
                    rig.run(100);
                    let (shown, real) = shown_and_real(&rig);
                    let wrong = shown.is_some_and(|s| s > 0.75) && real < 0.4;
                    assert!(!wrong, "{case}, {i}: {shown:?} {real:.2}");
                }
                assert!(rig.away() < 1.0, "{case}: {:.2}", rig.away());
                // And it stays there.
                let taken = rig.lens.taken.get();
                rig.run(10_000);
                assert!(rig.away() < 1.0, "{case} later: {:.2}", rig.away());
                assert!(
                    rig.lens.taken.get() - taken < 15,
                    "{case}: {}",
                    rig.lens.taken.get() - taken
                );
            }
        }
    }
}

#[test]
fn a_focus_of_the_operator_outside_the_usual_place_is_kept_through_a_turn() {
    // Another lens position than ever seen for this size, but the picture is sharp there.
    for off in [-0.09, -0.07, 0.05, 0.07, 0.09] {
        for mm in [104.0, 170.0, 205.0] {
            let mut rig = Rig::new(mm, 0.0);
            rig.offset = off;
            rig.lens.set(rig.best());
            rig.run(4000);
            let case = format!("{off} at {mm} mm");
            assert!(rig.away() < 0.6, "{case}: {:.2}", rig.away());
            rig.back = Some(0.0);
            rig.detail = 0.6;
            rig.run(5000);
            assert!(rig.away() < 1.0, "{case} turned: {:.2}", rig.away());
            rig.back = None;
            rig.detail = 1.0;
            rig.run(3000);
            assert!(rig.away() < 1.0, "{case} back: {:.2}", rig.away());
        }
    }
}

#[test]
fn a_blurred_focus_of_the_operator_far_away_is_left_when_nothing_is_sharp_there() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.lens.set(0.99);
    rig.run(3000);
    // The picture changes, so autofocus takes over.
    rig.detail = 0.3;
    rig.run(1500);
    rig.detail = 1.0;
    rig.run(15_000);
    assert!(
        rig.away() < 1.0 || rig.lens.get() == 0.99,
        "{:.2}",
        rig.away()
    );
}

#[test]
fn a_back_sharper_than_the_face_does_not_spoil_what_is_sharp() {
    for sharper in [1.5, 2.0, 2.4] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.run(3000);
        rig.back = Some(0.0);
        rig.detail = sharper;
        rig.run(10_000);
        rig.back = None;
        rig.detail = 1.0;
        let taken = rig.lens.taken.get();
        rig.run(1000);
        for _ in 0..40 {
            rig.run(100);
            let (shown, _) = shown_and_real(&rig);
            assert!(shown.unwrap() > 0.8, "{sharper}: {shown:?}");
        }
        assert!(
            rig.lens.taken.get() - taken <= 4,
            "{sharper}: {}",
            rig.lens.taken.get() - taken
        );
    }
}

#[test]
fn a_face_in_the_dark_follows_the_size_and_does_not_search() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(3000);
    // Too dark to tell sharp from blurred, while the person comes closer.
    (rig.brightness, rig.detail) = (22.0, 0.02);
    let (turns, blurred) = jumps(&mut rig, 6000, |rig, t| rig.nearer = 0.8 * t);
    assert!(turns <= 2 && blurred < 1.0, "{turns} {blurred:.1}");
}

#[test]
fn turned_away_and_walking_off_the_focus_goes_along_without_jumping() {
    for mm in [103.0, 150.0, 180.0] {
        for seed in 1..=6 {
            let mut rig = Rig::new(mm, 0.0);
            jumps(&mut rig, 3000, |rig, t| rig.nearer = 0.8 * t);
            rig.run(2000);
            // The width of the body says the distance with an error of up to 15 %.
            let (turns, blurred) = jumps(&mut rig, 6000, |rig, t| {
                rig.nearer = 0.8 * (1.0 - t);
                rig.back = Some(0.15 * (t * 23.0 + f64::from(seed)).sin());
            });
            assert!(
                turns <= 6 && blurred < 3.0,
                "{mm} {seed}: {turns} {blurred:.1}"
            );
            rig.back = None;
            rig.run(1500);
            assert!(rig.away() < 1.0, "{mm} {seed}: {:.2}", rig.away());
        }
    }
}

#[test]
fn turned_away_and_standing_the_lens_rests() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(3000);
    rig.back = Some(0.0);
    rig.detail = 0.8;
    let taken = rig.lens.taken.get();
    rig.run(8000);
    assert!(rig.lens.taken.get() - taken <= 1);
}

#[test]
fn neither_face_nor_body_for_a_moment_moves_nothing() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(3000);
    rig.face = false;
    // The place where the person was looks blurred: nobody is there.
    rig.detail = 0.05;
    let taken = rig.lens.taken.get();
    rig.run(3500);
    assert_eq!(rig.lens.taken.get(), taken);
}

#[test]
fn switched_on_out_of_focus_in_the_dark_it_gets_sharp() {
    for start in [0.80, 0.85, 0.93, 0.99] {
        for mm in [103.0, 150.0, 205.0] {
            for detail in [0.4, 1.0] {
                let mut rig = Rig::new(mm, 0.0);
                rig.engine.set_on(false);
                (rig.brightness, rig.detail) = (28.0, detail);
                rig.lens.set(start);
                rig.engine.set_on(true);
                rig.run(12_000);
                let case = format!("{start} {mm} mm, detail {detail}");
                // With little detail in the dark even the best place can hardly be told.
                let most = if detail < 1.0 { 2.0 } else { 1.0 };
                assert!(rig.away() < most, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn dark_spells_during_a_walk_leave_no_blur() {
    let mut rig = Rig::new(150.0, 0.0);
    let mut blurred = 0.0;
    for i in 0..12 {
        let (from, to) = if i % 2 == 0 { (0.0, 0.7) } else { (0.7, 0.0) };
        // Every other way is dark, with a third of the detail left.
        let dark = i % 4 > 1;
        (rig.brightness, rig.detail) = if dark { (25.0, 0.35) } else { (90.0, 1.0) };
        blurred += jumps(&mut rig, 5000, |rig, t| rig.nearer = from + (to - from) * t).1;
    }
    assert!(blurred < 2.0, "{blurred:.1} of 60 s");
}

#[test]
fn walking_and_zooming_again_and_again_it_stays_mostly_sharp() {
    let (mut blurred, mut all) = (0.0, 0.0);
    for phase in 0..6 {
        let mut rig = Rig::new(150.0, 0.0);
        rig.run(phase * 100);
        for (i, mm) in [200.0, 120.0, 170.0, 230.0, 150.0, 190.0]
            .into_iter()
            .enumerate()
        {
            let (from, to) = if i % 2 == 0 { (0.0, 0.5) } else { (0.5, 0.0) };
            let frames = 1500 / 33;
            for f in 1..=frames {
                rig.nearer = from + (to - from) * 0.3 * f as f64 / frames as f64;
                if f == 1 {
                    rig.zoom_to(rig.mm + (mm - rig.mm) / frames as f64, 33);
                } else {
                    let step = (mm - rig.mm) / (frames - f + 1) as f64;
                    rig.zoom_to(rig.mm + step, 33);
                }
            }
            // The lens is deaf until 0.6 s later. After that it counts.
            let on = |rig: &mut Rig, t: f64| rig.nearer = from + (to - from) * (0.3 + 0.7 * t);
            jumps(&mut rig, 800, |rig, t| on(rig, 0.2 * t));
            blurred += jumps(&mut rig, 3200, |rig, t| on(rig, 0.2 + 0.8 * t)).1;
            all += 3.2;
        }
    }
    println!(
        "walking and zooming: blurred {:.0} %",
        100.0 * blurred / all
    );
    assert!(blurred / all < 0.12, "{:.2}", blurred / all);
}

#[test]
fn a_zoom_too_small_to_be_told_is_not_taken_for_the_operator() {
    // The camera tells the focal length in steps. Within one the lens is deaf and drifts too.
    for (nearer, phase) in (0..16).map(|i| (if i % 2 == 0 { 0.5 } else { 0.25 }, i / 2)) {
        let mut rig = Rig::new(202.0, 0.0);
        rig.run(phase * 66);
        let told = rig.read.0;
        for i in 1..=60 {
            rig.nearer = nearer * f64::from(i) / 60.0;
            rig.lens.set(rig.lens.get() + 0.00002);
            rig.lens.deaf_until.set(rig.now + 600);
            rig.frame();
        }
        assert_eq!(rig.read.0, told);
        rig.run(1800);
        assert!(rig.away() < 1.0, "{nearer} {phase}: {:.2}", rig.away());
    }
}

#[test]
fn a_slow_correction_by_hand_while_the_person_walks_is_noticed() {
    let mut noticed = 0;
    let mut tries = 0;
    for mm in [150.0, 205.0] {
        for (way, ms) in [(0.008, 1500), (0.015, 1500), (0.015, 3000)] {
            for phase in 0..8 {
                let mut rig = Rig::new(mm, 0.0);
                rig.run(phase * 66);
                jumps(&mut rig, 1500, |rig, t| rig.nearer = 0.2 * t);
                let steps = ms / 33;
                let mut last = 0;
                for i in 1..=steps {
                    rig.nearer = 0.2 + 0.15 * i as f64 / steps as f64;
                    rig.lens.set(rig.lens.get() + way / steps as f64);
                    let before = rig.lens.taken.get();
                    rig.frame();
                    if rig.lens.taken.get() != before {
                        last = i;
                    }
                }
                // After 1.2 s at the latest nobody moves the lens against the hand.
                noticed += u32::from(last * 33 < 1200);
                tries += 1;
            }
        }
    }
    assert!(noticed * 10 >= tries * 8, "{noticed} of {tries}");
}

#[test]
fn focused_by_hand_on_a_back_it_stays_sharp_when_the_face_returns() {
    for mm in [104.0, 150.0, 205.0] {
        for nearer in [-0.2, 0.6, 1.0] {
            let mut rig = Rig::new(mm, 0.0);
            rig.nearer = nearer;
            rig.run(4000);
            rig.back = Some(0.0);
            rig.run(1500);
            // They walk on turned away, and the operator puts the focus right.
            rig.nearer = nearer + 0.15;
            for _ in 0..10 {
                rig.lens
                    .set(rig.lens.get() + 0.5 * (rig.best() - rig.lens.get()));
                rig.run(100);
            }
            rig.lens.set(rig.best());
            rig.run(2500);
            rig.back = None;
            for i in 0..30 {
                rig.run(100);
                assert!(
                    rig.away() < 1.0,
                    "{mm} mm, {nearer}, {i}: {:.2}",
                    rig.away()
                );
            }
        }
    }
}

#[test]
fn from_a_big_blur_it_goes_to_the_peak_with_few_turns_however_narrow_the_sharp_range_is() {
    // Owner, 22.12.2026: it jumped up and down wildly and then stayed beside the peak.
    for narrow in [0.6, 1.0, 1.4] {
        for mm in [103.0, 150.0, 205.0] {
            for off in [-0.35, -0.05, -0.025, -0.015, 0.015, 0.025, 0.05, 0.11] {
                let mut rig = Rig::new(mm, 0.0);
                rig.narrow = narrow;
                rig.run(3000);
                rig.engine.set_on(false);
                rig.lens.set(rig.best() + off);
                rig.engine.set_on(true);
                let case = format!("{narrow}, {mm} mm, {off}");
                let (turns, blurred) = jumps(&mut rig, 9000, |_, _| ());
                assert!(rig.away() < 0.6, "{case}: {:.2} away", rig.away());
                assert!(turns <= 6, "{case}: {turns} turns");
                assert!(blurred < 5.0, "{case}: {blurred:.1} s");
            }
        }
    }
}

#[test]
fn turned_so_far_by_hand_that_the_face_is_gone_it_comes_back() {
    for narrow in [0.6, 1.0] {
        for to in [0.4233, 0.6, 1.0] {
            let mut rig = Rig::new(150.0, 0.0);
            rig.narrow = narrow;
            rig.vanishes = 8.0;
            rig.run(5000);
            rig.lens.set(to);
            rig.run(3000);
            assert!((rig.lens.get() - to).abs() < 1e-9, "{to}: nobody waits");
            rig.run(9000);
            assert!(rig.away() < 0.6, "{narrow} {to}: {:.2}", rig.away());
        }
    }
}

#[test]
fn focused_by_hand_on_something_else_after_the_face_was_gone_it_stays() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(3000);
    rig.face = false;
    rig.lens.set(0.86);
    rig.run(1000);
    // The camera shows something else now, and the operator focuses on it.
    rig.offset = -0.09;
    rig.run(4000);
    rig.lens.set(rig.best());
    let to = rig.lens.get();
    rig.run(30_000);
    assert!((rig.lens.get() - to).abs() < 1e-9, "{}", rig.lens.get());
}

#[test]
fn the_panel_does_not_get_used_to_a_soft_picture() {
    // Owner, 22.12.2026: 100 % on a picture that had half of the sharpness of the minute before.
    for narrow in [0.6, 1.0] {
        let mut rig = Rig::new(150.0, 0.0);
        rig.narrow = narrow;
        rig.run(6000);
        // The lens slips a little and nobody has touched it: the person has moved.
        for off in [1.0, 1.4] {
            rig.offset += off * rig.width();
            for i in 0..80 {
                rig.run(100);
                let (shown, real) = shown_and_real(&rig);
                let wrong = i > 10 && shown.is_some_and(|s| s > 0.9) && real < 0.6;
                assert!(!wrong, "{narrow} {off} {i}: {shown:?} {real:.2}");
            }
            assert!(rig.away() < 0.6, "{narrow} {off}: {:.2}", rig.away());
        }
    }
}

#[test]
fn a_complete_blur_made_by_hand_ends_at_the_last_sharp_place_at_once() {
    // cam5, 22.12.2026: from 1.0 it first searched from the limit, 2.4 s with ten moves.
    for narrow in [0.6, 1.0] {
        for to in [0.76, 1.0] {
            let mut rig = Rig::new(150.0, 0.0);
            rig.narrow = narrow;
            rig.run(5000);
            rig.lens.set(to);
            rig.run(3000);
            assert!((rig.lens.get() - to).abs() < 1e-9, "{to}: nobody waits");
            let taken = rig.lens.taken.get();
            rig.run(4500);
            let moves = rig.lens.taken.get() - taken;
            assert!(rig.away() < 0.6, "{narrow} {to}: {:.2}", rig.away());
            assert!(moves <= 4, "{narrow} {to}: {moves} moves");
        }
    }
}

#[test]
fn turned_away_and_off_fast_the_lens_goes_the_way_the_person_does() {
    // cam5, 22.12.2026, 15:32: the width of the body fell by 8 % while the preacher went off by
    // about 25 % in 2 s. The search tried both sides in turn, 4 s across the sharp place.
    for mm in [103.0, 150.0, 180.0] {
        for lag in [0.5, 0.65, 0.8] {
            let mut rig = Rig::new(mm, 0.0);
            jumps(&mut rig, 3000, |rig, t| rig.nearer = 0.36 * t);
            rig.run(2000);
            let (turns, blurred) = jumps(&mut rig, 6000, |rig, t| {
                let gone = (t * 6.0 / 2.0).min(1.0);
                rig.nearer = 0.36 * (1.0 - gone);
                let seen = 1.36 * (1.0 - (1.0 - lag) * 0.265 * gone);
                rig.back = Some(seen / (1.0 + rig.nearer) - 1.0);
            });
            assert!(
                turns <= 3 && blurred < 2.2 && rig.away() < 1.0,
                "{mm} {lag}: {turns} turns, {blurred:.1} s, {:.2}",
                rig.away()
            );
        }
    }
}

#[test]
fn turned_away_after_a_blur_by_hand_it_stays_sharp_when_the_face_returns() {
    // Review of 0.9.1: the lens went back to the sharp place, and left it for good when the face
    // returned, with 100 % on the panel.
    for narrow in [0.6, 1.0] {
        for to in [0.76, 1.0] {
            for turned_first in [true, false] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.narrow = narrow;
                rig.run(5000);
                if turned_first {
                    rig.back = Some(0.0);
                    rig.run(1000);
                }
                rig.lens.set(to);
                rig.run(1000);
                rig.back = Some(0.0);
                rig.run(8000);
                rig.back = None;
                rig.run(6000);
                let case = format!("{narrow} {to} {turned_first}");
                assert!(rig.away() < 0.6, "{case}: {:.2}", rig.away());
            }
        }
    }
}

#[test]
fn turned_sideways_on_the_spot_the_lens_comes_back_soon() {
    // The body gets narrower as if the person went off, but the sharp place stays.
    let mut long = Vec::new();
    for mm in [120.0, 150.0, 180.0] {
        for narrower in [0.1, 0.2, 0.3] {
            for off in [-3.0, -2.0, 2.0, 3.0] {
                let mut rig = Rig::new(mm, 0.0);
                rig.narrow = 0.6;
                rig.run(3000);
                rig.back = Some(0.0);
                rig.run(500);
                rig.offset = off * 0.6 * rig.width();
                let (_, blurred) = jumps(&mut rig, 15_000, |rig, t| {
                    rig.back = Some(-narrower * (t * 10.0).min(1.0));
                });
                // Too blurred to measure anything: the lens rests, and is sharp when asked.
                let rests = blurred > 8.0;
                if rests {
                    rig.engine.look_again();
                    rig.run(5000);
                }
                if rests && rig.away() > 1.0 {
                    long.push(format!("{mm} {narrower} {off}: {blurred:.1}"));
                }
            }
        }
    }
    // One of the 36 stays long, as in 0.9.0.
    assert!(long.len() <= 1, "{long:?}");
}

#[test]
fn another_person_with_less_detail_is_a_hundred_percent_sharp_too() {
    // cam5, 22.12.2026, 16:50: HFR went to somebody who reaches 20 at the peak, the one before
    // reached 28. The panel stayed at 70 % and the lens looked for a better place in vain.
    for by_hand in [false, true] {
        for detail in [0.5, 0.7, 1.0, 1.8] {
            for (head, nearer) in [(1.0, 0.1), (0.92, -0.1), (1.08, 0.0)] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.detail = 1.4;
                rig.run(8000);
                if by_hand {
                    rig.lens.set(rig.lens.get() + 0.01);
                    rig.run(1000);
                    rig.lens.set(rig.best());
                    rig.run(4000);
                }
                let case = format!("{by_hand} {detail} {head} {nearer}");
                (rig.detail, rig.head, rig.nearer) = (detail, head, nearer);
                rig.engine.another_person();
                let taken = rig.lens.taken.get();
                rig.run(3500);
                assert!(rig.away() < 0.5, "{case}: {:.2}", rig.away());
                let quality = rig.engine.report().quality;
                assert!(quality.is_some_and(|q| q > 0.93), "{case}: {quality:?}");
                rig.run(3500);
                let moves = rig.lens.taken.get() - taken;
                assert!(moves <= 6, "{case}: {moves} moves");
            }
        }
    }
}

#[test]
fn another_person_chosen_by_switching_off_and_on_is_looked_at_like_any_other() {
    // The Pocket 6K has one button for both (#11). The press may be told before or after the
    // engine hears that it is on again.
    let mut bad = Vec::new();
    for told_first in [false, true] {
        for detail in [0.5, 0.7, 1.0, 1.8] {
            for (head, nearer) in [(1.0, 0.1), (0.92, -0.1), (1.08, 0.0), (1.0, 0.04)] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.detail = 1.4;
                rig.run(8000);
                rig.engine.set_on(false);
                rig.run(600);
                (rig.detail, rig.head, rig.nearer) = (detail, head, nearer);
                if told_first {
                    rig.engine.another_person();
                    rig.engine.set_on(true);
                } else {
                    rig.engine.set_on(true);
                    rig.engine.another_person();
                }
                rig.run(3500);
                let quality = rig.engine.report().quality;
                if rig.away() >= 0.5 || quality.is_none_or(|q| q <= 0.93) {
                    bad.push(format!(
                        "{told_first} {detail} {head} {nearer}: {:.2} {quality:?}",
                        rig.away()
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn another_person_who_turns_away_at_once_is_measured_when_they_turn_back() {
    // Review of 0.9.2: the look was broken off, and the lens searched again for half a minute.
    for mm in [150.0, 250.0, 300.0] {
        for after in [100, 200, 300, 400, 500] {
            for (detail, narrow) in [(0.5, 0.6), (0.7, 1.0), (0.7, 0.6)] {
                let mut rig = Rig::new(mm, 0.0);
                (rig.detail, rig.narrow, rig.late) = (1.4, narrow, 2);
                rig.run(8000);
                rig.detail = detail;
                rig.engine.another_person();
                rig.run(after);
                rig.back = Some(0.0);
                rig.run(3000);
                rig.back = None;
                rig.run(5000);
                let (_, blurred) = jumps(&mut rig, 25_000, |_, _| {});
                let case = format!("{mm} {after} {detail} {narrow}");
                assert!(blurred < 0.3, "{case}: {blurred:.1} s blurred");
                let quality = rig.engine.report().quality;
                assert!(quality.is_some_and(|q| q > 0.9), "{case}: {quality:?}");
            }
        }
    }
}

#[test]
fn with_a_picture_that_comes_late_it_gets_sharp_and_rests() {
    // The three wireless cameras: the command goes over WiFi, the picture comes over Teradek (#11).
    let mut bad = Vec::new();
    for late in [2, 4, 8, 12] {
        for mm in [103.0, 150.0, 205.0] {
            for off in [-0.05, -0.02, 0.02, 0.05] {
                let mut rig = Rig::far_away(mm, late);
                rig.run(3000);
                rig.engine.set_on(false);
                rig.lens.set(rig.best() + off);
                // Nobody switches it on before the picture shows what their hand did.
                rig.run(600);
                rig.engine.set_on(true);
                let (turns, _) = jumps(&mut rig, 9000, |_, _| ());
                let case = format!("{} ms, {mm} mm, {off}", (late + 1) * 33);
                let away = rig.away();
                let taken = rig.lens.taken.get();
                rig.run(5000);
                let moves = rig.lens.taken.get() - taken;
                if away > 0.6 || turns > 6 || moves > 1 {
                    bad.push(format!(
                        "{case}: {away:.2} away, {turns} turns, {moves} moves"
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn with_a_picture_that_comes_late_somebody_who_walks_stays_mostly_sharp() {
    for late in [2, 4, 8] {
        let mut rig = Rig::far_away(150.0, late);
        rig.run(3000);
        let (turns, blurred) = jumps(&mut rig, 16_000, |rig, t| {
            rig.nearer = 0.3 * (1.0 - (t * 4.0 * std::f64::consts::PI).cos());
        });
        let case = format!("{} ms", (late + 1) * 33);
        assert!(blurred < 1.6, "{case}: {blurred:.1} s blurred");
        assert!(turns <= 8, "{case}: {turns} turns");
    }
}

#[test]
fn with_a_picture_that_comes_late_the_panel_still_tells_a_peak_from_a_turn_back() {
    // Only the lens tells the two apart, so its place has to be that of the picture.
    for late in [2, 4, 8, 12] {
        for ms in [400, 800, 2000] {
            let mut rig = Rig::far_away(150.0, late);
            rig.engine.set_on(false);
            rig.engine.unwatch();
            let config = af_api::config::Config {
                picture_delay_ms: (late as u64 + 1) * 33,
                ..af_api::config::Config::default()
            };
            // As when the operator saves the setting while the service runs.
            rig.engine = Engine::new(Handle(rig.lens.clone()), Config::default());
            rig.engine.set_config(config.controller());
            let mut hand = Hand(rig);
            hand.turn(0.045, 1000);
            // Back before the sharp place: that was no peak.
            hand.turn(0.014, ms);
            hand.turn(0.045, ms);
            hand.turn(0.014, ms);
            // Through the sharp place and back to it.
            hand.turn(-0.03, ms);
            hand.turn(0.0, ms);
            hand.0.run(500);
            let (shown, _) = shown_and_real(&hand.0);
            let case = format!("{} ms, turned in {ms} ms", (late + 1) * 33);
            assert!(shown.is_some_and(|s| s > 0.85), "{case}: {shown:?}");
        }
    }
}

#[test]
fn with_a_picture_that_comes_late_a_face_lost_in_the_blur_is_found_again() {
    for late in [4, 8, 12] {
        for to in [0.4233, 1.0] {
            let mut rig = Rig::far_away(150.0, late);
            rig.vanishes = 8.0;
            rig.run(5000);
            rig.lens.set(to);
            rig.run(14_000);
            let case = format!("{} ms, {to}", (late + 1) * 33);
            assert!(rig.away() < 0.6, "{case}: {:.2} away", rig.away());
        }
    }
}

#[test]
fn switched_on_before_the_picture_shows_what_the_hand_did_it_gets_sharp() {
    // Review of 0.9.3: the first pictures still showed the lens as it was before, and were taken
    // for the blurred place. It rested there for good.
    let mut bad = Vec::new();
    for late in [2, 4, 8, 14] {
        for mm in [103.0, 150.0, 205.0] {
            for off in [-0.05, -0.02, 0.02, 0.05] {
                for wait in [0, 66, 200, 400] {
                    let mut rig = Rig::far_away(mm, late);
                    rig.run(3000);
                    rig.engine.set_on(false);
                    rig.lens.set(rig.best() + off);
                    rig.run(wait);
                    rig.engine.set_on(true);
                    rig.run(9000);
                    if rig.away() > 0.6 {
                        bad.push(format!(
                            "{} ms, {mm} mm, {off}, on after {wait} ms: {:.2} away",
                            (late + 1) * 33,
                            rig.away()
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn looking_around_it_waits_at_each_place_until_the_picture_shows_it() {
    for late in [2, 8, 14] {
        let mut rig = Rig::far_away(150.0, late);
        for nearer in [0.0, 0.4, 0.8] {
            rig.nearer = nearer;
            rig.run(4000);
        }
        // Nobody is there any more.
        (rig.face, rig.detail) = (false, 0.02);
        rig.engine.look_again();
        let (mut moved, mut last) = (Vec::new(), rig.lens.get());
        for _ in 0..400 {
            rig.frame();
            if rig.lens.get() != last {
                moved.push(rig.now);
                last = rig.lens.get();
            }
        }
        assert!(moved.len() > 3, "{late}: {moved:?}");
        let shown = (late as u64 + 1) * 33 + 300;
        let least = moved.windows(2).map(|m| m[1] - m[0]).min().unwrap();
        assert!(least >= shown, "{late}: {least} ms, wanted {shown}");
    }
}

#[test]
fn switched_on_at_the_end_where_the_camera_starts_the_canon_finds_the_person() {
    // After the camera of cam3 was switched on, its lens stood at 0.0.
    use lens::Lens::{Canon16To35, Canon24To105, Canon24To105Reduced, Canon70To200, Lumix100To300};
    let mut lost = Vec::new();
    for (kind, mm) in [
        (Canon16To35, 16.0),
        (Canon16To35, 35.0),
        (Canon24To105, 24.0),
        (Canon24To105, 50.0),
        (Canon24To105, 105.0),
        (Canon24To105Reduced, 32.0),
        (Canon24To105Reduced, 67.0),
        (Canon70To200, 70.0),
        // From about 200 mm on no lens finds everybody from a complete blur (#1).
        (Canon70To200, 140.0),
        (Lumix100To300, 150.0),
    ] {
        for start in [0.0, 0.3, 0.7] {
            for (elsewhere, restarted) in [
                (-0.05, false),
                (0.0, false),
                (0.02, false),
                (-0.05, true),
                (0.0, true),
                (0.02, true),
            ] {
                let config = Config {
                    lens: kind,
                    ..Config::default()
                };
                let mut rig = Rig::on(kind, mm, 0.0, config, 0);
                rig.engine.set_on(false);
                rig.offset = elsewhere;
                rig.lens.set(start);
                // So blurred that nobody finds the face.
                rig.vanishes = 6.0;
                rig.run(3000);
                if restarted {
                    // The service has not seen a face yet.
                    rig.engine = Engine::new(Handle(rig.lens.clone()), config);
                }
                rig.engine.set_on(true);
                rig.run(20_000);
                if rig.away() > 0.7 {
                    let away = rig.away();
                    lost.push(format!(
                        "{kind:?} {mm} from {start}, {elsewhere}, {restarted}: {away:.1}"
                    ));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} {lost:#?}", lost.len());
}

#[test]
fn switched_on_without_anybody_the_lens_stays_where_somebody_could_be_sharp() {
    for (mm, start) in [(24.0, 0.8), (50.0, 0.84), (105.0, 0.86)] {
        let mut rig = Rig::canon(mm, 0.0, true);
        rig.engine.set_on(false);
        rig.face = false;
        rig.lens.set(start);
        rig.run(3000);
        rig.engine.set_on(true);
        rig.run(20_000);
        assert_eq!(rig.lens.get(), start, "{mm} mm");
    }
}

#[test]
fn a_near_thing_that_the_operator_made_sharp_stays_sharp_without_a_face() {
    use lens::Lens::{Canon16To35, Canon24To105, Canon24To105Reduced, Canon70To200, Lumix100To300};
    for (kind, mm) in [
        (Canon16To35, 16.0),
        (Canon16To35, 35.0),
        (Canon24To105, 24.0),
        (Canon24To105, 105.0),
        (Canon24To105Reduced, 67.0),
        (Canon70To200, 70.0),
        (Canon70To200, 200.0),
        (Lumix100To300, 150.0),
    ] {
        for choice in [0.3, 0.5, 0.7] {
            let config = Config {
                lens: kind,
                ..Config::default()
            };
            let mut rig = Rig::on(kind, mm, 0.0, config, 0);
            rig.face = false;
            rig.run(1500);
            rig.lens.set(choice);
            // The place where the face was is blurred now.
            rig.run(20_000);
            // Pictures break off for a moment, as on cam5 on 23.12.2026.
            rig.now += 3000;
            rig.run(40_000);
            assert_eq!(rig.lens.get(), choice, "{kind:?} {mm}");
        }
    }
}

#[test]
fn a_lens_that_drops_after_the_camera_was_switched_on_is_not_the_operator() {
    // cam5 has to be switched off and on (23.12.2026). The pictures may be back before the lens
    // goes to its start, and nobody turned it.
    use lens::Lens::{Canon16To35, Canon24To105, Canon24To105Reduced, Canon70To200, Lumix100To300};
    let mut lost = Vec::new();
    for (kind, mm) in [
        (Canon16To35, 16.0),
        (Canon16To35, 35.0),
        (Canon24To105, 24.0),
        (Canon24To105, 105.0),
        (Canon24To105Reduced, 67.0),
        (Canon70To200, 70.0),
        (Canon70To200, 200.0),
        (Lumix100To300, 150.0),
        (Lumix100To300, 290.0),
    ] {
        for drops_after in [0, 500, 2000, 8000] {
            for person_after in [1000, 10_000] {
                let config = Config {
                    lens: kind,
                    ..Config::default()
                };
                let mut rig = Rig::on(kind, mm, 0.0, config, 0);
                rig.run(8000);
                rig.now += 15_000;
                rig.face = false;
                rig.run(drops_after);
                rig.lens.set(0.0);
                rig.run(person_after);
                rig.face = true;
                rig.vanishes = 6.0;
                rig.run(20_000);
                if rig.away() > 0.7 {
                    let away = rig.away();
                    lost.push(format!(
                        "{kind:?} {mm}, drops {drops_after}, person {person_after}: {away:.1}"
                    ));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} {lost:#?}", lost.len());
}

#[test]
fn a_box_that_starts_before_its_camera_does_not_take_the_lens_for_the_operator() {
    use lens::Lens::{Canon16To35, Canon24To105, Canon24To105Reduced, Canon70To200, Lumix100To300};
    let mut lost = Vec::new();
    for (kind, mm) in [
        (Canon16To35, 16.0),
        (Canon16To35, 35.0),
        (Canon24To105, 105.0),
        (Canon24To105Reduced, 67.0),
        (Canon70To200, 70.0),
        (Canon70To200, 200.0),
        (Lumix100To300, 150.0),
    ] {
        for unread in [false, true] {
            let config = Config {
                lens: kind,
                ..Config::default()
            };
            let mut rig = Rig::on(kind, mm, 0.0, config, 0);
            rig.now += 60_000;
            rig.face = false;
            rig.engine = Engine::new(Handle(rig.lens.clone()), config);
            rig.engine.set_on(true);
            if unread {
                // The pictures are there, only the lens is not told yet.
                for _ in 0..240 {
                    rig.lens.lost.set(true);
                    rig.frame();
                }
                rig.lens.lost.set(false);
            } else {
                rig.engine.no_frames("no picture");
            }
            rig.run(2000);
            rig.lens.set(0.0);
            rig.run(3000);
            rig.face = true;
            rig.vanishes = 6.0;
            rig.run(20_000);
            if rig.away() > 0.7 {
                lost.push(format!("{kind:?} {mm}, {unread}: {:.1}", rig.away()));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

#[test]
fn after_a_busy_box_the_operator_still_chooses_the_focus() {
    use lens::Lens::{Canon24To105, Lumix100To300};
    for (kind, mm) in [(Canon24To105, 105.0), (Lumix100To300, 150.0)] {
        let config = Config {
            lens: kind,
            ..Config::default()
        };
        let mut rig = Rig::on(kind, mm, 0.0, config, 0);
        rig.face = false;
        rig.run(5000);
        for _ in 0..180 {
            rig.now += 33;
            rig.engine.unread(rig.now);
        }
        rig.run(1000);
        rig.lens.set(0.5);
        rig.run(40_000);
        assert_eq!(rig.lens.get(), 0.5, "{kind:?} {mm}");
    }
}

#[test]
fn a_person_seen_far_from_the_usual_place_of_the_canon_gets_sharp() {
    use lens::Lens::{Canon24To105, Canon24To105Reduced};
    let mut blurred = Vec::new();
    for (kind, mm, places) in [
        (Canon24To105, 105.0, [-0.115, -0.1, 0.05]),
        (Canon24To105, 50.0, [-0.115, -0.1, 0.05]),
        (Canon24To105Reduced, 67.0, [-0.115, -0.1, 0.0]),
    ] {
        for elsewhere in places {
            for beside in [-0.02, 0.0, 0.02] {
                let config = Config {
                    lens: kind,
                    ..Config::default()
                };
                let mut rig = Rig::on(kind, mm, 0.0, config, 0);
                rig.engine.set_on(false);
                rig.offset = 0.874 - 0.8725 + elsewhere;
                rig.lens.set((rig.best() - beside).min(1.0));
                rig.run(300);
                rig.engine.set_on(true);
                rig.run(30_000);
                if rig.away() > 1.0 {
                    let away = rig.away();
                    blurred.push(format!("{kind:?} {mm} {elsewhere} {beside}: {away:.1}"));
                }
            }
        }
    }
    assert!(blurred.is_empty(), "{} {blurred:#?}", blurred.len());
}

/// How far the lens went from here, in widths, and when it first went farther than a test move.
fn wanders(rig: &mut Rig, ms: u64) -> (f64, Option<u64>) {
    let (from, began) = (rig.lens.get(), rig.now);
    let (mut most, mut first) = (0.0, None);
    while rig.now < began + ms {
        rig.frame();
        let by = (rig.lens.get() - from).abs() / rig.width();
        if by > 0.5 {
            first.get_or_insert(rig.now - began);
        }
        most = f64::max(most, by);
    }
    (most, first)
}

/// A sharp person, who then shows less detail at the same place.
fn soft(on_air: OnAir, detail: f64) -> Rig {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(6000);
    rig.engine.set_on_air(on_air);
    rig.run(1000);
    rig.detail = detail;
    rig
}

#[test]
fn on_air_a_little_softness_is_no_reason_to_look_beside() {
    for on_air in [OnAir::Unknown, OnAir::No] {
        let (most, _) = wanders(&mut soft(on_air, 0.7), 8000);
        assert!(most > 0.5, "{on_air:?}: {most:.2}, so this tests nothing");
    }
    let (most, _) = wanders(&mut soft(OnAir::Program, 0.7), 20_000);
    assert!(most <= 0.5, "{most:.2} widths");
}

#[test]
fn on_air_a_blur_is_still_repaired() {
    for off in [-2.5, -2.0, -1.3, 1.3, 2.0, 2.5] {
        let mut rig = soft(OnAir::Program, 1.0);
        rig.offset += off * rig.width();
        rig.run(10_000);
        assert!(rig.away() < 0.6, "{off}: {:.2} away", rig.away());
    }
}

#[test]
fn a_look_beside_ends_when_the_camera_goes_on_air() {
    let mut rig = soft(OnAir::Preview, 0.7);
    let from = rig.lens.get();
    while (rig.lens.get() - from).abs() < 0.5 * rig.width() {
        rig.frame();
        assert!(rig.now < 30_000, "it never looks");
    }
    rig.engine.set_on_air(OnAir::Program);
    rig.run(200);
    // From here on only test moves.
    for _ in 0..150 {
        rig.frame();
        assert!(rig.away() < 0.5, "{:.2} away", rig.away());
    }
}

#[test]
fn in_preview_it_looks_sooner() {
    let when = |on_air| wanders(&mut soft(on_air, 0.7), 8000).1.unwrap();
    let (preview, other) = (when(OnAir::Preview), when(OnAir::No));
    assert!(preview + 700 < other, "{preview} ms, else {other} ms");
}

/// When the lens first looks around for a person who is too blurred to be found, after the operator
/// has asked. Before that it rests at the last sharp place.
fn looks_around(on_air: OnAir) -> u64 {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(6000);
    rig.engine.set_on_air(on_air);
    rig.vanishes = 1.5;
    rig.offset -= 3.0 * rig.width();
    let (most, _) = wanders(&mut rig, 60_000);
    assert!(most < 0.3, "{on_air:?}: {most:.2} widths");
    rig.engine.look_again();
    let first = wanders(&mut rig, 20_000).1.unwrap();
    rig.run(12_000);
    assert!(rig.away() < 0.6, "{on_air:?}: {:.2} away", rig.away());
    first
}

#[test]
fn without_a_face_it_looks_around_only_when_asked_and_soonest_in_preview() {
    let (unknown, no) = (looks_around(OnAir::Unknown), looks_around(OnAir::No));
    assert_eq!(unknown, no);
    assert!(no < 5000, "{no} ms");
    // Asked for: the operator does not wait longer because it is on air.
    assert_eq!(looks_around(OnAir::Program), no);
    let preview = looks_around(OnAir::Preview);
    assert!(preview < 2500, "{preview} ms");
}

#[test]
fn asked_after_a_long_time_without_anybody_it_finds_the_person() {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(6000);
    // Nobody is there and everything is blurred.
    rig.vanishes = 1.5;
    rig.offset += 30.0 * rig.width();
    rig.run(90_000);
    rig.offset = -3.0 * rig.width();
    rig.engine.set_on_air(OnAir::Preview);
    rig.engine.look_again();
    rig.run(8000);
    assert!(rig.away() < 0.6, "{:.2} away", rig.away());
}

#[test]
fn new_settings_do_not_forget_who_sees_the_camera() {
    let mut rig = soft(OnAir::Program, 1.0);
    rig.engine.set_config(Config::default());
    rig.run(6000);
    rig.detail = 0.7;
    let (most, _) = wanders(&mut rig, 10_000);
    assert!(most <= 0.5, "{most:.2} widths");
}

/// The longest time in a row that the picture is blurred, in milliseconds.
fn longest_blur(rig: &mut Rig, ms: u64) -> u64 {
    let (began, mut sharp, mut longest) = (rig.now, rig.now, 0);
    while rig.now < began + ms {
        rig.frame();
        if rig.away() < 0.8 {
            sharp = rig.now;
        }
        longest = longest.max(rig.now - sharp);
    }
    longest
}

#[test]
fn a_person_found_by_looking_around_is_kept() {
    // The lens went back to the old place at once, lost the face there and began again, every 4 s.
    for vanishes in [1.5, 2.0, 3.0] {
        for off in [-3.0, -2.5, 2.5] {
            let mut rig = Rig::new(150.0, 0.0);
            rig.run(6000);
            rig.vanishes = vanishes;
            rig.offset += off * rig.width();
            rig.engine.look_again();
            rig.run(9000);
            let blur = longest_blur(&mut rig, 30_000);
            assert_eq!(blur, 0, "{vanishes} {off}");
        }
    }
}

#[test]
fn a_person_found_by_their_back_stays_sharp_when_they_turn_round() {
    // Review of 1.0.0: the face brought the place from before the search back.
    for on_air in [OnAir::Unknown, OnAir::Program] {
        for vanishes in [1.5, 2.0] {
            for off in [-3.0, -2.5, 2.5] {
                let mut rig = Rig::new(150.0, 0.0);
                rig.run(6000);
                rig.engine.set_on_air(on_air);
                rig.back = Some(0.0);
                rig.run(1000);
                rig.vanishes = vanishes;
                rig.offset += off * rig.width();
                rig.engine.look_again();
                rig.run(20_000);
                let case = format!("{on_air:?} {vanishes} {off}");
                assert!(rig.away() < 0.8, "{case}: {:.2} away", rig.away());
                rig.back = None;
                assert_eq!(longest_blur(&mut rig, 15_000), 0, "{case}");
            }
        }
    }
}

#[test]
fn a_look_beside_ends_on_air_also_when_the_face_goes_at_that_moment() {
    for later in [0, 1, 4] {
        let mut rig = soft(OnAir::Preview, 0.7);
        let from = rig.lens.get();
        while (rig.lens.get() - from).abs() < 0.5 * rig.width() {
            rig.frame();
        }
        rig.face = false;
        for _ in 0..later {
            rig.frame();
        }
        rig.engine.set_on_air(OnAir::Program);
        rig.run(200);
        assert!(rig.away() < 0.5, "{later}: {:.2} away", rig.away());
    }
}

/// How long a face stays blurred that comes back into reach after nothing was sharp for a while.
fn blurred_after_searches_in_vain(on_air: OnAir) -> u64 {
    let mut rig = Rig::new(150.0, 0.0);
    rig.run(6000);
    // Nothing is sharp where the lens can go.
    rig.offset += 20.0 * rig.width();
    rig.run(8_000);
    rig.offset -= 22.5 * rig.width();
    rig.engine.set_on_air(on_air);
    let began = rig.now;
    while rig.away() > 0.6 {
        rig.frame();
        assert!(
            rig.now < began + 40_000,
            "never: {on_air:?} {:.2}",
            rig.away()
        );
    }
    rig.now - began
}

#[test]
fn a_face_that_comes_back_into_reach_is_searched_soon() {
    // There were no searches in vain before, so nothing has to wait.
    for on_air in [OnAir::Preview, OnAir::No, OnAir::Program] {
        let blurred = blurred_after_searches_in_vain(on_air);
        assert!(blurred < 3000, "{on_air:?}: {blurred} ms");
    }
}

/// A face shows nothing at any place (cam5, 27.12.2026, 10:47, #1), and the one search that the
/// operator has asked for is over.
fn nothing_to_measure(on_air: OnAir) -> (Rig, f64) {
    let mut rig = soft(on_air, 1.0);
    let sharp = rig.lens.get();
    rig.detail = 0.0;
    rig.engine.look_again();
    let (most, _) = wanders(&mut rig, 9000);
    assert!(most > 2.0, "{on_air:?}: {most:.2}, it never searched");
    (rig, sharp)
}

#[test]
fn on_air_one_search_in_vain_is_enough() {
    let (mut rig, sharp) = nothing_to_measure(OnAir::Program);
    let back = (rig.lens.get() - sharp).abs() / rig.width();
    assert!(back < 0.5, "{back:.2} widths from the last sharp place");
    let (most, _) = wanders(&mut rig, 60_000);
    assert!(most < 0.3, "{most:.2} widths");
    // Nor does it look around when the face goes too.
    rig.face = false;
    let (most, _) = wanders(&mut rig, 60_000);
    assert!(most < 0.3, "{most:.2} widths without a face");
}

#[test]
fn on_air_one_search_in_vain_for_another_person_is_enough() {
    let mut rig = soft(OnAir::Program, 1.0);
    let sharp = rig.lens.get();
    rig.detail = 0.0;
    rig.engine.another_person();
    let (most, _) = wanders(&mut rig, 5000);
    assert!(most > 2.0, "{most:.2}, it never searched");
    let back = (rig.lens.get() - sharp).abs() / rig.width();
    assert!(back < 0.5, "{back:.2} widths from the last sharp place");
    let (most, _) = wanders(&mut rig, 60_000);
    assert!(most < 0.3, "{most:.2} widths");
}

#[test]
fn resting_after_a_search_in_vain_it_still_goes_with_the_person() {
    let (mut rig, _) = nothing_to_measure(OnAir::Program);
    for _ in 0..90 {
        rig.nearer += 0.003;
        rig.frame();
    }
    rig.run(1000);
    assert!(rig.away() < 0.7, "{:.2} away", rig.away());
}

#[test]
fn after_a_search_in_vain_it_gets_sharp_when_there_is_something_to_measure() {
    for off in [-1.4, 0.0, 1.4] {
        let (mut rig, _) = nothing_to_measure(OnAir::Program);
        rig.run(20_000);
        rig.offset += off * rig.width();
        rig.detail = 1.0;
        rig.run(8000);
        assert!(rig.away() < 0.6, "{off}: {:.2} away", rig.away());
    }
}

#[test]
fn after_a_search_in_vain_it_searches_only_when_the_operator_asks() {
    type Ask = fn(&mut Rig);
    let ways: [(&str, bool, Ask); 5] = [
        ("another person", true, |rig| rig.engine.another_person()),
        ("the same person", true, |rig| rig.engine.look_again()),
        ("off and on", true, |rig| {
            rig.engine.set_on(false);
            rig.run(1000);
            rig.engine.set_on(true);
        }),
        ("not on air", false, |rig| rig.engine.set_on_air(OnAir::No)),
        ("in preview", false, |rig| {
            rig.engine.set_on_air(OnAir::Preview)
        }),
    ];
    for (name, asked, ask) in ways {
        let (mut rig, _) = nothing_to_measure(OnAir::Program);
        let (most, _) = wanders(&mut rig, 20_000);
        assert!(most < 0.3, "{name}: {most:.2} widths before");
        ask(&mut rig);
        let (most, _) = wanders(&mut rig, 20_000);
        let right = if asked { most > 2.0 } else { most < 0.3 };
        assert!(right, "{name}: {most:.2} widths");
    }
}

/// On air the lens is on a test place of a search. Returns also the sharp place.
fn in_the_middle_of_a_search(why: fn(&mut Rig)) -> (Rig, f64) {
    let mut rig = soft(OnAir::Program, 1.0);
    let sharp = rig.lens.get();
    why(&mut rig);
    let until = rig.now + 9000;
    while (rig.lens.get() - sharp).abs() < 1.5 * rig.width() {
        rig.frame();
        assert!(rig.now < until, "it never searches");
    }
    (rig, sharp)
}

#[test]
fn on_air_the_lens_does_not_stay_on_a_test_place_when_the_face_goes() {
    // cam5, 27.12.2026, 11:24:38 (#1).
    let whys: [fn(&mut Rig); 2] = [
        |rig| {
            rig.detail = 0.0;
            rig.engine.look_again();
        },
        |rig| {
            rig.detail = 0.0;
            rig.engine.another_person();
        },
    ];
    for (i, why) in whys.into_iter().enumerate() {
        let (mut rig, sharp) = in_the_middle_of_a_search(why);
        rig.face = false;
        rig.run(300);
        for _ in 0..150 {
            rig.frame();
            let off = (rig.lens.get() - sharp).abs() / rig.width();
            assert!(off < 0.5, "{i}: {off:.2} widths from the sharp place");
        }
        // The face is back and sharp there.
        (rig.face, rig.detail) = (true, 1.0);
        rig.run(8000);
        assert!(rig.away() < 0.5, "{i}: {:.2} away", rig.away());
    }
}

#[test]
fn on_air_a_face_that_comes_back_with_nothing_to_measure_starts_no_search() {
    // cam5, 27.12.2026, 11:24:29 and 11:24:37 (#1).
    for looks in [1, 2] {
        let mut rig = soft(OnAir::Program, 1.0);
        let sharp = rig.lens.get();
        for round in 0..6 {
            // The face walks away: its old place is still measured, then there is no face.
            rig.detail = 0.0;
            for (face, ms) in [(true, 600), (false, 3000), (true, 260 * looks)] {
                rig.face = face;
                rig.run(ms);
            }
            rig.detail = 1.0;
            for _ in 0..30 {
                rig.frame();
                let off = (rig.lens.get() - sharp).abs() / rig.width();
                assert!(off < 0.5, "{looks} looks, round {round}: {off:.2} widths");
            }
        }
    }
}

#[test]
fn on_air_a_blur_is_repaired_although_the_face_went_during_the_search() {
    for off in [-2.0, -1.3, 1.3, 2.0] {
        let mut rig = soft(OnAir::Program, 1.0);
        rig.offset += off * rig.width();
        let from = rig.lens.get();
        while (rig.lens.get() - from).abs() < 0.7 * rig.width() {
            rig.frame();
            assert!(rig.now < 60_000, "{off}: it never searches");
        }
        rig.face = false;
        rig.run(1000);
        rig.face = true;
        rig.run(12_000);
        assert!(rig.away() < 0.6, "{off}: {:.2} away", rig.away());
    }
}

#[test]
fn resting_after_a_search_in_vain_a_face_that_comes_and_goes_moves_nothing() {
    let (mut rig, _) = nothing_to_measure(OnAir::Program);
    let from = rig.lens.get();
    for i in 0..20 {
        rig.face = i % 2 == 1;
        let (most, _) = wanders(&mut rig, 2700);
        let off = (rig.lens.get() - from).abs() / rig.width();
        assert!(most < 0.3 && off < 0.3, "{i}: {most:.2}, {off:.2} widths");
    }
}

#[test]
fn on_air_the_lens_leaves_the_test_place_also_when_the_back_is_held_then() {
    let (mut rig, sharp) = in_the_middle_of_a_search(|rig| {
        rig.detail = 0.0;
        rig.engine.look_again();
    });
    (rig.back, rig.detail) = (Some(0.0), 1.0);
    rig.run(300);
    for _ in 0..150 {
        rig.frame();
        let off = (rig.lens.get() - sharp).abs() / rig.width();
        assert!(off < 0.5, "{off:.2} widths from the sharp place");
    }
}
