//! Frames from vcapture's frame tap (zbynekdrlik/vstack#114).

use crate::eye::{Eye, Picture};
use crate::runner::Frames;
use af_api::config::{Config, HEIGHT, WIDTH};
use af_core::controller::Frame;
use af_core::sharpness::Region;
use frame_tap::{TapError, TapFrame, TapReader};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// No new frame for this long means that the camera sends no picture.
const NO_PICTURE: Duration = Duration::from_secs(2);

/// The focal length in hundredths of a millimetre, 0 while it is not known.
#[derive(Debug, Clone, Default)]
pub struct FocalLength(Arc<AtomicU64>);

impl FocalLength {
    /// Take a reading. A missing one is never a zoom change, so the last one stays.
    pub fn set(&self, millimetres: Option<f64>) {
        if let Some(mm) = millimetres {
            self.0.store((mm * 100.0) as u64, Ordering::Relaxed);
        }
    }

    fn get(&self) -> Option<f64> {
        match self.0.load(Ordering::Relaxed) {
            0 => None,
            value => Some(value as f64 / 100.0),
        }
    }
}

pub struct Tap {
    reader: TapReader,
    eye: Eye,
    focal_length: FocalLength,
    last_picture: u64,
}

impl Tap {
    pub fn open(socket: &Path, focal_length: FocalLength) -> Result<Self, String> {
        let reader = TapReader::connect(socket).map_err(|e| e.to_string())?;
        let size = (reader.width(), reader.height());
        if size != (WIDTH, HEIGHT) {
            return Err(format!("the picture is {size:?}, not {WIDTH}x{HEIGHT}"));
        }
        Ok(Self {
            reader,
            eye: Eye::new()?,
            focal_length,
            last_picture: 0,
        })
    }
}

/// One frame, and whether it was overwritten while it was read.
struct Shared<'a> {
    frame: TapFrame<'a>,
    late: bool,
}

impl Picture for Shared<'_> {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        luma.resize(r.width * r.height, 0);
        let copied = self.frame.copy_rect(r.x, r.y, r.width, r.height, luma);
        self.late |= matches!(copied, Err(TapError::Overwritten));
        copied.map_err(|e| e.to_string())
    }
}

impl Frames for Tap {
    fn next(&mut self, config: &Config) -> Result<(u64, Option<Frame>), String> {
        let asked = Instant::now();
        loop {
            let left = NO_PICTURE.saturating_sub(asked.elapsed());
            let frame = self.reader.next(left).map_err(|e| e.to_string())?;
            let Some(frame) = frame else {
                return Err("no picture from the camera".into());
            };
            let info = *frame.info();
            // A camera with 25 or 30 pictures a second: the same picture again says nothing new.
            if info.content_hash != 0 && info.content_hash == self.last_picture {
                if left.is_zero() {
                    return Err("the picture does not change".into());
                }
                continue;
            }
            self.last_picture = info.content_hash;
            let now = info.capture_mono_ns / 1_000_000;
            let mut picture = Shared { frame, late: false };
            match self.eye.look(now, &mut picture, config) {
                Ok(mut measured) => {
                    if let Some(frame) = &mut measured {
                        let zoom = self.focal_length.get();
                        frame.size = frame.size.zip(zoom).map(|(size, zoom)| size / zoom);
                    }
                    return Ok((now, measured));
                }
                // Too slow for this frame, the next one is there already.
                Err(_) if picture.late => tracing::debug!("a frame was overwritten while read"),
                Err(e) => return Err(e),
            }
        }
    }
}
