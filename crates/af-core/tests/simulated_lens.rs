//! The controller against a simulated lens with the delay, curve and noise measured on cam5.

use af_core::controller::{Activity, Config, Controller, Frame};
use af_core::lens::Lens;
use std::collections::VecDeque;

/// Half width of the sharpness curve of the microphone stand.
const WIDTH: f64 = 0.0129;
const START: f64 = 0.8725;

struct Rig {
    controller: Controller,
    /// Commands on their way to the picture: when they show, position.
    pending: VecDeque<(u64, f64)>,
    focus: f64,
    random: u64,
    /// Exposure. The measure cancels it out, up to a small rest.
    light: f64,
    /// The face size is measured too, and changes with the distance by this gain.
    faces: bool,
    gain: f64,
    now: u64,
    /// From a command to the picture that shows it.
    delay: u64,
    commands: Vec<f64>,
}

impl Rig {
    fn new() -> Self {
        Self::with_noise(1)
    }

    fn with_noise(random: u64) -> Self {
        let mut controller = Controller::new(Config::default());
        controller.enable(START);
        Self {
            controller,
            pending: VecDeque::new(),
            focus: START,
            random,
            light: 1.0,
            faces: false,
            gain: Config::default().size_gain,
            now: 0,
            delay: 104,
            commands: Vec::new(),
        }
    }

    /// A camera whose picture comes this late, and a controller that is told so.
    fn with_delay(delay_ms: u64) -> Self {
        let mut rig = Self::new();
        rig.controller = Controller::new(Config {
            delay_ms,
            ..Config::default()
        });
        rig.controller.enable(START);
        rig.delay = delay_ms;
        rig
    }

    /// Uniform in -1..1, the same on every run.
    fn noise(&mut self) -> f64 {
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.random >> 33) as f64 / f64::from(1u32 << 30) - 1.0
    }

    /// One frame at 30 fps. Returns the true sharpness relative to the best possible.
    fn frame(&mut self, subject: f64, detail: f64) -> f64 {
        self.now += 33;
        while let Some(&(at, focus)) = self.pending.front()
            && at <= self.now
        {
            self.focus = focus;
            self.pending.pop_front();
        }
        let sharp = 1.0 / (1.0 + ((self.focus - subject) / WIDTH).powi(2));
        let frame = Frame {
            sharpness: 20.0 * detail * sharp * self.light.powf(0.2) * (1.0 + 0.025 * self.noise()),
            brightness: 60.0 * self.light,
            size: self
                .faces
                .then(|| size_at(subject - START, self.gain) * (1.0 + 0.03 * self.noise())),
            zoom: None,
            zooming: false,
            across: 0.0,
        };
        if let Some(focus) = self.controller.on_frame(self.now, frame) {
            self.commands.push(focus);
            self.pending.push_back((self.now + self.delay, focus));
        }
        sharp
    }

    fn run(&mut self, seconds: u64, subject: impl Fn(f64) -> f64, detail: f64) -> Vec<f64> {
        let start = self.now;
        (0..seconds * 30)
            .map(|_| {
                let t = (self.now - start) as f64 / 1000.0;
                self.frame(subject(t), detail)
            })
            .collect()
    }
}

/// The size of a face that is sharp this far from where one of the usual size is, as measured on
/// 22.12.2026: nearer the focus changes less and less.
fn size_at(away: f64, gain: f64) -> f64 {
    let bigger = if away * gain > 0.0 {
        away / (gain - 0.73 * away)
    } else {
        away / gain
    };
    1.3 * (1.0 + bigger)
}

/// Share of frames that keep at least 70 % of the best sharpness.
fn share_sharp(frames: &[f64]) -> f64 {
    frames.iter().filter(|&&s| s > 0.7).count() as f64 / frames.len() as f64
}

/// Walking forth and back within +-0.02 of focus, once in `period` seconds.
fn walk(period: f64) -> impl Fn(f64) -> f64 {
    move |t| START + 0.02 * (t * std::f64::consts::TAU / period).sin()
}

#[test]
fn a_still_subject_never_moves_the_lens() {
    let mut rig = Rig::new();
    rig.run(120, |_| START, 1.0);
    assert_eq!(rig.commands, []);
    assert_eq!(rig.controller.activity(), Activity::Holding);
}

#[test]
fn a_walking_subject_stays_sharp() {
    for (period, at_least) in [(15.0, 0.85), (20.0, 0.90), (30.0, 0.95)] {
        let mean = |enabled: bool| {
            let total: f64 = (1..=20)
                .map(|noise| {
                    let mut rig = Rig::with_noise(noise);
                    if !enabled {
                        rig.controller.disable();
                    }
                    share_sharp(&rig.run(60, walk(period), 1.0))
                })
                .sum();
            total / 20.0
        };
        let (with, without) = (mean(true), mean(false));
        println!("period {period}: with {with:.3}, without {without:.3}");
        assert!(with > at_least, "period {period}: with autofocus {with}");
        assert!(without < 0.45, "period {period}: without {without}");
    }
}

#[test]
fn after_one_step_of_the_subject_the_lens_finds_it_and_rests() {
    for step in [-0.025, -0.01, 0.01, 0.025] {
        let mut rig = Rig::new();
        rig.run(2, |_| START, 1.0);
        rig.run(5, |_| START + step, 1.0);
        assert!(
            (rig.focus - START - step).abs() < 0.003,
            "step {step}: {}",
            rig.focus - START
        );
        let moves = rig.commands.len();
        rig.run(60, |_| START + step, 1.0);
        assert!(rig.commands.len() - moves <= 4, "step {step}: still moving");
    }
}

#[test]
fn with_a_picture_that_comes_late_it_finds_the_subject_too() {
    for delay in [150, 250, 400] {
        for step in [-0.025, -0.01, 0.01, 0.025] {
            let mut rig = Rig::with_delay(delay);
            rig.run(2, |_| START, 1.0);
            rig.run(9, |_| START + step, 1.0);
            let away = rig.focus - START - step;
            assert!(away.abs() < 0.003, "{delay} ms, step {step}: {away}");
        }
    }
}

#[test]
fn a_subject_that_turns_away_does_not_drag_the_focus() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    for _ in 0..30 * 20 {
        rig.frame(START, 0.4);
        // It looks around now and then, but stays here.
        assert!((rig.focus - START).abs() < 0.015, "{}", rig.focus - START);
    }
}

#[test]
fn focus_never_leaves_its_travel() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    rig.run(30, |_| START - 0.08, 1.0);
    let travel = Config::default().max_travel;
    assert!(!rig.commands.is_empty());
    for c in &rig.commands {
        assert!((c - START).abs() <= travel + 1e-9, "{c}");
    }
}

#[test]
fn a_picture_without_detail_stops_the_search() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    rig.run(10, |_| START, 0.0);
    assert_eq!(rig.controller.activity(), Activity::Holding);
    assert!((rig.focus - START).abs() < 1e-9);
}

#[test]
fn switched_off_it_never_moves_the_lens() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    rig.controller.disable();
    rig.run(10, walk(20.0), 1.0);
    assert_eq!(rig.commands, []);
    assert_eq!(rig.controller.activity(), Activity::Off);
}

#[test]
fn a_broken_measurement_is_ignored() {
    let mut controller = Controller::new(Config::default());
    controller.enable(START);
    for i in 0..300 {
        let frame = Frame {
            sharpness: if i % 2 == 0 { f64::NAN } else { 780.0 },
            brightness: if i % 3 == 0 { f64::NAN } else { 60.0 },
            size: Some(if i % 5 == 0 { f64::NAN } else { 190.0 }),
            zoom: None,
            zooming: false,
            across: 0.0,
        };
        assert_eq!(controller.on_frame(i * 33, frame), None);
    }
}

#[test]
fn a_light_change_during_a_search_does_not_pull_the_focus() {
    // Close the iris at every moment of a search that a small step of the subject started.
    for delay in 0..40 {
        for light in [0.6, 1.5] {
            let mut rig = Rig::new();
            rig.run(2, |_| START, 1.0);
            for _ in 0..delay {
                rig.frame(START + 0.006, 1.0);
            }
            let before = rig.commands.len();
            rig.light = light;
            rig.run(5, |_| START + 0.006, 1.0);
            for c in &rig.commands[before..] {
                assert!(
                    (c - START - 0.006).abs() < 0.012,
                    "delay {delay}, light {light}: {}",
                    c - START
                );
            }
            assert!((rig.focus - START - 0.006).abs() < 0.003);
        }
    }
}

#[test]
fn a_slow_fade_ends_in_focus() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    for i in 0..150 {
        rig.light = 1.0 - 0.7 * f64::from(i) / 150.0;
        rig.frame(START, 1.0);
        assert!((rig.focus - START).abs() < 0.008, "{}", rig.focus - START);
    }
    rig.run(5, |_| START, 1.0);
    assert!((rig.focus - START).abs() < 0.003);
    assert_eq!(rig.controller.activity(), Activity::Holding);
}

#[test]
fn a_face_that_talks_and_turns_does_not_lose_the_focus() {
    // What the ratio of fine to coarse detail leaves of it: about half as much as the detail
    // itself (recording of a person, 20.12.2026).
    let (mut frames, mut moves) = (Vec::new(), 0);
    for start in 0..20 {
        let mut rig = Rig::with_noise(start + 1);
        for i in 0..30 * 60 {
            let t = f64::from(i) / 30.0 + start as f64;
            let detail = 1.0 + 0.1 * (t * 5.1).sin() + 0.065 * (t * 11.7).sin();
            frames.push(rig.frame(START, detail));
        }
        moves += rig.commands.len();
    }
    let (sharp, per_minute) = (share_sharp(&frames), moves / 20);
    println!("talking: sharp {sharp:.3}, {per_minute} moves a minute");
    assert!(sharp > 0.9, "{sharp}");
    assert!(per_minute < 230, "{per_minute} moves a minute");
}

#[test]
fn a_paused_search_brings_the_lens_back() {
    let mut rig = Rig::new();
    rig.run(2, |_| START, 1.0);
    while rig.controller.activity() != Activity::Searching {
        rig.frame(START + 0.01, 1.0);
    }
    assert_eq!(rig.controller.pause(), Some(START));
    assert_eq!(rig.controller.activity(), Activity::Off);
    assert_eq!(rig.controller.pause(), None);
}

#[test]
fn it_does_not_rest_on_a_blurred_face() {
    // The subject jumps while the picture is unusable, so every search starts far out of focus.
    for jump in [-0.035, -0.02, 0.02, 0.035] {
        for noise in 1..=10 {
            let mut rig = Rig::with_noise(noise);
            rig.run(3, |_| START, 1.0);
            rig.run(12, |_| START + jump, 1.0);
            assert!(
                (rig.focus - START - jump).abs() < 0.005,
                "jump {jump}, noise {noise}: {}",
                rig.focus - START
            );
        }
    }
}

#[test]
fn the_face_size_shows_the_way() {
    // The person comes much nearer at once, and the lens is another one than the start value says.
    for gain in [-0.07, -0.109, -0.16] {
        for step in [-0.04, -0.025, 0.025] {
            let mut rig = Rig::new();
            (rig.faces, rig.gain) = (true, gain);
            rig.run(3, |_| START, 1.0);
            let frames = rig.run(30, |_| START + step, 1.0);
            let late = share_sharp(&frames[4 * 30..]);
            assert!(late > 0.95, "gain {gain}, step {step}: {late}");
        }
    }
}

#[test]
fn guided_by_the_face_size_it_follows_with_few_moves() {
    // Walks as on cam5 (focus +-0.02, forth and back in 20 s), and a face that talks and turns.
    for (name, depth, at_least, at_most) in [("walk", 0.02, 0.93, 150), ("stand", 0.0, 0.95, 80)] {
        let (mut frames, mut moves) = (Vec::new(), 0);
        for noise in 1..=20 {
            let mut rig = Rig::with_noise(noise);
            rig.faces = true;
            for i in 0..30 * 60 {
                let t = f64::from(i) / 30.0;
                let subject = START + depth * (t * std::f64::consts::TAU / 20.0).sin();
                let t = t + noise as f64;
                let detail = 1.0 + 0.1 * (t * 5.1).sin() + 0.065 * (t * 11.7).sin();
                frames.push(rig.frame(subject, detail));
            }
            moves += rig.commands.len();
        }
        let (sharp, per_minute) = (share_sharp(&frames), moves / 20);
        println!("guided {name}: sharp {sharp:.3}, {per_minute} moves a minute");
        assert!(sharp > at_least && per_minute < at_most, "{name}");
    }
}

#[test]
fn a_wide_walk_stays_sharp_with_the_face_size() {
    let share = |faces: bool| {
        let total: f64 = (1..=20)
            .map(|noise| {
                let mut rig = Rig::with_noise(noise);
                rig.faces = faces;
                let path = |t: f64| START + 0.05 * (t * std::f64::consts::TAU / 30.0).sin();
                share_sharp(&rig.run(60, path, 1.0))
            })
            .sum();
        total / 20.0
    };
    let (with, without) = (share(true), share(false));
    println!("wide walk: with face size {with:.3}, without {without:.3}");
    assert!(with > 0.8, "{with}");
}

#[test]
fn without_a_face_size_the_canon_is_never_sent_to_an_end() {
    let mut rig = Rig::new();
    rig.controller = Controller::new(Config {
        lens: Lens::Canon24To105,
        ..Config::default()
    });
    rig.controller.enable(0.95);
    rig.focus = 0.95;
    // Sharper and sharper up to the end of the lens.
    let _ = rig.run(40, |t| 0.95 + 0.004 * t, 1.0);
    let highest = rig.commands.iter().copied().fold(0.0, f64::max);
    assert!(highest > 0.97, "it never went there: {highest}");
    assert!(highest <= 0.98, "{highest}");
}
