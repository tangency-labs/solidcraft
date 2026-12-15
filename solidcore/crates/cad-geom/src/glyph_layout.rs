//! Screen-plane maths for laying out annotation glyphs and their boxes: distances, directions,
//! where a segment meets a point, a box or another segment, and how far a box sits beside its
//! anchor. Points, directions and sizes are `[x, y]` in screen pixels (`f32`, y down); a box is its
//! `[min, max]` corners. The app places the glyphs and makes the choices; these only measure.

use crate::det::DetMath;

/// A screen point or direction, `[x, y]` in pixels.
pub type P2 = [f32; 2];

/// Directions shorter than this have no direction.
const TINY: f32 = 1e-6;

/// The distance from `a` to `b`.
#[must_use]
pub fn dist(a: P2, b: P2) -> f32 {
    (b[0] - a[0]).det_hypot(b[1] - a[1])
}

/// `v` scaled to length one, or zero when it is too short to have a direction.
#[must_use]
pub fn unit(v: P2) -> P2 {
    let l = v[0].det_hypot(v[1]);
    if l > TINY {
        [v[0] / l, v[1] / l]
    } else {
        [0.0, 0.0]
    }
}

/// The unit direction from `from` to `to`, or zero when they coincide.
#[must_use]
pub fn direction(from: P2, to: P2) -> P2 {
    unit([to[0] - from[0], to[1] - from[1]])
}

/// The dot product of `a` and `b`.
#[must_use]
pub fn dot(a: P2, b: P2) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// `v` turned a quarter turn: `[-y, x]`.
#[must_use]
pub fn perp(v: P2) -> P2 {
    [-v[1], v[0]]
}

/// Whether `a` and `b` are within `half` of each other along both axes.
#[must_use]
pub fn within_box(a: P2, b: P2, half: f32) -> bool {
    (a[0] - b[0]).abs() <= half && (a[1] - b[1]).abs() <= half
}

/// The nearest point to `p` on the segment `[a, b]`, as its parameter `t` along the segment (0 at
/// `a`, 1 at `b`) and its distance from `p`.
#[must_use]
pub fn segment_closest(p: P2, a: P2, b: P2) -> (f32, f32) {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = dot(ab, ab);
    let t = if l2 > TINY {
        (dot([p[0] - a[0], p[1] - a[1]], ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (t, dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t]))
}

/// Where the segments `[a1, a2]` and `[b1, b2]` cross, as the parameters `(t, u)` along each, when
/// they are not parallel; the crossing is on both segments when both lie in `[0, 1]`.
#[must_use]
pub fn segments_cross(a1: P2, a2: P2, b1: P2, b2: P2) -> Option<(f32, f32)> {
    let r = [a2[0] - a1[0], a2[1] - a1[1]];
    let s = [b2[0] - b1[0], b2[1] - b1[1]];
    let rxs = r[0] * s[1] - r[1] * s[0];
    if rxs.abs() <= TINY {
        return None;
    }
    let q = [b1[0] - a1[0], b1[1] - a1[1]];
    Some((
        (q[0] * s[1] - q[1] * s[0]) / rxs,
        (q[0] * r[1] - q[1] * r[0]) / rxs,
    ))
}

/// The distance from `p` to the box `[min, max]`: zero inside it.
#[must_use]
pub fn box_dist(min: P2, max: P2, p: P2) -> f32 {
    (min[0] - p[0])
        .max(p[0] - max[0])
        .max(0.0)
        .det_hypot((min[1] - p[1]).max(p[1] - max[1]).max(0.0))
}

/// How long a stretch of the segment `[a, b]` lies inside the box `[min, max]`.
#[must_use]
pub fn segment_box_len(a: P2, b: P2, min: P2, max: P2) -> f32 {
    if a[0].max(b[0]) < min[0]
        || a[0].min(b[0]) > max[0]
        || a[1].max(b[1]) < min[1]
        || a[1].min(b[1]) > max[1]
    {
        return 0.0;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-dx, a[0] - min[0]),
        (dx, max[0] - a[0]),
        (-dy, a[1] - min[1]),
        (dy, max[1] - a[1]),
    ] {
        if p.abs() <= TINY {
            if q < 0.0 {
                return 0.0;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return 0.0;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return 0.0;
                }
                t1 = t1.min(t);
            }
        }
    }
    if t1 <= t0 {
        0.0
    } else {
        (t1 - t0) * dx.det_hypot(dy)
    }
}

/// Where the centre of a box of `size` goes beside `anchor` in the direction `towards`, `gap` plus
/// `extra` clear of it: diagonally off a corner when `towards` leans both ways, else straight out
/// by the box's half extent along `towards`.
#[must_use]
pub fn beside(anchor: P2, towards: P2, size: P2, gap: f32, extra: f32) -> P2 {
    if towards[0].abs() > 0.1 && towards[1].abs() > 0.1 {
        let off = gap + extra * 0.7;
        return [
            anchor[0] + towards[0].signum() * (size[0] * 0.5 + off),
            anchor[1] + towards[1].signum() * (size[1] * 0.5 + off),
        ];
    }
    let s = unit(towards);
    let reach = half_extent_along(s, size) + gap + extra;
    [anchor[0] + s[0] * reach, anchor[1] + s[1] * reach]
}

/// Half the extent of a box of `size` along the unit direction `s`.
#[must_use]
pub fn half_extent_along(s: P2, size: P2) -> f32 {
    0.5 * (s[0].abs() * size[0] + s[1].abs() * size[1])
}

/// The top-left corners of a box of `size` centred on `anchor` across, directly above, below, left
/// and right of the box `[min, max]` that holds the anchor's own glyph.
#[must_use]
pub fn around(anchor: P2, size: P2, min: P2, max: P2) -> [P2; 4] {
    [
        [anchor[0] - size[0] * 0.5, min[1] - size[1]],
        [anchor[0] - size[0] * 0.5, max[1]],
        [min[0] - size[0], anchor[1] - size[1] * 0.5],
        [max[0], anchor[1] - size[1] * 0.5],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_and_directions() {
        assert!((dist([0.0, 0.0], [3.0, 4.0]) - 5.0).abs() < 1e-6);
        assert_eq!(unit([0.0, 0.0]), [0.0, 0.0]);
        let u = direction([1.0, 1.0], [1.0, 5.0]);
        assert!(u[0].abs() < 1e-6 && (u[1] - 1.0).abs() < 1e-6);
        assert_eq!(perp([1.0, 0.0]), [-0.0, 1.0]);
        assert!(within_box([0.0, 0.0], [2.0, -2.0], 2.0));
        assert!(!within_box([0.0, 0.0], [2.1, 0.0], 2.0));
    }

    #[test]
    fn a_point_projects_onto_a_segment() {
        let (t, d) = segment_closest([5.0, 3.0], [0.0, 0.0], [10.0, 0.0]);
        assert!((t - 0.5).abs() < 1e-6 && (d - 3.0).abs() < 1e-6);
        // Past the end: the end point.
        let (t, d) = segment_closest([14.0, 3.0], [0.0, 0.0], [10.0, 0.0]);
        assert!((t - 1.0).abs() < 1e-6 && (d - 5.0).abs() < 1e-6);
    }

    #[test]
    fn segments_cross_at_their_parameters() {
        let (t, u) = segments_cross([0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0])
            .unwrap_or((-1.0, -1.0));
        assert!((t - 0.5).abs() < 1e-6 && (u - 0.5).abs() < 1e-6);
        assert!(segments_cross([0.0, 0.0], [10.0, 0.0], [0.0, 1.0], [10.0, 1.0]).is_none());
    }

    #[test]
    fn boxes_measure_points_and_segments() {
        let (min, max) = ([0.0, 0.0], [10.0, 10.0]);
        assert_eq!(box_dist(min, max, [5.0, 5.0]), 0.0);
        assert!((box_dist(min, max, [13.0, 14.0]) - 5.0).abs() < 1e-6);
        assert!((segment_box_len([-5.0, 5.0], [15.0, 5.0], min, max) - 10.0).abs() < 1e-5);
        assert_eq!(segment_box_len([-5.0, 20.0], [15.0, 20.0], min, max), 0.0);
    }

    #[test]
    fn a_box_goes_beside_its_anchor() {
        // Straight up: half the box's height plus the gap above the anchor.
        let c = beside([0.0, 0.0], [0.0, -1.0], [20.0, 10.0], 2.0, 0.0);
        assert!(c[0].abs() < 1e-6 && (c[1] + 7.0).abs() < 1e-6);
        // Diagonal: off the corner on both axes.
        let c = beside([0.0, 0.0], [0.7, 0.7], [20.0, 10.0], 2.0, 0.0);
        assert!((c[0] - 12.0).abs() < 1e-6 && (c[1] - 7.0).abs() < 1e-6);
        let a = around([5.0, 5.0], [4.0, 2.0], [0.0, 0.0], [10.0, 10.0]);
        assert_eq!(a[0], [3.0, -2.0]);
        assert_eq!(a[3], [10.0, 4.0]);
    }
}
