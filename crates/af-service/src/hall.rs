//! What goes on in the hall: the scene and the microphones. They are logged and shown, and the scene
//! tells when another person may be followed without a press of the button (issue #32).

use af_core::controller::OnAir;
use af_core::target::May;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Duration;
use tokio::time::Instant;

/// Somebody speaks into a microphone when it sounds for so long: a second, as often as the state
/// comes, and a little less because it never comes exactly then.
const BEGINS: Duration = Duration::from_millis(900);
/// Breaths and the pauses between sentences are shorter.
const ENDS: Duration = Duration::from_secs(3);

/// The scene of the songs, as Companion calls it.
const WORSHIP: &str = "chvaly";
/// From then on, and so long after it began, a new scene may bring another person. Sooner it may have
/// been pressed by mistake (27.12.2026: taken back after 4 s). In the services of 27. and 31.12.2026 the
/// next one was there within 16 s.
const NEW_SCENE: Range<Duration> = Duration::from_secs(3)..Duration::from_secs(20);

/// The one before is pressed again so soon after a new one: that was a mistake, and the time goes on.
const TAKEN_BACK: Duration = Duration::from_secs(10);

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
    /// The last one with a name since Companion was found, and when it began, if that was seen.
    last_scene: Option<String>,
    scene_before: Option<String>,
    scene_began: Option<Instant>,
    pub companion: Contact,
    pub microphones: Option<Microphones>,
    pub fohmixer: Contact,
}

impl Hall {
    /// Whether autofocus may go on to another person by itself when the held one is gone: from singer to
    /// singer, while nobody on air sees it (the owner, 29.12.2026), and for a while after a new scene,
    /// whoever sees it (28.12.2026).
    pub fn may_choose(&self, on_air: OnAir, now: Instant) -> May {
        let worship = self.scene.as_deref() == Some(WORSHIP);
        let off_air = matches!(on_air, OnAir::Preview | OnAir::No);
        let new = |began| NEW_SCENE.contains(&now.saturating_duration_since(began));
        if worship && off_air {
            May::Left
        } else if self.scene_began.is_some_and(new) {
            May::Gone
        } else {
            May::No
        }
    }

    /// The scene as Companion tells it, twice a second.
    pub fn scene_is(&mut self, scene: String, now: Instant) {
        if !scene.is_empty() && self.last_scene.as_ref() != Some(&scene) {
            let before = self.last_scene.replace(scene.clone());
            let lately = |at| now.saturating_duration_since(at) < TAKEN_BACK;
            let back = self.scene_before.as_ref() == Some(&scene);
            if !(back && self.scene_began.is_some_and(lately)) {
                // Of the first one nobody knows how old it is.
                self.scene_began = before.as_ref().map(|_| now);
            }
            self.scene_before = before;
        }
        self.scene = Some(scene);
    }

    /// Companion does not tell it any more.
    pub fn scene_is_lost(&mut self) {
        (self.scene, self.last_scene, self.scene_began) = (None, None, None);
        self.scene_before = None;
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
    fn another_person_may_be_chosen_only_in_worship_off_air() {
        for scene in [None, Some(""), Some("kazen"), Some("chvaly")] {
            let hall = Hall {
                scene: scene.map(str::to_owned),
                ..Hall::default()
            };
            for on_air in [OnAir::Program, OnAir::Preview, OnAir::No, OnAir::Unknown] {
                let off_air = matches!(on_air, OnAir::Preview | OnAir::No);
                let may = if scene == Some("chvaly") && off_air {
                    May::Left
                } else {
                    May::No
                };
                assert_eq!(
                    hall.may_choose(on_air, Instant::now()),
                    may,
                    "{scene:?} {on_air:?}"
                );
            }
        }
    }

    /// What happens second by second, and when another person may be chosen on air.
    fn allowed(heard: &[Option<&str>]) -> Vec<usize> {
        let (mut hall, began) = (Hall::default(), Instant::now());
        let mut may = Vec::new();
        for (second, scene) in heard.iter().enumerate() {
            let now = began + Duration::from_secs(second as u64);
            match scene {
                Some(scene) => hall.scene_is((*scene).to_owned(), now),
                None => hall.scene_is_lost(),
            }
            if hall.may_choose(OnAir::Program, now) != May::No {
                may.push(second);
            }
        }
        may
    }

    #[test]
    fn a_new_scene_allows_another_person_for_a_while_also_on_air() {
        let mut heard = vec![Some("oznamy"); 10];
        heard.extend([Some("zbierka"); 40]);
        assert_eq!(allowed(&heard), (13..30).collect::<Vec<_>>());
    }

    #[test]
    fn what_is_no_new_scene_allows_nobody() {
        // The first one that is heard, nobody knows how old it is.
        assert!(allowed(&[Some("kazen"); 30]).is_empty());
        // No scene for a moment, and the same again.
        let mut heard = vec![Some("kazen"); 5];
        heard.extend([Some(""); 3]);
        heard.extend([Some("kazen"); 30]);
        assert!(allowed(&heard).is_empty());
        // Companion was away, and it may have changed long ago.
        let mut heard = vec![Some("oznamy"); 5];
        heard.extend([None; 3]);
        heard.extend([Some("kazen"); 30]);
        assert!(allowed(&heard).is_empty());
        // Pressed by mistake and taken back at once (27.12.2026, 11:10:09): only the last one counts.
        let mut heard = vec![Some("oznamy"); 5];
        heard.extend([Some("zbierka"); 2]);
        heard.extend([Some("oznamy"); 30]);
        // The time goes on from the first one and does not begin anew.
        assert_eq!(allowed(&heard), (8..25).collect::<Vec<_>>());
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
