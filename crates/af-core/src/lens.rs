//! How this lens behaves when it is zoomed.

/// The lens of cam5 (100-300 mm), measured on 20.12.2026 on a still target at the distance of the
/// pulpit: focal length, sharpest focus position after zooming in, and after zooming out. The zoom
/// has play, so the two differ. The last point was measured once for both.
const CURVE: [(f64, f64, f64); 6] = [
    (103.0, 0.8929, 0.8941),
    (150.0, 0.8914, 0.9012),
    (171.0, 0.8930, 0.9050),
    (200.0, 0.8961, 0.9090),
    (231.0, 0.8986, 0.9100),
    (290.0, 0.8954, 0.8954),
];
/// The sharp range gets narrower with this power of the focal length: half of the sharpness was
/// lost at 0.012 with 103 mm, 0.005 with 150 mm and 0.002 with 290 mm.
const NARROWER: f64 = 1.8;
/// How much coarser the detail of a face gets with the focal length (power): 0 = not at all. A
/// person who comes nearer has 1.5, but whether zooming does the same nobody has measured, and a
/// still target on cam5 did not show it. A wrong guess leaves the picture blurred after a zoom, so
/// it stays 0 until it is measured on a face from the `sharp face` lines of the log (issue #1).
const COARSER: f64 = 0.0;
/// Face sizes are in pixels for each millimetre of focal length. At the lectern of cam5 it is this.
pub const USUAL_SIZE: f64 = 1.3;
/// How the focus changes with the size: per doubling from the usual one, and how fast that gets
/// less for a person who comes close. Measured on 22.12.2026 from size 1.3 to 5.0; the first part
/// also on 20.12.2026.
const NEARER: f64 = 0.73;
/// Where a face of the usual size was sharp, against the curve of the still target. It held on two
/// days with the camera switched off between them.
const FACE: f64 = -0.0074;

/// The part of the focus position that belongs to the distance, 0 at the usual size. `gain` is the
/// change for a doubling near it.
pub fn by_size(size: f64, gain: f64) -> f64 {
    let bigger = size / USUAL_SIZE - 1.0;
    gain * bigger / (1.0 + NEARER * bigger.max(0.0))
}

/// The focal length at which the width of the estimator was measured.
const USUAL_MM: f64 = 150.0;
/// Focal lengths are whole millimetres. A smaller change says nothing about the direction.
const TURNED_MM: f64 = 2.0;

/// The zoom as it was read last, and where it came from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Zoom {
    focal_length: Option<f64>,
    /// The farthest focal length in the direction of the last movement.
    turn: f64,
    /// Not known before the first movement.
    direction: Option<Direction>,
    /// Added to the curve, so that learning the first reading or the direction moves nothing.
    bias: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Direction {
    In,
    Out,
}

fn curve(mm: f64, direction: Direction) -> f64 {
    let at = |p: &(f64, f64, f64)| match direction {
        Direction::In => p.1,
        Direction::Out => p.2,
    };
    let after = CURVE.partition_point(|p| p.0 < mm);
    let (Some(b), Some(a)) = (CURVE.get(after), CURVE.get(after.wrapping_sub(1))) else {
        let end = if after == 0 { 0 } else { CURVE.len() - 1 };
        return at(&CURVE[end]);
    };
    at(a) + (at(b) - at(a)) * (mm - a.0) / (b.0 - a.0)
}

impl Zoom {
    /// Take a reading. Returns whether the focal length changed.
    pub fn read(&mut self, focal_length: f64) -> bool {
        let Some(old) = self.focal_length.replace(focal_length) else {
            self.turn = focal_length;
            self.bias = -curve(focal_length, Direction::In);
            return false;
        };
        let moved = focal_length - self.turn;
        let forward = match self.direction {
            Some(Direction::In) => moved,
            Some(Direction::Out) => -moved,
            None => -moved.abs(),
        };
        if forward <= -TURNED_MM {
            let new = if moved > 0.0 {
                Direction::In
            } else {
                Direction::Out
            };
            if self.direction.is_none() {
                // The lens was on this curve all the time.
                self.bias += curve(old, Direction::In) - curve(old, new);
            }
            self.direction = Some(new);
            self.turn = focal_length;
        } else if forward > 0.0 {
            self.turn = focal_length;
        }
        old != focal_length
    }

    /// The part of the focus position that belongs to the zoom: 0 at the first reading. Only
    /// differences count.
    pub fn focus(&self) -> f64 {
        self.focal_length.map_or(0.0, |mm| {
            curve(mm, self.direction.unwrap_or(Direction::In)) + self.bias
        })
    }

    /// The lens position where a face of the usual size should be sharp. `None` for another lens
    /// than the one that was measured.
    pub fn usual_place(&self) -> Option<f64> {
        let mm = self.focal_length.filter(|mm| (98.0..=305.0).contains(mm))?;
        let place = match self.direction {
            Some(direction) => curve(mm, direction),
            None => (curve(mm, Direction::In) + curve(mm, Direction::Out)) / 2.0,
        };
        Some(place + FACE)
    }

    /// How much coarser the detail of a face gets by zooming in, compared with the usual focal
    /// length: multiply its sharpness by this.
    pub fn coarser(&self) -> f64 {
        self.focal_length
            .map_or(1.0, |mm| (mm / USUAL_MM).powf(COARSER))
    }

    /// How wide the sharp range is, compared with the usual focal length.
    pub fn width(&self) -> f64 {
        self.focal_length
            .map_or(1.0, |mm| (USUAL_MM / mm).powf(NARROWER).clamp(0.2, 2.5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(readings: &[f64]) -> Zoom {
        let mut zoom = Zoom::default();
        for &mm in readings {
            zoom.read(mm);
        }
        zoom
    }

    /// How far the focus moves from the first of two states to the second.
    fn way(from: &[f64], to: &[f64]) -> f64 {
        let mut zoom = after(from);
        let start = zoom.focus();
        for &mm in to {
            zoom.read(mm);
        }
        zoom.focus() - start
    }

    #[test]
    fn a_near_face_changes_the_focus_less_and_less() {
        let shift = |size| by_size(size, -0.095);
        assert_eq!(shift(USUAL_SIZE), 0.0);
        // Measured on 22.12.2026 at 103 mm: 0.067 from size 1.28 to 3.23 and 0.084 to 5.02.
        assert!((shift(1.28) - shift(3.23) - 0.067).abs() < 0.006);
        assert!((shift(1.28) - shift(5.02) - 0.084).abs() < 0.008);
    }

    #[test]
    fn the_usual_place_is_where_faces_were_sharp() {
        // The preacher at the lectern, 22.12.2026, sizes 1.31 to 1.44.
        for (readings, focus) in [
            (&[120.0, 103.0][..], 0.8812),
            (&[103.0, 205.0], 0.8855),
            (&[205.0, 290.0], 0.8889),
        ] {
            let place = after(readings).usual_place().unwrap();
            assert!((place - focus).abs() < 0.01, "{readings:?}: {place}");
        }
        assert_eq!(after(&[50.0]).usual_place(), None);
    }

    #[test]
    fn the_direction_chooses_the_curve() {
        assert!((way(&[103.0, 150.0], &[200.0]) - (0.8961 - 0.8914)).abs() < 1e-9);
        assert!((way(&[290.0, 231.0], &[200.0]) - (0.9090 - 0.9100)).abs() < 1e-9);
        // Turning round at 200 mm costs the play.
        assert!((way(&[103.0, 200.0], &[198.0]) - 0.0128).abs() < 0.0003);
    }

    #[test]
    fn a_step_of_one_millimetre_does_not_turn_the_direction() {
        let jitter = [199.0, 200.0, 199.0, 200.0, 199.0];
        assert!(way(&[103.0, 200.0], &jitter).abs() < 0.0003);
        assert!(way(&[200.0], &jitter).abs() < 0.0003);
    }

    #[test]
    fn learning_the_direction_moves_nothing() {
        // Switched on at 200 mm, reached by zooming in or out, nobody knows.
        for (to, want) in [(197.0, 0.0), (203.0, 0.0003)] {
            let moved = way(&[200.0], &[to]);
            assert!((moved - want).abs() < 0.0006, "{to}: {moved}");
        }
    }

    #[test]
    fn the_first_reading_is_the_start_and_beyond_the_points_it_stays() {
        assert_eq!(after(&[200.0]).focus(), 0.0);
        assert_eq!(Zoom::default().focus(), 0.0);
        assert_eq!(way(&[60.0], &[90.0]), 0.0);
        assert_eq!(way(&[295.0], &[300.0]), 0.0);
    }

    #[test]
    fn a_long_zoom_has_a_narrow_range() {
        assert_eq!(after(&[150.0]).width(), 1.0);
        let long = after(&[290.0]).width();
        assert!((0.28..0.32).contains(&long), "{long}");
        assert_eq!(Zoom::default().width(), 1.0);
    }
}
