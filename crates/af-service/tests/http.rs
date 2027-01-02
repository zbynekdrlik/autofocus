//! The HTTP side, and the relay client against a relay that speaks the agreed route.

use af_api::config::Config;
use af_api::{Activity, Report};
use af_core::target::Face;
use af_service::api::{Service, Wanted, router};
use af_service::button::Buttons;
use af_service::engine::Lens;
use af_service::recorder::Writer;
use af_service::relay::{Assist, Relay};
use af_service::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use rig_service::{Machine, PowerState};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

/// A directory of one test, removed at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("af-service-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn service(dir: &Dir) -> Arc<Service> {
    let store = Store::new(&dir.0);
    let wanted = Wanted {
        state: store.state().unwrap(),
        config: store.config().unwrap(),
    };
    let machine = Machine {
        name: "cam5".into(),
        addresses: vec!["192.0.2.5".into()],
    };
    Service::new(store, machine, "run-1".into(), wanted)
}

struct Answer {
    code: StatusCode,
    etag: Option<String>,
    body: Value,
}

async fn call(
    service: &Arc<Service>,
    method: &str,
    path: &str,
    etag: Option<&str>,
    body: &str,
) -> Answer {
    let app = router(service.clone()).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 9))));
    let mut request = Request::builder().method(method).uri(path);
    if let Some(etag) = etag {
        request = request.header("if-match", etag);
    }
    let response = app
        .oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let code = response.status();
    let etag = response
        .headers()
        .get("etag")
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    Answer {
        code,
        etag,
        body: serde_json::from_slice(&bytes).unwrap(),
    }
}

#[tokio::test]
async fn the_status_follows_the_contract() {
    let dir = Dir::new("status");
    let service = service(&dir);
    let status = call(&service, "GET", "/api/status", None, "").await.body;
    assert_eq!(
        status,
        json!({
            "app": "autofocus",
            "version": env!("CARGO_PKG_VERSION"),
            "run_id": "run-1",
            "health": "ok",
            "problems": [],
            "contract": 2,
            "machine": {"name": "cam5", "addresses": ["192.0.2.5"]},
            "state": "off",
            "switchable": true,
            "hint": null,
            "autofocus": {"activity": "off", "focus": null, "sharpness": null, "quality": null, "turned": false, "unknown": false, "moves": 0, "problem": null},
            "load": {"minute": 0.0, "average": 0.0, "highest": 0.0, "looks": 0, "look_ms": null},
            "on_air": null,
            "links": [{"id": "vswitcher", "to": "strih", "kind": "tally", "direction": "up",
                "state": "off", "health": "ok", "problems": []},
                {"id": "companion", "to": "companion.lan", "kind": "scene", "direction": "up",
                "state": "off", "health": "ok", "problems": []},
                {"id": "fohmixer", "to": "fohmixer", "kind": "microphones", "direction": "up",
                "state": "off", "health": "ok", "problems": []}],
            "hall": {"scene": null, "microphones": null},
        })
    );
}

#[tokio::test]
async fn a_problem_makes_the_service_bad_only_while_it_is_on() {
    let dir = Dir::new("problem");
    let service = service(&dir);
    service.publish(Report {
        activity: Activity::Waiting,
        focus: None,
        problem: Some("camera gone".into()),
        ..Report::default()
    });
    let off = call(&service, "GET", "/api/status", None, "").await.body;
    assert_eq!(
        (&off["health"], &off["problems"]),
        (&json!("ok"), &json!([]))
    );
    let on = call(&service, "PUT", "/api/state", None, r#"{"state":"on"}"#).await;
    assert_eq!(on.code, StatusCode::ACCEPTED);
    assert_eq!(on.body["state"], "on");
    assert_eq!(on.body["health"], "bad");
    assert_eq!(on.body["problems"], json!(["camera gone"]));
}

/// Sixth review: the held person was never learnt, and nobody could see it. Nothing is wrong then.
#[tokio::test]
async fn who_is_not_known_by_the_face_is_a_hint_and_no_problem() {
    let dir = Dir::new("hint");
    let service = service(&dir);
    service.publish(Report {
        activity: Activity::Holding,
        unknown: true,
        ..Report::default()
    });
    let off = call(&service, "GET", "/api/status", None, "").await.body;
    assert_eq!(off["hint"], Value::Null);
    let on = call(&service, "PUT", "/api/state", None, r#"{"state":"on"}"#).await;
    let hint = on.body["hint"].as_str().unwrap();
    assert!(hint.contains("not known by the face"), "{hint}");
    assert_eq!(on.body["autofocus"]["unknown"], true);
    assert_eq!(
        (&on.body["health"], &on.body["problems"]),
        (&json!("ok"), &json!([]))
    );
}

#[tokio::test]
async fn the_switch_reaches_the_engine_and_survives_a_restart() {
    let dir = Dir::new("switch");
    let first = service(&dir);
    let mut wanted = first.wanted();
    call(&first, "PUT", "/api/state", None, r#"{"state":"on"}"#).await;
    assert!(wanted.has_changed().unwrap());
    assert_eq!(wanted.borrow_and_update().state, PowerState::On);
    assert_eq!(service(&dir).wanted().borrow().state, PowerState::On);

    let bad = call(&first, "PUT", "/api/state", None, r#"{"state":"maybe"}"#).await;
    assert_eq!(bad.code, StatusCode::BAD_REQUEST);
    assert!(bad.body["error"].as_str().unwrap().starts_with("state"));
    assert_eq!(wanted.borrow().state, PowerState::On);
}

#[tokio::test]
async fn settings_change_only_against_the_version_that_was_read() {
    let dir = Dir::new("config");
    let first = service(&dir);
    let read = call(&first, "GET", "/api/config", None, "").await;
    let mut config = read.body.clone();
    config["area"]["x"] = json!(100);
    let text = config.to_string();

    for etag in [None, Some("\"old\"")] {
        let refused = call(&first, "PUT", "/api/config", etag, &text).await;
        assert_eq!(refused.code, StatusCode::PRECONDITION_FAILED);
    }
    assert_eq!(first.wanted().borrow().config, Config::default());

    let applied = call(&first, "PUT", "/api/config", read.etag.as_deref(), &text).await;
    assert_eq!((applied.code, &applied.body), (StatusCode::OK, &config));
    assert_ne!(applied.etag, read.etag);
    assert_eq!(service(&dir).wanted().borrow().config.area.x, 100);

    let again = call(&first, "PUT", "/api/config", read.etag.as_deref(), &text).await;
    assert_eq!(again.code, StatusCode::PRECONDITION_FAILED);
}

#[tokio::test]
async fn wrong_settings_are_refused_with_the_field() {
    let dir = Dir::new("wrong");
    let service = service(&dir);
    let read = call(&service, "GET", "/api/config", None, "").await;
    for (body, want) in [
        (r#"{"probe": 5}"#, "probe"),
        (r#"{"zoom": 5}"#, "config unknown field `zoom`"),
        ("nonsense", "config"),
    ] {
        let refused = call(&service, "PUT", "/api/config", read.etag.as_deref(), body).await;
        assert_eq!(refused.code, StatusCode::BAD_REQUEST, "{body}");
        let error = refused.body["error"].as_str().unwrap().to_owned();
        assert!(error.starts_with(want), "{body}: {error}");
    }
}

#[tokio::test]
async fn only_off_is_applied_when_it_cannot_be_saved() {
    let dir = Dir::new("unsaved");
    let service = Service::new(
        Store::new(dir.0.join("missing")),
        Machine {
            name: "cam5".into(),
            addresses: vec![],
        },
        "run-1".into(),
        Wanted {
            state: PowerState::Off,
            config: Config::default(),
        },
    );
    let answer = call(&service, "PUT", "/api/state", None, r#"{"state":"on"}"#).await;
    assert_eq!(answer.code, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(service.wanted().borrow().state, PowerState::Off);

    // But off always works, and the status tells that it will not last.
    service.want(Wanted {
        state: PowerState::On,
        config: Config::default(),
    });
    let answer = call(&service, "PUT", "/api/state", None, r#"{"state":"off"}"#).await;
    assert_eq!(answer.code, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(service.wanted().borrow().state, PowerState::Off);
    let status = call(&service, "GET", "/api/status", None, "").await.body;
    assert_eq!(
        (&status["state"], &status["health"]),
        (&json!("off"), &json!("warn"))
    );
    assert!(
        status["problems"][0]
            .as_str()
            .unwrap()
            .contains("cannot save")
    );
}

#[tokio::test]
async fn the_schema_names_every_setting() {
    let dir = Dir::new("schema");
    let schema = call(&service(&dir), "GET", "/api/schema", None, "")
        .await
        .body;
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let config = json!(Config::default());
    assert_eq!(keys(&schema["properties"]), keys(&config));
    assert_eq!(
        keys(&schema["properties"]["area"]["properties"]),
        keys(&config["area"])
    );
}

#[test]
fn a_recognised_lens_is_saved_and_changes_nothing_else() {
    use af_api::config::Lens::{Canon16To35, Canon24To105, Canon70To200};
    let dir = Dir::new("lens");
    let before = Config {
        lens: Canon24To105,
        picture_delay_ms: 120,
        ..Config::default()
    };
    Store::new(&dir.0).save_config(&before).unwrap();
    let first = service(&dir);
    // Judged by a setting that somebody has changed meanwhile, it says nothing.
    first.set_lens(Canon70To200, Canon16To35);
    assert_eq!(first.wanted().borrow().config, before);
    first.set_lens(Canon24To105, Canon16To35);
    let after = Config {
        lens: Canon16To35,
        ..before
    };
    assert_eq!(first.wanted().borrow().config, after);
    assert_eq!(service(&dir).wanted().borrow().config, after, "restarted");
}

#[test]
fn damaged_files_are_errors_and_not_defaults() {
    let dir = Dir::new("damaged");
    let store = Store::new(&dir.0);
    std::fs::write(dir.0.join("config.json"), r#"{"probe": 9}"#).unwrap();
    std::fs::write(dir.0.join("state.json"), "on").unwrap();
    assert!(store.config().unwrap_err().contains("probe"));
    assert!(store.state().unwrap_err().contains("state.json"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_client_speaks_the_agreed_route() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    let route = get(|| async { r#"{"normalised":0.865,"cameraMs":4}"# }).put(
        move |body: String| async move {
            let value: Value = serde_json::from_str(&body).unwrap();
            let refused = value["normalised"] == 0.0;
            log.lock().unwrap().push(value);
            if refused {
                (StatusCode::SERVICE_UNAVAILABLE, "no camera")
            } else {
                (StatusCode::OK, r#"{"superseded":false}"#)
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let answers = [
        r#"{"displays":{"LCD":true,"HDMI":false},"unread":[]}"#,
        r#"{"displays":{"HDMI":false},"unread":["LCD"],"focalLength":null,"offSpeed":null}"#,
        r#"{"displays":{"LCD":false,"HDMI":false},"unread":[],"focalLength":162,"offSpeed":true}"#,
        r#"{"displays":{},"unread":["*"],"focalLength":24,"offSpeed":false}"#,
    ];
    let asked = Arc::new(Mutex::new(0));
    let assist = get(move || async move {
        let mut n = asked.lock().unwrap();
        *n += 1;
        answers[*n - 1]
    });
    let app = Router::new()
        .route("/api/focus", route)
        .route("/api/focus-assist", assist);
    tokio::spawn(async move { axum::serve(listener, app).await });

    tokio::task::spawn_blocking(move || {
        let relay = Relay::new(&format!("http://{address}/"));
        assert_eq!(relay.position(), Ok(0.865));
        assert_eq!(relay.move_to(0.87), Ok(()));
        // The camera loses a command that comes sooner than 45 ms after another one.
        let before = std::time::Instant::now();
        assert!(relay.move_to(0.0).unwrap_err().contains("503"));
        assert!(before.elapsed().as_millis() >= 55);
        let assist = |peaking, focal_length, off_speed| {
            Ok(Assist {
                peaking,
                no_displays: false,
                focal_length,
                off_speed,
            })
        };
        let problem = |assist: Result<Assist, String>| assist.unwrap().problem();
        assert_eq!(relay.assist(), assist(Some(true), None, None));
        let unread = relay.assist();
        assert_eq!(unread, assist(None, None, None));
        assert_eq!(problem(unread), Some("the camera button cannot be read"));
        assert_eq!(relay.assist(), assist(Some(false), Some(162.0), Some(true)));
        // A Pocket 6K tells nothing about its displays (#11). That is no fault, and never "off".
        let pocket_6k = relay.assist().unwrap();
        assert_eq!(
            (pocket_6k.peaking, pocket_6k.focal_length),
            (None, Some(24.0))
        );
        assert!(pocket_6k.no_displays);
        assert_eq!(
            (pocket_6k.off_speed, pocket_6k.problem()),
            (Some(false), None)
        );
        let nobody = Relay::new("http://127.0.0.1:1");
        assert!(nobody.position().is_err());
    })
    .await
    .unwrap();
    assert_eq!(
        *sent.lock().unwrap(),
        [json!({"normalised": 0.87}), json!({"normalised": 0.0})]
    );
}

#[tokio::test]
async fn the_faces_are_shown_only_while_it_is_on() {
    let dir = Dir::new("faces");
    let service = service(&dir);
    let face = |x, y| Face {
        x,
        y,
        width: 180.0,
        height: 220.0,
    };
    // The second one is cut by the edge of the picture.
    let found = [face(902.0, 350.0), face(1900.0, 100.0)];
    let picture = json!({"width": 1920, "height": 1080});
    let taken = frame_tap::monotonic_ns() / 1_000_000 - 100;
    service.faces().found(taken, &found, Some(1), None);
    let nothing = json!({"activity": "off", "faces": [], "locked": null, "picture": picture});
    assert_eq!(
        call(&service, "GET", "/api/faces", None, "").await.body,
        nothing
    );
    assert!(!service.faces_watched(), "vcapture asks all the time");

    // Somebody needs them also while it is off (shading, #17).
    let mut always = call(&service, "GET", "/api/faces?always=true", None, "")
        .await
        .body;
    assert!(service.faces_watched() && !service.watched());
    let age = always["ageMs"].take().as_u64().unwrap();
    assert!((100..600).contains(&age), "{age}");
    let squares = json!([
        {"x": 812, "y": 240, "width": 180, "height": 220},
        {"x": 1810, "y": 0, "width": 110, "height": 210},
    ]);
    assert_eq!(
        always,
        json!({"activity": "off", "faces": squares, "locked": 1, "picture": picture, "ageMs": null})
    );

    service.switch(PowerState::On, "test").unwrap();
    service.publish(Report {
        activity: Activity::NoFace,
        ..Report::default()
    });
    // Saving the switch may take longer than faces are shown.
    let taken = frame_tap::monotonic_ns() / 1_000_000 - 100;
    service.faces().found(taken, &found, Some(1), None);
    let mut on = call(&service, "GET", "/api/faces", None, "").await.body;
    assert!(on["ageMs"].take().is_u64());
    assert_eq!(
        on,
        json!({"activity": "noface", "faces": squares, "locked": 1, "picture": picture, "ageMs": null})
    );
    tokio::time::sleep(std::time::Duration::from_millis(650)).await;
    let old = call(&service, "GET", "/api/faces", None, "").await.body;
    assert_eq!((&old["faces"], &old["locked"]), (&json!([]), &json!(null)));
    assert_eq!(old.get("ageMs"), None, "nobody has looked");
}

#[tokio::test]
async fn the_panels_are_sent_again_only_when_they_look_different() {
    let dir = Dir::new("panels");
    let service = service(&dir);
    let ask = async |etag: Option<&str>| {
        let mut request = Request::builder().uri("/api/panels");
        if let Some(etag) = etag {
            request = request.header("if-none-match", etag);
        }
        let request = request.body(Body::empty()).unwrap();
        let answer = router(service.clone()).oneshot(request).await.unwrap();
        let (head, body) = answer.into_parts();
        let header = |name| {
            head.headers
                .get(name)
                .map(|v| v.to_str().unwrap().to_owned())
        };
        let size = [
            "x-panel-width",
            "x-panel-height",
            "x-panel-count",
            "x-panel-format",
        ]
        .map(header);
        let body = to_bytes(body, 1 << 22).await.unwrap();
        (head.status, header("etag").unwrap(), size, body)
    };
    let (code, etag, size, off) = ask(None).await;
    assert_eq!((code, off.len()), (StatusCode::OK, 240 * 810 * 4 * 2));
    assert_eq!(size.map(Option::unwrap), ["240", "810", "2", "BGRA"]);
    let (code, same, _, nothing) = ask(Some(&etag)).await;
    assert_eq!(
        (code, &same, nothing.len()),
        (StatusCode::NOT_MODIFIED, &etag, 0)
    );

    service.switch(PowerState::On, "test").unwrap();
    let report = |quality| Report {
        activity: Activity::Holding,
        focus: Some(0.893),
        quality: Some(quality),
        ..Report::default()
    };
    service.publish(report(0.9));
    let (code, sharp, _, on) = ask(Some(&etag)).await;
    assert_eq!(code, StatusCode::OK);
    assert_ne!(on, off);
    // Less than a percent is not worth new pixels.
    service.publish(report(0.902));
    assert_eq!(ask(Some(&sharp)).await.0, StatusCode::NOT_MODIFIED);
    service.publish(report(0.6));
    let (code, soft, _, _) = ask(Some(&sharp)).await;
    assert_eq!(code, StatusCode::OK);
    // The engine has said nothing for a while: the pictures have stopped.
    tokio::time::sleep(std::time::Duration::from_millis(850)).await;
    assert_eq!(ask(Some(&soft)).await.0, StatusCode::OK);
}

/// A camera with these buttons: peaking (`None`: it hides its displays) and HFR.
fn camera(peaking: Option<bool>, hfr: bool) -> Option<Assist> {
    Some(Assist {
        peaking,
        no_displays: peaking.is_none(),
        focal_length: Some(24.0),
        off_speed: Some(hfr),
    })
}

#[test]
fn without_displays_hfr_switches_and_off_and_on_again_is_the_next_person() {
    // Owner, 23.12.2026, for the Pocket 6K of cam3 (#11).
    let dir = Dir::new("hfr");
    let service = service(&dir);
    let mut buttons = Buttons::default();
    let start = std::time::Instant::now();
    let mut read = |hfr, ms| {
        let now = start + std::time::Duration::from_millis(ms);
        buttons.read(&service, camera(None, hfr).as_ref(), now);
        (service.is_on(), service.faces().pressed())
    };
    assert_eq!(read(false, 0), (false, 0), "only a change counts");
    assert_eq!(read(false, 200), (false, 0));
    assert_eq!(read(true, 5000), (true, 0));
    assert_eq!(read(true, 5200), (true, 0));
    // Off for a while, then on: the same as at first.
    assert_eq!(read(false, 9000), (false, 0));
    assert!(service.faces_watched(), "it must still know who it was");
    assert_eq!(read(true, 11_500), (true, 0));
    // Twice at once.
    assert_eq!(read(false, 20_000), (false, 0));
    assert_eq!(read(true, 20_600), (true, 1));
    assert_eq!(read(true, 20_800), (true, 0));
    // Switched off on the page meanwhile: HFR off leaves it off, and on switches it on. Nobody was
    // followed, so there is no next person.
    service.switch(PowerState::Off, "test").unwrap();
    assert_eq!(read(true, 24_000), (false, 0), "only going on switches on");
    assert_eq!(read(false, 25_000), (false, 0));
    assert_eq!(read(true, 25_600), (true, 0));
    // On and off at once is off, and on again later is no next person.
    assert_eq!(read(false, 53_000), (false, 0));
    assert_eq!(read(true, 56_000), (true, 0));
    assert_eq!(read(false, 56_500), (false, 0));
    assert_eq!(read(true, 58_600), (true, 0));
    // A reading that failed between them changes nothing.
    assert_eq!(read(false, 62_000), (false, 0));
    buttons.read(&service, None, start);
    let now = start + std::time::Duration::from_millis(62_800);
    buttons.read(&service, camera(None, true).as_ref(), now);
    assert_eq!((service.is_on(), service.faces().pressed()), (true, 1));
}

#[test]
fn without_displays_hfr_off_is_autofocus_off() {
    // Owner, 30.12.2026: when HFR is off on the camera, autofocus is off (#5).
    let dir = Dir::new("hfr-off");
    let service = service(&dir);
    service.switch(PowerState::On, "test").unwrap();
    let mut buttons = Buttons::default();
    let start = std::time::Instant::now();
    let mut read = |camera: Option<Assist>, ms| {
        let now = start + std::time::Duration::from_millis(ms);
        buttons.read(&service, camera.as_ref(), now);
        (service.is_on(), service.faces().pressed())
    };
    let hfr = |on| camera(None, on);
    let missing = || {
        camera(None, false).map(|camera| Assist {
            off_speed: None,
            ..camera
        })
    };
    assert_eq!(read(None, 0), (true, 0), "a failed reading is not off");
    assert_eq!(read(missing(), 200), (true, 0), "nor is a missing one");
    assert_eq!(read(hfr(false), 400), (false, 0), "the first after a start");

    // Every switch is saved and logged once, not at every reading.
    let saved = dir.0.join("state.json");
    std::fs::remove_file(&saved).unwrap();
    assert_eq!(read(hfr(false), 600), (false, 0));
    assert!(!saved.exists(), "it was switched off again");

    // The page cannot keep it on, and what it switched is no press.
    service.switch(PowerState::On, "test").unwrap();
    assert_eq!(read(None, 5000), (true, 0));
    assert_eq!(read(missing(), 5200), (true, 0));
    assert_eq!(read(hfr(false), 5400), (false, 0));
    assert_eq!(read(hfr(true), 6000), (true, 0));
    std::fs::remove_file(&saved).unwrap();
    assert_eq!(read(hfr(true), 6200), (true, 0));
    assert!(!saved.exists(), "it was switched on again");
}

#[test]
fn hfr_switched_off_in_a_break_of_the_relay_switches_off_when_it_is_back() {
    let dir = Dir::new("break");
    let service = service(&dir);
    let mut buttons = Buttons::default();
    let start = std::time::Instant::now();
    let mut read = |hfr: Option<bool>, ms| {
        let now = start + std::time::Duration::from_millis(ms);
        let camera = hfr.and_then(|hfr| camera(None, hfr));
        buttons.read(&service, camera.as_ref(), now);
        (service.is_on(), service.faces().pressed())
    };
    read(Some(false), 0);
    assert_eq!(read(Some(true), 200), (true, 0));
    for ms in [400, 5000, 30_000] {
        assert_eq!(read(None, ms), (true, 0));
    }
    assert_eq!(read(Some(false), 30_200), (false, 0));
    // Nobody knows when it was pressed, so this is not twice at once.
    assert_eq!(read(Some(true), 30_800), (true, 0));
    // In a short break it is.
    read(None, 40_000);
    assert_eq!(read(Some(false), 40_800), (false, 0));
    assert_eq!(read(Some(true), 41_400), (true, 1));
    // Switched on in a long break.
    assert_eq!(read(Some(false), 50_000), (false, 0));
    read(None, 50_200);
    read(None, 60_000);
    assert_eq!(read(Some(true), 60_200), (true, 0));
}

#[tokio::test]
async fn a_camera_that_begins_to_hide_its_displays_switches_nothing() {
    let dir = Dir::new("hides");
    let service = service(&dir);
    let found = [400.0, 1200.0].map(|x| Face {
        x,
        y: 300.0,
        width: 180.0,
        height: 220.0,
    });
    let mut buttons = Buttons::default();
    let now = std::time::Instant::now();
    buttons.read(&service, camera(Some(true), true).as_ref(), now);
    buttons.read(&service, camera(None, true).as_ref(), now);
    assert!(!service.is_on(), "nobody pressed anything");

    // The panel tells how to go on to the next person.
    service.switch(PowerState::On, "test").unwrap();
    let mut looks = Vec::new();
    for peaking in [None, Some(false), None] {
        buttons.read(&service, camera(peaking, true).as_ref(), now);
        service.faces().found(0, &found, Some(0), None);
        service.publish(Report {
            activity: Activity::Holding,
            ..Report::default()
        });
        let request = Request::builder().uri("/api/panels");
        let request = request.body(Body::empty()).unwrap();
        let answer = router(service.clone()).oneshot(request).await.unwrap();
        looks.push(answer.headers().get("etag").unwrap().clone());
    }
    assert_ne!(looks[0], looks[1]);
    assert_eq!(looks[0], looks[2]);
}

#[test]
fn with_displays_the_peaking_switches_and_hfr_is_the_next_person() {
    let dir = Dir::new("peaking");
    let service = service(&dir);
    let mut buttons = Buttons::default();
    let start = std::time::Instant::now();
    let mut read = |peaking, hfr, ms| {
        let now = start + std::time::Duration::from_millis(ms);
        buttons.read(&service, camera(Some(peaking), hfr).as_ref(), now);
        (service.is_on(), service.faces().pressed())
    };
    assert_eq!(read(true, false, 0), (false, 0));
    assert_eq!(read(true, true, 500), (false, 0), "off, nobody is picked");
    assert_eq!(read(false, true, 1000), (true, 0));
    assert_eq!(read(false, false, 1500), (true, 1));
    assert_eq!(read(true, false, 2000), (false, 0));
    assert_eq!(read(false, false, 2500), (true, 0));
}

#[tokio::test]
async fn the_recording_goes_on_where_the_reader_was() {
    let dir = Dir::new("recording");
    let service = service(&dir);
    let empty = call(&service, "GET", "/api/recording", None, "").await;
    assert_eq!(empty.code, StatusCode::OK);
    assert_eq!(empty.body["runId"], "run-1");
    assert_eq!(empty.body["readBack"], "lens");
    assert_eq!(
        (&empty.body["next"], &empty.body["more"]),
        (&json!(0), &json!(false))
    );
    assert!(empty.body["clock"]["unixMs"].as_u64().unwrap() > 1_700_000_000_000);

    let mut writer = Writer::new(service.recorder().clone());
    writer.switched(5, true);
    writer.switched(9, false);
    let all = call(&service, "GET", "/api/recording?since=0", None, "").await;
    assert_eq!(
        all.body["events"],
        json!([{"n": 0, "ms": 5, "what": "on"}, {"n": 1, "ms": 9, "what": "off"}])
    );
    let rest = call(&service, "GET", "/api/recording?since=1", None, "").await;
    assert_eq!(
        rest.body["events"],
        json!([{"n": 1, "ms": 9, "what": "off"}])
    );
    let wrong = Request::builder().uri("/api/recording?since=x");
    let wrong = wrong.body(Body::empty()).unwrap();
    let wrong = router(service).oneshot(wrong).await.unwrap();
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
}
