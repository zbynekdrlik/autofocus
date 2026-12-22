//! Finds people, also from behind, with YOLOX-nano run by tract. It gets the same small grey
//! picture as the face detector.
//!
//! On the recording of 22.12.2026 it found the preacher in every picture with a score of 0.78 or
//! more, turned away and completely out of focus too.

use crate::{HEIGHT, PADDED, SHRINK, WIDTH};
use af_core::target::Face;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;

const STRIDES: [usize; 3] = [8, 16, 32];
/// Below it there is nobody.
const SCORE: f32 = 0.45;
/// Two boxes that share more than this part are the same person.
const SAME: f64 = 0.5;
/// The value of the unused rows, as in training.
const PADDING: f32 = 114.0;

static MODEL: &[u8] = include_bytes!("../model/yolox_nano.onnx");

pub struct People {
    model: Arc<TypedRunnableModel>,
}

impl People {
    pub fn new() -> Result<Self, String> {
        Self::load().map_err(|e| format!("person detector: {e:#}"))
    }

    fn load() -> TractResult<Self> {
        // The file fixes 416x416 in its inner shapes; the network itself does not need it.
        let model = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true)
            .model_for_read(&mut Cursor::new(MODEL))?
            .with_input_fact(0, f32::fact([1, 3, PADDED, WIDTH]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { model })
    }

    /// Find the people in a grey picture of [`WIDTH`] x [`HEIGHT`], the surest first. Positions
    /// are those of the full 1920x1080 picture.
    pub fn find(&self, grey: &[u8]) -> Result<Vec<Face>, String> {
        if grey.len() != WIDTH * HEIGHT {
            return Err(format!("person detector: {} pixels", grey.len()));
        }
        self.run(grey)
            .map_err(|e| format!("person detector: {e:#}"))
    }

    fn run(&self, grey: &[u8]) -> TractResult<Vec<Face>> {
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, PADDED, WIDTH), |(_, _, y, x)| {
            grey.get(y * WIDTH + x).map_or(PADDING, |&p| f32::from(p))
        });
        let results = self.model.run(tvec!(input.into_tensor().into()))?;
        let view = results[0].to_plain_array_view::<f32>()?;
        let values: Vec<f32> = view.iter().copied().collect();
        // Every cell has the box, its score and the scores of the 80 classes; a person is the first.
        let mut cells = values.as_chunks::<85>().0.iter();
        let mut found = Vec::new();
        for stride in STRIDES {
            for y in 0..PADDED / stride {
                for x in 0..WIDTH / stride {
                    let Some(cell) = cells.next() else {
                        return Err(TractError::msg("the model has too few cells"));
                    };
                    let score = cell[4] * cell[5];
                    if score < SCORE {
                        continue;
                    }
                    let scale = (stride * SHRINK) as f64;
                    let person = Face {
                        x: (x as f64 + f64::from(cell[0])) * scale,
                        y: (y as f64 + f64::from(cell[1])) * scale,
                        width: f64::from(cell[2].exp()) * scale,
                        height: f64::from(cell[3].exp()) * scale,
                    };
                    found.push((score, person));
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut people: Vec<Face> = Vec::new();
        for (_, person) in found {
            if people.iter().all(|p| p.shared(&person) < SAME) {
                people.push(person);
            }
        }
        Ok(people)
    }
}
