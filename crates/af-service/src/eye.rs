//! Measures what has to be sharp in a picture: the face it follows, or a fixed area.

use crate::faces::Faces;
use af_api::config::{Config, HEIGHT, WIDTH};
use af_core::controller::Frame;
use af_core::sharpness::{Region, sharpness};
use af_core::target::Target;
use af_face::{Detector, SHRINK};

/// What the eye saw in a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sight {
    /// The face, or the fixed area.
    Measured(Frame),
    /// No face. `detail` is the sharpness around the place where it was last.
    NoFace {
        detail: Option<f64>,
        zoom: Option<f64>,
        zooming: bool,
    },
}

impl Sight {
    pub fn no_face(detail: Option<f64>) -> Self {
        Self::NoFace {
            detail,
            zoom: None,
            zooming: false,
        }
    }
}

/// A picture of [`WIDTH`] x [`HEIGHT`] whose luma can be copied out.
pub trait Picture {
    /// Copy the luma of `region` into `luma`, row after row without gaps.
    fn copy(&mut self, region: Region, luma: &mut Vec<u8>) -> Result<(), String>;
}

/// Faces are looked for this often. Twice as often costs twice as much and follows no better
/// (tests/real_walks.rs in af-core).
const FIND_EVERY_MS: u64 = 260;
/// A face that is not found again is kept this long.
const KEEP_MS: u64 = 600;

pub struct Eye {
    faces: Faces,
    detector: Detector,
    target: Target,
    next_find: u64,
    luma: Vec<u8>,
    small: Vec<u8>,
    /// Head and shoulders, where the face was last.
    place: Option<Region>,
}

impl Eye {
    /// `faces` is where the found faces are shown, and where the next one is asked for.
    pub fn new(faces: Faces) -> Result<Self, String> {
        // Asked for before there was a picture.
        faces.pressed();
        Ok(Self {
            faces,
            detector: Detector::new()?,
            target: Target::new(WIDTH, HEIGHT, KEEP_MS),
            next_find: 0,
            luma: Vec::new(),
            small: Vec::new(),
            place: None,
        })
    }

    /// Measure the picture captured at `now`.
    pub fn look(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
    ) -> Result<Sight, String> {
        for _ in 0..self.faces.pressed() {
            let changed = config.follow_face && self.target.next(now);
            tracing::info!(changed, "the next face was asked for");
            if changed {
                self.show(now);
            }
        }
        let region = if config.follow_face {
            // Also when the clock went back.
            if now >= self.next_find || now + FIND_EVERY_MS < self.next_find {
                self.next_find = now + FIND_EVERY_MS;
                self.find(now, picture, config)?;
            }
            match self.target.region(now) {
                Some(region) => {
                    self.place = Some(around(region));
                    region
                }
                None => {
                    let detail = match self.place {
                        Some(place) => self.measure(picture, place)?.map(|(detail, _)| detail),
                        None => None,
                    };
                    return Ok(Sight::no_face(detail));
                }
            }
        } else {
            config.area.into()
        };
        let size = config
            .follow_face
            .then(|| self.target.face(now))
            .flatten()
            .map(|f| (f.width * f.height).sqrt());
        let measured = self.measure(picture, region)?;
        Ok(match measured {
            Some((sharpness, brightness)) => Sight::Measured(Frame {
                sharpness,
                brightness,
                size,
                zoom: None,
                zooming: false,
            }),
            None => Sight::no_face(None),
        })
    }

    /// Sharpness and mean luma of a region.
    fn measure(
        &mut self,
        picture: &mut impl Picture,
        region: Region,
    ) -> Result<Option<(f64, f64)>, String> {
        picture.copy(region, &mut self.luma)?;
        let whole = Region {
            x: 0,
            y: 0,
            ..region
        };
        let total: u64 = self.luma.iter().map(|&p| u64::from(p)).sum();
        let brightness = total as f64 / self.luma.len() as f64;
        Ok(sharpness(&self.luma, region.width, whole).map(|s| (s, brightness)))
    }

    fn find(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
    ) -> Result<(), String> {
        self.small.clear();
        // Two of every six rows are enough for the detector and save memory traffic.
        for y in (0..HEIGHT).step_by(SHRINK) {
            let rows = Region {
                x: 0,
                y: y + 2,
                width: WIDTH,
                height: 2,
            };
            picture.copy(rows, &mut self.luma)?;
            let (upper, lower) = self.luma.split_at(WIDTH);
            let pairs = upper.chunks(SHRINK).zip(lower.chunks(SHRINK));
            self.small.extend(pairs.map(|(a, b)| {
                let sum: u32 = a.iter().chain(b).map(|&p| u32::from(p)).sum();
                (sum / (2 * SHRINK as u32)) as u8
            }));
        }
        let faces = self.detector.find(&self.small)?;
        let a = config.area;
        let middle = |start: usize, size: usize| start as f64 + size as f64 / 2.0;
        self.target
            .found(now, &faces, middle(a.x, a.width), middle(a.y, a.height));
        self.show(now);
        Ok(())
    }

    fn show(&self, now: u64) {
        let (faces, followed) = self.target.faces(now);
        self.faces.found(faces, followed);
    }
}

/// The region with half of its size more on each side, inside the picture.
fn around(r: Region) -> Region {
    let side = |start: usize, size: usize, limit: usize| {
        let from = start.saturating_sub(size / 2);
        (from, (start + size + size / 2).min(limit) - from)
    };
    let (x, width) = side(r.x, r.width, WIDTH);
    let (y, height) = side(r.y, r.height, HEIGHT);
    Region {
        x,
        y,
        width,
        height,
    }
}
