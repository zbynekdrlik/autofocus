//! Every clip as numbers, in every `cargo test`. The pictures are played by scripts/recordings.sh.

use af_replay::clip::Clip;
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
