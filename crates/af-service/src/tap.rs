//! Frames from vcapture's frame tap (zbynekdrlik/vstack#114).

use crate::eye::{Eye, Person, Picture, Sight};
use crate::runner::{Frames, Source};
use af_api::config::{Config, HEIGHT, WIDTH};
use af_core::sharpness::Region;
use frame_tap::{TapError, TapFrame, TapReader};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// No new frame for this long means that the camera sends no picture.
const NO_PICTURE: Duration = Duration::from_secs(2);

/// Pictures come, but this long all of them were overwritten while they were read: the box is busy.
/// The engine has to hear of the time, or it takes this for a break and starts over.
const BUSY: Duration = Duration::from_millis(500);
/// Late pictures are logged this often.
const NOTE_EVERY: Duration = Duration::from_secs(60);

/// After a change the zoom counts as moving for this long: it is read at least twice a second.
const ZOOMING: Duration = Duration::from_millis(1200);
/// A smaller change is no zooming.
const MOVED_MM: f64 = 2.0;
/// A reading this old no longer counts, the zoom may have moved since.
const OLD: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy)]
struct Reading {
    millimetres: f64,
    /// The value that changes are counted from: a reading that flips by 1 mm is no zooming.
    settled: f64,
    read: Instant,
    changed: Option<Instant>,
}

/// The focal length of the lens, read by one thread and used by another.
#[derive(Debug, Clone, Default)]
pub struct FocalLength(Arc<Mutex<Option<Reading>>>);

impl FocalLength {
    fn lock(&self) -> MutexGuard<'_, Option<Reading>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Take a reading. A missing one is never a zoom change, but it makes the last one older.
    pub fn set(&self, millimetres: Option<f64>) {
        let Some(millimetres) = millimetres else {
            return;
        };
        let now = Instant::now();
        let mut reading = self.lock();
        let (settled, changed) = match *reading {
            Some(old) if (old.settled - millimetres).abs() < MOVED_MM => (old.settled, old.changed),
            Some(_) => (millimetres, Some(now)),
            None => (millimetres, None),
        };
        *reading = Some(Reading {
            millimetres,
            settled,
            read: now,
            changed,
        });
    }

    /// The focal length and whether the zoom is moving, if it was read lately.
    pub fn get(&self) -> Option<(f64, bool)> {
        let reading = (*self.lock())?;
        let zooming = reading.changed.is_some_and(|c| c.elapsed() < ZOOMING);
        (reading.read.elapsed() < OLD).then_some((reading.millimetres, zooming))
    }
}

/// The eye outlives a break in the pictures, when the tap has to be opened again: the person it
/// follows is still the one the operator wants.
pub type SharedEye = Rc<RefCell<Eye>>;

/// Opens the tap, and keeps the eye.
pub struct Camera {
    socket: PathBuf,
    focal_length: FocalLength,
    make: Box<dyn Fn() -> Result<Eye, String>>,
    /// Made for the first picture: a box where autofocus is off does not pay for it.
    eye: Option<SharedEye>,
    on: bool,
}

impl Camera {
    pub fn new(
        socket: PathBuf,
        focal_length: FocalLength,
        make: impl Fn() -> Result<Eye, String> + 'static,
    ) -> Self {
        Self {
            socket,
            focal_length,
            make: Box::new(make),
            eye: None,
            on: false,
        }
    }
}

impl Source for Camera {
    type Frames = Tap;

    fn open(&mut self) -> Result<Tap, String> {
        let eye = match &self.eye {
            Some(eye) => eye.clone(),
            None => {
                let mut eye = (self.make)()?;
                if self.on {
                    eye.switched_on();
                }
                self.eye.insert(Rc::new(RefCell::new(eye))).clone()
            }
        };
        Tap::open(&self.socket, self.focal_length.clone(), eye)
    }

    fn switched(&mut self, on: bool) {
        self.on = on;
        if let Some(eye) = &self.eye {
            let mut eye = eye.borrow_mut();
            if on {
                eye.switched_on();
            } else {
                eye.switched_off();
            }
        }
    }
}

pub struct Tap {
    reader: TapReader,
    eye: SharedEye,
    focal_length: FocalLength,
    last_picture: u64,
    /// Pictures measured, and overwritten while they were read, since the last note.
    pictures: u32,
    late: u32,
    noted: Instant,
}

impl Tap {
    pub fn open(socket: &Path, focal_length: FocalLength, eye: SharedEye) -> Result<Self, String> {
        let reader = TapReader::connect(socket).map_err(|e| e.to_string())?;
        let size = (reader.width(), reader.height());
        if size != (WIDTH, HEIGHT) {
            return Err(format!("the picture is {size:?}, not {WIDTH}x{HEIGHT}"));
        }
        Ok(Self {
            reader,
            eye,
            focal_length,
            last_picture: 0,
            pictures: 0,
            late: 0,
            noted: Instant::now(),
        })
    }
}

impl Tap {
    /// Tell when the box is too busy for some of the pictures.
    fn note(&mut self) {
        if self.noted.elapsed() < NOTE_EVERY {
            return;
        }
        let (pictures, late) = (self.pictures, self.late);
        if late > 0 {
            tracing::warn!(
                pictures,
                late,
                "pictures were overwritten while they were read"
            );
        }
        (self.pictures, self.late, self.noted) = (0, 0, Instant::now());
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
    fn another_person(&mut self) -> bool {
        self.eye.borrow_mut().another_person()
    }

    fn another_by_itself(&mut self) -> bool {
        self.eye.borrow_mut().another_by_itself()
    }

    fn look_again(&mut self) -> bool {
        self.eye.borrow_mut().look_again()
    }

    fn problem(&self) -> Option<String> {
        self.eye.borrow().problem()
    }

    fn is_unknown(&self) -> bool {
        self.eye.borrow().is_unknown()
    }

    fn person(&self) -> Person {
        self.eye.borrow().person()
    }

    fn looked(&mut self) -> Vec<Duration> {
        self.eye.borrow_mut().looked()
    }

    fn next(&mut self, config: &Config) -> Result<(u64, Option<Sight>), String> {
        let asked = Instant::now();
        self.note();
        let mut why = "no picture from the camera";
        loop {
            let left = NO_PICTURE.saturating_sub(asked.elapsed());
            if left.is_zero() {
                return Err(why.into());
            }
            let frame = self.reader.next(left).map_err(|e| e.to_string())?;
            let Some(frame) = frame else {
                return Err("no picture from the camera".into());
            };
            let info = *frame.info();
            // A camera with 25 or 30 pictures a second: the same picture again says nothing new.
            if info.content_hash != 0 && info.content_hash == self.last_picture {
                why = "the picture does not change";
                continue;
            }
            self.last_picture = info.content_hash;
            self.pictures += 1;
            let now = info.capture_mono_ns / 1_000_000;
            let mut picture = Shared { frame, late: false };
            let mut eye = self.eye.borrow_mut();
            eye.zoomed(self.focal_length.get().map(|(mm, _)| mm));
            match eye.look(now, &mut picture, config) {
                Ok(mut measured) => {
                    let reading = self.focal_length.get();
                    let mm = reading.map(|(mm, _)| mm);
                    let moving = reading.is_some_and(|(_, moving)| moving);
                    match &mut measured {
                        Sight::Measured(frame) | Sight::Back(frame) => {
                            frame.size = frame.size.zip(mm).map(|(size, mm)| size / mm);
                            (frame.zoom, frame.zooming) = (mm, moving);
                        }
                        Sight::NoFace { zoom, zooming, .. } => (*zoom, *zooming) = (mm, moving),
                        Sight::Guess { size, .. } => {
                            // Without the zoom the size does not tell where they are sharp.
                            measured = match mm {
                                Some(mm) => Sight::Guess {
                                    size: *size / mm,
                                    zoom: Some(mm),
                                    zooming: moving,
                                },
                                None => Sight::no_face(None),
                            }
                        }
                    }
                    return Ok((now, Some(measured)));
                }
                // Too slow for this frame, the next one is there already.
                Err(_) if picture.late => {
                    self.late += 1;
                    if asked.elapsed() >= BUSY {
                        return Ok((now, None));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_that_flips_by_one_is_no_zooming() {
        let zoom = FocalLength::default();
        assert_eq!(zoom.get(), None);
        for mm in [200.0, 199.0, 200.0, 201.0, 200.0] {
            zoom.set(Some(mm));
            assert_eq!(zoom.get(), Some((mm, false)));
        }
        zoom.set(None);
        assert_eq!(zoom.get(), Some((200.0, false)));
        zoom.set(Some(203.0));
        assert_eq!(zoom.get(), Some((203.0, true)));
    }
}
