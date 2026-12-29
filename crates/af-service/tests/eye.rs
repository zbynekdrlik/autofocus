//! The eye on a real portrait, made six times bigger.

use af_api::Activity;
use af_api::config::{Area, Config, HEIGHT, WIDTH};
use af_core::controller::Frame;
use af_core::sharpness::Region;
use af_service::eye::{Eye, Picture, Sight};
use af_service::faces::Faces;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

static PORTRAIT: &[u8] = include_bytes!("../../af-face/tests/astronaut_320x180.gray");

/// The portrait shifted to the left by `shift` pixels, or black.
struct Photo {
    shift: usize,
    black: bool,
    /// Something dark is in front of the face.
    faceless: bool,
    copied: Vec<Region>,
}

impl Picture for Photo {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        assert!(r.x + r.width <= WIDTH && r.y + r.height <= HEIGHT, "{r:?}");
        self.copied.push(r);
        luma.clear();
        for y in r.y..r.y + r.height {
            luma.extend((r.x..r.x + r.width).map(|x| {
                let x = (x + self.shift) / 6;
                if self.black || x >= 320 {
                    0
                } else if self.faceless
                    && ((x as f64 - 179.0) / 22.0).powi(2)
                        + ((y as f64 / 6.0 - 42.0) / 28.0).powi(2)
                        < 1.0
                {
                    40
                } else {
                    PORTRAIT[y / 6 * 320 + x]
                }
            }));
        }
        Ok(())
    }
}

fn photo() -> Photo {
    Photo {
        shift: 0,
        black: false,
        faceless: false,
        copied: Vec::new(),
    }
}

fn measured(sight: Sight) -> Frame {
    match sight {
        Sight::Measured(frame) => frame,
        nothing => panic!("{nothing:?}"),
    }
}

#[test]
fn it_measures_the_face_and_follows_it() {
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config::default();
    let middle = |photo: &Photo| {
        let r = photo.copied.last().unwrap();
        (r.x + r.width / 2, r.y + r.height / 2)
    };
    let frame = measured(eye.look(0, &mut photo, &config).unwrap());
    assert!(
        frame.sharpness > 10.0 && frame.brightness > 50.0,
        "{frame:?}"
    );
    let (x, y) = middle(&photo);
    assert!(x.abs_diff(1074) < 60 && y.abs_diff(250) < 60, "{x},{y}");

    photo.shift = 240;
    measured(eye.look(300, &mut photo, &config).unwrap());
    assert!(
        middle(&photo).0.abs_diff(x - 240) < 30,
        "{:?}",
        middle(&photo)
    );

    // Its age counts from when the picture was taken.
    let taken = frame_tap::monotonic_ns() / 1_000_000 - 5000;
    eye.look(taken, &mut photo, &config).unwrap();
    let age = faces.shown(Activity::Holding, false).age_ms.unwrap();
    assert!((5000..9000).contains(&age), "{age}");
}

#[test]
fn without_a_face_it_measures_nothing() {
    let (mut eye, mut photo) = (Eye::new(Faces::default()).unwrap(), photo());
    let config = Config::default();
    measured(eye.look(0, &mut photo, &config).unwrap());
    photo.black = true;
    measured(eye.look(300, &mut photo, &config).unwrap());
    // The place where the face was is still measured: there is nothing sharp.
    let nobody = Sight::no_face(Some(0.0));
    // Not for the first moments: until then the body may only be hidden.
    assert_eq!(eye.look(2400, &mut photo, &config).unwrap(), nobody);
}

#[test]
fn a_place_that_somebody_left_is_not_measured_for_long() {
    // cam5, 27.12.2026: the lens searched in an empty place (#1).
    let (mut eye, mut photo) = (Eye::new(Faces::default()).unwrap(), photo());
    let config = Config::default();
    measured(eye.look(0, &mut photo, &config).unwrap());
    photo.black = true;
    for now in [300, 600, 900] {
        eye.look(now, &mut photo, &config).unwrap();
    }
    assert_eq!(
        eye.look(930, &mut photo, &config).unwrap(),
        Sight::no_face(Some(0.0))
    );
}

#[test]
fn a_fixed_area_is_measured_as_it_is() {
    let (mut eye, mut photo) = (Eye::new(Faces::default()).unwrap(), photo());
    let config = Config {
        follow_face: false,
        area: Area {
            x: 600,
            y: 100,
            width: 300,
            height: 200,
        },
        ..Config::default()
    };
    measured(eye.look(0, &mut photo, &config).unwrap());
    assert_eq!(photo.copied, [Region::from(config.area)]);
}

/// The portrait twice, side by side in the picture.
struct Twins(Photo);

const APART: usize = 720;

impl Picture for Twins {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        self.0.copied.push(r);
        luma.clear();
        for y in r.y..r.y + r.height {
            // The face of the portrait is at about 1074; show 720 to 1440 twice.
            luma.extend((r.x..r.x + r.width).map(|x| match x / APART {
                0 | 1 => PORTRAIT[y / 6 * 320 + (x % APART + APART) / 6],
                _ => 0,
            }));
        }
        Ok(())
    }
}

#[test]
fn the_button_moves_on_to_the_next_face() {
    let faces = Faces::default();
    let (mut eye, mut twins) = (Eye::new(faces.clone()).unwrap(), Twins(photo()));
    let config = Config::default();
    let mut look = |now| {
        measured(eye.look(now, &mut twins, &config).unwrap());
        let r = twins.0.copied.last().unwrap();
        (r.x + r.width / 2) / APART
    };
    let first = look(0);
    let shown = faces.shown(Activity::Holding, false);
    assert_eq!((shown.faces.len(), shown.locked), (2, Some(first)));
    assert!(shown.faces[0].x < shown.faces[1].x);
    faces.press();
    assert_eq!(look(33), 1 - first);
    assert_eq!(
        faces.shown(Activity::Holding, false).locked,
        Some(1 - first)
    );
    // It stays there when the faces are found again, and goes round.
    assert_eq!(look(300), 1 - first);
    faces.press();
    assert_eq!(look(333), first);
}

#[test]
fn in_a_fixed_area_the_button_does_nothing() {
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config {
        follow_face: false,
        ..Config::default()
    };
    measured(eye.look(0, &mut photo, &config).unwrap());
    faces.press();
    measured(eye.look(33, &mut photo, &config).unwrap());
    let area: Region = config.area.into();
    assert_eq!(photo.copied, [area, area]);
    // Used up, not kept for the time when faces are followed again.
    assert_eq!(faces.pressed(), 0);
}

#[test]
fn without_the_face_the_same_person_is_followed_by_the_body() {
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config::default();
    let mut size = 0.0;
    for i in 0..5 {
        size = measured(eye.look(i * 300, &mut photo, &config).unwrap())
            .size
            .unwrap();
    }
    photo.faceless = true;
    let mut turned = 0;
    for i in 5..25 {
        match eye.look(i * 300, &mut photo, &config).unwrap() {
            Sight::Back(frame) => {
                turned += 1;
                assert!(
                    (frame.size.unwrap() / size - 1.0).abs() < 0.25,
                    "{frame:?} {size}"
                );
                assert!(frame.sharpness > 5.0, "{frame:?}");
            }
            Sight::Measured(_) => assert!(i < 8, "{i}"),
            nothing => panic!("{i}: {nothing:?}"),
        }
    }
    assert!(turned >= 17, "{turned}");
    assert_eq!(faces.counted().1, None);
    // The face is back: the same person at once.
    photo.faceless = false;
    measured(eye.look(25 * 300, &mut photo, &config).unwrap());
    assert_eq!(faces.counted().1, Some(0));
}

/// A picture that is overwritten after so many copies.
struct Late<'a, P>(&'a mut P, usize);

impl<P: Picture> Picture for Late<'_, P> {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        self.1 = self.1.checked_sub(1).ok_or("overwritten")?;
        self.0.copy(r, luma)
    }
}

#[test]
fn a_picture_overwritten_while_it_was_read_does_not_cost_the_face() {
    // Owner, 22.12.2026: the square was lost often. The box was busy, and after a late picture the
    // face was looked for only a quarter of a second later.
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config::default();
    measured(eye.look(0, &mut photo, &config).unwrap());
    let mut now = 270;
    for round in 0..6 {
        assert!(eye.look(now, &mut Late(&mut photo, 50), &config).is_err());
        photo.copied.clear();
        measured(eye.look(now + 33, &mut photo, &config).unwrap());
        assert!(photo.copied.len() > 100, "{round}: it did not look again");
        now += 330;
    }
    assert_eq!(faces.shown(Activity::Holding, false).faces.len(), 1);
}

#[test]
fn somebody_turned_away_has_a_square_too() {
    // Owner, 22.12.2026: it said that it holds the back, but there was no square.
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config::default();
    for i in 0..5 {
        eye.look(i * 270, &mut photo, &config).unwrap();
    }
    let face = faces.shown(Activity::Holding, false).faces[0];
    photo.faceless = true;
    for i in 5..15 {
        eye.look(i * 270, &mut photo, &config).unwrap();
        let shown = faces.shown(Activity::Holding, false);
        assert_eq!((shown.faces.len(), shown.locked), (1, Some(0)), "{i}");
        assert_eq!((shown.held, shown.back), (i <= 6, i > 6), "{i}");
    }
    let back = faces.shown(Activity::Holding, false).faces[0];
    assert!(back.width > face.width, "{back:?} {face:?}");
    let middle = |o: af_service::faces::Outline| o.x + o.width / 2;
    assert!(middle(back).abs_diff(middle(face)) < face.width, "{back:?}");
    // Nobody counts a back as a face.
    assert_eq!(faces.counted(), (0, None));
}

/// A picture that is overwritten while the detectors work: their rows were read in time, and after them
/// nothing can be read any more.
struct Gone<'a>(&'a mut Photo, bool);

impl Picture for Gone<'_> {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        let for_detectors = r.height <= 3;
        self.1 |= for_detectors;
        if self.1 && !for_detectors {
            return Err("overwritten".into());
        }
        self.0.copy(r, luma)
    }
}

#[test]
fn a_box_too_slow_for_the_detectors_still_measures() {
    let (mut eye, mut photo) = (Eye::new(Faces::default()).unwrap(), photo());
    let config = Config::default();
    let mut measured = 0;
    for i in 0..60 {
        let sight = eye.look(i * 33, &mut Gone(&mut photo, false), &config);
        measured += u32::from(matches!(sight, Ok(Sight::Measured(_))));
    }
    assert!(measured > 40, "{measured} of 60");
}

/// A picture that is overwritten when the whole picture was searched for faces: 60 ms on an N100, and
/// with the bodies and the rest it is more than the 100 ms for which a picture stands.
struct Searched<'a> {
    photo: &'a mut Photo,
    clock: Rc<Cell<u64>>,
    until: u64,
}

impl Picture for Searched<'_> {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        if self.clock.get() >= self.until {
            return Err("overwritten".into());
        }
        self.photo.copy(r, luma)
    }
}

/// cam5, 29.12.2026 (#1): 6.7 % of the pictures were overwritten while they were read. The body of
/// somebody turned away was read after the search, so it was lost every time, and a press waited for
/// ever.
#[test]
fn a_picture_overwritten_after_the_search_costs_neither_the_body_nor_a_press() {
    let faces = Faces::default();
    let mut eye = Eye::new(faces.clone()).unwrap().replayed(400);
    let (mut photo, config) = (photo(), Config::default());
    for i in 0..5 {
        measured(eye.look(i * 300, &mut photo, &config).unwrap());
    }
    photo.faceless = true;
    let mut look = |now| {
        let clock = eye.replay_clock();
        let mut late = Searched {
            photo: &mut photo,
            until: clock.get() + 60,
            clock,
        };
        let sight = eye.look(now, &mut late, &config);
        (sight, eye.look_again())
    };
    let mut turned = 0;
    for i in 5..25 {
        // After a late picture the tap goes on with the next one.
        let sight = look(i * 300).0.or_else(|_| look(i * 300 + 133).0);
        turned += u32::from(matches!(sight, Ok(Sight::Back(_))));
    }
    assert!(turned >= 17, "{turned}");

    faces.press();
    let taken = (0..4).any(|i| look(7500 + i * 133).1);
    assert!(taken, "the press waits");
}

#[test]
fn the_button_finds_somebody_who_walks_and_waits_for_a_picture() {
    let faces = Faces::default();
    let (mut eye, config) = (Eye::new(faces.clone()).unwrap(), Config::default());
    let mut twins = Twins(photo());
    for i in 0..4 {
        eye.look(i * 33, &mut twins, &config).unwrap();
    }
    assert!(!eye.another_person());
    let before = faces.shown(Activity::Holding, false).locked;
    faces.press();
    // This picture is late, so the press has to wait for the next one.
    assert!(eye.look(140, &mut Late(&mut twins, 20), &config).is_err());
    twins.0.copied.clear();
    eye.look(173, &mut twins, &config).unwrap();
    assert!(twins.0.copied.len() > 100, "it took the old places");
    assert_ne!(faces.shown(Activity::Holding, false).locked, before);
    assert!(eye.another_person(), "nobody is told");
    assert!(!eye.another_person(), "told twice");
}

#[test]
fn the_button_with_only_one_person_asks_to_look_again() {
    let faces = Faces::default();
    let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
    let config = Config::default();
    eye.look(0, &mut photo, &config).unwrap();
    assert!(!eye.look_again());
    faces.press();
    eye.look(33, &mut photo, &config).unwrap();
    assert!(!eye.another_person(), "there is only one");
    assert!(eye.look_again(), "the press is lost");
    assert!(!eye.look_again(), "told twice");
}

/// Look at pictures until the recogniser has answered, at most this many. Its time is real, that of the
/// pictures is not: they go on slowly.
fn look_until(
    eye: &mut Eye,
    now: &mut u64,
    picture: &mut impl Picture,
    times: u32,
    mut done: impl FnMut() -> bool,
) -> bool {
    for _ in 0..times {
        *now += 33;
        let _ = eye.look(*now, picture, &Config::default());
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
    false
}

/// The person goes, and comes back at another place after a long time: known by the face, by the
/// real recogniser. Switched off meanwhile, nobody is known any more.
#[test]
fn the_same_face_is_taken_again_at_another_place() {
    for switched_off in [false, true] {
        let faces = Faces::default();
        let (mut eye, mut photo) = (Eye::new(faces.clone()).unwrap(), photo());
        eye.switched_on();
        let mut now = 0;
        look_until(&mut eye, &mut now, &mut photo, 300, || false);
        photo.black = true;
        look_until(&mut eye, &mut now, &mut photo, 10, || false);
        now += 8000;
        look_until(&mut eye, &mut now, &mut photo, 10, || false);
        if switched_off {
            eye.switched_off();
        }
        (photo.black, photo.shift) = (false, 600);
        let taken = look_until(&mut eye, &mut now, &mut photo, 150, || {
            faces.counted().1.is_some()
        });
        assert_eq!(taken, !switched_off);
    }
}

/// Every time somebody asks, the process has used another five seconds.
fn busy_all_the_time() -> Option<u64> {
    static USED: AtomicU64 = AtomicU64::new(0);
    Some(USED.fetch_add(5000, Ordering::Relaxed))
}

/// Third review of 27.12.2026: the looks took up to 83 % of a core, whatever the box could spare.
#[test]
fn without_processor_time_to_spare_nobody_is_looked_at_closely() {
    for spare in [false, true] {
        let mut eye = Eye::new(Faces::default()).unwrap();
        if !spare {
            eye = eye.limited(busy_all_the_time);
        }
        eye.switched_on();
        let (mut now, mut photo, mut looks) = (0, photo(), 0);
        for _ in 0..if spare { 20 } else { 2 } {
            look_until(&mut eye, &mut now, &mut photo, 30, || false);
            looks += eye.looked().len();
            if looks > 0 {
                break;
            }
        }
        assert_eq!(looks > 0, spare);
        assert_eq!(eye.problem(), None);
    }
}

#[test]
fn the_chest_is_measured_beside_the_face_while_autofocus_is_on() {
    let (mut eye, mut photo) = (Eye::new(Faces::default()).unwrap(), photo());
    let config = Config::default();
    let mut measured = |eye: &mut Eye, shift| {
        photo.shift = shift;
        let mut chests = Vec::new();
        for i in 0..20 {
            // Between two detections: they look at other parts of the picture.
            let sight = eye.look(300 * shift as u64 + 10 * i, &mut photo, &config);
            assert!(matches!(sight, Ok(Sight::Measured(_))), "{sight:?}");
            chests.extend(eye.person().chest);
        }
        (
            chests,
            eye.person().face,
            photo.copied.last().copied().unwrap(),
        )
    };
    let (chests, face, _) = measured(&mut eye, 0);
    assert!(chests.is_empty() && face.is_none(), "off, nobody records");

    eye.switched_on();
    let (chests, face, _) = measured(&mut eye, 6);
    let face = face.unwrap();
    // This face is so big that its chest costs more than one picture may.
    assert!((1..15).contains(&chests.len()), "{}", chests.len());
    assert!(chests.iter().all(|c| *c > 1.0), "{chests:?}");
    assert!((face.x - 1068.0).abs() < 60.0, "{face:?}");
}
