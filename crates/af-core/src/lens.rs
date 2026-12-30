//! How the lenses behave when they are zoomed. A new lens needs a value of [`Lens`] and its
//! answers here.

/// The lens on the camera. The camera does not always tell it, so it is a setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lens {
    /// LUMIX G VARIO 100-300 mm II on a Pocket 4K (cam5).
    #[default]
    Lumix100To300,
    /// Canon EF 24-105 mm f/4L IS II on a Pocket 6K (cam3).
    Canon24To105,
    /// The same behind a 0.64 reducer (Metabones) on a Pocket 4K (cam2): 15 to 67 mm.
    Canon24To105Reduced,
    /// Canon EF 70-200 mm f/2.8 on a Pocket 6K (cam6 and cam7).
    Canon70To200,
    /// Canon EF 16-35 mm f/4L IS USM on a Pocket 6K (cam1 or cam4, they change it).
    Canon16To35,
}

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
/// The lens of cam3 (24-105 mm), measured on 23.12.2026 on a still scene after touching the far end:
/// the mean of the two regions in the middle, good to about 0.01. At 105 mm only one of them had
/// detail, so that point is the way it went from 70 mm. It has no play.
const CANON_CURVE: [(f64, f64, f64); 5] = [
    (24.0, 0.864, 0.864),
    (35.0, 0.862, 0.862),
    (50.0, 0.862, 0.862),
    (70.0, 0.863, 0.863),
    (105.0, 0.874, 0.874),
];
/// The same lens behind the reducer of cam2, measured on 23.12.2026 with the place of the pastor at
/// 15 m. From 45 mm down the picture still got sharper at the very end of the focus, so the true
/// place is beyond it: there it can go no farther than 1.0.
const REDUCED_CURVE: [(f64, f64, f64); 2] = [(45.0, 1.0, 1.0), (67.0, 0.986, 0.986)];
/// There half of the sharpness is lost at about 0.0113 with 67 mm.
const REDUCED_WIDTH: f64 = 0.176;
/// The 70-200 on the stage of Poprad, measured on 30.12.2026 after touching the far end: 100, 105
/// and 200 mm on cam6 (there a face was sharp at 0.775), 70 and 140 mm on cam7, which is about 0.01
/// higher. The scale differs by up to 0.03 between two sweeps, so this is good to about that. Both
/// ways of the zoom were not compared.
const LONG_CURVE: [(f64, f64, f64); 4] = [
    (70.0, 0.780, 0.780),
    (100.0, 0.768, 0.768),
    (140.0, 0.770, 0.770),
    (200.0, 0.775, 0.775),
];
/// Half of its sharpness is lost at about 0.0065 with 200 mm, 0.02 with 100 mm and 0.045 with 70 mm,
/// at f/3.7: the same power as the others.
const LONG_WIDTH: f64 = 0.73;
/// The 16-35 on the stage of Poprad, measured on cam1 on 30.12.2026 after touching the far end:
/// 0.90 to 0.92 at both ends of the zoom. Between them nobody has measured.
const WIDE_CURVE: [(f64, f64, f64); 2] = [(16.0, 0.91, 0.91), (35.0, 0.91, 0.91)];
/// Half of its sharpness is lost at 0.085 with 16 mm and at 0.0375 with 35 mm. That is the first
/// power of the focal length, not the one of the others, and this part of the LUMIX.
const WIDE_WIDTH: f64 = 0.583;
const WIDE_NARROWER: f64 = 1.0;
/// Half of its sharpness is lost at 0.0083 with 105 mm, and at 0.017, 0.033, 0.07 and 0.11 with 70,
/// 50, 35 and 24 mm: the same power, and at the usual focal length this part of the other lens.
const CANON_WIDTH: f64 = 0.29;
/// Estimated from the two sharp ranges, not measured: the same way of a person moves its focus by
/// this part of what it is on the other lens.
const CANON_GAIN: f64 = 0.6;
/// The same for the 70-200, measured on a person on cam6 on 30.12.2026 (130 mm, size 1.2 to 1.5):
/// 1.7, somewhere between 1.3 and 2.1. This one keeps a walking person sharp over all of that, and
/// more would move the lens more with the jitter of the size.
const LONG_GAIN: f64 = 1.4;
/// The sensor of the 6K is so many times wider, so a face is that much smaller in the picture.
const CANON_SENSOR: f64 = 1.22;
/// At either end the scale of the Canon shifts by up to 0.04, and every place that was learnt is
/// wrong. Autofocus stays this far away from them.
const CANON_ENDS: f64 = 0.02;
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
    lens: Lens,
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

impl Lens {
    fn points(self) -> &'static [(f64, f64, f64)] {
        match self {
            Self::Lumix100To300 => &CURVE,
            Self::Canon24To105 => &CANON_CURVE,
            Self::Canon24To105Reduced => &REDUCED_CURVE,
            Self::Canon70To200 => &LONG_CURVE,
            Self::Canon16To35 => &WIDE_CURVE,
        }
    }

    /// Where autofocus may send the lens.
    pub fn ends(self) -> (f64, f64) {
        match self {
            Self::Lumix100To300 => (0.0, 1.0),
            Self::Canon24To105 | Self::Canon70To200 | Self::Canon16To35 => {
                (CANON_ENDS, 1.0 - CANON_ENDS)
            }
            // It is needed up to the far end, and that one always gives the same scale.
            Self::Canon24To105Reduced => (CANON_ENDS, 1.0),
        }
    }

    /// Whether the scale of the focus shifts when an end is touched.
    pub fn shifts(self) -> bool {
        self != Self::Lumix100To300
    }

    /// How far from [`Zoom::usual_place`] a face of the usual size may be sharp.
    pub fn unseen(self) -> f64 {
        match self {
            Self::Lumix100To300 => 0.06,
            // The scale shifts by up to 0.04, and the scene of cam3 was sharp from 0.79 to 0.90.
            Self::Canon24To105
            | Self::Canon24To105Reduced
            | Self::Canon70To200
            | Self::Canon16To35 => 0.09,
        }
    }

    /// `gain`, which belongs to the LUMIX, for this lens.
    pub fn gain(self, gain: f64) -> f64 {
        match self {
            Self::Lumix100To300 => gain,
            // On the 16-35 it is a guess too: chairs near the camera were sharp at 0.80 to 0.86.
            Self::Canon24To105 | Self::Canon24To105Reduced | Self::Canon16To35 => CANON_GAIN * gain,
            Self::Canon70To200 => LONG_GAIN * gain,
        }
    }

    /// The jitter of the part of the focus that goes with the size of a face. A lens that goes
    /// farther with the size makes more of the same 2 to 3 % of the detector.
    pub fn jitter(self) -> f64 {
        match self {
            Self::Canon70To200 => 0.002 * LONG_GAIN / CANON_GAIN,
            Self::Lumix100To300
            | Self::Canon24To105
            | Self::Canon24To105Reduced
            | Self::Canon16To35 => 0.002,
        }
    }

    /// [`by_size`] for this lens and its camera.
    pub fn by_size(self, size: f64, gain: f64) -> f64 {
        let size = match self {
            Self::Lumix100To300 | Self::Canon24To105Reduced => size,
            Self::Canon24To105 | Self::Canon70To200 | Self::Canon16To35 => CANON_SENSOR * size,
        };
        by_size(size, self.gain(gain))
    }

    /// How wide the sharp range is, compared with the LUMIX at the usual focal length.
    fn width(self, mm: f64) -> f64 {
        let width = (USUAL_MM / mm).powf(NARROWER);
        match self {
            Self::Lumix100To300 => width.clamp(0.2, 2.5),
            Self::Canon24To105 => (CANON_WIDTH * width).clamp(0.4, 8.0),
            Self::Canon24To105Reduced => (REDUCED_WIDTH * width).clamp(0.4, 8.0),
            Self::Canon70To200 => (LONG_WIDTH * width).clamp(0.2, 8.0),
            Self::Canon16To35 => (WIDE_WIDTH * (USUAL_MM / mm).powf(WIDE_NARROWER)).clamp(0.4, 8.0),
        }
    }
}

fn curve(points: &[(f64, f64, f64)], mm: f64, direction: Direction) -> f64 {
    let at = |p: &(f64, f64, f64)| match direction {
        Direction::In => p.1,
        Direction::Out => p.2,
    };
    let after = points.partition_point(|p| p.0 < mm);
    let (Some(b), Some(a)) = (points.get(after), points.get(after.wrapping_sub(1))) else {
        let end = if after == 0 { 0 } else { points.len() - 1 };
        return at(&points[end]);
    };
    at(a) + (at(b) - at(a)) * (mm - a.0) / (b.0 - a.0)
}

impl Zoom {
    pub fn new(lens: Lens) -> Self {
        Self {
            lens,
            ..Self::default()
        }
    }

    fn curve(&self, mm: f64, direction: Direction) -> f64 {
        curve(self.lens.points(), mm, direction)
    }

    /// Take a reading. Returns whether the focal length changed.
    pub fn read(&mut self, focal_length: f64) -> bool {
        let Some(old) = self.focal_length.replace(focal_length) else {
            self.turn = focal_length;
            self.bias = -self.curve(focal_length, Direction::In);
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
                self.bias += self.curve(old, Direction::In) - self.curve(old, new);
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
            self.curve(mm, self.direction.unwrap_or(Direction::In)) + self.bias
        })
    }

    /// The lens position where a face of the usual size should be sharp. `None` for another lens
    /// than the one that was measured.
    pub fn usual_place(&self) -> Option<f64> {
        let (told, face) = match self.lens {
            Lens::Lumix100To300 => (98.0..=305.0, FACE),
            // Measured on the scene, not on a face.
            Lens::Canon24To105 => (23.0..=107.0, 0.0),
            Lens::Canon24To105Reduced => (14.0..=69.0, 0.0),
            Lens::Canon70To200 => (68.0..=205.0, 0.0),
            Lens::Canon16To35 => (15.0..=36.0, 0.0),
        };
        let mm = self.focal_length.filter(|mm| told.contains(mm))?;
        let place = match self.direction {
            Some(direction) => self.curve(mm, direction),
            None => (self.curve(mm, Direction::In) + self.curve(mm, Direction::Out)) / 2.0,
        };
        Some(place + face)
    }

    /// How much coarser the detail of a face gets by zooming in, compared with the usual focal
    /// length: multiply its sharpness by this.
    pub fn coarser(&self) -> f64 {
        self.focal_length
            .map_or(1.0, |mm| (mm / USUAL_MM).powf(COARSER))
    }

    /// How wide the sharp range is, compared with the usual focal length.
    pub fn width(&self) -> f64 {
        self.focal_length.map_or(1.0, |mm| self.lens.width(mm))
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
    fn the_long_canon_is_sharp_on_the_stage_of_poprad() {
        // 30.12.2026: a face at 200 mm, the guitar at 100 mm, the stage at 70 mm.
        for (mm, focus) in [(200.0, 0.775), (100.0, 0.766), (70.0, 0.79)] {
            let mut zoom = Zoom::new(Lens::Canon70To200);
            zoom.read(mm);
            let place = zoom.usual_place().unwrap();
            assert!((place - focus).abs() < 0.012, "{mm}: {place}");
        }
    }

    #[test]
    fn the_wide_canon_is_sharp_on_the_stage_and_as_wide_as_measured() {
        // cam1, 30.12.2026, 19:50 and 19:58 CET: half of the sharpness was lost this far away.
        for (mm, half) in [(16.0, 0.085), (35.0, 0.0375)] {
            let mut zoom = Zoom::new(Lens::Canon16To35);
            zoom.read(mm);
            assert!((zoom.usual_place().unwrap() - 0.91).abs() < 0.01);
            let width = 0.015 * zoom.width();
            assert!((width / half - 1.0).abs() < 0.06, "{mm}: {width}");
        }
        let mut zoom = Zoom::new(Lens::Canon16To35);
        zoom.read(70.0);
        assert_eq!(zoom.usual_place(), None);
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
