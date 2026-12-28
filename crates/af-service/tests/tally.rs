//! Following vswitcher, against a server that speaks its API v1 (`docs/API.md` there).

use af_core::controller::OnAir;
use af_service::api::{Service, Wanted, router};
use af_service::store::Store;
use af_service::tally::follow;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use rig_service::{Machine, PowerState};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tower::ServiceExt;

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
    let store = Store::new(std::env::temp_dir().join("af-service-tally-never-made"));
    Service::new(store, machine, "run-1".into(), wanted)
}

/// A strih under the control of the test: what it got, and the connections it accepted.
struct Strih {
    base: String,
    came: mpsc::UnboundedReceiver<WebSocket>,
}

impl Strih {
    async fn new() -> Self {
        let (tell, came) = mpsc::unbounded_channel();
        let app = Router::new().route(
            "/api/v1/ws",
            get(move |upgrade: WebSocketUpgrade| {
                let tell = tell.clone();
                async move { upgrade.on_upgrade(async move |socket| drop(tell.send(socket))) }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { base, came }
    }

    async fn client(&mut self) -> WebSocket {
        let wait = tokio::time::timeout(Duration::from_secs(8), self.came.recv());
        wait.await.expect("nobody connects").unwrap()
    }
}

async fn say(socket: &mut WebSocket, message: Value) {
    let text = Message::Text(message.to_string().into());
    socket.send(text).await.unwrap();
}

/// The next thing the client says, without the answers to pings.
async fn heard(socket: &mut WebSocket) -> Value {
    let next = async {
        loop {
            if let Message::Text(text) = socket.recv().await.unwrap().unwrap() {
                return serde_json::from_str(&text).unwrap();
            }
        }
    };
    let wait = tokio::time::timeout(Duration::from_secs(3), next);
    wait.await.expect("the client says nothing")
}

fn state(rev: u64, program: Value, preview: Value) -> Value {
    json!({"type": "state", "state": {
        "api": 1, "box": "strih-snv", "rev": rev, "program": "moderatori",
        "tally": {"program": program, "preview": preview}, "something_new": [1],
    }})
}

async fn becomes(service: &Service, wanted: OnAir) {
    for _ in 0..500 {
        if service.on_air() == wanted {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{:?}, not {wanted:?}", service.on_air());
}

async fn status(service: &Arc<Service>) -> Value {
    let request = Request::get("/api/status").body(Body::empty()).unwrap();
    let answer = router(service.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn start(service: &Arc<Service>, base: &str) {
    let (service, base) = (service.clone(), base.to_owned());
    tokio::spawn(async move { follow(&service, &base).await });
}

#[tokio::test]
async fn it_follows_every_cut() {
    let (service, mut strih) = (service(), Strih::new().await);
    start(&service, &strih.base);
    let mut socket = strih.client().await;
    assert_eq!(
        heard(&mut socket).await,
        json!({"type": "hello", "client": "autofocus-cam5"})
    );
    say(&mut socket, state(7, json!(["cam2"]), json!(["cam5"]))).await;
    becomes(&service, OnAir::Preview).await;
    // During a fade a camera is in both.
    let both = json!({"tally": {"program": ["cam2", "cam5"], "preview": ["cam5"]}});
    say(
        &mut socket,
        json!({"type": "change", "rev": 8, "set": both}),
    )
    .await;
    becomes(&service, OnAir::Program).await;
    assert_eq!(status(&service).await["on_air"], "program");
    // Something else changes, or comes that nobody knows.
    say(
        &mut socket,
        json!({"type": "change", "rev": 9, "set": {"preview": "bible"}}),
    )
    .await;
    say(&mut socket, json!({"type": "later", "x": 1})).await;
    say(&mut socket, json!({"type": "alive", "rev": 9})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(service.on_air(), OnAir::Program);
    let none = json!({"tally": {"program": ["cam2"], "preview": []}});
    say(
        &mut socket,
        json!({"type": "change", "rev": 10, "set": none}),
    )
    .await;
    becomes(&service, OnAir::No).await;
    let status = status(&service).await;
    assert_eq!(status["on_air"], "no");
    assert_eq!(
        status["links"][0],
        json!({"id": "vswitcher", "to": "strih-snv", "kind": "tally", "direction": "up",
            "state": "on", "health": "ok", "problems": []})
    );
}

#[tokio::test]
async fn after_a_missed_change_it_asks_for_the_whole_state() {
    let (service, mut strih) = (service(), Strih::new().await);
    start(&service, &strih.base);
    let mut socket = strih.client().await;
    heard(&mut socket).await;
    say(&mut socket, state(7, json!([]), json!([]))).await;
    say(
        &mut socket,
        json!({"type": "change", "rev": 9, "set": {"program": "bible"}}),
    )
    .await;
    assert_eq!(heard(&mut socket).await, json!({"type": "state"}));
    say(&mut socket, state(9, json!(["cam5"]), json!([]))).await;
    becomes(&service, OnAir::Program).await;
    // The missed one was the last, only `alive` tells.
    say(&mut socket, json!({"type": "alive", "rev": 10})).await;
    assert_eq!(heard(&mut socket).await, json!({"type": "state"}));
}

#[tokio::test]
async fn a_silent_strih_is_not_believed_and_is_found_again() {
    let (service, mut strih) = (service(), Strih::new().await);
    start(&service, &strih.base);
    let mut socket = strih.client().await;
    say(&mut socket, state(7, json!(["cam5"]), json!([]))).await;
    becomes(&service, OnAir::Program).await;
    // The connection stays open and nothing comes.
    becomes(&service, OnAir::Unknown).await;
    let lost = status(&service).await;
    assert_eq!(lost["on_air"], Value::Null);
    assert_eq!(lost["links"][0]["health"], "bad");
    assert_eq!(lost["links"][0]["problems"].as_array().unwrap().len(), 1);
    // Autofocus works as if there were no vswitcher.
    assert_eq!(
        (&lost["health"], &lost["problems"]),
        (&json!("ok"), &json!([]))
    );
    drop(socket);
    let mut socket = strih.client().await;
    say(&mut socket, state(1, json!([]), json!(["cam5"]))).await;
    becomes(&service, OnAir::Preview).await;
    assert_eq!(status(&service).await["links"][0]["health"], "ok");
}

#[tokio::test]
async fn where_no_vswitcher_answers_nothing_is_wrong() {
    // Nobody listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nobody = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    // It is switched off, and API v1 says so.
    let off = Router::new().route(
        "/api/v1/ws",
        get(|| async { StatusCode::SERVICE_UNAVAILABLE.into_response() }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let switched_off = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, off).await });
    for base in [nobody, switched_off] {
        let service = service();
        start(&service, &base);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let status = status(&service).await;
        assert_eq!(status["on_air"], Value::Null, "{base}");
        assert_eq!(status["health"], "ok");
        assert_eq!(status["links"][0]["state"], "off");
        assert_eq!(status["links"][0]["to"], "strih");
    }
}
