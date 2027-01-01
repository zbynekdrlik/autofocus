//! The controller on three real walks of 20.12.2026 (cam5): the faces the detector found in each
//! picture, with all their jitter, turned heads and people who pass by. Where the focus should be
//! comes from the face size, smoothed with knowledge of the future, plus the error that the size
//! showed against the measured focus peaks. `walks/*.csv`: milliseconds, x, y, width, height.

use af_core::controller::Frame;
use af_core::guide::{Config, Guide};
use af_core::target::{Face, Target};
use std::collections::VecDeque;

const WALKS: [&str; 3] = [
    include_str!("walks/t4.csv"),
    include_str!("walks/t5.csv"),
    include_str!("walks/t6.csv"),
];
/// Focus and face size at a middle distance, and the measured gain between them.
const FOCUS: f64 = 0.868;
const SIZE: f64 = 190.0;
const GAIN: f64 = -0.095;
/// Focal length of the recording: a face at the lectern had this size and that one in pixels.
const RECORDED_MM: f64 = 146.0;
/// Smaller moves back are not seen: they change the sharpness by less than 3 %.
const PULSE: f64 = 0.0022;
/// Half width of the sharpness curve.
const WIDTH: f64 = 0.0129;

fn size(f: &Face) -> f64 {
    (f.width * f.height).sqrt()
}

fn read(walk: &str) -> Vec<(u64, Face)> {
    walk.lines()
        .map(|line| {
            let n: Vec<f64> = line.split(',').map(|v| v.parse().unwrap()).collect();
            let face = Face {
                x: n[1],
                y: n[2],
                width: n[3],
                height: n[4],
            };
            (n[0] as u64, face)
        })
        .collect()
}

/// The real face size at `now`: the middle value of 1.2 seconds around it.
fn true_size(faces: &[(u64, Face)], now: u64) -> f64 {
    let from = faces.partition_point(|f| f.0 + 600 < now);
    let to = faces.partition_point(|f| f.0 <= now + 600);
    // Somebody who passes by in front looks much bigger.
    let mut sizes: Vec<f64> = faces[from..to].iter().map(|f| size(&f.1)).collect();
    sizes.retain(|s| *s < 260.0);
    sizes.sort_by(f64::total_cmp);
    sizes.get(sizes.len() / 2).copied().unwrap_or(SIZE)
}

/// A random value that wanders around 0, the same on every run.
struct Wander {
    random: u64,
    value: f64,
    keep: f64,
    step: f64,
}

impl Wander {
    /// `spread` is its standard deviation, `seconds` how long it keeps a value.
    fn new(random: u64, spread: f64, seconds: f64) -> Self {
        let keep = (-1.0 / (30.0 * seconds)).exp();
        Self {
            random,
            value: 0.0,
            keep,
            // Uniform in -1..1 has a standard deviation of 1 / sqrt(3).
            step: spread * (3.0 * (1.0 - keep * keep)).sqrt(),
        }
    }

    fn next(&mut self) -> f64 {
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let uniform = (self.random >> 33) as f64 / f64::from(1u32 << 30) - 1.0;
        self.value = self.keep * self.value + self.step * uniform;
        self.value
    }
}

struct Result {
    /// Share of the time with at least 70 % of the best sharpness, while there was a face.
    sharp: f64,
    /// The longest time below 50 %, in seconds.
    worst: f64,
    moves_per_minute: f64,
    /// Moves back against the one before, within two seconds and bigger than the eye forgives, a
    /// minute: the picture pulses.
    pulses: f64,
}

/// How the lens, the camera and the person really are, unknown to the controller.
#[derive(Clone, Copy)]
struct World {
    gain: f64,
    width: f64,
    size_error: f64,
    face_noise: f64,
    start: f64,
    delay: u64,
    /// What the guide is told about it.
    told: u64,
    /// The person stands still: only the jitter of the detector is left of the walk.
    stands: bool,
    /// The focal length. The sharp range and `width` belong to 150 mm.
    mm: f64,
}

impl Default for World {
    fn default() -> Self {
        Self {
            gain: GAIN,
            width: WIDTH,
            size_error: 0.004,
            face_noise: 0.12,
            start: 0.0,
            delay: 85,
            told: 85,
            stands: false,
            mm: 150.0,
        }
    }
}

fn follow(walk: &str, seed: u64, world: &World) -> Result {
    let faces = read(walk);
    let start = |now| {
        if world.stands {
            FOCUS
        } else {
            FOCUS + world.gain * (true_size(&faces, now) / SIZE - 1.0)
        }
    };
    let mut lens = start(0) + world.start;
    let mut controller = Guide::new(Config {
        delay_ms: world.told,
        ..Config::default()
    });
    controller.read_zoom(world.mm);
    controller.take_over(lens);
    let mut target = Target::new(1920, 1080, 600);
    let mut face_moves = Wander::new(seed, world.face_noise, 0.4);
    let mut size_error = Wander::new(seed + 100, world.size_error, 6.0);
    let (mut last_move, mut pulses) = ((0, 0.0), 0);
    let mut pending: VecDeque<(u64, f64)> = VecDeque::new();
    let (mut next_find, mut paused, mut last) = (0, false, lens);
    let (mut good, mut seen, mut moves) = (0, 0, 0);
    let (mut blurred, mut worst) = (0u64, 0u64);
    let end = faces.last().unwrap().0;
    for now in (0..end).step_by(33) {
        while pending.front().is_some_and(|c| c.0 <= now) {
            lens = pending.pop_front().unwrap().1;
        }
        if now >= next_find {
            next_find = now + 260;
            let i = faces.partition_point(|f| f.0 + 16 < now);
            let mut found: Vec<Face> = faces[i..]
                .iter()
                .take(1)
                .filter(|f| f.0 < now + 34)
                .map(|f| f.1)
                .collect();
            if world.stands {
                let walked = true_size(&faces, now) / SIZE;
                for f in &mut found {
                    f.width /= walked;
                    f.height /= walked;
                }
            }
            target.found(now, &found, 960.0, 540.0);
        }
        let real = if world.stands {
            SIZE
        } else {
            true_size(&faces, now)
        };
        let best = FOCUS + world.gain * (real / SIZE - 1.0) + size_error.next();
        let quality =
            1.0 / (1.0 + ((lens - best) / (world.width * (150.0 / world.mm).powf(1.8))).powi(2));
        let sharpness = 20.0 * quality * face_moves.next().exp();
        let mut command = |focus: f64| {
            moves += 1;
            let by = focus - last;
            let (at, before) = last_move;
            if by * before < 0.0 && now - at < 2000 && by.abs().min(before.abs()) > PULSE {
                pulses += 1;
            }
            last_move = (now, by);
            last = focus;
            pending.push_back((now + world.delay, focus));
        };
        let Some(face) = target.face(now) else {
            if !std::mem::replace(&mut paused, true)
                && let Some(focus) = controller.pause(now, false)
            {
                command(focus);
            }
            continue;
        };
        paused = false;
        let frame = Frame {
            sharpness,
            brightness: 80.0,
            // The walks were recorded near the short end of the zoom.
            size: Some(size(&face) / RECORDED_MM),
            zoom: Some(world.mm),
            zooming: false,
            across: 0.0,
        };
        if let Some(focus) = controller.on_frame(now, frame) {
            command(focus);
        }
        seen += 1;
        good += u32::from(quality > 0.7);
        blurred = if quality < 0.5 { blurred + 33 } else { 0 };
        worst = worst.max(blurred);
    }
    let minutes = end as f64 / 60_000.0;
    Result {
        sharp: f64::from(good) / f64::from(seen),
        worst: worst as f64 / 1000.0,
        moves_per_minute: f64::from(moves) / minutes,
        pulses: f64::from(pulses) / minutes,
    }
}

/// One walk with `seeds` different noises.
struct Summary {
    sharp: f64,
    worst: f64,
    moves: f64,
    pulses: f64,
}

fn summary(world: &World) -> Summary {
    let all: Vec<Result> = WALKS
        .iter()
        .flat_map(|walk| (1..=4).map(|seed| follow(walk, seed, world)))
        .collect();
    let mean = |f: fn(&Result) -> f64| all.iter().map(f).sum::<f64>() / all.len() as f64;
    Summary {
        sharp: mean(|r| r.sharp),
        worst: all.iter().map(|r| r.worst).fold(0.0, f64::max),
        moves: mean(|r| r.moves_per_minute),
        pulses: mean(|r| r.pulses),
    }
}

#[test]
fn real_walks_stay_sharp_also_when_the_lens_is_not_as_expected() {
    let usual = World::default();
    for (name, world, sharp, worst) in [
        ("as expected", usual, 0.92, 2.5),
        (
            "starts too far",
            World {
                start: 0.03,
                ..usual
            },
            0.90,
            3.0,
        ),
        (
            "starts too near",
            World {
                start: -0.03,
                ..usual
            },
            0.90,
            3.0,
        ),
        (
            "smaller gain",
            World {
                gain: -0.07,
                ..usual
            },
            0.87,
            2.5,
        ),
        (
            "bigger gain",
            World {
                gain: -0.13,
                ..usual
            },
            0.82,
            3.0,
        ),
        (
            "narrow range",
            World {
                width: 0.009,
                ..usual
            },
            0.78,
            3.5,
        ),
        (
            "wide range",
            World {
                width: 0.02,
                ..usual
            },
            0.95,
            2.5,
        ),
        (
            "size misleads",
            World {
                size_error: 0.008,
                ..usual
            },
            0.78,
            3.0,
        ),
        (
            "restless face",
            World {
                face_noise: 0.2,
                ..usual
            },
            0.90,
            3.0,
        ),
        (
            "stands still",
            World {
                stands: true,
                ..usual
            },
            0.95,
            2.0,
        ),
        (
            "stands, long zoom",
            World {
                stands: true,
                mm: 290.0,
                size_error: 0.001,
                ..usual
            },
            0.93,
            2.5,
        ),
        (
            "walks, 200 mm",
            World {
                mm: 200.0,
                size_error: 0.002,
                ..usual
            },
            0.78,
            2.5,
        ),
        (
            "slow picture",
            World {
                delay: 120,
                ..usual
            },
            0.90,
            2.5,
        ),
    ] {
        let s = summary(&world);
        println!(
            "{name}: sharp {:.3}, blurred for {:.1} s at most, {:.0} moves and {:.1} pulses a minute",
            s.sharp, s.worst, s.moves, s.pulses
        );
        // The owner asked for a calm picture before the last percent of sharpness.
        let calm = s.moves < 65.0 && s.pulses < 12.0;
        assert!(s.sharp > sharp && s.worst < worst && calm, "{name}");
        assert!(!world.stands || s.pulses < 3.0, "{name}");
    }
}

#[test]
fn real_walks_stay_sharp_with_a_picture_that_comes_late() {
    // Told 85 ms as on cam5, it is 0.84 sharp at 250 ms, and 0.77 at 430 ms with a blur of 9 s.
    for (delay, sharp) in [(250, 0.90), (430, 0.865)] {
        let s = summary(&World {
            delay,
            told: delay,
            ..World::default()
        });
        println!(
            "{delay} ms: sharp {:.3}, blurred for {:.1} s at most, {:.0} moves and {:.1} pulses a minute",
            s.sharp, s.worst, s.moves, s.pulses
        );
        assert!(
            s.sharp > sharp && s.worst < 1.5 && s.pulses < 6.0,
            "{delay}"
        );
    }
}
