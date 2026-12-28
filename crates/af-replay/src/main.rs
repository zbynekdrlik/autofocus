use af_replay::clip::Clip;
use af_replay::judge::{Outcome, judge};
use af_replay::pictures::{Reader, Recording};
use af_replay::{numbers, pictures};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Plays recordings of real services through the eye and judges who was held.
#[derive(Parser)]
struct Options {
    #[command(subcommand)]
    what: What,
}

#[derive(Subcommand)]
enum What {
    /// Play the pictures of all clips, or of these, side by side.
    Run {
        names: Vec<String>,
        /// How many at a time.
        #[arg(long, default_value_t = 3)]
        jobs: usize,
    },
    /// Play one clip.
    One {
        name: String,
        /// Tell every moment too.
        #[arg(long)]
        moments: bool,
        #[command(flatten)]
        recording: Original,
    },
    /// Take the numbers out of a clip, for the tests without pictures.
    Numbers { name: String },
}

/// Instead of the clip the piece of the recording that it was cut from.
#[derive(Args)]
struct Original {
    #[arg(long, requires_all = ["from", "seconds"])]
    recording: Option<PathBuf>,
    #[arg(long)]
    from: Option<f64>,
    #[arg(long)]
    seconds: Option<f64>,
}

fn row(name: &str, o: &Outcome, l: &af_replay::clip::Limits) -> String {
    format!(
        "{name:22} judged {:4.0} s | on others {:4.1} s (at most {:4.1}), in one piece {:3.1} ({:3.1}) | \
         seen {:4.0} s, held {:5.1} % (at least {:5.1})",
        o.judged, o.others, l.others, o.longest, l.longest, o.seen, o.right, l.right
    )
}

fn one(name: &str, moments: bool, recording: Original) -> Result<bool, String> {
    let clip = Clip::load(name)?;
    let reader = match (recording.recording, recording.from, recording.seconds) {
        (Some(file), Some(from), Some(seconds)) => Reader::recording(&Recording {
            file,
            from,
            seconds,
        })?,
        _ => Reader::clip(name)?,
    };
    let states = pictures::play(&clip, reader)?;
    if moments {
        for state in &states {
            println!("{:.2} {:.0?}", state.at, state.head);
        }
    }
    let outcome = judge(&clip, &states);
    println!("{}", row(name, &outcome, &clip.pictures));
    if !outcome.wrong.is_empty() {
        println!("{:22} on others at {:?}", "", outcome.wrong);
    }
    let faults = outcome.faults(&clip.pictures);
    for fault in &faults {
        println!("{:22} FAILED: {fault}", "");
    }
    Ok(faults.is_empty())
}

/// Every clip has its own process: the recogniser is there only once in each.
fn run(names: Vec<String>, jobs: usize) -> Result<bool, String> {
    let names = if names.is_empty() {
        Clip::all()?
    } else {
        names
    };
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let played = Command::new(&program)
                        .args(["one", name])
                        .env("RAYON_NUM_THREADS", "2")
                        .output();
                    let ok = match played {
                        Ok(played) => {
                            print!("{}", String::from_utf8_lossy(&played.stdout));
                            eprint!("{}", String::from_utf8_lossy(&played.stderr));
                            played.status.success()
                        }
                        Err(e) => {
                            eprintln!("{name}: {e}");
                            false
                        }
                    };
                    if !ok && let Ok(mut failed) = failed.lock() {
                        failed.push(name.as_str());
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().map_err(|e| e.to_string())?;
    println!("{} clips, failed: {failed:?}", names.len());
    Ok(failed.is_empty())
}

fn main() -> ExitCode {
    let done = match Options::parse().what {
        What::Run { names, jobs } => run(names, jobs),
        What::One {
            name,
            moments,
            recording,
        } => one(&name, moments, recording),
        What::Numbers { name } => Clip::load(&name)
            .and_then(|clip| numbers::take(&clip, Reader::clip(&name)?))
            .map(|()| true),
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
