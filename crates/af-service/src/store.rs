//! Settings and the on/off state on disk.

use af_api::config::Config;
use rig_service::{PowerState, state_from_json, state_json};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The saved settings, or the defaults when nothing is saved yet.
    pub fn config(&self) -> Result<Config, String> {
        let path = self.dir.join("config.json");
        let Some(text) = read(&path)? else {
            return Ok(Config::default());
        };
        let config: Config =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        config
            .check()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(config)
    }

    /// The saved state. Off when nothing is saved: the lens must never move unasked.
    pub fn state(&self) -> Result<PowerState, String> {
        let path = self.dir.join("state.json");
        match read(&path)? {
            None => Ok(PowerState::Off),
            Some(text) => state_from_json(&text).map_err(|e| format!("{}: {e}", path.display())),
        }
    }

    pub fn save_config(&self, config: &Config) -> Result<(), String> {
        let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
        self.write("config.json", &text)
    }

    pub fn save_state(&self, state: PowerState) -> Result<(), String> {
        self.write("state.json", &state_json(state))
    }

    /// Write a new file beside the old one and swap them, so a power cut leaves one of the two.
    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.dir.join(name);
        let new = self.dir.join(format!("{name}.new"));
        let write = || -> std::io::Result<()> {
            std::fs::write(&new, text)?;
            std::fs::File::open(&new)?.sync_all()?;
            std::fs::rename(&new, &path)
        };
        write().map_err(|e| format!("cannot save {}: {e}", path.display()))
    }
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
