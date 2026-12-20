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
    zooming_out: bool,
}

impl Zoom {
    /// Take a reading. Returns whether the focal length changed.
    pub fn read(&mut self, focal_length: f64) -> bool {
        let Some(old) = self.focal_length.replace(focal_length) else {
            self.turn = focal_length;
            return false;
        };
        let back = if self.zooming_out {
            focal_length - self.turn
        } else {
            self.turn - focal_length
        };
        if back >= TURNED_MM {
            self.zooming_out = !self.zooming_out;
            self.turn = focal_length;
        } else if back < 0.0 {
            self.turn = focal_length;
        }
        old != focal_length
    }

    /// The part of the focus position that belongs to the zoom. Only differences count.
    pub fn focus(&self) -> f64 {
        let Some(mm) = self.focal_length else {
            return 0.0;
        };
        let at = |p: &(f64, f64, f64)| if self.zooming_out { p.2 } else { p.1 };
        let after = CURVE.partition_point(|p| p.0 < mm);
        let (Some(b), Some(a)) = (CURVE.get(after), CURVE.get(after.wrapping_sub(1))) else {
            let end = if after == 0 { 0 } else { CURVE.len() - 1 };
            return at(&CURVE[end]);
        };
        at(a) + (at(b) - at(a)) * (mm - a.0) / (b.0 - a.0)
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

    #[test]
    fn the_direction_chooses_the_curve() {
        let zoomed_in = after(&[103.0, 150.0, 200.0]).focus();
        let zoomed_out = after(&[290.0, 230.0, 200.0]).focus();
        assert!((zoomed_in - 0.8961).abs() < 1e-9);
        assert!((zoomed_out - 0.9090).abs() < 1e-9);
    }

    #[test]
    fn a_step_of_one_millimetre_does_not_turn_the_direction() {
        let zoom = after(&[103.0, 200.0, 199.0, 200.0, 199.0]);
        assert!((zoom.focus() - 0.8960).abs() < 0.0002);
        let turned = after(&[103.0, 200.0, 199.0, 198.0]);
        assert!(turned.focus() > 0.908);
    }

    #[test]
    fn between_and_beyond_the_measured_points_it_stays_sensible() {
        assert!((after(&[100.0, 175.0]).focus() - 0.8934).abs() < 0.0002);
        assert_eq!(after(&[60.0]).focus(), 0.8929);
        assert_eq!(after(&[300.0]).focus(), 0.8954);
        assert_eq!(Zoom::default().focus(), 0.0);
    }

    #[test]
    fn a_long_zoom_has_a_narrow_range() {
        assert_eq!(after(&[150.0]).width(), 1.0);
        let long = after(&[290.0]).width();
        assert!((0.28..0.32).contains(&long), "{long}");
        assert_eq!(Zoom::default().width(), 1.0);
    }
}
