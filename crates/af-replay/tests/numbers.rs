//! Every clip as numbers, in every `cargo test`. The pictures are played by scripts/recordings.sh.

use af_replay::clip::Clip;
use af_replay::judge::judge;
use af_replay::numbers;

#[test]
fn everyone_is_held_as_well_as_before() {
    let mut faults = Vec::new();
    let names = Clip::all().unwrap();
    assert!(names.len() >= 12, "{names:?}");
    for name in names {
        let clip = Clip::load(&name).unwrap();
        let outcome = judge(&clip, &numbers::play(&clip).unwrap());
        println!(
            "{name}: numbers {:.1} {:.1} {:.1}, on others at {:?}",
            outcome.others, outcome.longest, outcome.right, outcome.wrong
        );
        let new = outcome.faults(&clip.numbers);
        faults.extend(new.into_iter().map(|f| format!("{name}: {f}")));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}
