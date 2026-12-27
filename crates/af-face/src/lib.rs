//! Finds faces in a grey picture with YuNet, run by tract (no native library), and knows a face
//! again ([`known`]).
//!
//! On the cam5 test pictures of 20.12.2026, grey and at a sixth, every whole face scored
//! 0.78-0.90, a blurred half face about 0.3 and a picture without a face below 0.1. On the recording
//! of 27.12.2026 a sixth missed up to 67 % of the turned faces and 95 % of those of cam3 (60 to 80
//! pixels wide), a third 0 to 8 %.

pub mod known;
pub mod person;

use af_core::sharpness::Region;
use af_core::target::Face;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// The picture, and the size of it that the person detector takes: [`SHRINK`] times smaller.
const FULL: (usize, usize) = (1920, 1080);
pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 180;
pub const SHRINK: usize = 6;

/// The network needs multiples of 32.
const GRID: usize = 32;
const PADDED: usize = 192;
/// A face bigger than this part of a view does not fit in for sure.
const FITS: f64 = 0.45;
const STRIDES: [usize; 3] = [8, 16, 32];
/// Below it there is no face.
const SCORE: f32 = 0.6;
/// Two boxes that share more than this part are the same face.
const SAME: f64 = 0.3;

static MODEL: &[u8] = include_bytes!("../model/face_detection_yunet_2023mar.onnx");

/// The part of the picture to look at, and how many times smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub region: Region,
    pub shrink: usize,
}

impl View {
    /// The whole picture. A third costs five times as much as a sixth and finds small faces too.
    pub fn whole(shrink: usize) -> Self {
        let region = Region {
            x: 0,
            y: 0,
            width: FULL.0,
            height: FULL.1,
        };
        Self { region, shrink }
    }

    /// The part around a face, as fine as it fits in. It always costs the same.
    pub fn around(face: &Face) -> Self {
        let fits = |shrink: &usize| {
            let part = |pixels: usize| FITS * (pixels * shrink) as f64;
            face.width <= part(WIDTH) && face.height <= part(PADDED)
        };
        let Some(shrink) = [2, 3].into_iter().find(fits) else {
            return Self::whole(SHRINK);
        };
        // On the grid of the whole picture, so that the network sees the face the same way.
        let part = |middle: f64, pixels: usize, all: usize| {
            let cell = GRID * shrink;
            let size = pixels * shrink;
            let start = ((middle - size as f64 / 2.0) / cell as f64)
                .round()
                .max(0.0) as usize;
            let last = all.next_multiple_of(cell).saturating_sub(size);
            let start = (start * cell).min(last);
            (start, size.min(all - start))
        };
        let (x, width) = part(face.x, WIDTH, FULL.0);
        let (y, height) = part(face.y, PADDED, FULL.1);
        let region = Region {
            x,
            y,
            width,
            height,
        };
        Self { region, shrink }
    }

    /// The size of the small picture.
    pub fn size(&self) -> (usize, usize) {
        let (width, height) = (self.region.width, self.region.height);
        (width / self.shrink, height / self.shrink)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        let r = self.region;
        let inside = |at: f64, start: usize, size: usize| {
            (start as f64..(start + size) as f64).contains(&at)
        };
        inside(x, r.x, r.width) && inside(y, r.y, r.height)
    }
}

/// A face, in pixels of the full picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub face: Face,
    pub score: f32,
    /// The eyes, the nose and the corners of the mouth, those on the left of the picture first.
    pub points: [[f32; 2]; 5],
}

/// Output positions of one stride.
struct Outputs {
    stride: usize,
    class: usize,
    object: usize,
    bounds: usize,
    points: usize,
}

pub struct Detector {
    small: Arc<TypedRunnableModel>,
    large: Arc<TypedRunnableModel>,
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
                    points: position("kps", stride)?,
                })
            })
            .collect::<TractResult<_>>()?;
        let sized = |model: InferenceModel, times: usize| {
            model
                .with_input_fact(0, f32::fact([1, 3, times * PADDED, times * WIDTH]).into())?
                .into_optimized()?
                .into_runnable()
        };
        Ok(Self {
            small: sized(model.clone(), 1)?,
            large: sized(model, 2)?,
            outputs,
        })
    }

    /// Find the faces in the grey picture of a view.
    pub fn find(&self, view: &View, grey: &[u8]) -> Result<Vec<Found>, String> {
        let (width, height) = view.size();
        if grey.len() != width * height || width > 2 * WIDTH || height > 2 * PADDED {
            return Err(format!("face detector: {} pixels", grey.len()));
        }
        self.run(view, grey)
            .map_err(|e| format!("face detector: {e:#}"))
    }

    fn run(&self, view: &View, grey: &[u8]) -> TractResult<Vec<Found>> {
        let (width, height) = view.size();
        let (model, columns, rows) = if width > WIDTH || height > PADDED {
            (&self.large, 2 * WIDTH, 2 * PADDED)
        } else {
            (&self.small, WIDTH, PADDED)
        };
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, rows, columns), |(_, _, y, x)| {
            if x < width && y < height {
                f32::from(grey[y * width + x])
            } else {
                0.0
            }
        });
        let results = model.run(tvec!(input.into_tensor().into()))?;
        let values = |i: usize| -> TractResult<Vec<f32>> {
            let plain = results[i].to_plain_array_view::<f32>()?;
            Ok(plain.iter().copied().collect())
        };
        let mut found: Vec<Found> = Vec::new();
        for o in &self.outputs {
            let (class, object) = (values(o.class)?, values(o.object)?);
            let (bounds, points) = (values(o.bounds)?, values(o.points)?);
            let cells = class.iter().zip(&object);
            let shapes = bounds.as_chunks::<4>().0.iter();
            let shapes = shapes.zip(points.as_chunks::<10>().0);
            for (i, ((&c, &b), (rect, points))) in cells.zip(shapes).enumerate() {
                let score = (c.clamp(0.0, 1.0) * b.clamp(0.0, 1.0)).sqrt();
                if score < SCORE {
                    continue;
                }
                let scale = (o.stride * view.shrink) as f64;
                let across = columns / o.stride;
                let x =
                    |by: f32| ((i % across) as f64 + f64::from(by)) * scale + view.region.x as f64;
                let y =
                    |by: f32| ((i / across) as f64 + f64::from(by)) * scale + view.region.y as f64;
                found.push(Found {
                    face: Face {
                        x: x(rect[0]),
                        y: y(rect[1]),
                        width: f64::from(rect[2].exp()) * scale,
                        height: f64::from(rect[3].exp()) * scale,
                    },
                    score,
                    points: std::array::from_fn(|p| {
                        [x(points[2 * p]) as f32, y(points[2 * p + 1]) as f32]
                    }),
                });
            }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut faces: Vec<Found> = Vec::new();
        for new in found {
            if faces.iter().all(|f| f.face.shared(&new.face) < SAME) {
                faces.push(new);
            }
        }
        Ok(faces)
    }
}
