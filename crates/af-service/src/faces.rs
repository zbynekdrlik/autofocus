//! The faces for the cameraman's monitor (vcapture draws them), and the button that picks the next
//! one. Written by the engine's thread, read by the HTTP side.

use af_api::Activity;
use af_api::config::{HEIGHT, WIDTH};
use af_core::target::{Face, May};
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Older faces are not shown. They are looked for about four times a second.
const OLD: Duration = Duration::from_millis(600);

/// A face in the picture. `x`, `y` is its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Outline {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl From<&Face> for Outline {
    fn from(f: &Face) -> Self {
        let side = |middle: f64, size: f64, limit: usize| {
            let end = |at: f64| at.round().clamp(0.0, limit as f64) as usize;
            let start = end(middle - size / 2.0);
            (start, end(middle + size / 2.0) - start)
        };
        let (x, width) = side(f.x, f.width, WIDTH);
        let (y, height) = side(f.y, f.height, HEIGHT);
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// The space of the squares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Size {
    pub width: usize,
    pub height: usize,
}

/// The answer of `GET /api/faces`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shown {
    pub activity: Activity,
    /// From left to right.
    pub faces: Vec<Outline>,
    /// Which of them autofocus follows.
    pub locked: Option<usize>,
    /// That one is no face but head and shoulders of somebody who is turned away.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub back: bool,
    /// No face was found there: it is the place of the face a moment ago.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    pub picture: Size,
    /// How old the picture is in which the faces were found. `None`: nobody has looked lately, or
    /// autofocus is off and the request was not for that. While the followed face is seen, the
    /// others may be up to a second older, and a `held` or `back` square may be from before too.
    #[serde(rename = "ageMs", skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
}

/// Where the followed person is while no face of theirs is found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Held {
    /// The face was there a moment ago.
    Face(Face),
    /// Head and shoulders of the person turned away.
    Back(Face),
}

#[derive(Debug)]
struct Found {
    at: Instant,
    /// When the picture was taken, in milliseconds of the frame tap's clock.
    taken: u64,
    faces: Vec<Outline>,
    followed: Option<usize>,
}

#[derive(Debug, Default)]
struct Shared {
    found: Option<Found>,
    held: Option<Held>,
    pressed: u32,
    may_choose: May,
}

#[derive(Debug, Clone, Default)]
pub struct Faces(Arc<Mutex<Shared>>);

impl Faces {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From the engine's thread: the faces from left to right, and the followed one, in the
    /// picture captured at `taken`. `held` is the followed person when none of the faces is theirs.
    pub fn found(&self, taken: u64, faces: &[Face], followed: Option<usize>, held: Option<Held>) {
        let faces = faces.iter().map(Outline::from).collect();
        let mut shared = self.shared();
        shared.found = Some(Found {
            at: Instant::now(),
            taken,
            faces,
            followed,
        });
        shared.held = held.filter(|_| followed.is_none());
    }

    /// `always`: also while autofocus is off.
    pub fn shown(&self, activity: Activity, always: bool) -> Shown {
        let wanted = always || activity != Activity::Off;
        self.shown_if(activity, |f| wanted && f.at.elapsed() <= OLD)
    }

    /// The same in a replay, where `now` is the time of the picture.
    pub fn shown_at(&self, now: u64) -> Shown {
        let old = OLD.as_millis() as u64;
        self.shown_if(Activity::Holding, |f| now.saturating_sub(f.taken) <= old)
    }

    fn shown_if(&self, activity: Activity, fresh: impl Fn(&Found) -> bool) -> Shown {
        let shared = self.shared();
        let fresh = shared.found.as_ref().filter(|f| fresh(f));
        let (mut faces, mut locked) = fresh
            .map(|f| (f.faces.clone(), f.followed))
            .unwrap_or_default();
        let held = shared.held.filter(|_| fresh.is_some());
        if let Some(Held::Face(place) | Held::Back(place)) = held {
            let square = Outline::from(&place);
            let at = faces.partition_point(|f| f.x < square.x);
            faces.insert(at, square);
            locked = Some(at);
        }
        Shown {
            activity,
            faces,
            locked,
            back: matches!(held, Some(Held::Back(_))),
            held: matches!(held, Some(Held::Face(_))),
            picture: Size {
                width: WIDTH,
                height: HEIGHT,
            },
            age_ms: fresh.map(|f| (frame_tap::monotonic_ns() / 1_000_000).saturating_sub(f.taken)),
        }
    }

    /// How many faces there are and which one is measured, also while autofocus is off.
    pub fn counted(&self) -> (usize, Option<usize>) {
        let shared = self.shared();
        let found = shared.found.as_ref().filter(|f| f.at.elapsed() <= OLD);
        found.map_or((0, None), |f| (f.faces.len(), f.followed))
    }

    /// Whether the next person may be taken without a press, when the held one is gone.
    pub fn allow_choice(&self, may: May) {
        self.shared().may_choose = may;
    }

    /// For the engine's thread.
    pub fn may_choose(&self) -> May {
        self.shared().may_choose
    }

    /// The cameraman wants the next face.
    pub fn press(&self) {
        self.shared().pressed += 1;
    }

    /// For the engine's thread: how often it was pressed since the last call.
    pub fn pressed(&self) -> u32 {
        std::mem::take(&mut self.shared().pressed)
    }
}
