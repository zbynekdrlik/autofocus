//! From a recording of the service to a trace, and the trace over a simulated lens.

use af_api::Activity;
use af_core::controller::{Config, Frame, OnAir};
use af_core::lens::Lens as Kind;
use af_core::target::Face;
use af_replay::trace::{Step, from_recording};
use af_service::engine::{Engine, Lens, Moment};
use af_service::eye::{Person, Sight};
use af_service::recorder::{Recorder, Writer};
use std::cell::Cell;
use std::rc::Rc;

const SHARP: f64 = 0.88;
const WIDTH: f64 = 0.015;

struct Still(Rc<Cell<f64>>);

impl Lens for Still {
    fn position(&self) -> Result<f64, String> {
        Ok(self.0.get())
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        self.0.set(focus);
        Ok(())
    }
}

/// A minute as the service records it: every ten seconds the face loses half of its sharpness for
/// 0.3 s and the chest does not, and for one second nobody is seen.
fn recording() -> Vec<String> {
    let recorder = Recorder::default();
    let mut writer = Writer::new(recorder.clone());
    writer.switched(1000, true);
    let mut files = Vec::new();
    let mut next = 0;
    for i in 0..1800 {
        let at = i * 33;
        let nods = at % 10_000 >= 5000 && at % 10_000 < 5300;
        let sight = if (30_000..31_000).contains(&at) {
            Sight::no_face(None)
        } else {
            Sight::Measured(Frame {
                sharpness: if nods { 9.0 } else { 18.0 },
                brightness: 60.0,
                size: Some(1.3),
                zoom: Some(150.0),
                zooming: false,
                across: 0.0,
            })
        };
        let person = Person {
            face: Some(Face {
                x: 900.0,
                y: 400.0,
                width: 170.0,
                height: 224.0,
            }),
            chest: (i % 3 == 0).then_some(26.0),
        };
        let engine = Moment {
            told: Some((1000 + at, 0.8611)),
            sent: None,
            expected: Some(18.0),
            activity: Activity::Holding,
            on_air: OnAir::Program,
        };
        writer.picture(1000 + at, &sight, person, engine);
        if i % 700 == 0 || i == 1799 {
            let piece = recorder.since(next);
            let json = piece.json("cam5-1", Kind::default(), (0, 0));
            // A reader may ask twice for the same.
            next = i.saturating_sub(100);
            files.push(json);
        }
    }
    files
}

#[test]
fn a_recording_becomes_a_trace_and_plays_over_the_simulated_lens() {
    let steps = from_recording(&recording()).unwrap();
    assert_eq!(steps.len(), 1800 - 30, "every picture with the face once");
    let lines: Vec<String> = steps.iter().map(Step::to_string).collect();
    assert_eq!(lines[0], "0 1.000 1.000 1.000 0.86110");
    assert_eq!(lines[1], "33 1.000 - 1.000 0.86110");
    assert!(
        lines.contains(&"5049 0.500 1.000 1.000 0.86110".to_owned()),
        "{:?}",
        &lines[150..155]
    );
    let steps: Vec<Step> = lines.iter().map(|line| line.parse().unwrap()).collect();

    // Two widths out of focus: the nods of the trace do not keep it there.
    let focus = Rc::new(Cell::new(SHARP - 2.0 * WIDTH));
    let mut engine = Engine::new(Still(focus.clone()), Config::default());
    engine.set_on(true);
    for step in &steps {
        let away = (focus.get() - SHARP) / WIDTH;
        let frame = Frame {
            sharpness: 20.0 * step.face / (1.0 + away * away),
            brightness: 60.0,
            size: Some(1.3 * step.size),
            zoom: Some(150.0),
            zooming: false,
            across: 0.0,
        };
        engine.on_frame(1000 + step.ms, Sight::Measured(frame));
    }
    assert!((focus.get() - SHARP).abs() < 0.5 * WIDTH, "{}", focus.get());
}

#[test]
fn two_runs_of_the_service_are_no_trace() {
    let mut files = recording();
    files[1] = files[1].replace("cam5-1", "cam5-2");
    assert!(from_recording(&files).is_err());
    assert!(from_recording(&["{}".to_owned()]).is_err());
    let empty = Recorder::default().since(0);
    let empty = empty.json("cam5-1", Kind::default(), (0, 0));
    assert!(from_recording(&[empty]).is_err(), "nothing to play");
}
