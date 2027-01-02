//! Every clip as numbers, in every `cargo test`. The pictures are played by scripts/recordings.sh.

use af_core::target::May;
use af_replay::clip::{Clip, Limits};
use af_replay::numbers;

#[test]
fn everyone_is_held_as_well_as_before() {
    let mut faults = Vec::new();
    let names = Clip::all().unwrap();
    assert!(names.len() >= 17, "{names:?}");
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
            // There the held one really goes: the camera leaves them, or they leave.
            "song" | "worship-by-turns" | "another-comes" | "scene-collection" => continue,
            // Two sermons, where the permission never holds, and the camera is turned to and fro while the
            // preacher is not found. This is what it costs there.
            "hidden-and-back" => Limits {
                others: 3.0,
                mean: 0.9,
                longest: 1.5,
                right: 38.0,
                least: 8.0,
            },
            "turned-among-singers" => Limits {
                others: 2.5,
                mean: 2.0,
                longest: 1.5,
                right: 52.5,
                least: 33.0,
            },
            // Here it holds the right one 82 % of the time with the permission, instead of 66 %.
            "blurred-start" => Limits {
                mean: 0.5,
                ..clip.numbers
            },
            _ => clip.numbers,
        };
        let plays = numbers::play_with(&clip, |_| May::Left).unwrap();
        faults.extend(plays.faults(&limits).iter().map(|f| format!("{name}: {f}")));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// After a new scene everybody may see it, in a sermon too. So there nothing may be worse than without
/// the permission, although it holds for the whole clip here.
#[test]
fn after_a_new_scene_nobody_in_the_picture_is_left() {
    let mut faults = Vec::new();
    for name in Clip::all().unwrap() {
        // There the held one really goes.
        if [
            "song",
            "worship-by-turns",
            "another-comes",
            "scene-collection",
        ]
        .contains(&name.as_str())
        {
            continue;
        }
        let clip = Clip::load(&name).unwrap();
        let plays = numbers::play_with(&clip, |_| May::Gone).unwrap();
        let told = plays.faults(&clip.numbers);
        faults.extend(told.iter().map(|f| format!("{name}: {f}")));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}
