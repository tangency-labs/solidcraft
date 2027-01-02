//! Maths for handles an application draws over a model view: where a pointer ray passes nearest
//! a line or turns about an axis (model units), and distances, directions and arrowheads in the
//! view's screen points (`[f32; 2]`). The application holds the handles and draws them; the
//! numbers come from here.

use crate::vector::dot;

/// `a - b`.
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Where along the line through `base` in direction `dir` the ray from `o` along `d` passes
/// nearest, in lengths of `dir` from `base`. `None` when the ray runs along the line (or a value
/// is not finite).
#[must_use]
pub fn ray_line_param(o: [f64; 3], d: [f64; 3], base: [f64; 3], dir: [f64; 3]) -> Option<f64> {
    let w = sub(o, base);
    let (a, b, c) = (dot(d, d), dot(d, dir), dot(dir, dir));
    let (dd, e) = (dot(d, w), dot(dir, w));
    let denom = a * c - b * b;
    if !denom.is_finite() || denom.abs() < 1e-12 * a * c {
        return None;
    }
    let t = (a * e - b * dd) / denom;
    t.is_finite().then_some(t)
}

/// The turn about `n` at `base`, from `u` toward `w`, of the point where the ray from `o` along
/// `d` meets the plane through `base` square to `n`, in radians in (-π, π]. `None` when the ray
/// runs along the plane (or a value is not finite).
#[must_use]
pub fn ray_turn(
    o: [f64; 3],
    d: [f64; 3],
    base: [f64; 3],
    u: [f64; 3],
    w: [f64; 3],
    n: [f64; 3],
) -> Option<f64> {
    let across = dot(d, n);
    if !across.is_finite() || across.abs() < 1e-9 {
        return None;
    }
    let s = dot(sub(base, o), n) / across;
    let p = sub([o[0] + d[0] * s, o[1] + d[1] * s, o[2] + d[2] * s], base);
    let a = crate::det::atan2(dot(p, w), dot(p, u));
    a.is_finite().then_some(a)
}

/// The distance between two screen points.
#[must_use]
pub fn screen_distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    crate::det::hypot(f64::from(a[0] - b[0]), f64::from(a[1] - b[1])) as f32
}

/// `v` scaled to length 1; `v` as it is when it has no length.
#[must_use]
pub fn screen_unit(v: [f32; 2]) -> [f32; 2] {
    let len = crate::det::hypot(f64::from(v[0]), f64::from(v[1])) as f32;
    if len > 0.0 {
        [v[0] / len, v[1] / len]
    } else {
        v
    }
}

/// The corners of a filled arrowhead `len` long, its tip at `tip`, pointing along `dir`, and
/// `half_width` wide each side of its axis. `None` when `dir` has no direction.
#[must_use]
pub fn arrowhead(tip: [f32; 2], dir: [f32; 2], len: f32, half_width: f32) -> Option<[[f32; 2]; 3]> {
    let d = screen_unit(dir);
    let l = crate::det::hypot(f64::from(d[0]), f64::from(d[1])) as f32;
    if !l.is_finite() || l < 0.5 {
        return None;
    }
    let back = [tip[0] - d[0] * len, tip[1] - d[1] * len];
    let side = [-d[1] * half_width, d[0] * half_width];
    Some([
        tip,
        [back[0] + side[0], back[1] + side[1]],
        [back[0] - side[0], back[1] - side[1]],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_finds_where_it_passes_a_line_and_how_far_it_turns() {
        // A ray straight down at x = 7 passes the X axis 7 along it.
        assert_eq!(
            ray_line_param(
                [7.0, 0.0, 50.0],
                [0.0, 0.0, -1.0],
                [0.0; 3],
                [1.0, 0.0, 0.0]
            ),
            Some(7.0)
        );
        assert_eq!(
            ray_line_param([0.0; 3], [1.0, 0.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0]),
            None,
            "along the line"
        );
        // Straight down onto (0, 1) on the XY plane: a quarter turn from X toward Y.
        let t = ray_turn(
            [0.0, 1.0, 10.0],
            [0.0, 0.0, -1.0],
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        assert!((t.unwrap_or(0.0) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(
            ray_turn(
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0]
            ),
            None
        );
    }

    #[test]
    fn screen_points_measure_and_point() {
        assert_eq!(screen_distance([0.0, 0.0], [3.0, 4.0]), 5.0);
        assert_eq!(screen_unit([0.0, 2.0]), [0.0, 1.0]);
        assert_eq!(screen_unit([0.0, 0.0]), [0.0, 0.0]);
        assert_eq!(
            arrowhead([10.0, 0.0], [1.0, 0.0], 4.0, 1.0),
            Some([[10.0, 0.0], [6.0, 1.0], [6.0, -1.0]])
        );
        assert_eq!(arrowhead([10.0, 0.0], [0.0, 0.0], 4.0, 1.0), None);
    }
}
