//! The autofocus page: the switch, what autofocus is doing, and the area that has to be sharp.

mod area;

use af_api::config::{Area, Config, HEIGHT, WIDTH};
use af_api::{Activity, Report};
use futures::StreamExt;
use gloo_net::http::{Request, Response};
use gloo_net::websocket::{Message, futures::WebSocket};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, PointerEvent};

/// The part of the service's status the page shows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Status {
    version: String,
    state: String,
    machine: Machine,
    problems: Vec<String>,
    autofocus: Report,
    /// `None` while nobody tells it.
    #[serde(default)]
    on_air: Option<String>,
    #[serde(default)]
    hall: Hall,
}

/// What goes on in the hall. `None` is not known.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
struct Hall {
    scene: Option<String>,
    microphones: Option<Microphones>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Microphones {
    open: Vec<String>,
    speaking: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Machine {
    name: String,
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}

/// Follow the status over the websocket, for as long as the page is open.
async fn follow(status: RwSignal<Option<Status>>) {
    let location = web_sys::window().expect("a window").location();
    let scheme = match location.protocol().as_deref() {
        Ok("https:") => "wss",
        _ => "ws",
    };
    let url = format!("{scheme}://{}/api/ws", location.host().unwrap_or_default());
    loop {
        if let Ok(mut socket) = WebSocket::open(&url) {
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                if let Ok(new) = serde_json::from_str(&text) {
                    status.set(Some(new));
                }
            }
        }
        status.set(None);
        gloo_timers::future::TimeoutFuture::new(1000).await;
    }
}

/// The service's own words for a refused request.
async fn refusal(response: Response) -> String {
    #[derive(Deserialize)]
    struct Refusal {
        error: String,
    }
    match response.json::<Refusal>().await {
        Ok(r) => r.error,
        Err(_) => format!("HTTP {}", response.status()),
    }
}

async fn read_config() -> Result<(Config, Option<String>), String> {
    let response = Request::get("/api/config")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(refusal(response).await);
    }
    let etag = response.headers().get("etag");
    let config = response.json().await.map_err(|e| e.to_string())?;
    Ok((config, etag))
}

async fn write_config(config: Config, etag: Option<String>) -> Result<(), String> {
    let response = Request::put("/api/config")
        .header("if-match", &etag.unwrap_or_default())
        .json(&config)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.ok() {
        Ok(())
    } else {
        Err(refusal(response).await)
    }
}

async fn write_state(on: bool) -> Result<(), String> {
    let response = Request::put("/api/state")
        .body(format!(
            r#"{{"state":"{}"}}"#,
            if on { "on" } else { "off" }
        ))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.ok() {
        Ok(())
    } else {
        Err(refusal(response).await)
    }
}

fn describe(status: Option<&Status>) -> (&'static str, &'static str) {
    match status.map(|s| s.autofocus.activity) {
        None => ("lost", "Služba neodpovedá"),
        Some(Activity::Off) => ("off", "Vypnuté, objektív sa nehýbe"),
        Some(Activity::Waiting) => ("waiting", "Čaká na kameru alebo obraz"),
        Some(Activity::NoFace) => ("waiting", "Nevidí tvár, objektív stojí"),
        Some(Activity::Holding) => ("holding", "Ostré, objektív stojí"),
        Some(Activity::Searching) => ("searching", "Doostruje"),
    }
}

fn seen_by(on_air: Option<&str>) -> &'static str {
    match on_air {
        Some("program") => "Kamera je vo vysielaní",
        Some("preview") => "Kamera je v náhľade",
        Some(_) => "Kamera nie je vo vysielaní",
        None => "Nevie, či je kamera vo vysielaní",
    }
}

/// Only what is known. `None` when that is nothing, as where there is no Companion.
fn goes_on(hall: &Hall) -> Option<String> {
    let scene = hall.scene.as_ref().map(|scene| match scene.as_str() {
        "" => "Bez scény".to_owned(),
        scene => format!("Scéna {scene}"),
    });
    let microphones = hall.microphones.as_ref().map(|m| match m.open.len() {
        0 => "mikrofóny sú zatvorené".to_owned(),
        open => format!(
            "otvorené mikrofóny: {open}, hovorí sa do: {}",
            m.speaking.len()
        ),
    });
    let known: Vec<String> = scene.into_iter().chain(microphones).collect();
    (!known.is_empty()).then(|| known.join(" · "))
}

#[component]
fn App() -> impl IntoView {
    let status = RwSignal::new(None::<Status>);
    let message = RwSignal::new(String::new());
    let switching = RwSignal::new(false);
    spawn_local(follow(status));

    let on = move || status.with(|s| s.as_ref().is_some_and(|s| s.state == "on"));
    let problem = move || {
        status.with(|s| {
            s.as_ref()
                .map(|s| s.problems.join(". "))
                .filter(|p| !p.is_empty())
        })
    };
    let unknown = move || {
        status.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.state == "on" && s.autofocus.unknown)
        })
    };
    let hall = move || status.with(|s| s.as_ref().and_then(|s| goes_on(&s.hall)));
    let toggle = move |_| {
        let want = !on();
        switching.set(true);
        spawn_local(async move {
            message.set(match write_state(want).await {
                Ok(()) => String::new(),
                Err(e) => format!("Neprepnuté: {e}"),
            });
            switching.set(false);
        });
    };

    view! {
        <main>
            <header>
                <h1>
                    "Autofocus "
                    {move || status.with(|s| s.as_ref().map(|s| s.machine.name.clone()))}
                </h1>
                <span id="version">
                    {move || status.with(|s| s.as_ref().map(|s| format!("v{}", s.version)))}
                </span>
            </header>
            <button
                id="switch"
                role="switch"
                aria-checked=move || on().to_string()
                disabled=move || switching.get() || status.with(Option::is_none)
                on:click=toggle
            >
                {move || if on() { "Autofocus je zapnutý" } else { "Autofocus je vypnutý" }}
            </button>
            <p id="activity" class=move || status.with(|s| describe(s.as_ref()).0) aria-live="polite">
                {move || status.with(|s| describe(s.as_ref()).1)}
            </p>
            <Show when=move || status.with(Option::is_some)>
                <p id="on-air" class="soft">
                    {move || status.with(|s| seen_by(s.as_ref().and_then(|s| s.on_air.as_deref())))}
                </p>
            </Show>
            <Show when=move || hall().is_some()>
                <p id="hall" class="soft">{hall}</p>
            </Show>
            <Show when=unknown>
                <p id="unknown" role="status">
                    "Tohto človeka si ešte nepamätám. Keď je otočený ku kamere, vyber ho znova tlačidlom HFR."
                </p>
            </Show>
            <Show when=move || problem().is_some()>
                <p id="problem">{problem}</p>
            </Show>
            <AreaEditor message/>
            <p id="message" class="bad" role="status">{message}</p>
        </main>
    }
}

/// Moves and resizes the area. Every finished change is saved at once.
#[component]
fn AreaEditor(message: RwSignal<String>) -> impl IntoView {
    let config = RwSignal::new(None::<Config>);
    let etag = StoredValue::new(None::<String>);
    let saving = RwSignal::new(false);
    // Where the pointer took hold: its position and the area at that moment.
    let held = StoredValue::new(None::<(f64, f64, Area)>);

    let load = move || async move {
        match read_config().await {
            Ok((new, tag)) => {
                etag.set_value(tag);
                config.set(Some(new));
            }
            Err(e) => message.set(format!("Nastavenia sa nedajú načítať: {e}")),
        }
    };
    spawn_local(load());

    let save = move || {
        let Some(new) = config.get_untracked() else {
            return;
        };
        saving.set(true);
        spawn_local(async move {
            message.set(match write_config(new, etag.get_value()).await {
                Ok(()) => String::new(),
                Err(e) => format!("Neuložené: {e}"),
            });
            // Saved or refused, show what the service has now.
            load().await;
            saving.set(false);
        });
    };
    let change = move |new: Area| config.update(|c| c.iter_mut().for_each(|c| c.area = new));

    let down = move |e: PointerEvent| {
        let Some(c) = config.get_untracked() else {
            return;
        };
        if saving.get_untracked() {
            return;
        }
        if let Some(target) = e.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) {
            // Without it the drag ends when the pointer leaves the area.
            let _ = target.set_pointer_capture(e.pointer_id());
            held.set_value(Some((e.client_x().into(), e.client_y().into(), c.area)));
        }
    };
    let moved = move |e: PointerEvent| {
        let Some((x, y, start)) = held.get_value() else {
            return;
        };
        let picture = e
            .target()
            .and_then(|t| t.dyn_into::<HtmlElement>().ok())
            .and_then(|t| t.parent_element());
        if let Some(picture) = picture {
            let scale = WIDTH as f64 / picture.get_bounding_client_rect().width();
            change(area::shifted(
                start,
                (f64::from(e.client_x()) - x) * scale,
                (f64::from(e.client_y()) - y) * scale,
            ));
        }
    };
    let up = move |_: PointerEvent| {
        let start = held.get_value().map(|(_, _, area)| area);
        held.set_value(None);
        let now = config.with_untracked(|c| c.map(|c| c.area));
        if start.is_some() && start != now {
            save();
        }
    };
    let resize = move |factor: f64| {
        move |_| {
            if let Some(c) = config.get_untracked() {
                change(area::resized(c.area, factor));
                save();
            }
        }
    };
    let centre = move |_| {
        change(Config::default().area);
        save();
    };
    let percent = |part: usize, whole: usize| format!("{:.3}%", part as f64 * 100.0 / whole as f64);
    let style = move || {
        config.with(|c| {
            c.map(|c| {
                format!(
                    "left:{};top:{};width:{};height:{}",
                    percent(c.area.x, WIDTH),
                    percent(c.area.y, HEIGHT),
                    percent(c.area.width, WIDTH),
                    percent(c.area.height, HEIGHT)
                )
            })
        })
    };
    let busy = move || saving.get() || config.with(Option::is_none);

    view! {
        <section>
            <h2>"Oblasť, ktorá má byť ostrá"</h2>
            <span class="soft">"Autofocus sleduje tvár najbližšie k stredu rámika."</span>
            <div id="picture">
                <Show when=move || config.with(Option::is_some)>
                    <div
                        id="area"
                        style=style
                        on:pointerdown=down
                        on:pointermove=moved
                        on:pointerup=up
                        on:pointercancel=up
                    ></div>
                </Show>
            </div>
            <div class="sizes">
                <button id="smaller" disabled=busy on:click=resize(0.8)>"Zmenšiť"</button>
                <button id="bigger" disabled=busy on:click=resize(1.25)>"Zväčšiť"</button>
                <button id="centre" disabled=busy on:click=centre>"Do stredu"</button>
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_of_the_hall_says_only_what_is_known() {
        let hall = |scene: Option<&str>, microphones: Option<(usize, usize)>| {
            let some = |n| vec!["Hand1".to_owned(); n];
            goes_on(&Hall {
                scene: scene.map(str::to_owned),
                microphones: microphones.map(|(open, speaking)| Microphones {
                    open: some(open),
                    speaking: some(speaking),
                }),
            })
        };
        assert_eq!(hall(None, None), None);
        assert_eq!(hall(Some(""), None).unwrap(), "Bez scény");
        let all = "Scéna kazen · otvorené mikrofóny: 2, hovorí sa do: 1";
        assert_eq!(hall(Some("kazen"), Some((2, 1))).unwrap(), all);
        let shut = "Scéna chvaly · mikrofóny sú zatvorené";
        assert_eq!(hall(Some("chvaly"), Some((0, 0))).unwrap(), shut);
    }
}
