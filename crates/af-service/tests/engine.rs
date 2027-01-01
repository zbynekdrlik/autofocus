//! The engine with a lens that can fail and that an operator can move.

use af_api::Activity;
use af_core::controller::{Config, Frame};
use af_service::engine::{Engine, Happened, Lens};
use af_service::eye::Sight;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct FakeLens {
    focus: Cell<f64>,
    time: Cell<u64>,
    moved_at: Cell<u64>,
    broken: Cell<bool>,
    reads: Cell<u32>,
    moves: RefCell<Vec<f64>>,
}

struct Handle(Rc<FakeLens>);

impl Lens for Handle {
    fn position(&self) -> Result<f64, String> {
        self.0.reads.set(self.0.reads.get() + 1);
        if self.0.broken.get() {
            return Err("camera gone".into());
        }
        Ok(self.0.focus.get())
    }

    fn move_to(&self, focus: f64) -> Result<(), String> {
        if self.0.broken.get() {
            return Err("camera gone".into());
        }
        // As the real camera: too soon after another command it is lost without an error.
        let soon = self.0.time.get() < self.0.moved_at.get() + 45;
        if !soon || self.0.moves.borrow().is_empty() {
            self.0.focus.set(focus);
            self.0.moved_at.set(self.0.time.get());
        }
        self.0.moves.borrow_mut().push(focus);
        Ok(())
    }
}

/// The size of a face that is sharp this far from where one of the usual size is, as measured on
/// 22.12.2026: nearer the focus changes less and less.
fn size_at(away: f64, gain: f64) -> f64 {
    let bigger = if away * gain > 0.0 {
        away / (gain - 0.73 * away)
    } else {
        away / gain
    };
    1.3 * (1.0 + bigger)
}

struct Rig {
    lens: Rc<FakeLens>,
    engine: Engine<Handle>,
    now: u64,
    subject: f64,
    face: bool,
    /// The face size is known.
    sizes: bool,
    /// A face farther out of focus, in half widths, is not found.
    visible: f64,
    /// The face size changes by this because of the zoom.
    zoom: f64,
    zooming: bool,
    /// No fine detail at all farther than this out of focus, in half widths.
    detail: f64,
    /// Moves of the check after switching on.
    checked: usize,
}

impl Rig {
    fn new() -> Self {
        let lens = Rc::new(FakeLens::default());
        lens.focus.set(0.5);
        Self {
            engine: Engine::new(Handle(lens.clone()), Config::default()),
            lens,
            now: 0,
            subject: 0.5,
            face: true,
            sizes: false,
            visible: f64::INFINITY,
            zoom: 1.0,
            zooming: false,
            detail: f64::INFINITY,
            checked: 0,
        }
    }

    fn switched_on() -> Self {
        let mut rig = Self::new();
        rig.engine.set_on(true);
        // Long enough for the one check after switching on.
        rig.run(3000);
        rig.checked = rig.lens.moves.borrow().len();
        rig
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 33 {
            self.now += 33;
            self.lens.time.set(self.now);
            let away = (self.lens.focus.get() - self.subject) / 0.0129;
            let size = size_at(self.subject - 0.5, -0.095) * self.zoom;
            let frame = Frame {
                sharpness: if away.abs() < self.detail {
                    20.0 / (1.0 + away * away)
                } else {
                    0.0
                },
                brightness: 60.0,
                size: self.sizes.then_some(size),
                zoom: None,
                zooming: self.zooming,
                across: 0.0,
            };
            // A face that is too blurred is not found.
            let found = self.face && away.abs() < self.visible;
            let sight = if found {
                Sight::Measured(frame)
            } else {
                Sight::no_face(Some(frame.sharpness))
            };
            self.engine.on_frame(self.now, sight);
        }
    }

    /// Moves since the check after switching on.
    fn moves(&self) -> usize {
        self.lens.moves.borrow().len() - self.checked
    }
}

#[test]
fn it_starts_off_and_does_not_touch_the_lens() {
    let mut rig = Rig::new();
    rig.run(3000);
    assert_eq!(rig.lens.reads.get(), 0);
    assert_eq!(rig.engine.report().activity, Activity::Off);
}

#[test]
fn switched_on_it_follows_the_subject() {
    let mut rig = Rig::switched_on();
    assert_eq!(rig.engine.report().activity, Activity::Holding);
    assert_eq!(rig.moves(), 0);
    rig.subject = 0.515;
    rig.run(4000);
    assert!((rig.lens.focus.get() - 0.515).abs() < 0.002);
    let report = rig.engine.report();
    assert_eq!(report.moves, (rig.checked + rig.moves()) as u64);
    assert_eq!(report.focus, Some(rig.lens.focus.get()));
}

#[test]
fn switched_on_out_of_focus_it_finds_the_focus() {
    let mut rig = Rig::new();
    rig.subject = 0.53;
    rig.engine.set_on(true);
    rig.run(6000);
    assert!((rig.lens.focus.get() - 0.53).abs() < 0.002);
}

#[test]
fn it_does_not_pull_the_focus_out_of_the_operators_hand() {
    let mut rig = Rig::switched_on();
    let moves = rig.moves();
    // The operator goes out of focus on purpose and rests there.
    rig.lens.focus.set(0.53);
    rig.run(6000);
    assert_eq!(rig.moves(), moves);
    assert_eq!(rig.lens.focus.get(), 0.53);
}

#[test]
fn switched_off_during_a_search_it_stops_at_once() {
    let mut rig = Rig::switched_on();
    rig.subject = 0.515;
    while rig.engine.report().activity != Activity::Searching {
        rig.run(33);
    }
    rig.engine.set_on(false);
    let (moves, reads) = (rig.moves(), rig.lens.reads.get());
    rig.run(3000);
    assert_eq!((rig.moves(), rig.lens.reads.get()), (moves, reads));
}

#[test]
fn a_resting_lens_is_read_about_twice_a_second() {
    let mut rig = Rig::switched_on();
    let before = rig.lens.reads.get();
    rig.run(10_000);
    assert!((18..=20).contains(&(rig.lens.reads.get() - before)));
}

#[test]
fn the_focus_set_by_the_operator_is_the_new_start() {
    let mut rig = Rig::switched_on();
    // Far outside the travel around the old start.
    rig.lens.focus.set(0.8);
    rig.subject = 0.8;
    // Autofocus keeps its hands off for a moment first.
    rig.run(4000);
    assert_eq!(rig.moves(), 0);
    rig.subject = 0.815;
    rig.run(4000);
    assert!((rig.lens.focus.get() - 0.815).abs() < 0.002);
}

#[test]
fn a_lost_camera_is_reported_and_taken_up_again_where_it_is() {
    let mut rig = Rig::switched_on();
    rig.lens.broken.set(true);
    rig.run(1500);
    let report = rig.engine.report();
    assert_eq!(report.activity, Activity::Waiting);
    assert_eq!(report.problem.as_deref(), Some("camera gone"));
    let reads = rig.lens.reads.get();
    rig.run(5000);
    assert!((4..=5).contains(&(rig.lens.reads.get() - reads)));

    rig.lens.broken.set(false);
    rig.lens.focus.set(0.6);
    rig.subject = 0.6;
    rig.run(2000);
    let report = rig.engine.report();
    assert_eq!((report.activity, report.problem), (Activity::Holding, None));
    assert_eq!(report.focus, Some(0.6));
    assert_eq!(rig.moves(), 0);
}

#[test]
fn a_refused_move_stops_the_search() {
    let mut rig = Rig::switched_on();
    rig.subject = 0.515;
    while rig.engine.report().activity != Activity::Searching {
        rig.run(33);
    }
    rig.lens.broken.set(true);
    rig.run(300);
    assert_eq!(rig.engine.report().activity, Activity::Waiting);
    assert_eq!(rig.engine.report().focus, None);
}

#[test]
fn missing_frames_are_reported_only_when_on() {
    let mut rig = Rig::new();
    rig.engine.no_frames("no picture");
    assert_eq!(rig.engine.report().problem, None);
    rig.engine.set_on(true);
    rig.engine.no_frames("no picture");
    assert_eq!(rig.engine.report().problem.as_deref(), Some("no picture"));
    assert_eq!(rig.engine.report().activity, Activity::Waiting);
    rig.run(1000);
    assert_eq!(rig.engine.report().problem, None);
}

#[test]
fn after_a_break_in_the_frames_the_lens_is_read_again() {
    let mut rig = Rig::switched_on();
    rig.run(700);
    let reads = rig.lens.reads.get();
    rig.now += 1200;
    rig.run(33);
    assert_eq!(rig.lens.reads.get(), reads + 1);
    assert_eq!(rig.moves(), 0);
}

#[test]
fn without_a_face_the_lens_goes_back_and_rests() {
    // The face disappears at every moment of a search.
    for frames in 1..25 {
        let mut rig = Rig::switched_on();
        let start = rig.lens.focus.get();
        rig.subject = 0.515;
        while rig.engine.report().activity != Activity::Searching {
            rig.run(33);
        }
        rig.face = false;
        rig.run(33 * frames);
        rig.run(200);
        assert_eq!(rig.engine.report().activity, Activity::NoFace);
        assert!((rig.lens.focus.get() - start).abs() < 0.0015, "{frames}");
        let moves = rig.moves();
        rig.run(5000);
        assert_eq!(rig.moves(), moves);
        rig.face = true;
        rig.run(5000);
        assert!((rig.lens.focus.get() - 0.515).abs() < 0.002, "{frames}");
    }
}

#[test]
fn no_command_comes_too_soon_for_the_camera() {
    let mut rig = Rig::switched_on();
    rig.subject = 0.515;
    while rig.engine.report().activity != Activity::Searching {
        rig.run(33);
    }
    // One frame after a probing move the face is gone, so the lens has to go back at once.
    let start = rig.engine.report().focus.unwrap() + Config::default().probe;
    rig.face = false;
    rig.run(150);
    assert!(
        (rig.lens.focus.get() - start).abs() < 0.001,
        "{}",
        rig.lens.focus.get()
    );
}

#[test]
fn with_the_face_size_it_follows_at_once() {
    let mut rig = Rig::new();
    rig.sizes = true;
    rig.engine.set_on(true);
    rig.run(3000);
    for subject in [0.47, 0.52, 0.5] {
        rig.subject = subject;
        rig.run(700);
        let focus = rig.lens.focus.get();
        // Closer than 0.45 half widths of 0.015 is not worth turning round.
        assert!((focus - subject).abs() < 0.0075, "{subject}: {focus}");
    }
}

#[test]
fn with_the_face_size_the_operator_and_a_lost_face_are_respected() {
    let mut rig = Rig::new();
    rig.sizes = true;
    rig.engine.set_on(true);
    rig.run(3000);
    rig.face = false;
    rig.run(300);
    let moves = rig.moves();
    rig.run(3000);
    assert_eq!(rig.moves(), moves, "it rests without a face");
    assert_eq!(rig.engine.report().activity, Activity::NoFace);

    // Without a face the operator moves on to another person.
    rig.lens.focus.set(0.6);
    rig.run(1500);
    assert_eq!(rig.lens.focus.get(), 0.6);
}

#[test]
fn a_person_who_turned_away_and_moved_far_is_found_when_asked() {
    for away in [-0.07, -0.05, 0.05] {
        let mut rig = Rig::new();
        (rig.sizes, rig.visible) = (true, 2.5);
        rig.engine.set_on(true);
        rig.run(5000);
        // Turned away, walks far, turns back: too blurred for the detector by now.
        rig.face = false;
        rig.subject = 0.5 + away;
        rig.run(1000);
        rig.face = true;
        // Nothing can be measured there, so the lens rests until the operator asks.
        rig.run(8000);
        assert!((rig.lens.focus.get() - 0.5).abs() < 0.006, "{away}");
        rig.engine.look_again();
        rig.run(8000);
        let focus = rig.lens.focus.get();
        assert!((focus - rig.subject).abs() < 0.006, "{away}: {focus}");
    }
}

#[test]
fn a_sharp_picture_without_a_face_is_left_alone() {
    let mut rig = Rig::new();
    rig.sizes = true;
    rig.engine.set_on(true);
    rig.run(5000);
    // The person turns round and stays where they are.
    rig.face = false;
    rig.run(500);
    let moves = rig.moves();
    rig.run(60_000);
    assert_eq!(rig.moves(), moves);
}

#[test]
fn it_does_not_look_around_for_ever_when_nobody_is_there() {
    let mut rig = Rig::new();
    (rig.sizes, rig.visible) = (true, 2.5);
    rig.engine.set_on(true);
    rig.run(5000);
    rig.face = false;
    rig.subject = 0.8;
    rig.run(300);
    let moves = rig.moves();
    rig.run(60_000);
    assert!(rig.moves() - moves < 70, "{}", rig.moves() - moves);
    // Between the looks it waits at the last sharp place.
    let waits = (0..60).filter(|_| {
        rig.run(1000);
        (rig.lens.focus.get() - 0.5).abs() < 0.01
    });
    let waits = waits.count();
    assert!(waits > 45, "{waits} of 60 seconds");
}

fn guided() -> Rig {
    let mut rig = Rig::new();
    rig.sizes = true;
    rig.engine.set_on(true);
    rig.run(5000);
    rig
}

#[test]
fn autofocus_keeps_its_hands_off_while_the_operator_turns_the_focus() {
    let mut rig = guided();
    let moves = rig.moves();
    for i in 1..=20 {
        rig.lens.focus.set(0.5 + 0.003 * f64::from(i));
        rig.run(100);
    }
    // At most the one command that was under way when the hand came.
    assert!(rig.moves() - moves <= 1, "{}", rig.moves() - moves);
    // A little out of focus on purpose, with the face in the picture: it stays.
    rig.lens.focus.set(0.519);
    rig.run(20_000);
    assert!((rig.lens.focus.get() - 0.519).abs() < 1e-9);
    // Completely blurred is not wanted by anybody.
    rig.lens.focus.set(0.56);
    rig.run(10_000);
    assert!((rig.lens.focus.get() - 0.5).abs() < 0.0065);
}

#[test]
fn after_the_operator_it_still_follows_the_person() {
    let mut rig = guided();
    rig.lens.focus.set(0.53);
    rig.subject = 0.53;
    rig.run(4000);
    rig.subject = 0.48;
    rig.run(4000);
    let focus = rig.lens.focus.get();
    assert!((focus - 0.48).abs() < 0.0075, "{focus}");
}

#[test]
fn the_operator_ends_a_look_around() {
    let mut rig = guided();
    rig.visible = 1.0;
    rig.face = false;
    rig.subject = 0.8;
    rig.engine.look_again();
    let moves = rig.moves();
    while rig.moves() < moves + 2 {
        rig.run(33);
    }
    rig.run(200);
    rig.lens.focus.set(0.6);
    rig.run(20_000);
    assert!(
        (rig.lens.focus.get() - 0.6).abs() < 1e-9,
        "{}",
        rig.lens.focus.get()
    );
}

#[test]
fn a_face_without_any_detail_is_searched_when_asked() {
    // Their head may be a third bigger or smaller than usual, not more.
    for jump in [0.04, -0.03, 0.025] {
        let mut rig = guided();
        rig.detail = 1.5;
        // The detector still finds the face, its size says nothing here.
        rig.sizes = true;
        rig.zoom = 1.3 / size_at(jump, -0.095);
        rig.subject = 0.5 + jump;
        rig.engine.look_again();
        rig.run(12_000);
        let focus = rig.lens.focus.get();
        assert!((focus - rig.subject).abs() < 0.0075, "{jump}: {focus}");
    }
}

#[test]
fn a_face_that_comes_and_goes_is_found_when_asked() {
    let mut rig = guided();
    rig.zoom = 1.3 / size_at(0.04, -0.095);
    rig.subject = 0.54;
    rig.engine.look_again();
    for _ in 0..20 {
        rig.face = true;
        rig.run(900);
        rig.face = false;
        rig.run(600);
    }
    let focus = rig.lens.focus.get();
    assert!((focus - 0.54).abs() < 0.0075, "{focus}");
}

#[test]
fn zooming_is_not_taken_for_walking() {
    let mut rig = guided();
    // The zoom is noticed half a second late and has gone on for a second.
    for i in 1..=45 {
        rig.zoom = 1.0 + 0.5 * f64::from(i) / 45.0;
        rig.zooming = i > 15;
        rig.run(33);
        assert!((rig.lens.focus.get() - 0.5).abs() < 0.02);
    }
    rig.run(1200);
    rig.zooming = false;
    rig.run(3000);
    assert!(
        (rig.lens.focus.get() - 0.5).abs() < 0.0075,
        "{}",
        rig.lens.focus.get()
    );
    rig.subject = 0.47;
    rig.zoom = 1.5;
    rig.run(3000);
    assert!(
        (rig.lens.focus.get() - 0.47).abs() < 0.0075,
        "{}",
        rig.lens.focus.get()
    );
}

#[test]
fn a_clock_that_goes_back_does_not_stop_it() {
    for back in [10, 400, 100_000] {
        let mut rig = guided();
        rig.now = 200_000;
        rig.run(3000);
        rig.now -= back;
        rig.subject = 0.47;
        rig.run(5000);
        let focus = rig.lens.focus.get();
        assert!((focus - 0.47).abs() < 0.0075, "{back}: {focus}");
    }
}

#[test]
fn the_travel_limit_does_not_creep() {
    let mut rig = Rig::switched_on();
    let travel = Config::default().max_travel;
    for _ in 0..30 {
        rig.subject = rig.lens.focus.get() + 0.04;
        rig.face = true;
        rig.run(3000);
        rig.face = false;
        rig.run(500);
    }
    let focus = rig.lens.focus.get();
    assert!(focus <= 0.5 + travel + 0.003, "{focus}");
}

#[test]
fn pictures_that_nobody_could_read_change_nothing_and_are_told() {
    let mut rig = Rig::switched_on();
    // The operator corrects the focus a little and keeps it.
    rig.lens.focus.set(rig.lens.focus.get() + 0.006);
    rig.run(4000);
    let (chosen, moves) = (rig.lens.focus.get(), rig.lens.moves.borrow().len());
    for i in 1..=24 {
        rig.now += 500;
        rig.lens.time.set(rig.now);
        rig.engine.unread(rig.now);
        let told = rig.engine.report().problem;
        assert_eq!(told.is_some(), i > 10, "{i}: {told:?}");
        assert_ne!(rig.engine.report().activity, Activity::NoFace);
    }
    rig.run(3000);
    assert_eq!(rig.engine.report().problem, None);
    assert_eq!(rig.engine.report().activity, Activity::Holding);
    assert_eq!(rig.lens.focus.get(), chosen);
    assert_eq!(rig.lens.moves.borrow().len(), moves, "nothing started over");
}

#[test]
fn a_box_too_busy_is_told_after_a_long_gap_and_from_the_start_and_shows_no_old_value() {
    for started in [true, false] {
        let mut rig = if started {
            Rig::switched_on()
        } else {
            let mut rig = Rig::new();
            rig.engine.set_on(true);
            rig
        };
        rig.now += 1100;
        for _ in 0..14 {
            rig.lens.time.set(rig.now);
            rig.engine.unread(rig.now);
            assert_eq!(rig.engine.report().quality, None, "{started}");
            rig.now += 500;
        }
        assert!(rig.engine.report().problem.is_some(), "{started}");
        rig.run(3000);
        assert_eq!(rig.engine.report().problem, None, "{started}");
        assert_eq!(rig.engine.report().activity, Activity::Holding);
    }
}

/// For the recording: what the camera told and what it was sent are two things.
#[test]
fn it_tells_what_happened_to_the_lens() {
    let mut rig = Rig::switched_on();
    let (_, sent) = rig.engine.moment().sent.unwrap();
    assert_eq!(Some(&sent), rig.lens.moves.borrow().last());
    rig.engine.happened();

    rig.lens.focus.set(0.53);
    rig.run(3000);
    let moment = rig.engine.moment();
    assert_eq!(moment.told.unwrap().1, 0.53);
    assert_eq!(moment.sent.unwrap().1, sent, "the hand is no command");
    let by_hand = [
        Happened::Moved { to: 0.53 },
        Happened::Chosen { focus: 0.53 },
    ];
    assert_eq!(rig.engine.happened(), by_hand);

    rig.lens.broken.set(true);
    rig.run(4000);
    let why = "camera gone".to_owned();
    assert_eq!(rig.engine.happened(), [Happened::NoLens { why }], "once");
    rig.lens.broken.set(false);
    rig.run(2000);
    assert_eq!(rig.engine.happened(), [Happened::LensBack]);
}
