//! Conservative intersection of a rectangular bundle of camera rays with a box.
const MARGIN: f64 = 1.0 / 2048.0;

/// Camera axes including the half-width and half-height of the film at unit depth.
pub struct FilmRays {
    /// Camera origin in the same frame as the bounds.
    pub eye: [f64; 3],
    /// Horizontal film offset from the centre to the right edge.
    pub right: [f64; 3],
    /// Vertical film offset from the centre to the top edge.
    pub up: [f64; 3],
    /// Unit vector pointing away from the viewing direction.
    pub back: [f64; 3],
    /// Use diverging pinhole rays if true, parallel rays otherwise.
    pub perspective: bool,
}
impl FilmRays {
    /// True only when the complete pixel rectangle misses the box.
    /// Use a top-left origin and inclusive pixel footprints. Invalid inputs
    /// conservatively retain the rectangle. Padding targets f32 camera rays.
    pub fn misses(
        &self,
        [lo, hi]: [[f64; 3]; 2],
        [width, height]: [u32; 2],
        [x, y, w, h]: [u32; 4],
    ) -> bool {
        let Self {
            eye,
            right,
            up,
            back,
            perspective,
        } = *self;
        if w == 0
            || h == 0
            || width > 16384
            || height > 16384
            || w > width
            || h > height
            || x > width - w
            || y > height - h
            || [lo, hi, eye, right, up, back]
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1e9)
            || lo.into_iter().zip(hi).any(|(l, h)| l > h)
        {
            return false;
        }
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        if (dot(back, back) - 1.0).abs() > 0.001
            || dot(back, right).abs() + dot(back, up).abs() > 0.01
        {
            return false;
        }
        // Exact full-pixel endpoints include jitter from either generator.
        let u = (f64::from(x) + f64::from(x + w)) / f64::from(width) - 1.0;
        let v = 1.0 - (f64::from(y) + f64::from(y + h)) / f64::from(height);
        let du = f64::from(w) / f64::from(width);
        let dv = f64::from(h) / f64::from(height);
        let mut near = 0.0_f64;
        let mut far = f64::INFINITY;
        let axes = right.into_iter().zip(up).zip(back);
        let slabs = lo.into_iter().zip(hi).zip(eye);
        for (((right, up), back), ((lo, hi), eye)) in axes.zip(slabs) {
            let offset = right * u + up * v;
            let radius = right.abs() * du + up.abs() * dv;
            // Expand f32 projection, slab and direction ranges in f64.
            // Directions need not be normalized: any positive scaling
            // yields the same half-ray. Ignore all axis correlations.
            let uv_pad = MARGIN * (1.0 + right.abs() + up.abs());
            let world_pad = MARGIN * (1.0 + eye.abs() + lo.abs() + hi.abs());
            let (o, o_radius, d, d_radius) = if perspective {
                (eye, world_pad, offset - back, radius + uv_pad)
            } else {
                (eye + offset, world_pad + radius + uv_pad, -back, MARGIN)
            };
            // For a possible hit, t >= 0 has to satisfy both inequalities
            // on every axis. Never divide by an interval containing zero.
            // (d + d_radius) * t >= lo - (o + o_radius)
            // (d_radius - d) * t >= (o - o_radius) - hi
            for (slope, bound) in [
                (d + d_radius, lo - o - o_radius),
                (d_radius - d, o - hi - o_radius),
            ] {
                if slope > 0.0 {
                    near = near.max(bound / slope);
                } else if slope < 0.0 {
                    far = far.min(bound / slope);
                } else if bound > 0.0 {
                    return true;
                }
            }
        }
        far < near
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;
    #[test]
    fn invalid_inputs_never_cull() {
        let mut r = FilmRays {
            eye: [0., 0., 2.],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            back: [0., 0., 1.],
            perspective: false,
        };
        let b = [[3.; 3], [4.; 3]];
        assert!(r.misses(b, [10, 10], [0, 0, 1, 1]));
        assert!(!r.misses(b, [10, 10], [u32::MAX, 0, 1, 1]));
        assert!(!r.misses(b, [10, 10], [0, 0, 0, 1]));
        assert!(!r.misses([b[1], b[0]], [10, 10], [0, 0, 1, 1]));
        r.up[1] = f64::NAN;
        assert!(!r.misses(b, [10, 10], [0, 0, 1, 1]));
    }

    // Replay the scalar f32 primary shader at a grid of subpixel locations
    // including the complete tile boundary. Compare to the original slabs.
    #[test]
    fn empty_tiles_rotated_frusta_keep_all_sampled_root_crossings() {
        let bounds = [[-0.63, -0.19, -0.23], [0.52, 0.36, 0.41]];
        let mut culled = 0;
        let mut live = 0;
        for perspective in [false, true] {
            for i in 0..24 {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 24.).det_sin_cos();
                let eye = [s * 2.4, 0.05, c * 2.4];
                let right = [c, 0., -s];
                let back = [s, 0., c];
                for y in 0..12 {
                    for x in 0..12 {
                        let rays = FilmRays {
                            eye: eye.map(f64::from),
                            right: right.map(f64::from),
                            up: [0., 1., 0.],
                            back: back.map(f64::from),
                            perspective,
                        };
                        let rejected = rays.misses(bounds, [768, 768], [64 * x, 64 * y, 64, 64]);
                        culled += u32::from(rejected);
                        for j in 0..=16 {
                            for k in 0..=16 {
                                let u = (x * 64 + k * 4) as f32 / 768. * 2. - 1.;
                                let v = 1. - (y * 64 + j * 4) as f32 / 768. * 2.;
                                let mut o = eye;
                                let mut d = back.map(|z| -z);
                                let delta = [u * right[0], v, u * right[2]];
                                if perspective {
                                    for a in 0..3 {
                                        d[a] += delta[a];
                                    }
                                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                                    d = d.map(|z| z / len);
                                } else {
                                    for a in 0..3 {
                                        o[a] += delta[a];
                                    }
                                }
                                let (mut n, mut f) = (0.0_f32, f32::INFINITY);
                                for a in 0..3 {
                                    let lo = bounds[0][a] as f32;
                                    let hi = bounds[1][a] as f32;
                                    if d[a] == 0.0 {
                                        if o[a] < lo || o[a] > hi {
                                            f = -1.;
                                        }
                                    } else {
                                        let l = (lo - o[a]) / d[a];
                                        let h = (hi - o[a]) / d[a];
                                        n = n.max(l.min(h));
                                        f = f.min(l.max(h));
                                    }
                                }
                                if f >= n {
                                    live += 1;
                                    assert!(!rejected, "{perspective} {i} {x} {y} {u} {v}");
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(culled > 3000 && live > 50000, "{culled} {live}");
    }
}
