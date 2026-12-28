//! The speaking microphones, told by fohmixer's hub in the hall: `GET /api/happening`, an endless
//! answer with the whole state at every change and once a second (issue #32).

use crate::api::Service;
use crate::hall::{Kind, Microphones, Voices};
use crate::web::{Connection, LONGEST};
use http_body_util::BodyExt;
use hyper::StatusCode;
use serde::Deserialize;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

const PATH: &str = "/api/happening";
/// Without a word for so long nobody knows what goes on (agreed in zbynekdrlik/fohmixer#334).
const SILENT: Duration = Duration::from_secs(5);
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// What of its state matters here. It may tell more.
#[derive(Debug, Deserialize)]
struct Said {
    #[serde(default)]
    kind: Kind,
    speech: Vec<Strip>,
}

#[derive(Debug, Deserialize)]
struct Strip {
    label: String,
    /// `None` while its mixer is offline.
    open: Option<bool>,
    sounds: bool,
}

/// Where the hub is, and the file with the key that opens it.
#[derive(Debug, Clone)]
pub struct Hub {
    pub base: String,
    pub key: PathBuf,
}

/// Follow the hub, for as long as the service runs.
pub async fn follow(service: &Service, hub: &Hub) -> Infallible {
    // What was logged last. A short break is no change.
    let mut last = None;
    loop {
        let why = match listen(service, hub, &mut last).await {
            Ok(never) => match never {},
            Err(why) => why,
        };
        service.change_hall(|hall| {
            hall.microphones = None;
            hall.fohmixer.lost("fohmixer", why);
        });
        sleep(RETRY_AFTER).await;
    }
}

/// Read every time, so that a new key needs no restart.
fn key(file: &Path) -> Result<String, String> {
    let key = std::fs::read_to_string(file).map_err(|e| format!("no key: {}", e.kind()))?;
    match key.trim() {
        "" => Err("the file of the key is empty".into()),
        key => Ok(key.to_owned()),
    }
}

async fn listen(
    service: &Service,
    hub: &Hub,
    last: &mut Option<Microphones>,
) -> Result<Infallible, String> {
    let key = key(&hub.key)?;
    let mut connection = Connection::open(&hub.base).await?;
    let answer = connection.get(PATH, Some(&key)).await?;
    match answer.status() {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err("it refuses the key".into()),
        status => return Err(format!("it answers {status}")),
    }
    let mut body = answer.into_body();
    let (mut lines, mut voices) = (Vec::new(), Voices::default());
    let mut silent_at = Instant::now() + SILENT;
    loop {
        let frame = timeout_at(silent_at, body.frame()).await;
        let frame = frame.map_err(|_| "it says nothing")?;
        let frame = frame.ok_or("it has gone")?.map_err(|e| e.to_string())?;
        let Some(data) = frame.data_ref() else {
            continue;
        };
        lines.extend_from_slice(data);
        while let Some(end) = lines.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = lines.drain(..=end).collect();
            let Some(word) = line.strip_prefix(b"data:") else {
                continue;
            };
            // Its own words stay out of the error: they are whatever came.
            let said: Said = serde_json::from_slice(word)
                .map_err(|e| format!("it is not understood ({:?})", e.classify()))?;
            silent_at = Instant::now() + SILENT;
            let known = microphones(&said, &mut voices);
            if known.is_some() && known != *last {
                if let Some(Microphones {
                    open,
                    speaking,
                    kind,
                }) = &known
                {
                    tracing::info!(?open, ?speaking, ?kind, "the microphones have changed");
                }
                last.clone_from(&known);
            }
            service.change_hall(|hall| {
                hall.fohmixer.found("fohmixer");
                hall.microphones = known;
            });
        }
        if lines.len() > LONGEST {
            return Err("it says too much at once".into());
        }
    }
}

/// `None` while the mixer they are at is offline.
fn microphones(said: &Said, voices: &mut Voices) -> Option<Microphones> {
    let now = Instant::now();
    let mut microphones = Microphones {
        kind: said.kind,
        ..Microphones::default()
    };
    for strip in &said.speech {
        let open = strip.open == Some(true);
        if voices.speaks(&strip.label, open && strip.sounds, now) && open {
            microphones.speaking.push(strip.label.clone());
        }
        if open {
            microphones.open.push(strip.label.clone());
        }
    }
    said.speech
        .iter()
        .any(|strip| strip.open.is_some())
        .then_some(microphones)
}
