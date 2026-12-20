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
