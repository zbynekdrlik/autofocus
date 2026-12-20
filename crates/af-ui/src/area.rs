//! Moving and resizing the area inside the picture.

use af_api::config::{Area, HEIGHT, MIN_SIDE, WIDTH};

/// The area moved by picture pixels, kept inside the picture.
pub fn shifted(area: Area, dx: f64, dy: f64) -> Area {
    let place = |start: usize, by: f64, size: usize, limit: usize| {
        (start as f64 + by)
            .round()
            .clamp(0.0, (limit - size) as f64) as usize
    };
    Area {
        x: place(area.x, dx, area.width, WIDTH),
        y: place(area.y, dy, area.height, HEIGHT),
        ..area
    }
}

/// The area made bigger or smaller around its middle, kept inside the picture.
pub fn resized(area: Area, factor: f64) -> Area {
    let size = |old: usize, limit: usize| {
        (old as f64 * factor)
            .round()
            .clamp(MIN_SIDE as f64, limit as f64) as usize
    };
    let new = Area {
        x: 0,
        y: 0,
        width: size(area.width, WIDTH),
        height: size(area.height, HEIGHT),
    };
    let middle =
        |start: usize, old: usize, new: usize| start as f64 + (old as f64 - new as f64) / 2.0;
    shifted(
        new,
        middle(area.x, area.width, new.width),
        middle(area.y, area.height, new.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_api::config::Config;

    const AREA: Area = Area {
        x: 700,
        y: 300,
        width: 400,
        height: 500,
    };

    fn valid(area: Area) -> bool {
        Config {
            area,
            ..Config::default()
        }
        .check()
        .is_ok()
    }

    #[test]
    fn it_moves_and_stops_at_the_edges() {
        let moved = shifted(AREA, 100.4, -50.0);
        assert_eq!((moved.x, moved.y), (800, 250));
        let far = shifted(AREA, 5000.0, 5000.0);
        assert_eq!((far.x, far.y), (1520, 580));
        let back = shifted(AREA, -5000.0, -5000.0);
        assert_eq!((back.x, back.y), (0, 0));
    }

    #[test]
    fn it_resizes_around_its_middle() {
        let half = resized(AREA, 0.5);
        assert_eq!(
            (half.x, half.y, half.width, half.height),
            (800, 425, 200, 250)
        );
    }

    #[test]
    fn every_size_is_one_the_service_takes() {
        for factor in [0.01, 0.8, 1.25, 100.0] {
            for area in [AREA, shifted(AREA, 5000.0, 5000.0)] {
                assert!(valid(resized(area, factor)), "{factor}");
            }
        }
    }
}
