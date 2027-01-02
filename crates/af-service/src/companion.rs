//! The scene of the service, read from Companion: its scene buttons set the variable `scena`
//! (issue #32). A second press of the same button is not seen.

use crate::api::Service;
use crate::web::Connection;
use hyper::StatusCode;
use std::convert::Infallible;
use std::time::Duration;
use tokio::time::{Instant, sleep};

const PATH: &str = "/api/custom-variable/scena/value";
const EVERY: Duration = Duration::from_millis(500);
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// A name is one word. More of it is not logged or shown.
const NAME: usize = 60;

/// Follow Companion at `base`, for as long as the service runs.
pub async fn follow(service: &Service, base: &str) -> Infallible {
    let to = base.parse::<hyper::Uri>().ok();
    let to = to.and_then(|base| base.host().map(str::to_owned));
    service.change_hall(|hall| hall.companion.to = to);
    // The scene that was known last, and since when. A short break is no change.
    let mut last = None;
    loop {
        let why = match listen(service, base, &mut last).await {
            Ok(never) => match never {},
            Err(why) => why,
        };
        service.change_hall(|hall| {
            hall.scene = None;
            hall.companion.lost("Companion", why);
        });
        sleep(RETRY_AFTER).await;
    }
}

async fn listen(
    service: &Service,
    base: &str,
    last: &mut Option<(String, Instant)>,
) -> Result<Infallible, String> {
    let mut companion = Connection::open(base).await?;
    loop {
        let (status, scene) = companion.text(PATH).await?;
        match status {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => return Err("it has no variable scena".into()),
            status => return Err(format!("it answers {status}")),
        }
        let scene: String = scene.trim().chars().take(NAME).collect();
        if last.as_ref().is_none_or(|(before, _)| *before != scene) {
            let stood = last.as_ref().map(|(_, since)| since.elapsed().as_secs());
            let before = last.as_ref().map(|(before, _)| before);
            tracing::info!(?scene, ?before, stood_s = stood, "the scene has changed");
            if before.is_some() {
                service.change_hall(|hall| hall.scene_began = Some(Instant::now()));
            }
            *last = Some((scene.clone(), Instant::now()));
        }
        service.change_hall(|hall| {
            hall.companion.found("Companion");
            hall.scene = Some(scene);
        });
        sleep(EVERY).await;
    }
}
