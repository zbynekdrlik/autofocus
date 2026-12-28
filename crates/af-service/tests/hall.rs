//! The scene from Companion and the microphones from fohmixer, against real servers that answer as
//! those two do.

use af_service::api::{Service, Wanted, router};
use af_service::companion;
use af_service::fohmixer::{self, Hub};
use af_service::store::Store;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use rig_service::{Machine, PowerState};
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

const KEY: &str = "very-secret-0123456789";

fn service() -> Arc<Service> {
    let wanted = Wanted {
        state: PowerState::Off,
        config: af_api::config::Config::default(),
    };
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec![],
    };
    // Nothing is saved here.
    let store = Store::new(std::env::temp_dir().join("af-service-hall-never-made"));
    Service::new(store, machine, "run-1".into(), wanted)
}

async fn status(service: &Arc<Service>) -> Value {
    let request = Request::get("/api/status").body(Body::empty()).unwrap();
    let answer = router(service.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Waits until this part of the status is so.
async fn becomes(service: &Arc<Service>, part: &str, wanted: Value) {
    let mut is = Value::Null;
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(12) {
        is = status(service).await.pointer(part).cloned().unwrap();
        if is == wanted {
            return;
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("{part} is {is}, not {wanted}");
}

/// Autofocus itself is as well as without them.
async fn is_well(service: &Arc<Service>) {
    let status = status(service).await;
    assert_eq!(
        (&status["health"], &status["problems"]),
        (&json!("ok"), &json!([]))
    );
}

/// All that is logged in this test. Everything runs on its one thread.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn start() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    fn lines(&self, with: &str) -> Vec<String> {
        let text = self.text();
        let lines = text.lines().filter(|line| line.contains(with));
        lines.map(str::to_owned).collect()
    }
}

/// A server on a port of its own, which it keeps while it is away.
struct Server {
    listener: TcpListener,
    base: String,
}

impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        Self { listener, base }
    }

    async fn client(&self) -> TcpStream {
        let came = timeout(Duration::from_secs(12), self.listener.accept());
        came.await.expect("nobody connects").unwrap().0
    }
}

/// The next request on this connection, all its lines.
async fn asked(client: &mut TcpStream) -> String {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let byte = timeout(Duration::from_secs(12), client.read_u8()).await;
        request.push(byte.expect("nothing is asked").expect("it has gone"));
    }
    String::from_utf8(request).unwrap()
}

async fn answer(client: &mut TcpStream, status: &str, body: &str) {
    let length = body.len();
    let text = format!("HTTP/1.1 {status}\r\ncontent-length: {length}\r\n\r\n{body}");
    client.write_all(text.as_bytes()).await.unwrap();
}

fn follow_companion(service: &Arc<Service>, base: &str) {
    let (service, base) = (service.clone(), base.to_owned());
    tokio::spawn(async move { companion::follow(&service, &base).await });
}

#[tokio::test]
async fn the_scene_is_read_twice_a_second_on_one_connection() {
    let (log, _logging) = Log::start();
    let (service, server) = (service(), Server::new().await);
    let link = |state: &str| {
        json!({"id": "companion", "to": "127.0.0.1", "kind": "scene", "direction": "up",
            "state": state, "health": "ok", "problems": []})
    };
    follow_companion(&service, &server.base);
    let mut client = server.client().await;
    becomes(&service, "/links/1", link("off")).await;
    assert_eq!(status(&service).await["hall"]["scene"], Value::Null);
    let request = asked(&mut client).await;
    assert!(request.starts_with("GET /api/custom-variable/scena/value HTTP/1.1\r\n"));
    // Before the service nothing was pressed.
    answer(&mut client, "200 OK", "").await;
    becomes(&service, "/hall/scene", json!("")).await;
    let began = Instant::now();
    for scene in ["chvaly", "chvaly", "uctievacia piesen", "never\nheard of"] {
        asked(&mut client).await;
        answer(&mut client, "200 OK", scene).await;
        becomes(&service, "/hall/scene", json!(scene)).await;
    }
    let took = began.elapsed().as_millis();
    assert!((1900..3500).contains(&took), "{took} ms");
    becomes(&service, "/links/1", link("on")).await;
    is_well(&service).await;
    let changes = log.lines("the scene has changed");
    assert_eq!(changes.len(), 4, "{changes:#?}");
    assert!(changes[2].contains(r#"scene="uctievacia piesen" before=Some("chvaly") stood_s=1"#));
    // One line, whatever the name is.
    assert!(changes[3].contains(r#"scene="never\nheard of""#));
}

#[tokio::test]
async fn a_companion_that_breaks_off_is_found_again() {
    let (log, _logging) = Log::start();
    let (service, server) = (service(), Server::new().await);
    follow_companion(&service, &server.base);
    let mut client = server.client().await;
    asked(&mut client).await;
    answer(&mut client, "200 OK", "kazen").await;
    becomes(&service, "/hall/scene", json!("kazen")).await;
    drop(client);
    becomes(&service, "/hall/scene", Value::Null).await;
    let lost = status(&service).await;
    assert_eq!(lost["links"][1]["health"], "bad");
    assert_eq!(lost["links"][1]["problems"].as_array().unwrap().len(), 1);
    is_well(&service).await;
    // It is back and has not started yet, then it does not know the variable, then it is well.
    for (code, scene) in [
        ("503 Service Unavailable", Value::Null),
        ("404 Not Found", Value::Null),
        ("200 OK", json!("kazen")),
    ] {
        let mut client = server.client().await;
        asked(&mut client).await;
        answer(&mut client, code, "kazen").await;
        becomes(&service, "/hall/scene", scene.clone()).await;
        if !scene.is_null() {
            becomes(&service, "/links/1/health", json!("ok")).await;
        }
    }
    // The scene was the same all the time.
    assert_eq!(log.lines("the scene has changed").len(), 1);
    assert_eq!(log.lines("does not tell").len(), 1);
}

#[tokio::test]
async fn a_companion_that_says_nothing_or_too_much_is_let_go() {
    for much in [false, true] {
        let (service, server) = (service(), Server::new().await);
        follow_companion(&service, &server.base);
        let mut client = server.client().await;
        asked(&mut client).await;
        answer(&mut client, "200 OK", "kazen").await;
        becomes(&service, "/hall/scene", json!("kazen")).await;
        asked(&mut client).await;
        if much {
            answer(&mut client, "200 OK", &"x".repeat(100_000)).await;
        }
        becomes(&service, "/hall/scene", Value::Null).await;
        is_well(&service).await;
    }
}

#[tokio::test]
async fn where_nobody_is_nothing_is_wrong() {
    let (log, _logging) = Log::start();
    let service = service();
    let gone = Server::new().await.base;
    follow_companion(&service, &gone);
    let hub = Hub {
        base: "http://127.0.0.1:1".into(),
        key: "/nobody/has/this".into(),
    };
    let told = service.clone();
    tokio::spawn(async move { fohmixer::follow(&told, &hub).await });
    sleep(Duration::from_millis(5600)).await;
    let status = status(&service).await;
    assert_eq!(status["hall"], json!({"scene": null, "microphones": null}));
    for link in [&status["links"][1], &status["links"][2]] {
        assert_eq!(
            (&link["state"], &link["health"], &link["problems"]),
            (&json!("off"), &json!("ok"), &json!([]))
        );
    }
    is_well(&service).await;
    // Once for each, not at every try.
    assert_eq!(log.lines("does not tell").len(), 2, "{}", log.text());
}

/// A key in a file, taken away at the end.
struct KeyFile(PathBuf);

impl KeyFile {
    fn new(name: &str, key: &str) -> Self {
        let file = format!("af-service-key-{name}-{}", std::process::id());
        let file = Self(std::env::temp_dir().join(file));
        file.write(key);
        file
    }

    fn write(&self, key: &str) {
        std::fs::write(&self.0, key).unwrap();
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

fn follow_fohmixer(service: &Arc<Service>, server: &Server, key: &KeyFile) {
    let hub = Hub {
        base: server.base.clone(),
        key: key.0.clone(),
    };
    let service = service.clone();
    tokio::spawn(async move { fohmixer::follow(&service, &hub).await });
}

/// The hub accepts the stream.
async fn stream(server: &Server) -> (TcpStream, String) {
    let mut client = server.client().await;
    let request = asked(&mut client).await;
    let head =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
    client.write_all(head.as_bytes()).await.unwrap();
    (client, request)
}

async fn send(client: &mut TcpStream, text: &str) {
    let chunk = format!("{:x}\r\n{text}\r\n", text.len());
    client.write_all(chunk.as_bytes()).await.unwrap();
}

/// A state as the hub sends it, with things that do not matter here.
fn said(kind: &str, hands: [(Value, bool); 2]) -> String {
    let speech = hands.iter().zip(["Hand1", "Hand2"]).map(|((open, sounds), label)| {
        json!({"instance": "mbc", "label": label, "open": open, "sounds": sounds})
    });
    let state = json!({"kind": kind, "since_ms": 1, "at_ms": 2, "speech": speech.collect::<Vec<_>>(),
        "music": [], "band": {"plays": true, "song": 7, "beat": 12.5}, "scene": null});
    format!("data: {state}\n\n")
}

#[tokio::test]
async fn it_tells_which_microphones_are_open_and_spoken_into() {
    let (log, _logging) = Log::start();
    let (service, server) = (service(), Server::new().await);
    let key = KeyFile::new("open", &format!("{KEY}\n"));
    follow_fohmixer(&service, &server, &key);
    let (mut hub, request) = stream(&server).await;
    assert!(request.starts_with("GET /api/happening HTTP/1.1\r\n"));
    assert!(request.contains(&format!("authorization: Bearer {KEY}\r\n")));
    let part = "/hall/microphones";
    let is = |open: Value, speaking: Value, kind: &str| json!({"open": open, "speaking": speaking, "kind": kind});
    let (open, shut) = (json!(true), json!(false));

    send(
        &mut hub,
        &said("none", [(shut.clone(), false), (shut.clone(), false)]),
    )
    .await;
    becomes(&service, part, is(json!([]), json!([]), "none")).await;
    // It sounds from now on. A word that comes in two pieces is one word.
    let word = said("speech", [(open.clone(), true), (open.clone(), false)]);
    let (first, second) = word.split_at(40);
    send(&mut hub, &format!(": still here\n\n{first}")).await;
    send(&mut hub, second).await;
    becomes(
        &service,
        part,
        is(json!(["Hand1", "Hand2"]), json!([]), "speech"),
    )
    .await;
    sleep(Duration::from_millis(1000)).await;
    send(&mut hub, &word).await;
    let speaks = is(json!(["Hand1", "Hand2"]), json!(["Hand1"]), "speech");
    becomes(&service, part, speaks.clone()).await;
    // A pause between two sentences.
    send(
        &mut hub,
        &said("speech", [(open.clone(), false), (open.clone(), false)]),
    )
    .await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(status(&service).await.pointer(part), Some(&speaks));
    // Shut, it is not spoken into at once, and a kind nobody knows yet is neither.
    send(
        &mut hub,
        &said("theatre", [(shut.clone(), true), (open.clone(), false)]),
    )
    .await;
    becomes(&service, part, is(json!(["Hand2"]), json!([]), "none")).await;
    assert_eq!(
        status(&service).await["links"][2],
        json!({"id": "fohmixer", "to": "fohmixer", "kind": "microphones", "direction": "up",
            "state": "on", "health": "ok", "problems": []})
    );
    // Nobody knows while the mixer is away.
    send(
        &mut hub,
        &said("none", [(Value::Null, false), (Value::Null, false)]),
    )
    .await;
    becomes(&service, part, Value::Null).await;
    is_well(&service).await;
    let changes = log.lines("the microphones have changed");
    assert_eq!(changes.len(), 4, "{changes:#?}");
    assert!(changes[2].contains(r#"open=["Hand1", "Hand2"] speaking=["Hand1"] kind=Speech"#));
}

#[tokio::test]
async fn silence_and_nonsense_are_not_believed_and_it_is_found_again() {
    let (service, server) = (service(), Server::new().await);
    let key = KeyFile::new("silence", KEY);
    follow_fohmixer(&service, &server, &key);
    let (mut hub, _) = stream(&server).await;
    let word = said("speech", [(json!(true), false), (json!(false), false)]);
    let known = json!({"open": ["Hand1"], "speaking": [], "kind": "speech"});
    send(&mut hub, &word).await;
    becomes(&service, "/hall/microphones", known.clone()).await;
    // Only signs of life are no word.
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(4) {
        send(&mut hub, ": still here\n\n").await;
        sleep(Duration::from_millis(500)).await;
        assert_eq!(status(&service).await["hall"]["microphones"], known);
    }
    becomes(&service, "/hall/microphones", Value::Null).await;
    assert!(began.elapsed() < Duration::from_millis(6500));
    assert_eq!(status(&service).await["links"][2]["health"], "bad");
    is_well(&service).await;
    for nonsense in ["data: {\"speech\": 1}\n\n".to_owned(), "x".repeat(70_000)] {
        let (mut hub, _) = stream(&server).await;
        send(&mut hub, &word).await;
        becomes(&service, "/hall/microphones", known.clone()).await;
        send(&mut hub, &nonsense).await;
        becomes(&service, "/hall/microphones", Value::Null).await;
    }
}

#[tokio::test]
async fn the_key_is_never_told() {
    let (log, _logging) = Log::start();
    let (service, server) = (service(), Server::new().await);
    let key = KeyFile::new("told", KEY);
    follow_fohmixer(&service, &server, &key);
    let mut seen = Vec::new();
    // Even a hub that repeats it everywhere, and one that refuses it.
    let echo = format!("data: {{\"speech\": \"{KEY}\"}}\n\n");
    for (code, body) in [("200 OK", echo.as_str()), ("401 Unauthorized", KEY)] {
        let mut client = server.client().await;
        assert!(asked(&mut client).await.contains(KEY));
        answer(&mut client, code, body).await;
        sleep(Duration::from_millis(200)).await;
        seen.push(status(&service).await.to_string());
    }
    // A key that cannot be one is not sent, and the next one is read without a restart.
    key.write(&format!("{KEY}\u{1}x"));
    drop(timeout(Duration::from_millis(5500), server.listener.accept()).await);
    seen.push(status(&service).await.to_string());
    key.write("another-key");
    let (mut hub, request) = stream(&server).await;
    assert!(request.contains("Bearer another-key\r\n"));
    send(
        &mut hub,
        &said("none", [(json!(false), false), (json!(false), false)]),
    )
    .await;
    becomes(&service, "/links/2/state", json!("on")).await;
    seen.push(status(&service).await.to_string());
    seen.push(log.text());
    assert!(log.text().contains("it does not tell"));
    for text in seen {
        assert!(
            !text.contains(KEY) && !text.contains("another-key"),
            "{text}"
        );
    }
}
