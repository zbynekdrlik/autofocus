//! Writes the cameraman's panels of some states as raw BGRA files, to look at them:
//! `cargo run -p af-service --example panels -- <directory>`

use af_api::Activity;
use af_service::panels::{View, draw};

fn main() -> std::io::Result<()> {
    let directory = std::env::args().nth(1).expect("a directory for the files");
    let view = |activity, faces, locked, sharpness| View {
        activity,
        faces,
        locked,
        turned: false,
        sharpness,
        focus: (activity != Activity::Off).then_some((893, 860, 920)),
        millimetres: Some(171),
        lens: af_api::config::Lens::Lumix100To300,
        hfr_switches: false,
    };
    for (name, view) in [
        ("sharp", view(Activity::Holding, 3, Some(2), Some(90))),
        ("searching", view(Activity::Searching, 1, Some(1), Some(60))),
        ("unknown", view(Activity::Holding, 1, Some(1), None)),
        (
            "back",
            View {
                turned: true,
                ..view(Activity::Holding, 0, None, Some(85))
            },
        ),
        (
            "hfr-switches",
            View {
                hfr_switches: true,
                ..view(Activity::Holding, 3, Some(2), Some(90))
            },
        ),
        ("noface", view(Activity::NoFace, 0, None, None)),
        ("waiting", view(Activity::Waiting, 0, None, None)),
        ("off", view(Activity::Off, 0, None, None)),
        ("off-unknown", view(Activity::Off, 1, Some(1), None)),
        ("off-sharp", view(Activity::Off, 1, Some(1), Some(95))),
    ] {
        std::fs::write(format!("{directory}/{name}.bgra"), draw(&view))?;
    }
    Ok(())
}
