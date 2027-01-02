//! Sharpness of a region of an 8-bit luma frame.

/// A region in pixels. `x`, `y` is its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Distance of the compared pixels for fine detail. Two, not one: less sensitive to sensor noise.
const FINE: usize = 2;
/// Distance for coarse detail, which stays when the picture is slightly out of focus.
const COARSE: usize = 8;
/// The noise is measured in blocks of this size: the smoothest ones show nothing else.
const BLOCK: usize = 12;
const SMOOTHEST: f64 = 0.1;
/// How much more noise the whole region has than its smoothest blocks, and how much more than that
/// may still be noise (cam5, 22.12.2026, bright and dark faces).
const WHOLE_NOISE: f64 = 1.85;
const MARGIN: f64 = 1.3;
/// Coarse detail that every lit face has, as a part of its squared brightness. A face without any
/// is blurred, whatever the ratio of the little that is left.
const CONTRAST: f64 = 0.02;
const DARKEST: f64 = 30.0;
/// Below this brightness there are only a few grey values, and their steps look like detail.
const BLACK: f64 = 10.0;

/// What a movement takes away one way and not the other is given back by this part (cam5,
/// 31.12.2026: with the lens in place, the sharpness of a preacher scatters least so).
const GIVEN_BACK: f64 = 0.5;

/// Something counted along the rows and along the columns.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ways {
    sideways: f64,
    upright: f64,
}

/// Fine detail in percent of coarse detail, without the sensor noise.
///
/// The amount of detail alone changes with every turn of a head and every change of light. Both
/// cancel out here, blur does not. On cam5 (31.12.2026) a face in focus has 22 to 27, and
/// completely blurred 0 to 1.
///
/// People move sideways, and that smears only the detail along the rows. The lens blurs both ways
/// alike. So the detail along the columns counts, and the difference tells the movement. Also the
/// other way round: of a nod, or of a curtain with upright edges only, half of the rest counts.
///
/// `None` when the region is too small or does not fit into `luma` with the given `stride`.
pub fn sharpness(luma: &[u8], stride: usize, region: Region) -> Option<f64> {
    let fine = gradient(luma, stride, region, FINE)?;
    let coarse = gradient(luma, stride, region, COARSE)?;
    let noise = noise(luma, stride, region);
    let rows = (region.y..region.y + region.height)
        .map(|y| &luma[y * stride + region.x..][..region.width]);
    let total: u64 = rows.flatten().map(|&p| u64::from(p)).sum();
    let light = total as f64 / (region.width * region.height) as f64;
    if light < BLACK {
        return Some(0.0);
    }
    let least = (CONTRAST * light * light + DARKEST) / 2.0;
    let part = |fine: f64, coarse: f64, noise: f64| {
        100.0 * (fine - MARGIN * noise).max(0.0) / ((coarse - noise).max(0.0) + least)
    };
    let sideways = part(fine.sideways, coarse.sideways, noise.sideways);
    let upright = part(fine.upright, coarse.upright, noise.upright);
    Some(upright + GIVEN_BACK * (upright - sideways).abs())
}

/// The gradient that the sensor noise alone makes in this region.
fn noise(luma: &[u8], stride: usize, region: Region) -> Ways {
    let (mut sideways, mut upright) = (Vec::new(), Vec::new());
    for y in (region.y..(region.y + region.height).saturating_sub(BLOCK)).step_by(BLOCK) {
        for x in (region.x..(region.x + region.width).saturating_sub(BLOCK)).step_by(BLOCK) {
            let block = Region {
                x,
                y,
                width: BLOCK,
                height: BLOCK,
            };
            if let Some(here) = gradient(luma, stride, block, 1) {
                sideways.push(here.sideways);
                upright.push(here.upright);
            }
        }
    }
    let smooth = |mut blocks: Vec<f64>| {
        blocks.sort_by(f64::total_cmp);
        let at = (blocks.len() as f64 * SMOOTHEST) as usize;
        WHOLE_NOISE * blocks.get(at).copied().unwrap_or(0.0)
    };
    Ways {
        sideways: smooth(sideways),
        upright: smooth(upright),
    }
}

/// Mean squared difference of pixels `reach` apart.
fn gradient(luma: &[u8], stride: usize, region: Region, reach: usize) -> Option<Ways> {
    let Region {
        x,
        y,
        width,
        height,
    } = region;
    if width <= reach || height <= reach || x.checked_add(width)? > stride {
        return None;
    }
    let end = y
        .checked_add(height)?
        .checked_sub(1)?
        .checked_mul(stride)?
        .checked_add(x + width)?;
    if end > luma.len() {
        return None;
    }
    let row = |r: usize| &luma[(y + r) * stride + x..][..width];
    let squares = |a: &[u8], b: &[u8]| -> u64 {
        a.iter()
            .zip(b)
            .map(|(&p, &q)| u64::from(p.abs_diff(q)).pow(2))
            .sum()
    };
    let sideways: u64 = (0..height).map(|r| squares(row(r), &row(r)[reach..])).sum();
    let upright: u64 = (reach..height)
        .map(|r| squares(row(r), row(r - reach)))
        .sum();
    Some(Ways {
        sideways: sideways as f64 / ((width - reach) * height) as f64,
        upright: upright as f64 / (width * (height - reach)) as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fine gradient, as the tests below count it.
    fn fine(luma: &[u8], stride: usize, region: Region) -> Option<f64> {
        gradient(luma, stride, region, FINE).map(|ways| ways.sideways + ways.upright)
    }

    const WHOLE: Region = Region {
        x: 0,
        y: 0,
        width: 8,
        height: 4,
    };

    #[test]
    fn a_flat_picture_has_no_sharpness() {
        assert_eq!(fine(&[90; 32], 8, WHOLE), Some(0.0));
    }

    #[test]
    fn a_vertical_edge_counts_only_horizontally() {
        let row = [0, 0, 0, 0, 10, 10, 10, 10];
        let luma: Vec<u8> = row.repeat(4);
        // Two of the six compared pairs in a row cross the edge.
        assert_eq!(fine(&luma, 8, WHOLE), Some(200.0 / 6.0));
    }

    #[test]
    fn a_horizontal_edge_counts_only_vertically() {
        let luma: Vec<u8> = [[0u8; 8], [0; 8], [10; 8], [10; 8]].concat();
        assert_eq!(fine(&luma, 8, WHOLE), Some(100.0));
    }

    #[test]
    fn pixels_outside_the_region_do_not_count() {
        let mut luma = vec![50u8; 10 * 6];
        let region = Region {
            x: 1,
            y: 1,
            width: 8,
            height: 4,
        };
        for (i, p) in luma.iter_mut().enumerate() {
            let (cx, cy) = (i % 10, i / 10);
            if cx == 0 || cx == 9 || cy == 0 || cy == 5 {
                *p = 255;
            }
        }
        assert_eq!(fine(&luma, 10, region), Some(0.0));
    }

    #[test]
    fn a_region_that_does_not_fit_is_refused() {
        let luma = [0u8; 32];
        for region in [
            Region { x: 1, ..WHOLE },
            Region { y: 1, ..WHOLE },
            Region { width: 2, ..WHOLE },
            Region { height: 2, ..WHOLE },
            Region {
                y: usize::MAX,
                ..WHOLE
            },
            Region {
                x: usize::MAX,
                ..WHOLE
            },
        ] {
            assert_eq!(fine(&luma, 8, region), None, "{region:?}");
        }
    }

    /// Checks of the given width and strength around grey: detail both ways, as a face has.
    fn checks(width: usize, strength: u8) -> Vec<u8> {
        (0..64 * 64)
            .map(|i| {
                if (i % 64 / width + i / 64 / width).is_multiple_of(2) {
                    120 - strength
                } else {
                    120 + strength
                }
            })
            .collect()
    }

    /// The mean of so many pixels on each side: what moves sideways while the shutter is open.
    fn smeared(luma: &[u8], reach: usize) -> Vec<u8> {
        (0..64 * 64)
            .map(|i| {
                let row = &luma[i / 64 * 64..][..64];
                let near = &row[(i % 64).saturating_sub(reach)..(i % 64 + reach + 1).min(64)];
                (near.iter().map(|&p| u32::from(p)).sum::<u32>() / near.len() as u32) as u8
            })
            .collect()
    }

    fn turned(luma: &[u8]) -> Vec<u8> {
        (0..64 * 64).map(|i| luma[i % 64 * 64 + i / 64]).collect()
    }

    const BIG: Region = Region {
        x: 0,
        y: 0,
        width: 64,
        height: 64,
    };

    #[test]
    fn contrast_and_light_cancel_out() {
        let low = sharpness(&checks(6, 30), 64, BIG).unwrap();
        let high = sharpness(&checks(6, 60), 64, BIG).unwrap();
        // Little contrast counts a little less: a blurred face has none at all.
        assert!((0.85..1.0).contains(&(low / high)), "{low} {high}");
    }

    /// The picture with the noise of a camera, the same on every run.
    fn noisy(luma: &[u8], strength: i32) -> Vec<u8> {
        let mut random = 7_u32;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            (random % (2 * strength as u32 + 1)) as i32 - strength
        };
        luma.iter()
            .map(|&p| (i32::from(p) + next()).clamp(0, 255) as u8)
            .collect()
    }

    #[test]
    fn a_nearly_black_region_is_not_sharp() {
        // A few grey values of a black stage, as in the recording of 22.12.2026.
        let black: Vec<u8> = (0..64 * 64)
            .map(|i| {
                if i / 64 > 20 && i % 64 / 6 % 2 == 0 {
                    6
                } else {
                    2
                }
            })
            .collect();
        let s = sharpness(&black, 64, BIG).unwrap();
        assert!(s < 12.0, "{s}");
    }

    #[test]
    fn noise_alone_is_not_sharp_however_strong_it_is() {
        // As a completely blurred face: a slow change of brightness and noise. On 22.12.2026 that
        // passed for sharp.
        let blurred: Vec<u8> = (0..64 * 64).map(|i| 80 + (i % 64) as u8 / 2).collect();
        for strength in [0, 2, 4, 6, 8] {
            for picture in [&blurred, &turned(&blurred)] {
                let s = sharpness(&noisy(picture, strength), 64, BIG).unwrap();
                assert!(s < 2.0, "{strength}: {s}");
            }
            let edges = sharpness(&noisy(&checks(12, 40), strength), 64, BIG).unwrap();
            assert!(edges > 12.0, "{strength}: {edges}");
        }
    }

    #[test]
    fn blur_lowers_it() {
        let sharp = checks(12, 60);
        // The lens blurs both ways.
        let blurred = turned(&smeared(&turned(&smeared(&sharp, 3)), 3));
        let (a, b) = (
            sharpness(&sharp, 64, BIG).unwrap(),
            sharpness(&blurred, 64, BIG).unwrap(),
        );
        assert!(b < 0.6 * a, "{a} {b}");
    }

    #[test]
    fn a_face_that_moves_sideways_is_not_out_of_focus() {
        // On 31.12.2026 the lens stood right on cam5 and went to and fro, because the preacher moved.
        let sharp = checks(12, 60);
        let read = |luma: &[u8]| sharpness(luma, 64, BIG).unwrap();
        let moving = read(&smeared(&sharp, 3)) / read(&sharp);
        assert!((0.85..1.4).contains(&moving), "{moving}");
        // Out of focus it reads as blurred, whether it moves or not.
        let blurred = turned(&smeared(&turned(&smeared(&sharp, 3)), 3));
        for picture in [&blurred, &smeared(&blurred, 3)] {
            let part = read(picture) / read(&sharp);
            assert!(part < 0.6, "{part}");
        }
    }

    #[test]
    fn a_nod_costs_no_more_than_half() {
        // It smears the other way, and then only the detail sideways is left.
        let sharp = checks(12, 60);
        let read = |luma: &[u8]| sharpness(luma, 64, BIG).unwrap();
        let nodding = read(&turned(&smeared(&turned(&sharp), 3))) / read(&sharp);
        assert!(nodding > 0.55, "{nodding}");
    }

    #[test]
    fn a_curtain_has_a_sharpness_too() {
        // A fixed area may show only upright edges, and the lens must find them.
        let stripes: Vec<u8> = (0..64 * 64)
            .map(|i| 60 + 120 * (i % 64 / 12 % 2) as u8)
            .collect();
        let read = |luma: &[u8]| sharpness(luma, 64, BIG).unwrap();
        let (sharp, blurred) = (read(&stripes), read(&smeared(&stripes, 3)));
        assert!(sharp > 10.0 && blurred < 0.6 * sharp, "{sharp} {blurred}");
    }

    #[test]
    fn a_movement_of_a_blurred_face_does_not_make_it_sharp() {
        // Nearly nothing is left sideways, so the difference of both ways is as large as it gets.
        let sharp = checks(12, 60);
        let blurred = turned(&smeared(&turned(&sharp), 5));
        let read = |luma: &[u8]| sharpness(luma, 64, BIG).unwrap();
        let part = read(&smeared(&blurred, 9)) / read(&sharp);
        assert!(part < 0.5, "{part}");
    }

    #[test]
    fn sensor_noise_alone_is_not_sharp() {
        assert_eq!(sharpness(&checks(1, 2), 64, BIG), Some(0.0));
    }
}
