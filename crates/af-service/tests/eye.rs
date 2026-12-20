//! The eye on a real portrait, made six times bigger.

use af_api::config::{Area, Config, HEIGHT, WIDTH};
use af_core::controller::Frame;
use af_core::sharpness::Region;
use af_service::eye::{Eye, Picture, Sight};

static PORTRAIT: &[u8] = include_bytes!("../../af-face/tests/astronaut_320x180.gray");

/// The portrait shifted to the left by `shift` pixels, or black.
struct Photo {
    shift: usize,
    black: bool,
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
    let (mut eye, mut photo) = (Eye::new().unwrap(), photo());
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
}

#[test]
fn without_a_face_it_measures_nothing() {
    let (mut eye, mut photo) = (Eye::new().unwrap(), photo());
    let config = Config::default();
    measured(eye.look(0, &mut photo, &config).unwrap());
    photo.black = true;
    measured(eye.look(300, &mut photo, &config).unwrap());
    // The place where the face was is still measured: there is nothing sharp.
    let nobody = Sight::NoFace { detail: Some(0.0) };
    assert_eq!(eye.look(900, &mut photo, &config).unwrap(), nobody);
}

#[test]
fn a_fixed_area_is_measured_as_it_is() {
    let (mut eye, mut photo) = (Eye::new().unwrap(), photo());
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
