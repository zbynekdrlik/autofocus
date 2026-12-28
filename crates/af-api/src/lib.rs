//! What the autofocus service and its web page say to each other: the settings and the live
//! report. No input or output, so it also builds for the browser.

pub mod config;

use serde::{Deserialize, Serialize};

/// What autofocus is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    #[default]
    Off,
    /// On, but without a lens or without frames.
    Waiting,
    /// No face to measure. The lens rests.
    NoFace,
    /// The picture is sharp and the lens rests.
    Holding,
    Searching,
}

/// The live part of the status.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub activity: Activity,
    /// The focus position, when it is known.
    pub focus: Option<f64>,
    /// Sharpness of the last frame.
    pub sharpness: Option<f64>,
    /// The same as a part of what is known as sharp for this face, `0..`.
    #[serde(default)]
    pub quality: Option<f64>,
    /// The followed person is turned away, so the focus goes by the body.
    #[serde(default)]
    pub turned: bool,
    /// The followed person is seen for long and still not known by the face: gone, they will not be
    /// found again. The operator can choose them anew.
    #[serde(default)]
    pub unknown: bool,
    /// Lens moves since the service started.
    pub moves: u64,
    /// Why autofocus cannot work now.
    pub problem: Option<String>,
}
