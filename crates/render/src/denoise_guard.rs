//! Geometry-aware compositor for externally denoised HDR RGB. The caller
//! keeps original color and alpha immutable. This component never invokes a
//! denoiser and never changes the render default.
#[derive(Clone, Copy, Debug)]
pub struct GuidePixel {
    /// World-space occurrence/material identity; zero denotes background.
    pub surface: u32,
    pub depth: f32,
    pub normal: [f32; 3],
}

#[derive(PartialEq, Eq, Debug)]
pub enum GuardError {
    Shape,
    InvalidColor,
    InvalidAlpha,
    InvalidGuide,
}

pub fn protect(
    dimensions: [usize; 2],
    master: &[[f32; 3]],
    filtered: &[[f32; 3]],
    associated_alpha: Option<&[f32]>,
    guide: Option<&[GuidePixel]>,
) -> Result<Vec<[f32; 3]>, GuardError> {
    let [width, height] = dimensions;
    let n = width
        .checked_mul(height)
        .filter(|n| (1..=33_554_432).contains(n))
        .ok_or(GuardError::Shape)?;
    if master.len() != n
        || filtered.len() != n
        || guide.is_some_and(|g| g.len() != n)
        || associated_alpha.is_some_and(|a| a.len() != n)
    {
        return Err(GuardError::Shape);
    }
    if master.iter().flatten().any(|v| !v.is_finite() || *v < 0.)
        || filtered.iter().flatten().any(|v| !v.is_finite())
    {
        return Err(GuardError::InvalidColor);
    }
    let mut sparse = false;
    if let Some(alpha) = associated_alpha {
        let mut solid = 0;
        for (c, a) in master.iter().zip(alpha) {
            if !a.is_finite() || !(0. ..=1.).contains(a) || (*a == 0. && c.iter().any(|c| *c != 0.))
            {
                return Err(GuardError::InvalidAlpha);
            }
            if *a == 1. {
                solid += 1;
            }
        }
        sparse = 5 * solid < n;
    }
    let Some(guide) = guide else {
        return Ok(master.to_vec());
    };
    if sparse {
        return Ok(master.to_vec());
    }
    if guide.iter().any(|g| {
        g.surface != 0
            && (!g.depth.is_finite()
                || g.depth <= 0.
                || g.normal.iter().any(|v| !v.is_finite())
                || ((g.normal.iter().map(|v| v * v).sum::<f32>()) - 1.).abs() > 0.015)
    }) {
        return Err(GuardError::InvalidGuide);
    }
    let mut levels = vec![3u8; n];
    for i in 0..n {
        if associated_alpha.is_some_and(|a| a[i] < 1.) {
            levels[i] = 0;
        }
        let g = guide[i];
        let near = [
            if i % width + 1 < width {
                Some(i + 1)
            } else {
                None
            },
            if i / width + 1 < height {
                Some(i + width)
            } else {
                None
            },
        ];
        for j in near.into_iter().flatten() {
            let h = guide[j];
            let valid_pair = g.surface != 0 && h.surface != 0;
            let dot = || {
                g.normal
                    .iter()
                    .zip(h.normal)
                    .map(|(x, y)| x * y)
                    .sum::<f32>()
            };
            if g.surface != h.surface
                || (valid_pair
                    && ((g.depth - h.depth).abs() > 0.035 * g.depth.min(h.depth) || dot() < 0.86))
            {
                levels[i] = 0;
                levels[j] = 0;
            }
        }
    }
    for band in [0u8, 1] {
        // Only propagate the value of the previous band; no travelling the full row.
        for i in 0..n {
            if levels[i] != band {
                continue;
            }
            let x = i % width;
            let y = i / width;
            let neighbors = [
                (x > 0).then(|| i - 1),
                (x + 1 < width).then(|| i + 1),
                (y > 0).then(|| i - width),
                (y + 1 < height).then(|| i + width),
            ];
            for j in neighbors.into_iter().flatten() {
                levels[j] = levels[j].min(band + 1);
            }
        }
    }
    let lut = [0.0, 0.4, 0.75, 1.0];
    Ok(master
        .iter()
        .zip(filtered)
        .zip(levels)
        .map(|((m, f), l)| match l {
            _ if m == f => *m,
            0 => *m,
            3 => f.map(|c| c.max(0.)),
            _ => std::array::from_fn(|i| {
                m[i] * (1. - lut[l as usize]) + f[i].max(0.) * lut[l as usize]
            }),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g(surface: u32) -> GuidePixel {
        GuidePixel {
            surface,
            depth: 4.,
            normal: [1., 0., 0.],
        }
    }
    #[test]
    fn keeps_seams_and_tapers_without_wrapping_rows() {
        let guide = [g(1), g(1), g(1), g(1), g(2), g(2), g(2), g(2), g(2), g(2)];
        let raw = [[10., 10., 10.]; 10];
        let r = protect([10, 1], &raw, &[[0.; 3]; 10], None, Some(&guide)).unwrap();
        assert_eq!(
            r.iter().map(|p| p[0]).collect::<Vec<_>>(),
            [0., 2.5, 6., 10., 10., 6., 2.5, 0., 0., 0.]
        );
        let r = protect([5, 2], &raw, &[[0.; 3]; 10], None, Some(&guide)).unwrap();
        assert_eq!(r[4], raw[4]);
    }
    #[test]
    fn sparse_and_missing_guides_never_change_a_frame() {
        let raw = [[0.; 3], [0.; 3], [0.; 3], [0.; 3], [0.; 3], [100.; 3]];
        let alpha = [0., 0., 0., 0.2, 0.2, 1.];
        assert_eq!(
            protect([6, 1], &raw, &[[1.; 3]; 6], Some(&alpha), Some(&[g(1); 6])).unwrap(),
            raw
        );
        assert_eq!(
            protect([6, 1], &raw, &[[1.; 3]; 6], None, None).unwrap(),
            raw
        );
    }
    #[test]
    fn preserves_opaque_hdr_and_rejects_leaked_alpha() {
        let g = [g(1); 2];
        let raw = [[1.; 3], [2.; 3]];
        assert_eq!(
            protect([2, 1], &raw, &[[2.; 3], [-1., 5., 90.]], None, Some(&g)).unwrap(),
            [[2.; 3], [0., 5., 90.]]
        );
        assert_eq!(
            protect([2, 1], &raw, &raw, Some(&[0., 1.]), Some(&g)),
            Err(GuardError::InvalidAlpha)
        );
        assert_eq!(
            protect([1, 1], &raw, &raw, None, None),
            Err(GuardError::Shape)
        );
    }
}
