//! What goes on in the hall: the scene and the microphones. They are logged and shown, and the scene
//! tells when another person may be followed without a press of the button (issue #32).

use af_core::controller::OnAir;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::time::Instant;

/// Somebody speaks into a microphone when it sounds for so long: a second, as often as the state
/// comes, and a little less because it never comes exactly then.
const BEGINS: Duration = Duration::from_millis(900);
/// Breaths and the pauses between sentences are shorter.
const ENDS: Duration = Duration::from_secs(3);

/// The scene of the songs, as Companion calls it.
const WORSHIP: &str = "chvaly";
/// So long after its beginning a scene may bring another person.
const NEW_SCENE: Duration = Duration::from_secs(20);

/// A program that is listened to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contact {
    /// The machine, when it is another one than usual.
    pub to: Option<String>,
    /// It was heard since the start.
    pub heard: bool,
    /// Why it is not heard now.
    pub problem: Option<String>,
}

impl Contact {
    /// Why there is nothing from it, logged once for each time it goes. It may be away for days,
    /// or not be there at all.
    pub fn lost(&mut self, name: &str, why: String) {
        if self.problem.is_none() {
            tracing::info!(name, why, "it does not tell what goes on in the hall");
        }
        self.problem = Some(why);
    }

    pub fn found(&mut self, name: &str) {
        if !self.heard || self.problem.is_some() {
            tracing::info!(name, "it tells what goes on in the hall");
        }
        (self.heard, self.problem) = (true, None);
    }

    /// As the rig-service contract wants it for the Map.
    fn link(&self, id: &str, to: &str, kind: &str) -> Value {
        let problem = self.problem.as_ref().filter(|_| self.heard);
        json!({
            "id": id,
            "to": self.to.as_deref().unwrap_or(to),
            "kind": kind,
            "direction": "up",
            "state": if self.heard { "on" } else { "off" },
            "health": if problem.is_some() { "bad" } else { "ok" },
            "problems": problem.iter().collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Speech,
    Music,
    /// Neither, also anything that is still to be invented.
    #[default]
    #[serde(other)]
    None,
}

/// The speaking microphones, by the names they have at the mixer.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Microphones {
    pub open: Vec<String>,
    /// Those that somebody speaks into. [`Voices`] says from when to when.
    pub speaking: Vec<String>,
    pub kind: Kind,
}

/// All that is known. `None` is not known, an empty scene is that there is none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hall {
    pub scene: Option<String>,
    /// When it changed last. Not the first one that was heard: nobody knows how old that is.
    pub scene_began: Option<Instant>,
    pub companion: Contact,
    pub microphones: Option<Microphones>,
    pub fohmixer: Contact,
}

impl Hall {
    /// Whether autofocus may go on to another person by itself when the held one is gone (the
    /// owner, 28. and 29.12.2026).
    pub fn may_choose(&self, on_air: OnAir, now: Instant) -> bool {
        let Some(scene) = &self.scene else {
            return false;
        };
        let new = |began: Instant| now.saturating_duration_since(began) < NEW_SCENE;
        // From singer to singer, but nobody on air sees the lens go to another one.
        let worship = scene == WORSHIP && matches!(on_air, OnAir::Preview | OnAir::No);
        worship || self.scene_began.is_some_and(new)
    }

    /// For the status.
    pub fn shown(&self) -> Value {
        json!({"scene": self.scene, "microphones": self.microphones})
    }

    pub fn links(&self) -> [Value; 2] {
        [
            self.companion.link("companion", "companion.lan", "scene"),
            self.fohmixer.link("fohmixer", "fohmixer", "microphones"),
        ]
    }
}

#[derive(Debug, Default)]
struct Voice {
    since: Option<Instant>,
    last: Option<Instant>,
    speaks: bool,
}

/// Who speaks, without the pauses of every sentence.
#[derive(Debug, Default)]
pub struct Voices(BTreeMap<String, Voice>);

impl Voices {
    /// Whether somebody speaks into `name`, which sounds or not at `now`.
    pub fn speaks(&mut self, name: &str, sounds: bool, now: Instant) -> bool {
        let voice = self.0.entry(name.to_owned()).or_default();
        if sounds {
            let since = *voice.since.get_or_insert(now);
            voice.last = Some(now);
            voice.speaks |= now - since >= BEGINS;
        } else {
            voice.since = None;
            voice.speaks &= voice.last.is_some_and(|last| now - last < ENDS);
        }
        voice.speaks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_person_may_be_chosen_in_worship_off_air_and_after_a_new_scene() {
        let began = Instant::now();
        let may = |scene: Option<&str>, on_air, after| {
            let hall = Hall {
                scene: scene.map(str::to_owned),
                scene_began: Some(began),
                ..Hall::default()
            };
            hall.may_choose(on_air, began + Duration::from_secs(after))
        };
        for on_air in [OnAir::Program, OnAir::Preview, OnAir::No, OnAir::Unknown] {
            // A new scene allows it for a while, whoever sees the camera.
            assert!(may(Some("kazen"), on_air, 5), "{on_air:?}");
            assert!(!may(Some("kazen"), on_air, 25), "{on_air:?}");
            // Companion was lost meanwhile.
            assert!(!may(None, on_air, 5), "{on_air:?}");
            let seen = matches!(on_air, OnAir::Program | OnAir::Unknown);
            assert_eq!(may(Some("chvaly"), on_air, 600), !seen, "{on_air:?}");
        }
        assert!(!Hall::default().may_choose(OnAir::No, began));
    }

    #[test]
    fn a_pause_between_sentences_and_a_cough_change_nothing() {
        let (mut voices, began) = (Voices::default(), Instant::now());
        let mut at = |ms, sounds| voices.speaks("Hand1", sounds, began + Duration::from_millis(ms));
        // A cough.
        assert!(!at(0, true) && !at(500, true) && !at(700, false) && !at(1000, true));
        // Speech, with pauses of 2 s.
        assert!(!at(1800, true) && at(2000, true) && at(2500, false) && at(4400, false));
        assert!(at(4500, true) && at(7400, false));
        assert!(!at(7500, false) && !at(8000, true));
    }

    #[test]
    fn every_microphone_counts_by_itself() {
        let (mut voices, now) = (Voices::default(), Instant::now());
        voices.speaks("Hand1", true, now);
        let later = now + BEGINS;
        assert!(voices.speaks("Hand1", true, later));
        assert!(!voices.speaks("Hand2", true, later));
    }
}
