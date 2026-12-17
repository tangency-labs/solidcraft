//! Where a dimension drawn over the model puts its marks: the line in the model, and its handle
//! and grips on the screen. Points in the model are `[x, y, z]`; points on the screen `[x, y]`.

use crate::vector::{
    EFF_ZERO_SQ, add, cross, dot, non_negative_sqrt, scaled, signed_unit_angle, sub, unit,
    unit_ortho_vectors,
};

/// The unit direction from `inner` out to `outer`, across the plane whose normal is `normal`
/// (unit): the way a dimension line stands off a profile. `None` when the two are one point
/// across that plane.
#[must_use]
pub fn outward(inner: [f64; 3], outer: [f64; 3], normal: [f64; 3]) -> Option<[f64; 3]> {
    let out = sub(outer, inner);
    unit(sub(out, scaled(normal, dot(out, normal))))
}

/// The distance between two screen points.
#[must_use]
pub fn screen_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    non_negative_sqrt(x * x + y * y)
}

/// `v` on the screen made unit; `None` for no length or a value that is not finite.
#[must_use]
pub fn screen_unit(v: [f64; 2]) -> Option<[f64; 2]> {
    let len_sq = v[0] * v[0] + v[1] * v[1];
    if !len_sq.is_finite() || len_sq < EFF_ZERO_SQ {
        return None;
    }
    let len = non_negative_sqrt(len_sq);
    Some([v[0] / len, v[1] / len])
}

/// The end of a dimension's handle on the screen: `end` when it lies at least `least` from
/// `start`, else `least` from `start` along `toward` (unit), so a short dimension still has a
/// handle to grab.
#[must_use]
pub fn handle_end(start: [f64; 2], end: [f64; 2], toward: [f64; 2], least: f64) -> [f64; 2] {
    if screen_distance(start, end) >= least {
        end
    } else {
        [start[0] + toward[0] * least, start[1] + toward[1] * least]
    }
}

/// The point `back` before `tip` against `toward` (unit): where an arrowhead at `tip` is grabbed,
/// or where its back lies.
#[must_use]
pub fn behind(tip: [f64; 2], toward: [f64; 2], back: f64) -> [f64; 2] {
    [tip[0] - toward[0] * back, tip[1] - toward[1] * back]
}

/// Of `points`, the one nearest `at` within `radius`, by its place in the list.
#[must_use]
pub fn nearest_within(
    points: impl IntoIterator<Item = [f64; 2]>,
    at: [f64; 2],
    radius: f64,
) -> Option<usize> {
    points
        .into_iter()
        .enumerate()
        .map(|(i, p)| (i, screen_distance(p, at)))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The 2D dot product of a sketch point or direction with another.
fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Which way on the sketch plane an arrowhead at `tip` moves to make a linear dimension from `p0`
/// to `p1` along the unit `dir` longer: towards `p1`'s side when the tip is nearer `p1` along
/// `dir`, else towards `p0`'s. `None` when the two ends are one place along `dir`.
#[must_use]
pub fn linear_growth(p0: [f64; 2], p1: [f64; 2], dir: [f64; 2], tip: [f64; 2]) -> Option<[f64; 2]> {
    let (s0, s1, st) = (dot2(p0, dir), dot2(p1, dir), dot2(tip, dir));
    if !(s0.is_finite() && s1.is_finite() && st.is_finite()) || (s1 - s0).abs() < 1e-12 {
        return None;
    }
    // The end the tip stands at, and the way out past it.
    let far = if (st - s1).abs() <= (st - s0).abs() {
        s1 - s0
    } else {
        s0 - s1
    };
    let sign = if far > 0.0 { 1.0 } else { -1.0 };
    screen_unit([dir[0] * sign, dir[1] * sign])
}

/// Which way on the sketch plane an arrowhead at `tip` moves to make a radius about `center`
/// larger: straight out from the centre. `None` at the centre.
#[must_use]
pub fn radial_growth(center: [f64; 2], tip: [f64; 2]) -> Option<[f64; 2]> {
    screen_unit([tip[0] - center[0], tip[1] - center[1]])
}

/// Whether turning an angle dimension's arrowhead at `tip` counter-clockwise about `vertex` makes
/// the angle from the unit ray `d0`, counter-clockwise by `sweep`, larger (1) or smaller (-1): the
/// arrowhead at the end ray grows it, the one at `d0` shrinks it.
#[must_use]
pub fn angular_growth(vertex: [f64; 2], d0: [f64; 2], sweep: f64, tip: [f64; 2]) -> f64 {
    let v = [tip[0] - vertex[0], tip[1] - vertex[1]];
    let at = crate::det::atan2(d0[0] * v[1] - d0[1] * v[0], dot2(d0, v));
    let at = if at < 0.0 {
        at + core::f64::consts::TAU
    } else {
        at
    };
    // Nearer the end ray (at `sweep`) than the start ray (at 0, or a whole turn).
    let to_start = at.min(core::f64::consts::TAU - at);
    if (at - sweep).abs() < to_start {
        1.0
    } else {
        -1.0
    }
}

/// The distance on the screen from `p` to the segment from `a` to `b`.
#[must_use]
pub fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len_sq = dot2(ab, ab);
    let t = if len_sq > EFF_ZERO_SQ {
        (dot2([p[0] - a[0], p[1] - a[1]], ab) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    screen_distance(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// A 3D arrow's cone: the tip at `tip`, pointing along `dir`, `length` long with a base of
/// `radius`. Its base centre and `n` (at least 3) points round the base, in order. `None` for a
/// direction of no length or sizes that are not positive.
#[must_use]
pub fn cone(
    tip: [f64; 3],
    dir: [f64; 3],
    length: f64,
    radius: f64,
    n: usize,
) -> Option<([f64; 3], Vec<[f64; 3]>)> {
    if !(length > 0.0 && radius > 0.0 && length.is_finite() && radius.is_finite()) {
        return None;
    }
    let [x, y, z] = unit_ortho_vectors(dir, None).ok()?;
    let base = sub(tip, scaled(x, length));
    let n = n.max(3);
    let ring = (0..n)
        .map(|i| {
            let (s, c) = crate::det::sin_cos(core::f64::consts::TAU * i as f64 / n as f64);
            add(base, add(scaled(y, c * radius), scaled(z, s * radius)))
        })
        .collect();
    Some((base, ring))
}

/// How squarely the triangle `a`, `b`, `c` of a closed convex shape around `inside` faces a
/// viewer looking along the unit `view`: the cosine between its outward normal and the way back to
/// the viewer, above 0 when it is in sight. `None` for a triangle of no area.
#[must_use]
pub fn facing(
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    inside: [f64; 3],
    view: [f64; 3],
) -> Option<f64> {
    let n = unit(cross(sub(b, a), sub(c, a)))?;
    let n = if dot(n, sub(a, inside)) < 0.0 {
        scaled(n, -1.0)
    } else {
        n
    };
    Some(-dot(n, view))
}

/// The unit direction, square to the unit `axis`, from `center` to where the ray from `origin`
/// along `dir` meets the plane through `center` square to `axis`: where a pointer stands for a
/// turn about the axis. `None` when the ray runs along the plane, meets it behind its start, or
/// meets it at the centre.
#[must_use]
pub fn turn_direction(
    origin: [f64; 3],
    dir: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
) -> Option<[f64; 3]> {
    let across = dot(dir, axis);
    if across.abs() < 1e-6 {
        return None;
    }
    let t = dot(sub(center, origin), axis) / across;
    // Behind where the ray starts it never meets the plane.
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let hit = add(origin, scaled(dir, t));
    let v = sub(hit, center);
    unit(sub(v, scaled(axis, dot(v, axis))))
}

/// The signed turn in radians about the unit `axis` from the unit `from` to the unit `to` (both
/// square to it): positive counter-clockwise seen from the tip of `axis`.
#[must_use]
pub fn turn_between(axis: [f64; 3], from: [f64; 3], to: [f64; 3]) -> Option<f64> {
    signed_unit_angle(axis, from, to)
}

/// The point where three planes (each a point on it and its normal) meet. `None` when two of
/// them are parallel or the three share a line.
#[must_use]
pub fn three_planes(
    a: ([f64; 3], [f64; 3]),
    b: ([f64; 3], [f64; 3]),
    c: ([f64; 3], [f64; 3]),
) -> Option<[f64; 3]> {
    let (bc, ca, ab) = (cross(b.1, c.1), cross(c.1, a.1), cross(a.1, b.1));
    let det = dot(a.1, bc);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let p = add(
        add(scaled(bc, dot(a.0, a.1)), scaled(ca, dot(b.0, b.1))),
        scaled(ab, dot(c.0, c.1)),
    );
    let p = scaled(p, 1.0 / det);
    p.iter().all(|v| v.is_finite()).then_some(p)
}

/// Of the flat faces next to a chamfer face (their unit normals `beside`), the two it was cut
/// between: the two that meet the chamfer face along lines of one direction and are not parallel
/// to each other (the ends of the chamfer meet it across). Their places in `beside`, and that
/// direction, the chamfered edge's (unit). `None` when no two do.
#[must_use]
pub fn chamfer_sides(chamfer: [f64; 3], beside: &[[f64; 3]]) -> Option<(usize, usize, [f64; 3])> {
    let runs: Vec<Option<[f64; 3]>> = beside.iter().map(|n| unit(cross(chamfer, *n))).collect();
    for (i, (ri, ni)) in runs.iter().zip(beside).enumerate() {
        let Some(ri) = ri else { continue };
        for (j, (rj, nj)) in runs.iter().zip(beside).enumerate().skip(i + 1) {
            let Some(rj) = rj else { continue };
            let along = dot(*ri, *rj).abs() > 1.0 - 1e-9;
            let apart = unit(cross(*ni, *nj)).is_some();
            if along && apart {
                return Some((i, j, *ri));
            }
        }
    }
    None
}

/// `v` turned by `angle` radians about the unit `axis` (counter-clockwise seen from its tip).
#[must_use]
pub fn turned(v: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = crate::det::sin_cos(angle);
    let along = scaled(axis, dot(axis, v) * (1.0 - c));
    add(add(scaled(v, c), scaled(cross(axis, v), s)), along)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outward_drops_the_normal() {
        let out = outward([0.0; 3], [3.0, 0.0, 9.0], [0.0, 0.0, 1.0]);
        assert_eq!(out, Some([1.0, 0.0, 0.0]));
        assert_eq!(
            outward([0.0; 3], [0.0, 0.0, 5.0], [0.0, 0.0, 1.0]),
            None,
            "straight up: no way across"
        );
    }

    #[test]
    fn a_short_handle_still_reaches_its_least_length() {
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 40.0], [0.0, 1.0], 30.0),
            [0.0, 40.0]
        );
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 10.0], [0.0, 1.0], 30.0),
            [0.0, 30.0]
        );
        assert_eq!(behind([0.0, 30.0], [0.0, 1.0], 9.0), [0.0, 21.0]);
    }

    #[test]
    fn the_nearest_grip_within_reach_is_taken() {
        let grips = [[0.0, 0.0], [10.0, 0.0], [4.0, 0.0]];
        assert_eq!(nearest_within(grips, [5.0, 0.0], 3.0), Some(2));
        assert_eq!(nearest_within(grips, [50.0, 0.0], 3.0), None);
        assert_eq!(screen_unit([3.0, 4.0]), Some([0.6, 0.8]));
        assert_eq!(screen_unit([0.0, 0.0]), None);
        assert!((screen_distance([0.0, 0.0], [3.0, 4.0]) - 5.0).abs() < 1e-12);
    }
    #[test]
    fn a_sketch_arrow_grows_its_dimension_outward() {
        let (p0, p1, dir) = ([0.0, 0.0], [10.0, 0.0], [1.0, 0.0]);
        assert_eq!(linear_growth(p0, p1, dir, [10.0, 5.0]), Some([1.0, 0.0]));
        assert_eq!(linear_growth(p0, p1, dir, [0.0, 5.0]), Some([-1.0, 0.0]));
        assert_eq!(linear_growth(p0, p0, dir, [0.0, 5.0]), None);
        assert_eq!(radial_growth([0.0, 0.0], [0.0, 4.0]), Some([0.0, 1.0]));
        // A right angle from +x: the arrow on +y grows it, the one on +x shrinks it.
        let quarter = core::f64::consts::FRAC_PI_2;
        assert!((angular_growth([0.0; 2], [1.0, 0.0], quarter, [0.0, 3.0]) - 1.0).abs() < 1e-12);
        assert!((angular_growth([0.0; 2], [1.0, 0.0], quarter, [3.0, 0.1]) + 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_cone_and_its_faces_toward_the_viewer() {
        let (base, ring) = cone([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], 4.0, 1.0, 8).unwrap();
        assert_eq!(base, [0.0, 0.0, 6.0]);
        assert_eq!(ring.len(), 8);
        assert!(ring.iter().all(|p| (p[2] - 6.0).abs() < 1e-12));
        assert!(cone([0.0; 3], [0.0; 3], 4.0, 1.0, 8).is_none());
        // Seen from above (looking down -z) the base, whose outward side faces -z, is hidden.
        let inside = [0.0, 0.0, 7.0];
        let down = [0.0, 0.0, -1.0];
        assert!(facing(ring[0], ring[2], ring[4], inside, down).unwrap() < -0.99);
        assert!(facing(ring[0], ring[2], ring[4], inside, [0.0, 0.0, 1.0]).unwrap() > 0.99);
        assert!(facing(ring[0], ring[0], ring[4], inside, down).is_none());
        assert!((segment_distance([5.0, 3.0], [0.0, 0.0], [10.0, 0.0]) - 3.0).abs() < 1e-12);
        assert!((segment_distance([-4.0, 3.0], [0.0, 0.0], [10.0, 0.0]) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_pointer_ray_turns_about_an_axis() {
        let z = [0.0, 0.0, 1.0];
        let from = turn_direction([5.0, 0.0, 9.0], [0.0, 0.0, -1.0], [0.0; 3], z).unwrap();
        let to = turn_direction([0.0, 5.0, 9.0], [0.0, 0.0, -1.0], [0.0; 3], z).unwrap();
        let turn = turn_between(z, from, to).unwrap();
        assert!((turn - core::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!(turn_direction([5.0, 0.0, 9.0], [1.0, 0.0, 0.0], [0.0; 3], z).is_none());
        assert!(
            turn_direction([2.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0; 3], z).is_none(),
            "the plane is behind the ray"
        );
    }
    #[test]
    fn a_chamfers_corner_and_sides() {
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let y = [0.0, 1.0, 0.0];
        let p = three_planes(
            ([0.0, 0.0, 5.0], z),
            ([3.0, 0.0, 0.0], x),
            ([0.0, 2.0, 0.0], y),
        )
        .unwrap();
        assert_eq!(p, [3.0, 2.0, 5.0]);
        assert!(three_planes(([0.0; 3], z), ([0.0, 0.0, 1.0], z), ([0.0; 3], x)).is_none());
        // A 45 degree chamfer between the top (z) and the side (x), with end faces along y.
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let chamfer = [h, 0.0, h];
        let (i, j, run) = chamfer_sides(chamfer, &[y, z, [0.0, -1.0, 0.0], x]).unwrap();
        assert_eq!((i, j), (1, 3));
        assert!((run[1].abs() - 1.0).abs() < 1e-12);
        let t = turned(x, z, core::f64::consts::FRAC_PI_2);
        assert!((t[0]).abs() < 1e-12 && (t[1] - 1.0).abs() < 1e-12);
    }
}
