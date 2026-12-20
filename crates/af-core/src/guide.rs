//! Keeps a person sharp by putting together everything that was seen in the last seconds.
//!
//! The sharp focus position is `offset + gain * (size / first size - 1)`: a nearer face looks
//! bigger. The offset is not known, and it wanders. For each possible offset, [`Guide`] asks how
//! well it explains the sharpness of the last seconds at the positions the lens had. The moves
//! that follow the person tell this by themselves. Only when they do not tell enough, the lens
//! makes small test moves.

use crate::controller::{Activity, Frame};
use std::collections::VecDeque;

/// Tuning. Focus positions and distances are the camera's normalised `0..1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    /// Change of the sharp focus position when the face gets twice as big.
    pub size_gain: f64,
    /// Distance from the best position at which half of the sharpness is lost.
    pub half_width: f64,
    /// Focus never leaves this distance from where autofocus was switched on.
    pub max_travel: f64,
    /// Size of a test move.
    pub probe: f64,
    /// Time from a command to the picture.
    pub delay_ms: u64,
    /// Sharpness of a usual face in focus.
    pub usual: f64,
}

impl Default for Config {
    /// Measured on cam5 on 20.12.2026. The half width came out between 0.013 and 0.023; a smaller
    /// value asks for more certainty.
    fn default() -> Self {
        Self {
            size_gain: -0.095,
            half_width: 0.015,
            max_travel: 0.12,
            probe: 0.004,
            delay_ms: 85,
            usual: 30.0,
        }
    }
}

/// Possible offsets on each side of the last one, and their distance in half widths.
const SIDE: usize = 24;
const GRID: f64 = 0.14;
/// How long a picture counts.
const MEMORY_MS: f64 = 1800.0;
/// How much the sharpness of a face changes by itself (logarithm), and how long such a change
/// lasts: pictures closer together say the same.
const FACE_NOISE: f64 = 0.16;
const FACE_NOISE_MS: f64 = 800.0;
/// How well the sharpness of a face in focus is known beforehand (logarithm).
const BEST_SPREAD: f64 = 0.35;
/// The times over which it is learnt.
const BETTER_MS: f64 = 3000.0;
const WORSE_MS: f64 = 60_000.0;
/// How far the offset may have wandered, in half widths.
const OFFSET_SPREAD: f64 = 1.8;
/// Below this part of the sharpness in focus the picture is lost, and the offset may be anywhere.
const LOST: f64 = 0.45;
const LOST_SPREAD: f64 = 3.0;
/// At least this part of it is a sharp picture.
const SHARP: f64 = 0.75;
/// After this time lost, the positions around the last sharp one are tried.
const PATIENCE_MS: u64 = 1000;
/// Distance between them, in half widths, and their number.
const SCAN_STEP: f64 = 0.9;
const SCAN_PLACES: usize = 11;
const SCAN_SETTLE_MS: u64 = 35;
const SCAN_MEASURE_MS: u64 = 60;
/// How much bigger the test moves are then.
const LOST_PROBE: f64 = 2.0;
/// Smoothing of the sharpness for that.
const SEEN_MS: f64 = 400.0;
/// Above this uncertainty, in half widths, the lens makes test moves.
const UNSURE: f64 = 0.45;
/// A test position is held this long.
const PROBE_MS: u64 = 400;
/// Smaller corrections, in half widths, are not worth a move.
const WORTH: f64 = 0.2;
/// Time between two corrections.
const COMMAND_MS: u64 = 120;
/// Bigger faces show coarser detail, see `controller`.
const SIZE_POWER: f64 = 1.5;

/// How one possible offset explains what was seen.
#[derive(Debug, Clone, Copy, Default)]
struct Trial {
    /// Mean and variance of the logarithm of the best possible sharpness it would mean. A right
    /// offset always gives the same one.
    mean: f64,
    variance: f64,
}

/// A walk through the positions around the last sharp one, nearest first.
#[derive(Debug, Clone, Copy)]
struct Scan {
    /// The offset it goes around.
    middle: f64,
    index: usize,
    since: u64,
    sum: f64,
    pictures: u32,
    /// The sharpest position so far: sharpness, offset.
    sharpest: (f64, f64),
}

impl Scan {
    /// Offset of the position measured now, in half widths: 0, 1, -1, 2, -2 and so on.
    fn place(&self) -> f64 {
        let ring = self.index.div_ceil(2) as f64;
        let side = if self.index.is_multiple_of(2) {
            -1.0
        } else {
            1.0
        };
        side * ring * SCAN_STEP
    }
}

#[derive(Debug, Clone)]
pub struct Guide {
    cfg: Config,
    on: bool,
    anchor: f64,
    offset: f64,
    trials: Vec<Trial>,
    /// Weight of the pictures in `trials`, in milliseconds.
    weight: f64,
    /// Logarithm of the sharpness in focus.
    best: f64,
    /// The picture is far less sharp than it could be.
    lost: bool,
    lost_since: Option<u64>,
    /// The last offset that gave a sharp picture.
    sharp_offset: f64,
    scan: Option<Scan>,
    first_size: Option<f64>,
    /// The part of the focus position that follows the face size.
    shift: f64,
    last: Option<u64>,
    /// Logarithm of the sharpness, smoothed.
    now_seen: f64,
    /// Commands and when they show in the picture.
    lens: VecDeque<(u64, f64)>,
    next_command: u64,
    probe_since: Option<u64>,
    unsure: bool,
}

impl Guide {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            on: false,
            anchor: 0.0,
            offset: 0.0,
            trials: vec![Trial::default(); 2 * SIDE + 1],
            weight: 0.0,
            best: cfg.usual.ln(),
            lost: false,
            lost_since: None,
            sharp_offset: 0.0,
            scan: None,
            first_size: None,
            shift: 0.0,
            last: None,
            now_seen: cfg.usual.ln(),
            lens: VecDeque::new(),
            next_command: 0,
            probe_since: None,
            unsure: true,
        }
    }

    /// Start at the focus position the lens has now.
    pub fn enable(&mut self, focus: f64) {
        self.on = true;
        self.anchor = focus;
        self.lens = VecDeque::from([(0, focus)]);
        self.first_size = None;
        self.shift = 0.0;
        self.offset = focus;
        self.sharp_offset = focus;
        self.scan = None;
        self.forget();
        self.best = self.cfg.usual.ln();
        self.now_seen = self.best;
    }

    /// There is no face. Returns where the lens should go if it stands on a test position.
    pub fn pause(&mut self, now: u64) -> Option<f64> {
        self.last = None;
        self.scan = None;
        self.lost_since = None;
        let rest = self.offset + self.shift;
        self.on.then(|| self.command(now, rest)).flatten()
    }

    pub fn disable(&mut self) {
        self.on = false;
    }

    pub fn activity(&self) -> Activity {
        match (self.on, self.unsure) {
            (false, _) => Activity::Off,
            (true, true) => Activity::Searching,
            (true, false) => Activity::Holding,
        }
    }

    fn forget(&mut self) {
        self.trials.fill(Trial::default());
        self.weight = 0.0;
        self.last = None;
        self.probe_since = None;
        self.unsure = true;
        self.lost = false;
        self.lost_since = None;
    }

    fn step(&self) -> f64 {
        self.cfg.half_width * GRID
    }

    fn offset_of(&self, trial: usize) -> f64 {
        self.offset + (trial as f64 - SIDE as f64) * self.step()
    }

    /// Take one frame. Returns the position the lens should move to, if it should move.
    pub fn on_frame(&mut self, now: u64, frame: Frame) -> Option<f64> {
        let usable = frame.sharpness.is_finite() && frame.sharpness > 0.0;
        if !self.on || !usable {
            return None;
        }
        let size = frame.size.filter(|s| s.is_finite() && *s > 0.0);
        let grown = size.map_or(1.0, |s| s / *self.first_size.get_or_insert(s));
        let shift = self.cfg.size_gain * (grown - 1.0);
        self.shift = shift;
        let seen = (frame.sharpness * grown.powf(SIZE_POWER)).ln();

        while self.lens.len() > 1 && self.lens[1].0 + self.cfg.delay_ms <= now {
            self.lens.pop_front();
        }
        let shown = self.lens[0].1;
        if let Some(scan) = self.scan {
            return self.scan(now, scan, seen, shift);
        }
        let dt = self.last.map_or(33.0, |l| now.saturating_sub(l) as f64);
        self.last = Some(now);
        self.learn(dt.min(200.0), shown - shift, seen);
        let spread = self.estimate(dt.min(200.0));
        self.now_seen += (dt / SEEN_MS).min(1.0) * (seen - self.now_seen);
        self.lost = self.now_seen < self.best + LOST.ln();
        if self.now_seen > self.best + SHARP.ln() {
            self.sharp_offset = self.offset;
        }
        if self.lost {
            if now - *self.lost_since.get_or_insert(now) >= PATIENCE_MS {
                let scan = Scan {
                    middle: self.sharp_offset,
                    index: 0,
                    since: now,
                    sum: 0.0,
                    pictures: 0,
                    sharpest: (f64::NEG_INFINITY, self.sharp_offset),
                };
                self.unsure = true;
                self.scan = Some(scan);
                return self.command(now, scan.middle + shift);
            }
        } else {
            self.lost_since = None;
        }

        self.unsure = self.lost || spread > UNSURE * self.cfg.half_width;
        if now < self.next_command {
            return None;
        }
        let mut target = self.offset + shift;
        if self.unsure {
            let since = *self.probe_since.get_or_insert(now);
            // One side, the other side, and again.
            let side = if ((now - since) / PROBE_MS).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            let far = if self.lost { LOST_PROBE } else { 1.0 };
            target += side * self.cfg.probe * far;
        } else {
            self.probe_since = None;
        }
        self.command(now, target)
    }

    /// Send the lens somewhere, if it is worth a move.
    fn command(&mut self, now: u64, target: f64) -> Option<f64> {
        let travel = self.cfg.max_travel;
        let target = target
            .clamp(self.anchor - travel, self.anchor + travel)
            .clamp(0.0, 1.0);
        let last = self.lens.back()?.1;
        if (target - last).abs() < WORTH * self.cfg.half_width {
            return None;
        }
        self.next_command = now + COMMAND_MS;
        self.lens.push_back((now, target));
        Some(target)
    }

    /// Measure one position of the scan, then go to the next one or stop at the sharpest.
    fn scan(&mut self, now: u64, mut scan: Scan, seen: f64, shift: f64) -> Option<f64> {
        let age = now - scan.since;
        if age < self.cfg.delay_ms + SCAN_SETTLE_MS {
            return None;
        }
        scan.sum += seen;
        scan.pictures += 1;
        if age < self.cfg.delay_ms + SCAN_SETTLE_MS + SCAN_MEASURE_MS {
            self.scan = Some(scan);
            return None;
        }
        let here = scan.middle + scan.place() * self.cfg.half_width;
        let sharp = scan.sum / f64::from(scan.pictures);
        if sharp > scan.sharpest.0 {
            scan.sharpest = (sharp, here);
        }
        scan.index += 1;
        let found = sharp > self.best + SHARP.ln();
        if found || scan.index >= SCAN_PLACES {
            self.scan = None;
            self.offset = scan.sharpest.1;
            self.forget();
            self.now_seen = scan.sharpest.0;
            if !found {
                // Nothing is as sharp as before: the light or the face is another one.
                self.best = scan.sharpest.0;
            }
            return self.command(now, self.offset + shift);
        }
        (scan.since, scan.sum, scan.pictures) = (now, 0.0, 0);
        let next = scan.middle + scan.place() * self.cfg.half_width;
        self.scan = Some(scan);
        self.command(now, next + shift)
    }

    /// Put the picture into every trial. `position` is the lens position without the part that
    /// follows the face size.
    fn learn(&mut self, dt: f64, position: f64, seen: f64) {
        let keep = (-dt / MEMORY_MS).exp();
        self.weight = self.weight * keep + dt;
        let share = dt / self.weight;
        for i in 0..self.trials.len() {
            let away = (position - self.offset_of(i)) / self.cfg.half_width;
            let best = seen + (1.0 + away * away).ln();
            let t = &mut self.trials[i];
            let off = best - t.mean;
            t.mean += share * off;
            t.variance = (1.0 - share) * (t.variance + share * off * off);
        }
    }

    /// Find the most likely offset and make it the middle of the trials. Returns how far off it
    /// may be.
    fn estimate(&mut self, dt: f64) -> f64 {
        let pictures = self.weight / FACE_NOISE_MS;
        let half = self.cfg.half_width;
        let offset_spread = if self.lost {
            LOST_SPREAD
        } else {
            OFFSET_SPREAD
        };
        let cost: Vec<f64> = (0..self.trials.len())
            .map(|i| {
                let t = &self.trials[i];
                let wandered = (i as f64 - SIDE as f64) * GRID / offset_spread;
                let odd = (t.mean - self.best) / BEST_SPREAD;
                0.5 * (pictures * t.variance / FACE_NOISE.powi(2) + wandered.powi(2) + odd.powi(2))
            })
            .collect();
        let least = cost.iter().copied().fold(f64::INFINITY, f64::min);
        let (mut sum, mut mean, mut square) = (0.0, 0.0, 0.0);
        for (i, c) in cost.iter().enumerate() {
            let (p, x) = ((least - c).exp(), i as f64 - SIDE as f64);
            sum += p;
            mean += p * x;
            square += p * x * x;
        }
        mean /= sum;
        let spread = (square / sum - mean * mean).max(0.0).sqrt() * GRID * half;

        let steps = mean.round() as isize;
        let top = self.trials[(SIDE as isize + steps).clamp(0, 2 * SIDE as isize) as usize].mean;
        // Believe in better at once, in worse only slowly: a blurred picture is not the new best.
        let time = if top > self.best { BETTER_MS } else { WORSE_MS };
        self.best += (dt / time).min(1.0) * (top - self.best);
        self.recentre(steps);
        spread
    }

    /// Move the trials by whole steps, so that the likely offset stays in the middle.
    fn recentre(&mut self, steps: isize) {
        if steps == 0 {
            return;
        }
        let end = self.trials.len() as isize - 1;
        let old = self.trials.clone();
        for (i, t) in self.trials.iter_mut().enumerate() {
            *t = old[(i as isize + steps).clamp(0, end) as usize];
        }
        self.offset += steps as f64 * self.step();
    }
}
