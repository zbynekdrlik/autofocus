use af_replay::clip::{Clip, Limits};
use af_replay::judge::{Plays, judge};
use af_replay::pictures::{Reader, Recording};
use af_replay::{numbers, pictures, trace};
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
    /// Play one clip in every way.
    One {
        name: String,
        /// Tell every moment too.
        #[arg(long)]
        moments: bool,
        /// Only in this way.
        #[arg(long)]
        play: Option<usize>,
        #[command(flatten)]
        recording: Original,
    },
    /// Take the numbers out of a clip, for the tests without pictures.
    Numbers { name: String },
    /// Turn answers of `GET /api/recording` into a trace for the simulated lens, on the output.
    Trace {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

fn print_trace(files: &[PathBuf]) -> Result<bool, String> {
    let read = |file: &PathBuf| {
        std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))
    };
    let answers = files.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    for step in trace::from_recording(&answers)? {
        println!("{step}");
    }
    Ok(true)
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

fn row(name: &str, plays: &Plays, l: &Limits) -> String {
    let (r, most) = (plays.reached(), plays.most());
    format!(
        "{name:22} on others at most {:4.1} s ({:4.1}), mean {:4.1} ({:4.1}), in one piece {:3.1} ({:3.1}) | \
         held {:5.1} % (at least {:5.1}), {:.1} ({:.1}) to {most:.1}",
        r.others,
        l.others,
        r.mean,
        l.mean,
        r.longest,
        l.longest,
        r.right,
        l.right,
        r.least,
        l.least
    )
}

fn one(
    name: &str,
    moments: bool,
    play: Option<usize>,
    recording: Original,
) -> Result<bool, String> {
    let clip = Clip::load(name)?;
    let mut plays = Plays::default();
    for (i, way) in pictures::PLAYS.into_iter().enumerate() {
        if play.is_some_and(|only| only != i) {
            continue;
        }
        let reader = match (&recording.recording, recording.from, recording.seconds) {
            (Some(file), Some(from), Some(seconds)) => Reader::recording(&Recording {
                file: file.clone(),
                from,
                seconds,
            })?,
            _ => Reader::clip(name)?,
        };
        let played = pictures::play(&clip, reader, way)?;
        if moments {
            for state in &played.states {
                println!("{:.2} {:.0?}", state.at, state.head);
            }
        }
        let o = judge(&clip, &played.states);
        println!(
            "{name:22} play {i}: on others {:.1} s, in one piece {:.1}, held {:.1} %, {} looks, {:.1} % of a core, at {:?}",
            o.others, o.longest, o.right, played.looks, played.share, o.wrong
        );
        plays.0.push(o);
    }
    println!("{}", row(name, &plays, &clip.pictures));
    let faults = plays.faults(&clip.pictures);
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
            play,
            recording,
        } => one(&name, moments, play, recording),
        What::Numbers { name } => Clip::load(&name)
            .and_then(|clip| numbers::take(&clip, Reader::clip(&name)?))
            .map(|()| true),
        What::Trace { files } => print_trace(&files),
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
