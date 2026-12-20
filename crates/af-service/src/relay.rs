//! The lens, through the shading relay on the same box (zbynekdrlik/shading#74).

use crate::engine::Lens;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// The relay gives the camera 300 ms and drops what waited longer, so this is a dead relay.
const TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Debug, Deserialize)]
struct Position {
    normalised: f64,
}

/// The relay's focus route.
#[derive(Debug, Clone)]
pub struct Relay {
    agent: ureq::Agent,
    url: String,
}

impl Relay {
    /// `base` is the relay's address, `http://127.0.0.1:8771` on a camera box.
    pub fn new(base: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .build()
            .into();
        Self {
            agent,
            url: format!("{}/api/focus", base.trim_end_matches('/')),
        }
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
        self.agent
            .put(&self.url)
            .send_json(json!({"normalised": focus}))
            .map(drop)
            .map_err(|e| format!("cannot move the focus through the shading relay: {e}"))
    }
}
