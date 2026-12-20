//! The best focus position from three sharpness measurements.

/// What three measurements around a position say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Peak {
    /// The sharpest position, computed.
    At(f64),
    /// The peak is too far away to compute; it lies towards larger (`1.0`) or smaller (`-1.0`)
    /// positions.
    Towards(f64),
    /// Sharpness does not depend on focus here.
    Flat,
}

/// How far from the middle, in probe widths, a computed peak is still trusted.
const TRUSTED_WIDTHS: f64 = 3.0;

/// Find the peak from the sharpness at `centre - probe`, `centre` and `centre + probe`.
///
/// Measured on cam5, sharpness follows `S0 / (1 + ((x - p) / g)^2)`. Its inverse is a parabola, so
/// three points give `p` without knowing `S0` or `g`. `noise` is the relative difference that says
/// nothing.
pub fn find_peak(centre: f64, probe: f64, sharpness: [f64; 3], noise: f64) -> Peak {
    let [below, middle, above] = sharpness;
    let high = below.max(middle).max(above);
    let low = below.min(middle).min(above);
    if low.is_nan() || low <= 0.0 || (high - low) / high < noise {
        return Peak::Flat;
    }
    let (a, b, c) = (1.0 / below, 1.0 / middle, 1.0 / above);
    let curvature = a - 2.0 * b + c;
    let offset = (a - c) / (2.0 * curvature);
    if curvature > 0.0 && offset.abs() <= TRUSTED_WIDTHS {
        Peak::At(centre + offset * probe)
    } else if above == below {
        Peak::Flat
    } else {
        Peak::Towards((above - below).signum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The microphone stand in the sweep of cam5 on 20.12.2026: focus, sharpness.
    const CAM5: [(f64, f64); 17] = [
        (0.857, 285.0),
        (0.859, 337.0),
        (0.861, 408.0),
        (0.863, 484.0),
        (0.865, 574.0),
        (0.867, 662.0),
        (0.869, 731.0),
        (0.871, 775.0),
        (0.873, 778.0),
        (0.875, 748.0),
        (0.877, 686.0),
        (0.879, 613.0),
        (0.881, 507.0),
        (0.883, 419.0),
        (0.885, 329.0),
        (0.887, 273.0),
        (0.889, 238.0),
    ];

    #[test]
    fn real_measurements_give_the_real_peak() {
        for i in 4..=12 {
            let s = [CAM5[i - 2].1, CAM5[i].1, CAM5[i + 2].1];
            let Peak::At(p) = find_peak(CAM5[i].0, 0.004, s, 0.03) else {
                panic!("no peak from {}", CAM5[i].0);
            };
            assert!((p - 0.8725).abs() < 0.003, "from {}: {p}", CAM5[i].0);
        }
    }

    #[test]
    fn far_from_the_peak_the_direction_is_right() {
        let curve = |x: f64| 1.0 / (1.0 + ((x - 0.9) / 0.01_f64).powi(2));
        for (centre, direction) in [(0.85, 1.0), (0.95, -1.0)] {
            let s = [curve(centre - 0.004), curve(centre), curve(centre + 0.004)];
            assert_eq!(find_peak(centre, 0.004, s, 0.03), Peak::Towards(direction));
        }
    }

    #[test]
    fn equal_or_useless_measurements_are_flat() {
        for s in [
            [100.0, 101.0, 100.0],
            [0.0, 50.0, 100.0],
            [f64::NAN, f64::NAN, f64::NAN],
            [100.0, 50.0, 100.0],
        ] {
            assert_eq!(find_peak(0.5, 0.004, s, 0.03), Peak::Flat, "{s:?}");
        }
    }
}
