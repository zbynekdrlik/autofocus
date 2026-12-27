//! The real frame tap: vcapture's end publishes the portrait, the service reads it.

use af_api::Activity;
use af_api::config::{Config, HEIGHT, WIDTH};
use af_service::eye::{Eye, Sight};
use af_service::faces::Faces;
use af_service::runner::Frames;
use af_service::tap::{FocalLength, SharedEye, Tap};
use frame_tap::{Offer, Publisher, SourceFrame};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static PORTRAIT: &[u8] = include_bytes!("../../af-face/tests/astronaut_320x180.gray");

fn eye(faces: Faces) -> SharedEye {
    Rc::new(RefCell::new(Eye::new(faces).unwrap()))
}

#[test]
fn it_measures_the_face_from_the_frame_tap() {
    let socket = std::env::temp_dir().join(format!("af-tap-{}.sock", std::process::id()));
    let mut publisher = Publisher::bind(&socket, WIDTH as u32, HEIGHT as u32, None).unwrap();
    let yuyv: Vec<u8> = (0..WIDTH * HEIGHT)
        .flat_map(|i| [PORTRAIT[i / WIDTH / 6 * 320 + i % WIDTH / 6], 128])
        .collect();
    let zoom = FocalLength::default();
    let mut tap = Tap::open(&socket, zoom.clone(), eye(Faces::default())).unwrap();
    while !publisher.attached() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut publish = |n: u32, hash: u64| {
        let offer = publisher.offer(&SourceFrame {
            yuyv: &yuyv,
            stride: WIDTH * 2,
            v4l2_sequence: n,
            capture_mono_ns: u64::from(n) * 1_000_000_000,
            repeat: false,
            content_hash: hash,
        });
        assert!(matches!(offer, Offer::Published(_)), "{offer:?}");
    };
    let config = Config::default();

    publish(5, 1);
    let (at, frame) = tap.next(&config).unwrap();
    let Some(Sight::Measured(frame)) = frame else {
        panic!("no face: {frame:?}");
    };
    assert_eq!(at, 5000);
    assert!(
        frame.sharpness > 1.0 && frame.brightness > 50.0,
        "{frame:?}"
    );
    assert_eq!(frame.size, None, "no size without the focal length");

    zoom.set(Some(200.0));
    publish(6, 2);
    let Some(Sight::Measured(frame)) = tap.next(&config).unwrap().1 else {
        panic!("no face");
    };
    let size = frame.size.unwrap();
    assert!((0.5..1.8).contains(&size), "{size}");

    // The same picture again, then nothing.
    publish(7, 2);
    assert!(tap.next(&config).is_err());

    drop(publisher);
    assert!(tap.next(&config).is_err());
    assert!(Tap::open(&socket, zoom, eye(Faces::default())).is_err());
}

#[test]
fn a_box_too_busy_for_a_while_is_no_missing_camera() {
    // cam5, 22.12.2026: after 2 s without one picture read in time everything started over, 3 to
    // 4 s without autofocus. Here the search for faces is due in every picture, and the
    // publisher has overwritten it before the face can be measured.
    let socket = std::env::temp_dir().join(format!("af-busy-{}.sock", std::process::id()));
    let mut publisher = Publisher::bind(&socket, WIDTH as u32, HEIGHT as u32, None).unwrap();
    let yuyv: Vec<u8> = (0..WIDTH * HEIGHT)
        .flat_map(|i| [PORTRAIT[i / WIDTH / 6 * 320 + i % WIDTH / 6], 128])
        .collect();
    let mut tap = Tap::open(&socket, FocalLength::default(), eye(Faces::default())).unwrap();
    while !publisher.attached() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let done = AtomicBool::new(false);
    let seen = std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut n = 0;
            while !done.load(Ordering::Relaxed) {
                n += 1;
                let _ = publisher.offer(&SourceFrame {
                    yuyv: &yuyv,
                    stride: WIDTH * 2,
                    v4l2_sequence: n,
                    capture_mono_ns: u64::from(n) * 1_000_000_000,
                    repeat: false,
                    content_hash: u64::from(n),
                });
            }
        });
        let look = |_| {
            let asked = Instant::now();
            (tap.next(&Config::default()), asked.elapsed())
        };
        let seen: Vec<_> = (0..3).map(look).collect();
        done.store(true, Ordering::Relaxed);
        seen
    });
    for (seen, took) in seen {
        // The engine starts over after a second without news.
        assert!(took < Duration::from_millis(950), "{took:?}");
        assert!(matches!(seen, Ok((_, None))), "{seen:?}");
    }
}

#[test]
fn a_break_in_the_pictures_chooses_nobody_else() {
    // Second review of 27.12.2026: every new tap began with an empty choice, also on air.
    let socket = std::env::temp_dir().join(format!("af-break-{}.sock", std::process::id()));
    let bind = || Publisher::bind(&socket, WIDTH as u32, HEIGHT as u32, None).unwrap();
    // The portrait twice, side by side.
    let yuyv: Vec<u8> = (0..WIDTH * HEIGHT)
        .flat_map(|i| match i % WIDTH / 720 {
            0 | 1 => [
                PORTRAIT[i / WIDTH / 6 * 320 + (i % WIDTH % 720 + 720) / 6],
                128,
            ],
            _ => [0, 128],
        })
        .collect();
    let (zoom, faces, config) = (FocalLength::default(), Faces::default(), Config::default());
    let eye = eye(faces.clone());
    let open = || Tap::open(&socket, zoom.clone(), eye.clone()).unwrap();
    let look = |tap: &mut Tap, publisher: &mut Publisher, ms: u64| {
        while !publisher.attached() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let offer = publisher.offer(&SourceFrame {
            yuyv: &yuyv,
            stride: WIDTH * 2,
            v4l2_sequence: ms as u32,
            capture_mono_ns: ms * 1_000_000,
            repeat: false,
            content_hash: ms,
        });
        assert!(matches!(offer, Offer::Published(_)), "{offer:?}");
        let sight = tap.next(&config).unwrap().1;
        assert!(matches!(sight, Some(Sight::Measured(_))), "{sight:?}");
        faces.shown(Activity::Holding, false).locked.unwrap()
    };

    let mut publisher = bind();
    let mut tap = open();
    let first = look(&mut tap, &mut publisher, 5000);
    faces.press();
    let chosen = look(&mut tap, &mut publisher, 5300);
    assert_eq!(chosen, 1 - first);

    drop(publisher);
    assert!(tap.next(&config).is_err());
    drop(tap);
    let mut publisher = bind();
    let mut tap = open();
    assert_eq!(look(&mut tap, &mut publisher, 8000), chosen);
}
