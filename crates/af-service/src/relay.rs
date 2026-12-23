//! The lens, through the shading relay on the same box (zbynekdrlik/shading#74).

use crate::engine::Lens;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The camera drops a command that comes sooner after another one, although it answers as if it
/// had taken it: at 30 ms one of 8 was lost on cam5, at 45 ms none. Measured here by the clock:
/// the engine counts in capture times, and frames take different times to measure.
const COMMAND_GAP: Duration = Duration::from_millis(60);
/// The relay reads the displays one after another, each for up to 300 ms.
const ASSIST_TIMEOUT: Duration = Duration::from_secs(2);
/// The relay gives the camera 300 ms and drops what waited longer, so this is a dead relay.
const TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Debug, Deserialize)]
struct Position {
    normalised: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssistAnswer {
    displays: BTreeMap<String, bool>,
    #[serde(default)]
    unread: Vec<String>,
    focal_length: Option<f64>,
    off_speed: Option<bool>,
}

/// What the cameraman sees and does on the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Assist {
    /// Peaking is on, on any display. `None` when a display could not be read.
    pub peaking: Option<bool>,
    /// The camera tells nothing about its displays (Pocket 6K), so it has no peaking button.
    pub no_displays: bool,
    /// In millimetres. `None` while the relay does not tell it.
    pub focal_length: Option<f64>,
    /// The HFR button is on. `None` while the relay does not tell it.
    pub off_speed: Option<bool>,
}

impl Assist {
    /// What of it should be there and is not.
    pub fn problem(&self) -> Option<&'static str> {
        if self.peaking.is_none() && !self.no_displays {
            Some("the camera button cannot be read")
        } else if self.focal_length.is_none() {
            Some("the zoom is not known, so the focus is only searched")
        } else {
            None
        }
    }
}

/// The relay's focus route.
#[derive(Debug, Clone)]
pub struct Relay {
    agent: ureq::Agent,
    /// When the camera answered the last command.
    last_command: Arc<Mutex<Option<Instant>>>,
    url: String,
    assist_url: String,
}

impl Relay {
    /// `base` is the relay's address, `http://127.0.0.1:8771` on a camera box.
    pub fn new(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .build()
            .into();
        Self {
            agent,
            last_command: Arc::default(),
            url: format!("{base}/api/focus"),
            assist_url: format!("{base}/api/focus-assist"),
        }
    }

    /// Read the peaking state and the focal length.
    pub fn assist(&self) -> Result<Assist, String> {
        let answer: AssistAnswer = self
            .agent
            .get(&self.assist_url)
            .config()
            .timeout_global(Some(ASSIST_TIMEOUT))
            .build()
            .call()
            .and_then(|mut r| r.body_mut().read_json())
            .map_err(|e| format!("cannot read the peaking state from the shading relay: {e}"))?;
        let known = answer.unread.is_empty() && !answer.displays.is_empty();
        Ok(Assist {
            no_displays: answer.unread.iter().any(|name| name == "*"),
            peaking: known.then(|| answer.displays.values().any(|&on| on)),
            focal_length: answer.focal_length.filter(|f| *f > 0.0),
            off_speed: answer.off_speed,
        })
    }
}

impl Lens for Relay {
    fn position(&self) -> Result<f64, String> {
        let position: Position = self
            .agent
            .get(&self.url)
            .call()
            .and_then(|mut r| r.body_mut().read_json())
            .map_err(|e| format!("cannot read the focus from the shading relay: {e}"))?;
        Ok(position.normalised)
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        let mut last = self
            .last_command
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(last) = *last {
            std::thread::sleep(COMMAND_GAP.saturating_sub(last.elapsed()));
        }
        let sent = self
            .agent
            .put(&self.url)
            .send_json(json!({"normalised": focus}))
            .map(drop)
            .map_err(|e| format!("cannot move the focus through the shading relay: {e}"));
        *last = Some(Instant::now());
        sent
    }
}
