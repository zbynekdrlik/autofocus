//! Every clip as numbers, in every `cargo test`. The pictures are played by scripts/recordings.sh.

use af_replay::clip::{Clip, Limits};
use af_replay::numbers;

#[test]
fn everyone_is_held_as_well_as_before() {
    let mut faults = Vec::new();
    let names = Clip::all().unwrap();
    assert!(names.len() >= 13, "{names:?}");
    for name in names {
        let clip = Clip::load(&name).unwrap();
        let plays = numbers::play(&clip).unwrap();
        let (r, most) = (plays.reached(), plays.most());
        println!(
            "{name}: numbers {:.1} {:.1} {:.1} {:.1} {:.1}, held up to {most:.1} %",
            r.others, r.mean, r.longest, r.right, r.least
        );
        let new = plays.faults(&clip.numbers);
        faults.extend(new.into_iter().map(|f| format!("{name}: {f}")));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Review of pull request 44: with the permission of 1.9.0 whoever was in plain view, only turned or
/// covered, was left for somebody else.
#[test]
fn with_the_permission_to_choose_nobody_in_the_picture_is_left() {
    let mut faults = Vec::new();
    for name in Clip::all().unwrap() {
        let clip = Clip::load(&name).unwrap();
        let limits = match name.as_str() {
            // There the camera goes on to the next one.
            "song" | "worship-by-turns" => continue,
            // Hands and heads are in front of the preacher for up to 14 s.
            "hidden-and-back" => Limits {
                others: 3.0,
                mean: 0.9,
                longest: 1.5,
                right: 56.0,
                least: 23.0,
            },
            _ => clip.numbers,
        };
        let plays = numbers::play_with(&clip, true).unwrap();
        faults.extend(plays.faults(&limits).iter().map(|f| format!("{name}: {f}")));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}
