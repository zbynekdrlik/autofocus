//! The HTTP side: dcontroller's rig-service contract, version 2.

use crate::faces::{Faces, Shown};
use crate::hall::Hall;
use crate::load::{self, Counter};
use crate::panels::{self, Travel, View};
use crate::recorder::Recorder;
use crate::store::Store;
use crate::tally::Tally;
use crate::tap::FocalLength;
use af_api::config::{Config, Lens};
use af_api::{Activity, Report};
use af_core::controller::OnAir;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use rig_service::{Machine, PowerState, state_from_json};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// The engine reports five times a second while pictures come.
const SILENT: Duration = Duration::from_millis(800);
/// vcapture asks for the panels 2 to 4 times a second while they are on the screen, shading for the
/// faces about once a second.
const WATCHED: Duration = Duration::from_secs(3);
const MINUTE: Duration = Duration::from_secs(60);
/// What the operator can do about a person who is not known by the face.
const NOT_KNOWN: &str = "The followed person is not known by the face yet and would not be found again. \
    Choose them with the button while they face the camera.";

/// What the operator wants. The engine follows every change of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wanted {
    pub state: PowerState,
    pub config: Config,
}

/// Shared by the HTTP side and the engine.
pub struct Service {
    store: Store,
    machine: Machine,
    run_id: String,
    wanted: watch::Sender<Wanted>,
    /// How often autofocus was switched off. Off and on again at once leaves no other trace.
    times_off: AtomicU64,
    report: watch::Sender<Report>,
    /// What does not work beside the engine, by its source.
    notes: watch::Sender<BTreeMap<&'static str, String>>,
    tally: watch::Sender<Tally>,
    hall: watch::Sender<Hall>,
    faces: Faces,
    recorder: Recorder,
    focal_length: FocalLength,
    travel: Mutex<Travel>,
    /// When the engine said last what it is doing.
    published: Mutex<Instant>,
    /// When somebody asked last for the panels, and for the faces also while autofocus is off.
    asked: Mutex<Option<Instant>>,
    asked_faces: Mutex<Option<Instant>>,
    /// The HFR button of this camera switches autofocus.
    hfr_switches: AtomicBool,
    load: Mutex<Counter>,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Service {
    /// `wanted` is what was saved, `run_id` names this run of the service.
    pub fn new(store: Store, machine: Machine, run_id: String, wanted: Wanted) -> Arc<Self> {
        Arc::new(Self {
            store,
            machine,
            run_id,
            wanted: watch::Sender::new(wanted),
            times_off: AtomicU64::default(),
            report: watch::Sender::new(Report::default()),
            notes: watch::Sender::default(),
            tally: watch::Sender::default(),
            hall: watch::Sender::default(),
            faces: Faces::default(),
            recorder: Recorder::default(),
            focal_length: FocalLength::default(),
            travel: Mutex::default(),
            published: Mutex::new(Instant::now()),
            asked: Mutex::default(),
            asked_faces: Mutex::default(),
            hfr_switches: AtomicBool::default(),
            load: Mutex::default(),
            changing: Mutex::new(()),
        })
    }

    /// The name of this camera.
    pub fn camera(&self) -> &str {
        &self.machine.name
    }

    /// Who sees the picture of this camera.
    pub fn on_air(&self) -> OnAir {
        self.tally.borrow().on_air
    }

    /// From [`crate::tally`]: what vswitcher says, or why nobody knows.
    pub fn set_tally(&self, tally: Tally) {
        self.tally.send_if_modified(|old| {
            let changed = *old != tally;
            *old = tally;
            changed
        });
    }

    /// From [`crate::companion`] and [`crate::fohmixer`]: what goes on in the hall.
    pub fn change_hall(&self, change: impl FnOnce(&mut Hall)) {
        self.hall.send_if_modified(|hall| {
            let before = hall.clone();
            change(hall);
            *hall != before
        });
    }

    /// Tell the eye whether it may go on to another person by itself now.
    pub fn allow_choice(&self) {
        let may = self
            .hall
            .borrow()
            .may_choose(self.on_air(), tokio::time::Instant::now());
        self.faces.allow_choice(may);
    }

    /// The faces in the picture, and the button that picks the next one.
    pub fn faces(&self) -> &Faces {
        &self.faces
    }

    /// The last half hour with autofocus on.
    pub fn recorder(&self) -> &Recorder {
        &self.recorder
    }

    /// The zoom, as it was read last.
    pub fn focal_length(&self) -> &FocalLength {
        &self.focal_length
    }

    fn activity(&self) -> Activity {
        // The report may still be from before it was switched off.
        match self.wanted.borrow().state {
            PowerState::On => self.report.borrow().activity,
            PowerState::Off => Activity::Off,
        }
    }

    fn view(&self) -> View {
        let mut travel = self.travel.lock().unwrap_or_else(PoisonError::into_inner);
        let zoom = self.focal_length.get().map(|(mm, _)| mm);
        let (mut activity, mut report) = (self.activity(), self.report());
        if self.published().elapsed() > SILENT {
            // No pictures come, so nobody knows how it looks now.
            report.quality = None;
            if activity != Activity::Off {
                activity = Activity::Waiting;
            }
        }
        View {
            lens: self.lens(),
            hfr_switches: self.hfr_switches.load(Ordering::Relaxed),
            ..View::new(activity, self.faces.counted(), &report, zoom, &mut travel)
        }
    }

    /// Whether HFR switches autofocus on this camera, for what the panels say about it.
    pub fn hfr_switches(&self, switches: bool) {
        self.hfr_switches.store(switches, Ordering::Relaxed);
    }

    pub fn is_on(&self) -> bool {
        self.wanted.borrow().state == PowerState::On
    }

    /// Somebody reads the panels.
    pub fn watch(&self) {
        note_time(&self.asked);
    }

    /// Somebody has the panels on a screen.
    pub fn watched(&self) -> bool {
        lately(&self.asked)
    }

    /// Somebody reads the faces also while autofocus is off.
    pub fn watch_faces(&self) {
        note_time(&self.asked_faces);
    }

    /// Somebody needs the faces also while autofocus is off.
    pub fn faces_watched(&self) -> bool {
        lately(&self.asked_faces)
    }

    fn published(&self) -> MutexGuard<'_, Instant> {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// For the engine: what the operator wants, now and later.
    pub fn wanted(&self) -> watch::Receiver<Wanted> {
        self.wanted.subscribe()
    }

    /// Change what the operator wants, without saving it.
    pub fn want(&self, wanted: Wanted) {
        self.count_off(wanted.state);
        self.wanted.send_replace(wanted);
    }

    /// Before the engine can see the change.
    fn count_off(&self, state: PowerState) {
        if state == PowerState::Off {
            self.times_off.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// How often autofocus was switched off since the start.
    pub fn times_off(&self) -> u64 {
        self.times_off.load(Ordering::SeqCst)
    }

    /// What the engine is doing.
    pub fn report(&self) -> Report {
        self.report.borrow().clone()
    }

    /// From the engine: what it is doing.
    pub fn publish(&self, report: Report) {
        *self.published() = Instant::now();
        self.report.send_if_modified(|old| {
            let changed = *old != report;
            *old = report;
            changed
        });
    }

    fn load(&self) -> MutexGuard<'_, Counter> {
        self.load.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Closer looks at faces took this long.
    pub fn looked(&self, took: &[Duration]) {
        if !took.is_empty() {
            let mut load = self.load();
            took.iter().for_each(|took| load.looked(*took));
        }
    }

    /// Count the processor time of every minute, for the status and the log.
    pub async fn count_load(&self) {
        let mut began = Instant::now();
        loop {
            tokio::time::sleep(MINUTE).await;
            let lasted = std::mem::replace(&mut began, Instant::now()).elapsed();
            let Some(used) = load::cpu_time() else {
                tracing::warn!("the processor time cannot be read");
                continue;
            };
            let load = self.load().minute(lasted, used);
            tracing::info!(
                minute = load.minute,
                average = load.average,
                highest = load.highest,
                looks = load.looks,
                look_ms = load.look_ms,
                "processor time, parts of one core"
            );
        }
    }

    /// Say in the status that something of `source` does not work, or that it works again.
    pub fn note(&self, source: &'static str, problem: Option<String>) {
        self.notes.send_if_modified(|notes| {
            let changed = notes.get(source) != problem.as_ref();
            match problem {
                Some(problem) if changed => {
                    tracing::warn!(source, problem, "problem");
                    notes.insert(source, problem);
                }
                None if changed => {
                    tracing::info!(source, "works again");
                    notes.remove(source);
                }
                _ => {}
            }
            changed
        });
    }

    /// Save and apply the on/off state. `caller` is for the log. Off always applies: an error then
    /// only says that it will not survive a restart.
    pub fn switch(&self, state: PowerState, caller: &str) -> Result<(), String> {
        let _change = self.change();
        let saved = self.store.save_state(state);
        self.note("settings", saved.as_ref().err().cloned());
        if state == PowerState::On {
            saved.clone()?;
        }
        let before = self.wanted.borrow().state;
        self.count_off(state);
        self.wanted.send_modify(|w| w.state = state);
        tracing::info!(
            caller,
            before = before.name(),
            after = state.name(),
            "state changed"
        );
        saved
    }

    /// Another lens was seen on the camera. It is saved like a setting made on the page.
    /// When it cannot be saved, it counts until the next start. `judged` is the setting that was found
    /// wrong: when somebody has changed it meanwhile, theirs counts.
    pub fn set_lens(&self, judged: Lens, lens: Lens) {
        let _change = self.change();
        let before = self.wanted.borrow().config;
        if before.lens != judged {
            return;
        }
        let config = Config { lens, ..before };
        if let Err(e) = self.store.save_config(&config) {
            tracing::error!(e, "the lens is not saved");
        }
        self.wanted.send_modify(|w| w.config = config);
        tracing::info!(before = ?before.lens, after = ?lens, "another lens is on the camera");
    }

    /// The lens that autofocus counts with.
    pub fn lens(&self) -> Lens {
        self.wanted.borrow().config.lens
    }

    fn change(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn status(&self) -> Value {
        let state = self.wanted.borrow().state;
        let report = self.report.borrow().clone();
        let tally = self.tally.borrow().clone();
        let hall = self.hall.borrow().clone();
        let [companion, fohmixer] = hall.links();
        let mut problems: Vec<String> = match state {
            PowerState::On => report.problem.iter().cloned().collect(),
            PowerState::Off => Vec::new(),
        };
        let works = problems.is_empty();
        // Nothing is wrong with autofocus, so the health stays as it is.
        let hint = (state == PowerState::On && report.unknown).then_some(NOT_KNOWN);
        problems.extend(self.notes.borrow().values().cloned());
        let health = match (works, problems.is_empty()) {
            (false, _) => "bad",
            (true, false) => "warn",
            (true, true) => "ok",
        };
        json!({
            "app": "autofocus",
            "version": env!("CARGO_PKG_VERSION"),
            "run_id": self.run_id,
            "health": health,
            "problems": problems,
            "contract": rig_service::CONTRACT,
            "machine": self.machine,
            "state": state,
            "switchable": true,
            "hint": hint,
            "autofocus": report,
            "load": self.load().load(),
            "on_air": tally.on_air_name(),
            "hall": hall.shown(),
            "links": [tally.link(), companion, fohmixer],
        })
    }
}

fn note_time(asked: &Mutex<Option<Instant>>) {
    *asked.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
}

fn lately(asked: &Mutex<Option<Instant>>) -> bool {
    let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
    asked.is_some_and(|at| at.elapsed() < WATCHED)
}

type Shared = State<Arc<Service>>;

pub fn router(service: Arc<Service>) -> Router {
    let router = Router::new()
        .route("/api/status", get(status))
        .route("/api/faces", get(faces))
        .route("/api/panels", get(panels))
        .route("/api/recording", get(recording))
        .route("/api/state", put(put_state))
        .route("/api/config", get(get_config).put(put_config))
        .route("/api/schema", get(|| async { Json(Config::schema()) }))
        .route(
            "/api/sources",
            get(|| async { Json(json!({"errors": []})) }),
        )
        .route("/api/ws", get(ws));
    #[cfg(feature = "ui")]
    let router = router.fallback(page);
    router.with_state(service)
}

/// The web page, built by Trunk.
#[cfg(feature = "ui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../af-ui/dist"]
struct Page;

#[cfg(feature = "ui")]
async fn page(uri: axum::http::Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let Some(file) = Page::get(path) else {
        return refuse(StatusCode::NOT_FOUND, "no such page");
    };
    // The browser must ask every time: after an update it would keep the old page.
    let headers = [
        (header::CONTENT_TYPE, file.metadata.mimetype().to_owned()),
        (header::CACHE_CONTROL, "no-cache".to_owned()),
    ];
    (headers, file.data).into_response()
}

async fn status(State(service): Shared) -> Json<Value> {
    Json(service.status())
}

#[derive(serde::Deserialize)]
struct Asked {
    /// Also while autofocus is off. vcapture asks without it all the time, and that must not keep
    /// the detector running.
    #[serde(default)]
    always: bool,
}

async fn faces(State(service): Shared, Query(asked): Query<Asked>) -> Json<Shown> {
    if asked.always {
        service.watch_faces();
    }
    Json(service.faces.shown(service.activity(), asked.always))
}

#[derive(serde::Deserialize)]
struct Since {
    /// `next` of the last answer.
    #[serde(default)]
    since: u64,
}

/// What autofocus saw and did, one row for each picture.
async fn recording(State(service): Shared, Query(asked): Query<Since>) -> Response {
    let piece = service.recorder.since(asked.since);
    let day = SystemTime::now().duration_since(UNIX_EPOCH);
    let clock = (
        frame_tap::monotonic_ns() / 1_000_000,
        day.map_or(0, |d| d.as_millis() as u64),
    );
    let lens = service.wanted.borrow().config.lens.into();
    let json = piece.json(&service.run_id, lens, clock);
    ([(header::CONTENT_TYPE, "application/json")], json).into_response()
}

/// The cameraman's panels as pixels. Nothing is sent while they look the same.
async fn panels(State(service): Shared, headers: HeaderMap) -> Response {
    service.watch();
    let view = service.view();
    let mut hasher = DefaultHasher::new();
    // An update of the program may draw the same view differently.
    (env!("CARGO_PKG_VERSION"), view).hash(&mut hasher);
    let etag = format!("\"{:x}\"", hasher.finish());
    let known = headers.get(header::IF_NONE_MATCH);
    if known.is_some_and(|known| known.as_bytes() == etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let size = [
        ("x-panel-width", panels::WIDTH.to_string()),
        ("x-panel-height", panels::HEIGHT.to_string()),
        ("x-panel-count", panels::COUNT.to_string()),
        ("x-panel-format", "BGRA".to_owned()),
        ("etag", etag),
        ("content-type", "application/octet-stream".to_owned()),
    ];
    (size, panels::draw(&view)).into_response()
}

fn refuse(code: StatusCode, error: impl Into<String>) -> Response {
    (code, Json(json!({"error": error.into()}))).into_response()
}

async fn put_state(
    State(service): Shared,
    ConnectInfo(caller): ConnectInfo<SocketAddr>,
    body: String,
) -> Response {
    let state = match state_from_json(&body) {
        Ok(state) => state,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
    };
    if let Err(e) = service.switch(state, &caller.to_string()) {
        tracing::error!(%caller, e, "state not changed");
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    (StatusCode::ACCEPTED, Json(service.status())).into_response()
}

/// Names the content of the settings, so a writer cannot overwrite a change it has not seen.
fn etag(config: &Config) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    json!(config).to_string().hash(&mut hasher);
    format!("\"{:016x}\"", hasher.finish())
}

fn config_answer(config: &Config) -> Response {
    ([(header::ETAG, etag(config))], Json(config)).into_response()
}

async fn get_config(State(service): Shared) -> Response {
    let config = service.wanted.borrow().config;
    config_answer(&config)
}

async fn put_config(
    State(service): Shared,
    ConnectInfo(caller): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let config: Config = match serde_json::from_str(&body) {
        Ok(config) => config,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, format!("config {e}")),
    };
    if let Err(e) = config.check() {
        return refuse(StatusCode::BAD_REQUEST, e);
    }
    let _change = service.change();
    let before = service.wanted.borrow().config;
    let seen = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok());
    if seen != Some(etag(&before).as_str()) {
        return refuse(
            StatusCode::PRECONDITION_FAILED,
            "the settings changed meanwhile, or If-Match is missing",
        );
    }
    if let Err(e) = service.store.save_config(&config) {
        tracing::error!(%caller, e, "settings not changed");
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    service.wanted.send_modify(|w| w.config = config);
    tracing::info!(%caller, ?before, after = ?config, "settings changed");
    config_answer(&config)
}

async fn ws(State(service): Shared, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| push_status(socket, service))
}

/// Send the status now and after every change, until the other side leaves.
async fn push_status(mut socket: WebSocket, service: Arc<Service>) {
    let mut wanted = service.wanted.subscribe();
    let mut report = service.report.subscribe();
    let mut notes = service.notes.subscribe();
    let mut tally = service.tally.subscribe();
    let mut hall = service.hall.subscribe();
    loop {
        let text = service.status().to_string();
        if socket.send(Message::Text(text.into())).await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                changed = wanted.changed() => if changed.is_ok() { break } else { return },
                changed = report.changed() => if changed.is_ok() { break } else { return },
                changed = notes.changed() => if changed.is_ok() { break } else { return },
                changed = hall.changed() => if changed.is_ok() { break } else { return },
                changed = tally.changed() => if changed.is_ok() { break } else { return },
                message = socket.recv() => match message {
                    Some(Ok(_)) => {}
                    _ => return,
                },
            }
        }
    }
}
