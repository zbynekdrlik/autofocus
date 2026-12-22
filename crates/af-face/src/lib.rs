//! Finds faces in a small grey picture with YuNet, run by tract (no native library).
//!
//! On the cam5 test pictures of 20.12.2026, grey and at this size, every whole face scored
//! 0.78-0.90, a blurred half face about 0.3 and a picture without a face below 0.1.

pub mod person;

use af_core::target::Face;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// The picture size the detector takes: the 1920x1080 picture made [`SHRINK`] times smaller.
pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 180;
pub const SHRINK: usize = 6;

/// The network needs multiples of 32.
const GRID: usize = 32;
const PADDED: usize = 192;
/// The part of the picture that is enough for one known face, at a quarter of the cost.
const PART_WIDTH: usize = 160;
const PART_HEIGHT: usize = 96;
/// A face bigger than this part of it does not fit in for sure.
const FITS: f64 = 0.45;
const STRIDES: [usize; 3] = [8, 16, 32];
/// Below it there is no face.
const SCORE: f32 = 0.6;
/// Two boxes that share more than this part are the same face.
const SAME: f64 = 0.3;

static MODEL: &[u8] = include_bytes!("../model/face_detection_yunet_2023mar.onnx");

/// Output positions of one stride.
struct Outputs {
    stride: usize,
    class: usize,
    object: usize,
    bounds: usize,
}

pub struct Detector {
    whole: Arc<TypedRunnableModel>,
    part: Arc<TypedRunnableModel>,
    outputs: Vec<Outputs>,
}

impl Detector {
    pub fn new() -> Result<Self, String> {
        Self::load().map_err(|e| format!("face detector: {e:#}"))
    }

    fn load() -> TractResult<Self> {
        // The file fixes 640x640 in its inner shapes; the network itself does not need it.
        let model = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true)
            .model_for_read(&mut Cursor::new(MODEL))?;
        let names: Vec<String> = model
            .output_outlets()?
            .iter()
            .map(|&o| {
                let label = model.outlet_label(o);
                label.unwrap_or(&model.node(o.node).name).to_owned()
            })
            .collect();
        let position = |kind: &str, stride: usize| {
            let name = format!("{kind}_{stride}");
            let found = names.iter().position(|n| *n == name);
            found.ok_or_else(|| TractError::msg(format!("the model has no output {name}")))
        };
        let outputs = STRIDES
            .iter()
            .map(|&stride| {
                Ok(Outputs {
                    stride,
                    class: position("cls", stride)?,
                    object: position("obj", stride)?,
                    bounds: position("bbox", stride)?,
                })
            })
            .collect::<TractResult<_>>()?;
        let sized = |model: InferenceModel, width: usize, height: usize| {
            model
                .with_input_fact(0, f32::fact([1, 3, height, width]).into())?
                .into_optimized()?
                .into_runnable()
        };
        Ok(Self {
            part: sized(model.clone(), PART_WIDTH, PART_HEIGHT)?,
            whole: sized(model, WIDTH, PADDED)?,
            outputs,
        })
    }

    /// Find the faces in a grey picture of [`WIDTH`] x [`HEIGHT`]. Positions are those of the
    /// full 1920x1080 picture.
    pub fn find(&self, grey: &[u8]) -> Result<Vec<Face>, String> {
        if grey.len() != WIDTH * HEIGHT {
            return Err(format!("face detector: {} pixels", grey.len()));
        }
        self.run(&self.whole, grey, (0, 0), (WIDTH, PADDED))
            .map_err(|e| format!("face detector: {e:#}"))
    }

    /// Find the faces around a known one, and tell which part of the picture was looked at. `None`
    /// when the face is too big for that.
    pub fn find_near(&self, grey: &[u8], face: &Face) -> Result<Option<(Vec<Face>, Face)>, String> {
        if grey.len() != WIDTH * HEIGHT {
            return Err(format!("face detector: {} pixels", grey.len()));
        }
        let fits = |size: f64, part: usize| size <= FITS * (part * SHRINK) as f64;
        if !fits(face.width, PART_WIDTH) || !fits(face.height, PART_HEIGHT) {
            return Ok(None);
        }
        // On the grid of the whole picture, so that the network sees the face the same way.
        let start = |middle: f64, part: usize, all: usize| {
            let start = middle / SHRINK as f64 - part as f64 / 2.0;
            let cell = (start / GRID as f64).round().max(0.0) as usize * GRID;
            cell.min(all - part)
        };
        let corner = (
            start(face.x, PART_WIDTH, WIDTH),
            start(face.y, PART_HEIGHT, PADDED),
        );
        let full = |pixels: usize| (pixels * SHRINK) as f64;
        let part = Face {
            x: full(corner.0 + PART_WIDTH / 2),
            y: full(corner.1 + PART_HEIGHT / 2),
            width: full(PART_WIDTH),
            height: full(PART_HEIGHT),
        };
        self.run(&self.part, grey, corner, (PART_WIDTH, PART_HEIGHT))
            .map(|faces| Some((faces, part)))
            .map_err(|e| format!("face detector: {e:#}"))
    }

    fn run(
        &self,
        model: &Arc<TypedRunnableModel>,
        grey: &[u8],
        corner: (usize, usize),
        size: (usize, usize),
    ) -> TractResult<Vec<Face>> {
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, size.1, size.0), |(_, _, y, x)| {
            let at = (y + corner.1) * WIDTH + x + corner.0;
            grey.get(at).map_or(0.0, |&p| f32::from(p))
        });
        let results = model.run(tvec!(input.into_tensor().into()))?;
        let values = |i: usize| -> TractResult<Vec<f32>> {
            let view = results[i].to_plain_array_view::<f32>()?;
            Ok(view.iter().copied().collect())
        };
        let mut found = Vec::new();
        for o in &self.outputs {
            let (class, object, bounds) = (values(o.class)?, values(o.object)?, values(o.bounds)?);
            let columns = size.0 / o.stride;
            let cells = class.iter().zip(&object).zip(bounds.as_chunks::<4>().0);
            for (i, ((&c, &b), rect)) in cells.enumerate() {
                let score = (c.clamp(0.0, 1.0) * b.clamp(0.0, 1.0)).sqrt();
                if score < SCORE {
                    continue;
                }
                let scale = (o.stride * SHRINK) as f64;
                let at = |cell: usize, offset: f32, corner: usize| {
                    (cell as f64 + f64::from(offset)) * scale + (corner * SHRINK) as f64
                };
                let face = Face {
                    x: at(i % columns, rect[0], corner.0),
                    y: at(i / columns, rect[1], corner.1),
                    width: f64::from(rect[2].exp()) * scale,
                    height: f64::from(rect[3].exp()) * scale,
                };
                found.push((score, face));
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut faces: Vec<Face> = Vec::new();
        for (_, face) in found {
            if faces.iter().all(|f| f.shared(&face) < SAME) {
                faces.push(face);
            }
        }
        Ok(faces)
    }
}
