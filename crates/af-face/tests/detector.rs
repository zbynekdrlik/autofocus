use af_core::target::Face;
use af_face::person::People;
use af_face::{Detector, HEIGHT, WIDTH};

static PORTRAIT: &[u8] = include_bytes!("astronaut_320x180.gray");

#[test]
fn it_finds_the_face_where_it_is() {
    let faces = Detector::new().unwrap().find(PORTRAIT).unwrap();
    assert_eq!(faces.len(), 1, "{faces:?}");
    let f = faces[0];
    // Eyes and mouth are near (179, 43) in the small picture, six times that in the full one.
    assert!(
        (f.x - 1074.0).abs() < 60.0 && (f.y - 250.0).abs() < 60.0,
        "{f:?}"
    );
    assert!((120.0..320.0).contains(&f.width), "{f:?}");
}

#[test]
fn a_picture_without_a_face_gives_none() {
    let detector = Detector::new().unwrap();
    assert_eq!(detector.find(&[60; WIDTH * HEIGHT]).unwrap(), []);
    let stripes: Vec<u8> = (0..WIDTH * HEIGHT)
        .map(|i| if i % 16 < 8 { 20 } else { 200 })
        .collect();
    assert_eq!(detector.find(&stripes).unwrap(), []);
}

#[test]
fn a_picture_of_another_size_is_refused() {
    assert!(Detector::new().unwrap().find(&[0; 10]).is_err());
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
    assert_eq!(Detector::new().unwrap().find(&faceless()).unwrap(), []);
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

#[test]
fn around_a_known_face_it_finds_the_same_as_in_the_whole_picture() {
    let detector = Detector::new().unwrap();
    let whole = detector.find(PORTRAIT).unwrap();
    let (near, part) = detector.find_near(PORTRAIT, &whole[0]).unwrap().unwrap();
    assert!((part.x - whole[0].x).abs() < part.width / 2.0, "{part:?}");
    assert_eq!(near.len(), 1, "{near:?}");
    assert!(near[0].shared(&whole[0]) > 0.9, "{near:?} {whole:?}");
    let big = Face {
        width: 900.0,
        height: 1000.0,
        ..whole[0]
    };
    assert_eq!(detector.find_near(PORTRAIT, &big).unwrap(), None);
}
