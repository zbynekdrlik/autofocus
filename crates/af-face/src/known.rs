//! Tells whether a face is that of somebody seen before, with SFace run by tract: every face gives
//! 128 numbers ([`Print`]), and those of the same person point the same way.
//!
//! On the recording of 27.12.2026 (six persons) the same person had a likeness of 0.50 or more in
//! 88 % of the looks, and nobody else in 140,981 comparisons. It says nothing about a face in profile or
//! clearly blurred.

use crate::Found;
use af_core::memory::{Portrait, Print};
use af_core::sharpness::Region;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// The network takes a face of this size, upright, with the eyes, the nose and the mouth here.
const SIDE: usize = 112;
const PLACES: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];
/// The face without hair and background. It is brought to this brightness and contrast: without
/// that, dim faces resembled nobody.
const ROWS: std::ops::Range<usize> = 20..100;
const COLUMNS: std::ops::Range<usize> = 25..87;
const BRIGHT: f32 = 120.0;
const CONTRAST: f32 = 50.0;
/// Only such a look shows what somebody looks like: surely a face, the nose at most this part of the
/// distance of the eyes beside their middle, and this much difference from pixel to pixel.
/// In a soft face the even contrast raises that too, so it has to be this part of the difference
/// over 8 pixels, which a blur leaves: 0.19 to 0.33 in sharp faces of 27.12.2026, at most 0.16 after
/// a blur of 4 pixels.
const SURE: f32 = 0.85;
const FRONT: f32 = 0.3;
const SHARP: f32 = 4.0;
const FINE: f32 = 0.175;
/// Turned up to here a sharp face still resembles its own looks as often, and nobody else.
const TURNED: f32 = 0.6;

static MODEL: &[u8] = include_bytes!("../model/face_recognition_sface_2021dec.onnx");

/// How the upright face lies in the picture: turned, and `step` picture pixels for each of its own.
#[derive(Debug, Clone, Copy)]
struct Upright {
    middle: [f32; 2],
    along: f32,
    across: f32,
    step: f32,
}

impl Upright {
    fn new(points: &[[f32; 2]; 5]) -> Self {
        let mean = |p: &[[f32; 2]; 5]| -> [f32; 2] {
            std::array::from_fn(|i| p.iter().map(|p| p[i]).sum::<f32>() / 5.0)
        };
        let (from, to) = (mean(points), mean(&PLACES));
        let (mut along, mut across) = (0.0, 0.0);
        for (p, place) in points.iter().zip(&PLACES) {
            let (a, b) = (
                [p[0] - from[0], p[1] - from[1]],
                [place[0] - to[0], place[1] - to[1]],
            );
            along += a[0] * b[0] + a[1] * b[1];
            across += a[1] * b[0] - a[0] * b[1];
        }
        let spread: f32 = points
            .iter()
            .map(|p| (p[0] - from[0]).powi(2) + (p[1] - from[1]).powi(2))
            .sum();
        // The best turn and size that bring the points to their places, the other way round.
        let length = (along * along + across * across).max(1e-6);
        let by = spread / length;
        Self {
            middle: from,
            along: along * by,
            across: across * by,
            step: spread / length.sqrt(),
        }
    }

    /// Where a pixel of the upright face is in the picture.
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let middle = PLACES.iter().fold([0.0; 2], |sum, p| {
            [sum[0] + p[0] / 5.0, sum[1] + p[1] / 5.0]
        });
        let (x, y) = (x - middle[0], y - middle[1]);
        (
            self.middle[0] + self.along * x - self.across * y,
            self.middle[1] + self.across * x + self.along * y,
        )
    }
}

/// The part of the picture with one face, as it was captured.
#[derive(Debug, Clone)]
pub struct Cut {
    pub region: Region,
    /// Row after row, to be filled by whoever has the picture.
    pub luma: Vec<u8>,
    found: Found,
    whole: bool,
}

impl Cut {
    /// What is needed of a picture of `width` x `height` for this face.
    pub fn new(found: Found, width: usize, height: usize) -> Option<Self> {
        let upright = Upright::new(&found.points);
        let end = SIDE as f32;
        let corners =
            [(0.0, 0.0), (end, 0.0), (0.0, end), (end, end)].map(|(x, y)| upright.at(x, y));
        let span = |at: [f32; 4], limit: usize| {
            let low = at.into_iter().fold(f32::MAX, f32::min) - upright.step;
            let high = at.into_iter().fold(f32::MIN, f32::max) + upright.step;
            let inside = |v: f32| v.clamp(0.0, limit as f32) as usize;
            let whole = low >= 0.0 && high <= limit as f32;
            (inside(low), inside(high.ceil()), whole)
        };
        let (left, right, wide) = span(corners.map(|c| c.0), width);
        let (top, bottom, high) = span(corners.map(|c| c.1), height);
        (right > left + 8 && bottom > top + 8).then(|| Self {
            region: Region {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            },
            luma: Vec::new(),
            found,
            whole: wide && high,
        })
    }

    /// Whether a look at it can say what somebody looks like. Told in a moment, and the recogniser
    /// takes a third of a second.
    pub fn is_clear(&self) -> bool {
        self.luma.len() == self.region.width * self.region.height
            && self.shows(&self.upright())
            && self.turn() < TURNED
    }

    /// Whole, surely a face and sharp.
    fn shows(&self, face: &[f32]) -> bool {
        let fine = detail(face, 1);
        let sharp = fine > SHARP && fine > FINE * detail(face, 8);
        self.whole && self.found.score >= SURE && sharp
    }

    /// The mean around a point of the picture, over a square of `step` pixels.
    fn sample(&self, x: f32, y: f32, step: f32) -> f32 {
        let r = self.region;
        let (x, y) = (x - r.x as f32, y - r.y as f32);
        let n = step.ceil().max(1.0) as usize;
        let beside = |i: usize| (i as f32 + 0.5) / n as f32 * step - step / 2.0;
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                let u = (x + beside(i)).clamp(0.0, r.width as f32 - 1.01);
                let v = (y + beside(j)).clamp(0.0, r.height as f32 - 1.01);
                let (a, b) = (u as usize, v as usize);
                let (right, down) = (u - a as f32, v - b as f32);
                let at = |a: usize, b: usize| f32::from(self.luma[b * r.width + a]);
                let row = |b: usize| at(a, b) * (1.0 - right) + at(a + 1, b) * right;
                sum += row(b) * (1.0 - down) + row(b + 1) * down;
            }
        }
        sum / (n * n) as f32
    }

    /// The upright face with even brightness.
    fn upright(&self) -> Vec<f32> {
        let upright = Upright::new(&self.found.points);
        let pixels = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
        let mut face: Vec<f32> = pixels
            .map(|(x, y)| {
                let (x, y) = upright.at(x as f32, y as f32);
                self.sample(x, y, upright.step)
            })
            .collect();
        let inner = || ROWS.flat_map(|y| COLUMNS.map(move |x| y * SIDE + x));
        let count = (ROWS.len() * COLUMNS.len()) as f32;
        let mean = inner().map(|i| face[i]).sum::<f32>() / count;
        let spread = inner().map(|i| (face[i] - mean).powi(2)).sum::<f32>() / count;
        let spread = spread.sqrt().max(1.0);
        for v in &mut face {
            *v = ((*v - mean) / spread * CONTRAST + BRIGHT)
                .clamp(0.0, 255.0)
                .round();
        }
        face
    }

    /// How far the nose is from the middle between the eyes, as a part of their distance.
    fn turn(&self) -> f32 {
        let [left, right, nose, ..] = self.found.points;
        let eyes = (right[0] - left[0]).abs().max(1.0);
        (nose[0] - (left[0] + right[0]) / 2.0).abs() / eyes
    }
}

/// The mean difference of two pixels so far apart in a row.
fn detail(face: &[f32], apart: usize) -> f32 {
    let columns = COLUMNS.start..COLUMNS.end - apart;
    let count = (ROWS.len() * columns.len()) as f32;
    let row = |y: usize| {
        let at = move |x: usize| y * SIDE + x;
        columns
            .clone()
            .map(move |x| (face[at(x + apart)] - face[at(x)]).abs())
    };
    ROWS.flat_map(row).sum::<f32>() / count
}

pub struct Recogniser {
    model: Arc<TypedRunnableModel>,
}

impl Recogniser {
    /// It takes about 100 MB and a third of a second.
    pub fn new() -> Result<Self, String> {
        Self::load().map_err(|e| format!("face recogniser: {e:#}"))
    }

    fn load() -> TractResult<Self> {
        let model = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true)
            .model_for_read(&mut Cursor::new(MODEL))?
            .with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { model })
    }

    /// Look at a face. It takes about 0.35 s on an N100.
    pub fn look(&self, cut: &Cut) -> Result<Portrait, String> {
        if cut.luma.len() != cut.region.width * cut.region.height {
            return Err(format!("face recogniser: {} pixels", cut.luma.len()));
        }
        let face = cut.upright();
        let print = self
            .run(&face)
            .map_err(|e| format!("face recogniser: {e:#}"))?;
        let clear = cut.shows(&face);
        Ok(Portrait {
            print,
            sharp: clear,
            good: clear && cut.turn() < FRONT,
            turned: clear && (FRONT..TURNED).contains(&cut.turn()),
        })
    }

    fn run(&self, face: &[f32]) -> TractResult<Print> {
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, _, y, x)| {
            face[y * SIDE + x]
        });
        let results = self.model.run(tvec!(input.into_tensor().into()))?;
        let plain = results[0].to_plain_array_view::<f32>()?;
        let values: Vec<f32> = plain.iter().copied().collect();
        let print: Print = values
            .try_into()
            .map_err(|_| TractError::msg("the model gives another number of values"))?;
        let length = print.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        Ok(print.map(|v| v / length))
    }
}
