//! Measures what has to be sharp in a picture: the face it follows, or a fixed area.

use af_api::config::{Config, HEIGHT, WIDTH};
use af_core::controller::Frame;
use af_core::sharpness::{Region, sharpness};
use af_core::target::Target;
use af_face::{Detector, SHRINK};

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
    detector: Detector,
    target: Target,
    next_find: u64,
    luma: Vec<u8>,
    small: Vec<u8>,
}

impl Eye {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            detector: Detector::new()?,
            target: Target::new(WIDTH, HEIGHT, KEEP_MS),
            next_find: 0,
            luma: Vec::new(),
            small: Vec::new(),
        })
    }

    /// Measure the picture captured at `now`. `None` when there is no face to measure.
    pub fn look(
        &mut self,
        now: u64,
        picture: &mut impl Picture,
        config: &Config,
    ) -> Result<Option<Frame>, String> {
        let region = if config.follow_face {
            if now >= self.next_find {
                self.next_find = now + FIND_EVERY_MS;
                self.find(now, picture, config)?;
            }
            match self.target.region(now) {
                Some(region) => region,
                None => return Ok(None),
            }
        } else {
            config.area.into()
        };
        let size = config
            .follow_face
            .then(|| self.target.face(now))
            .flatten()
            .map(|f| (f.width * f.height).sqrt());
        picture.copy(region, &mut self.luma)?;
        let whole = Region {
            x: 0,
            y: 0,
            ..region
        };
        let total: u64 = self.luma.iter().map(|&p| u64::from(p)).sum();
        Ok(
            sharpness(&self.luma, region.width, whole).map(|sharpness| Frame {
                sharpness,
                brightness: total as f64 / self.luma.len() as f64,
                size,
            }),
        )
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
        Ok(())
    }
}
