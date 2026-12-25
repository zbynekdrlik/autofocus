//! Who sees this camera, told by vswitcher over its API v1 (`docs/API.md` in
//! zbynekdrlik/vswitcher). Without vswitcher autofocus works all the same.

use crate::api::Service;
use af_core::controller::OnAir;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

/// It says every second that it is alive. After this long without a word the connection is dead.
const SILENT: Duration = Duration::from_secs(3);
const RETRY_AFTER: Duration = Duration::from_secs(2);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// What is known about it, for the engine and the status.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub on_air: OnAir,
    /// The name of the strih, once it was heard.
    pub strih: Option<String>,
    /// vswitcher answers.
    pub connected: bool,
    /// Why a strih that was heard before is silent.
    pub problem: Option<String>,
}

impl Tally {
    /// For the status. Nothing while nobody tells it.
    pub fn on_air_name(&self) -> Option<&'static str> {
        match self.on_air {
            OnAir::Unknown => None,
            OnAir::Program => Some("program"),
            OnAir::Preview => Some("preview"),
            OnAir::No => Some("no"),
        }
    }

    /// The connection, as the rig-service contract wants it for the Map.
    pub fn link(&self) -> Value {
        let used = self.connected || self.problem.is_some();
        json!({
            "id": "vswitcher",
            "to": self.strih.as_deref().unwrap_or("strih"),
            "kind": "tally",
            "direction": "up",
            "state": if used { "on" } else { "off" },
            "health": if self.problem.is_some() { "bad" } else { "ok" },
            "problems": self.problem.iter().collect::<Vec<_>>(),
        })
    }
}

/// The cameras that are really seen.
#[derive(Debug, Deserialize)]
struct Seen {
    program: Vec<String>,
    preview: Vec<String>,
}

impl Seen {
    fn on_air(&self, camera: &str) -> OnAir {
        let has = |list: &[String]| list.iter().any(|c| c == camera);
        // During a fade it may be in both.
        if has(&self.program) {
            OnAir::Program
        } else if has(&self.preview) {
            OnAir::Preview
        } else {
            OnAir::No
        }
    }
}

#[derive(Debug, Deserialize)]
struct Whole {
    #[serde(rename = "box")]
    strih: String,
    rev: u64,
    tally: Seen,
}

#[derive(Debug, Deserialize)]
struct Changed {
    tally: Option<Seen>,
}

/// What vswitcher says, as far as it matters here.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Said {
    State {
        state: Whole,
    },
    Change {
        rev: u64,
        set: Changed,
    },
    Alive {
        rev: u64,
    },
    #[serde(other)]
    Other,
}

/// Why there is no connection.
enum Ended {
    /// vswitcher is switched off on purpose.
    Off,
    Broken(String),
}

impl From<tungstenite::Error> for Ended {
    fn from(e: tungstenite::Error) -> Self {
        match e {
            tungstenite::Error::Http(answer) if answer.status() == 503 => Self::Off,
            e => Self::Broken(e.to_string()),
        }
    }
}

/// Follow vswitcher at `base`, for as long as the service runs.
pub async fn follow(service: &Service, base: &str) -> Infallible {
    let base = base.trim_end_matches('/').replacen("http", "ws", 1);
    let url = format!("{base}/api/v1/ws");
    let mut tally = Tally::default();
    let mut logged = None;
    loop {
        let ended = match listen(service, &url, &mut tally).await {
            Ok(never) => match never {},
            Err(ended) => ended,
        };
        let (why, problem) = match ended {
            Ended::Off => ("vswitcher is switched off".to_owned(), None),
            Ended::Broken(why) => (why.clone(), tally.strih.is_some().then_some(why)),
        };
        // It may be away for days.
        if tally.connected || logged.as_ref() != Some(&why) {
            tracing::info!(url, why, "nobody tells who sees this camera");
            logged = Some(why);
        }
        tally = Tally {
            on_air: OnAir::Unknown,
            connected: false,
            problem,
            ..tally
        };
        service.set_tally(tally.clone());
        sleep(RETRY_AFTER).await;
    }
}

async fn say(socket: &mut Socket, message: Value) -> Result<(), Ended> {
    let sent = socket.send(Message::text(message.to_string()));
    match timeout(SILENT, sent).await {
        Ok(sent) => Ok(sent?),
        Err(_) => Err(Ended::Broken("vswitcher does not listen".into())),
    }
}

/// One connection, until it ends.
async fn listen(service: &Service, url: &str, tally: &mut Tally) -> Result<Infallible, Ended> {
    let silent = || Ended::Broken("vswitcher says nothing".into());
    let connected = timeout(SILENT, connect_async(url)).await;
    let (mut socket, _) = connected.map_err(|_| silent())??;
    let client = format!("autofocus-{}", service.camera());
    say(&mut socket, json!({"type": "hello", "client": client})).await?;
    // The state that is known, and whether the whole one was asked for.
    let mut known = None;
    let mut asked = false;
    loop {
        let message = timeout(SILENT, socket.next()).await.map_err(|_| silent())?;
        let message = message.ok_or_else(|| Ended::Broken("vswitcher has gone".into()))??;
        let Message::Text(text) = message else {
            continue;
        };
        let said = serde_json::from_str(&text)
            .map_err(|e| Ended::Broken(format!("vswitcher is not understood: {e}")))?;
        let (missed, seen) = match said {
            Said::State { state } => {
                (known, asked) = (Some(state.rev), false);
                tally.strih = Some(state.strih);
                (false, Some(state.tally))
            }
            Said::Change { rev, set } => {
                let missed = known.is_some_and(|known| rev != known + 1);
                if !missed {
                    known = known.map(|_| rev);
                }
                (missed, set.tally)
            }
            Said::Alive { rev } => (known.is_some_and(|known| rev != known), None),
            Said::Other => (false, None),
        };
        if missed && !std::mem::replace(&mut asked, true) {
            say(&mut socket, json!({"type": "state"})).await?;
        }
        if let Some(seen) = seen {
            if !tally.connected {
                tracing::info!(
                    url,
                    strih = tally.strih,
                    "vswitcher tells who sees this camera"
                );
            }
            (tally.connected, tally.problem) = (true, None);
            tally.on_air = seen.on_air(service.camera());
            service.set_tally(tally.clone());
        }
    }
}
