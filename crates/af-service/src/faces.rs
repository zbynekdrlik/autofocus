//! The faces for the cameraman's monitor (vcapture draws them), and the button that picks the next
//! one. Written by the engine's thread, read by the HTTP side.

use af_api::Activity;
use af_api::config::{HEIGHT, WIDTH};
use af_core::target::Face;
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
}

/// Where the followed person is while no face of theirs is found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Held {
    /// The face was there a moment ago.
    Face(Face),
    /// Head and shoulders of the person turned away.
    Back(Face),
}

#[derive(Debug, Default)]
struct Shared {
    found: Option<(Instant, Vec<Outline>, Option<usize>)>,
    held: Option<Held>,
    pressed: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Faces(Arc<Mutex<Shared>>);

impl Faces {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From the engine's thread: the faces from left to right, and the followed one.
    /// `held` is the followed person when none of the faces is theirs.
    pub fn found(&self, faces: &[Face], followed: Option<usize>, held: Option<Held>) {
        let faces = faces.iter().map(Outline::from).collect();
        let mut shared = self.shared();
        shared.found = Some((Instant::now(), faces, followed));
        shared.held = held.filter(|_| followed.is_none());
    }

    pub fn shown(&self, activity: Activity) -> Shown {
        let shared = self.shared();
        let found = shared.found.as_ref();
        let fresh = found.filter(|(at, ..)| activity != Activity::Off && at.elapsed() <= OLD);
        let (mut faces, mut locked) = fresh
            .map(|(_, faces, followed)| (faces.clone(), *followed))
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
        }
    }

    /// How many faces there are and which one is measured, also while autofocus is off.
    pub fn counted(&self) -> (usize, Option<usize>) {
        let shared = self.shared();
        let found = shared.found.as_ref().filter(|(at, ..)| at.elapsed() <= OLD);
        found.map_or((0, None), |(_, faces, followed)| (faces.len(), *followed))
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
