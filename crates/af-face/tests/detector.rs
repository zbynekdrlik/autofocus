use af_core::target::Face;
use af_face::known::{Cut, Recogniser};
use af_face::person::People;
use af_face::{Detector, Found, HEIGHT, SHRINK, View, WIDTH};

static PORTRAIT: &[u8] = include_bytes!("astronaut_320x180.gray");

fn whole(grey: &[u8]) -> Vec<Found> {
    let detector = Detector::new().unwrap();
    detector.find(&View::whole(SHRINK), grey).unwrap()
}

/// The portrait six times bigger, with the head turned upside by `turn` and brighter by `light`.
fn cut(turn: f64, light: f64) -> Cut {
    let found = whole(PORTRAIT)[0];
    let (middle_x, middle_y) = (found.face.x, found.face.y);
    let (sin, cos) = turn.sin_cos();
    let points = found.points.map(|[x, y]| {
        let (x, y) = (f64::from(x) - middle_x, f64::from(y) - middle_y);
        [
            (middle_x + x * cos - y * sin) as f32,
            (middle_y + x * sin + y * cos) as f32,
        ]
    });
    let mut cut = Cut::new(Found { points, ..found }, 1920, 1080).unwrap();
    let r = cut.region;
    let at = |x: f64, y: f64| {
        let (x, y) = (x - middle_x, y - middle_y);
        let (u, v) = (middle_x + x * cos + y * sin, middle_y - x * sin + y * cos);
        let (u, v) = ((u / 6.0 - 0.5).max(0.0), (v / 6.0 - 0.5).max(0.0));
        let (a, b) = (u as usize, v as usize);
        let grey = |a: usize, b: usize| f64::from(PORTRAIT[b * WIDTH + a]);
        let row = |b| grey(a, b) * (1.0 - u.fract()) + grey(a + 1, b) * u.fract();
        (row(b) * (1.0 - v.fract()) + row(b + 1) * v.fract()) * light
    };
    let rows = r.y..r.y + r.height;
    cut.luma = rows
        .flat_map(|y| (r.x..r.x + r.width).map(move |x| (x, y)))
        .map(|(x, y)| at(x as f64, y as f64) as u8)
        .collect();
    cut
}

/// The same face with the head on one side and in a quarter of the light gives the same print.
#[test]
fn a_face_is_known_again() {
    let recogniser = Recogniser::new().unwrap();
    let print = |turn, light| recogniser.look(&cut(turn, light)).unwrap().print;
    let first = print(0.0, 1.0);
    let alike = |other: [f32; 128]| first.iter().zip(&other).map(|(a, b)| a * b).sum::<f32>();
    assert!((alike(first) - 1.0).abs() < 1e-3);
    for (turn, light) in [(0.3, 1.0), (-0.3, 1.0), (0.0, 0.25)] {
        let alike = alike(print(turn, light));
        assert!(alike > 0.7, "{turn} {light}: {alike}");
    }
    // Something else in the same place is somebody else.
    let mut other = cut(0.0, 1.0);
    let (width, height) = (other.region.width, other.region.height);
    other.luma = (0..width * height)
        .map(|i| ((i % width / 9 + i / width / 7) % 5 * 50) as u8)
        .collect();
    let alike = alike(recogniser.look(&other).unwrap().print);
    assert!(alike < 0.4, "{alike}");
    other.luma.pop();
    assert!(recogniser.look(&other).is_err());
}

/// A face at the edge is not whole, so it does not show what somebody looks like.
#[test]
fn a_face_that_is_cut_off_is_no_good_look() {
    let found = whole(PORTRAIT)[0];
    let by = found.face.x as f32 - 40.0;
    let points = found.points.map(|[x, y]| [x - by, y]);
    let mut cut = Cut::new(Found { points, ..found }, 1920, 1080).unwrap();
    cut.luma = vec![90; cut.region.width * cut.region.height];
    assert_eq!(cut.region.x, 0);
    assert!(!Recogniser::new().unwrap().look(&cut).unwrap().good);
}

/// Before the slow recogniser it is known whether a look at the face is worth it.
#[test]
fn a_blurred_a_turned_and_a_cut_off_face_are_not_clear() {
    assert!(cut(0.0, 1.0).is_clear());
    let mut blurred = cut(0.0, 1.0);
    let (width, height) = (blurred.region.width, blurred.region.height);
    blurred.luma = (0..width * height)
        .map(|i| (100 + 60 * (i % width) / width) as u8)
        .collect();
    assert!(!blurred.is_clear());

    let found = whole(PORTRAIT)[0];
    let again = |points| {
        let mut other = Cut::new(Found { points, ..found }, 1920, 1080).unwrap();
        other.luma = vec![0; other.region.width * other.region.height];
        for (i, value) in other.luma.iter_mut().enumerate() {
            *value = (i % 7 * 36) as u8;
        }
        other.is_clear()
    };
    assert!(again(found.points));
    let mut profile = found.points;
    profile[2][0] += 0.8 * (profile[1][0] - profile[0][0]);
    assert!(!again(profile));
    let by = found.face.x as f32 - 40.0;
    assert!(!again(found.points.map(|[x, y]| [x - by, y])));
}

/// The finest view the face fits in, always inside the picture and of the same small size.
#[test]
fn the_view_around_a_face_is_as_fine_as_it_fits() {
    for (width, shrink) in [(60.0, 2), (120.0, 2), (180.0, 3), (400.0, 6)] {
        for (x, y) in [
            (960.0, 540.0),
            (10.0, 5.0),
            (1915.0, 1075.0),
            (300.0, 900.0),
        ] {
            let face = Face {
                x,
                y,
                width,
                height: 1.3 * width,
            };
            let view = View::around(&face);
            assert_eq!(view.shrink, shrink, "{face:?}");
            assert!(view.contains(x, y), "{face:?} {view:?}");
            let r = view.region;
            assert!(r.x + r.width <= 1920 && r.y + r.height <= 1080, "{view:?}");
            let (columns, rows) = view.size();
            assert!(columns <= 320 && rows <= 192, "{view:?}");
        }
    }
}

#[test]
fn it_finds_the_face_where_it_is() {
    let faces = whole(PORTRAIT);
    assert_eq!(faces.len(), 1, "{faces:?}");
    let f = faces[0].face;
    // Eyes and mouth are near (179, 43) in the small picture, six times that in the full one.
    assert!(
        (f.x - 1074.0).abs() < 60.0 && (f.y - 250.0).abs() < 60.0,
        "{f:?}"
    );
    assert!((120.0..320.0).contains(&f.width), "{f:?}");
}

#[test]
fn a_picture_without_a_face_gives_none() {
    assert_eq!(whole(&[60; WIDTH * HEIGHT]), []);
    let stripes: Vec<u8> = (0..WIDTH * HEIGHT)
        .map(|i| if i % 16 < 8 { 20 } else { 200 })
        .collect();
    assert_eq!(whole(&stripes), []);
}

#[test]
fn a_picture_of_another_size_is_refused() {
    let detector = Detector::new().unwrap();
    assert!(detector.find(&View::whole(SHRINK), &[0; 10]).is_err());
}

/// The portrait with something dark in front of the face: a person whose face is not seen.
fn faceless() -> Vec<u8> {
    let mut picture = PORTRAIT.to_vec();
    for (i, p) in picture.iter_mut().enumerate() {
        let (x, y) = ((i % WIDTH) as f64, (i / WIDTH) as f64);
        if ((x - 179.0) / 22.0).powi(2) + ((y - 42.0) / 28.0).powi(2) < 1.0 {
            *p = 40;
        }
    }
    picture
}

#[test]
fn a_person_is_found_with_and_without_a_face() {
    let people = People::new().unwrap();
    assert_eq!(whole(&faceless()), []);
    for picture in [PORTRAIT.to_vec(), faceless()] {
        let found = people.find(&picture).unwrap();
        // The surest one; the helmet beside her may pass for another person.
        let p = found[0];
        assert!((p.x - 1074.0).abs() < 250.0 && p.width > 400.0, "{p:?}");
        assert!(p.y - p.height / 2.0 < 250.0, "{p:?}");
    }
}

#[test]
fn nobody_is_found_in_an_empty_picture() {
    let people = People::new().unwrap();
    assert_eq!(people.find(&[60; WIDTH * HEIGHT]).unwrap(), []);
    assert!(people.find(&[0; 10]).is_err());
}

/// The eyes, the nose and the mouth are where they are in the portrait.
#[test]
fn it_tells_where_the_eyes_the_nose_and_the_mouth_are() {
    let [left, right, nose, mouth_left, mouth_right] = whole(PORTRAIT)[0].points;
    assert!(left[0] < nose[0] && nose[0] < right[0], "{left:?} {nose:?}");
    assert!(left[1] < nose[1] && right[1] < nose[1], "{left:?} {nose:?}");
    assert!(nose[1] < mouth_left[1] && nose[1] < mouth_right[1]);
    assert!(mouth_left[0] < mouth_right[0]);
}

/// In a part of the picture the face is where it is in the whole one.
#[test]
fn a_part_of_the_picture_has_the_face_at_the_same_place() {
    let first = whole(PORTRAIT)[0].face;
    // The portrait is only this big, so it is taken for a picture twice as big as itself.
    let view = View::around(&Face {
        x: 358.0,
        y: 86.0,
        width: first.width / 3.0,
        height: first.height / 3.0,
    });
    assert_eq!(view.shrink, 2);
    let (width, height) = view.size();
    let r = view.region;
    let grey: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x + r.x / 2, y + r.y / 2)))
        .map(|(x, y)| {
            PORTRAIT
                .get(y * WIDTH + x)
                .copied()
                .filter(|_| x < WIDTH)
                .unwrap_or(0)
        })
        .collect();
    let found = Detector::new().unwrap().find(&view, &grey).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let f = found[0].face;
    assert!(
        (f.x - first.x / 3.0).abs() < 8.0 && (f.y - first.y / 3.0).abs() < 8.0,
        "{f:?}"
    );
}

/// Third review of 27.12.2026: the contrast is made even before the detail is measured, so a soft face
/// passed for a clear one, and nobody is known by a soft face.
#[test]
fn a_soft_face_is_not_clear_whatever_its_contrast() {
    let sharp = cut(0.0, 1.0);
    let (width, height) = (sharp.region.width, sharp.region.height);
    let mut soft = sharp.clone();
    let step = width as f32 / 112.0;
    // Waves of 34 points of the upright face: soft, but with all the contrast.
    let wave = |x: usize| (x as f32 / step / 34.0 * std::f32::consts::TAU).sin();
    soft.luma = (0..width * height)
        .map(|i| (120.0 + 100.0 * wave(i % width)) as u8)
        .collect();
    assert!(!soft.is_clear());
    let mut fine = sharp;
    let period = (4.0 * step) as usize;
    fine.luma = (0..width * height)
        .map(|i| {
            if i % width % period < period / 2 {
                60
            } else {
                200
            }
        })
        .collect();
    assert!(fine.is_clear());
}
