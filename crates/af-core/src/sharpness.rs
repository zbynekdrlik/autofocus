//! Sharpness of a region of an 8-bit luma frame.

/// A region in pixels. `x`, `y` is its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Distance of the compared pixels. Two, not one: it is less sensitive to sensor noise.
const REACH: usize = 2;

/// Mean squared luma gradient, horizontal plus vertical.
///
/// `None` when the region is too small or does not fit into `luma` with the given `stride`.
pub fn sharpness(luma: &[u8], stride: usize, region: Region) -> Option<f64> {
    let Region {
        x,
        y,
        width,
        height,
    } = region;
    if width <= REACH || height <= REACH || x.checked_add(width)? > stride {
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
    let horizontal: u64 = (0..height).map(|r| squares(row(r), &row(r)[REACH..])).sum();
    let vertical: u64 = (REACH..height)
        .map(|r| squares(row(r), row(r - REACH)))
        .sum();
    Some(
        horizontal as f64 / ((width - REACH) * height) as f64
            + vertical as f64 / (width * (height - REACH)) as f64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: Region = Region {
        x: 0,
        y: 0,
        width: 8,
        height: 4,
    };

    #[test]
    fn a_flat_picture_has_no_sharpness() {
        assert_eq!(sharpness(&[90; 32], 8, WHOLE), Some(0.0));
    }

    #[test]
    fn a_vertical_edge_counts_only_horizontally() {
        let row = [0, 0, 0, 0, 10, 10, 10, 10];
        let luma: Vec<u8> = row.repeat(4);
        // Two of the six compared pairs in a row cross the edge.
        assert_eq!(sharpness(&luma, 8, WHOLE), Some(200.0 / 6.0));
    }

    #[test]
    fn a_horizontal_edge_counts_only_vertically() {
        let luma: Vec<u8> = [[0u8; 8], [0; 8], [10; 8], [10; 8]].concat();
        assert_eq!(sharpness(&luma, 8, WHOLE), Some(100.0));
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
        assert_eq!(sharpness(&luma, 10, region), Some(0.0));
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
            assert_eq!(sharpness(&luma, 8, region), None, "{region:?}");
        }
    }
}
