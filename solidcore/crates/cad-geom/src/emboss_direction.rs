//! The maths of an emboss raised along a face's normal or stopped at a face's edge: where the
//! profiles are, how far they reach, the slab an emboss keeps over a face, the cone of a profile
//! on a sphere, and the walls a plane runs onto. The frame laid on the face is
//! [`lay_frame`](crate::lay_frame)'s.
//!
//! Plain arithmetic on points and vectors given as `[x, y, z]` (and profile points as `[u, v]` in
//! a frame); the solids are built by the caller. Moved here unchanged from SolidCraft's
//! feature-plastic crate, operation for operation, so its results are bit-identical.

use std::f64::consts::TAU;

use cad_values::{Loop2, MAX_BEZIER_DEGREE, Seg2, Vec2, Vec3};

use crate::prelude::*;
/// How much Normal to face lets a length change on a face that does not unroll (a sphere, cone,
/// torus or freeform face): a tenth.
pub const SIZE_TOLERANCE: f64 = 0.10;

/// A point or vector as the record's.
fn v(a: [f64; 3]) -> Vec3 {
    Vec3::from(a)
}

/// Points of a profile loop to bound it by: each line's ends, and `per_curve + 1` points
/// evenly along the parameter of every other segment.
#[must_use]
pub fn loop_points(l: &Loop2, per_curve: usize) -> Vec<[f64; 2]> {
    let n = per_curve.max(1);
    let mut out = Vec::new();
    for seg in &l.segs {
        let ts: Vec<f64> = match seg {
            Seg2::Line { .. } => vec![0.0, 1.0],
            _ => (0..=n).map(|i| i as f64 / n as f64).collect(),
        };
        out.extend(ts.into_iter().map(|t| segment_point(seg, t)));
    }
    out.retain(|p| p[0].is_finite() && p[1].is_finite());
    out
}

/// The point a fraction `t` along a profile segment's parameter, as the kernel evaluates it: a
/// line and an arc in closed form, and a cubic, conic or Bézier by de Casteljau on its
/// homogeneous control points, in the kernel's order of operations so the point has the same
/// bits. Not finite for a Bézier of a degree out of range.
#[must_use]
pub fn segment_point(seg: &Seg2, t: f64) -> [f64; 2] {
    let h = |p: Vec2, w: f64| [p.x * w, p.y * w, w];
    let span: Vec<[f64; 3]> = match *seg {
        Seg2::Line { .. } | Seg2::Arc { .. } => {
            let p = seg.point_at(t);
            return [p.x, p.y];
        }
        Seg2::Cubic { p0, p1, p2, p3 } => vec![h(p0, 1.0), h(p1, 1.0), h(p2, 1.0), h(p3, 1.0)],
        Seg2::Conic { a, apex, b, w } => vec![h(a, 1.0), h(apex, w), h(b, 1.0)],
        Seg2::Bezier { n, ref p } => match p
            .get(..=usize::from(n))
            .filter(|_| (1..=MAX_BEZIER_DEGREE).contains(&usize::from(n)))
        {
            Some(controls) => controls.iter().map(|q| h(*q, 1.0)).collect(),
            None => return [f64::NAN; 2],
        },
    };
    let mut q = span;
    while q.len() > 1 {
        q = q
            .iter()
            .zip(q.iter().skip(1))
            .map(|(&[ax, ay, aw], &[bx, by, bw])| {
                [ax + (bx - ax) * t, ay + (by - ay) * t, aw + (bw - aw) * t]
            })
            .collect();
    }
    q.first()
        .map_or([f64::NAN; 2], |p| [p[0] / p[2], p[1] / p[2]])
}

/// `count` points evenly along a profile segment's parameter, from its start, short of its end.
#[must_use]
pub fn segment_points(seg: &Seg2, count: usize) -> Vec<[f64; 2]> {
    let n = count.max(1);
    (0..n)
        .map(|i| segment_point(seg, i as f64 / n as f64))
        .collect()
}

/// The middle of the bounds of `points`; `None` for no points.
#[must_use]
pub fn bounds_middle(points: &[[f64; 2]]) -> Option<[f64; 2]> {
    let first = *points.first()?;
    let (lo, hi) = points.iter().fold((first, first), |(l, h), p| {
        (
            [l[0].min(p[0]), l[1].min(p[1])],
            [h[0].max(p[0]), h[1].max(p[1])],
        )
    });
    Some([(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5])
}

/// How far the farthest of `points` is from `from`.
#[must_use]
pub fn reach(points: &[[f64; 2]], from: [f64; 2]) -> f64 {
    points
        .iter()
        .map(|p| crate::det::hypot(p[0] - from[0], p[1] - from[1]))
        .fold(0.0, f64::max)
}

/// The point `(u, v)` of the frame (`origin`, `x`, `y`).
#[must_use]
pub fn frame_point(origin: [f64; 3], x: [f64; 3], y: [f64; 3], [u, v_]: [f64; 2]) -> [f64; 3] {
    (v(origin) + v(x) * u + v(y) * v_).into()
}

/// The unit normal `x × y` of a frame; `None` where `x` and `y` are parallel or not finite.
#[must_use]
pub fn frame_normal(x: [f64; 3], y: [f64; 3]) -> Option<[f64; 3]> {
    crate::frame::unit_cross(x, y)
}

/// The point `t` along `direction` from `p`.
#[must_use]
pub fn along(p: [f64; 3], direction: [f64; 3], t: f64) -> [f64; 3] {
    (v(p) + v(direction) * t).into()
}

/// `v` reversed.
#[must_use]
pub fn reversed(v: [f64; 3]) -> [f64; 3] {
    (-Vec3::from(v)).into()
}

/// How far the slab an emboss keeps over a face reaches past it, below and above (along its
/// outward normal), for `depth` (positive raised, negative sunk): a little past the face on the
/// side away from the depth, so the pieces overlap the body rather than touch it, and exactly to
/// the depth, which then bounds prisms run through the body. A tool already `depth` deep
/// (`exact`) takes the margin on both sides.
#[must_use]
pub fn slab_reach(depth: f64, exact: bool) -> (f64, f64) {
    let d = depth.abs();
    let overlap = (d * 0.2).clamp(0.1, 2.0);
    let past = if exact { overlap } else { 0.0 };
    if depth > 0.0 {
        (-overlap, d + past)
    } else {
        (-d - past, overlap)
    }
}

/// The inner and outer radii of the offsets `lo` and `hi` (along the outward normal) of a
/// cylinder or sphere of `radius`: `convex` when its outward normal points away from its axis or
/// centre.
#[must_use]
pub fn offset_radii(radius: f64, (lo, hi): (f64, f64), convex: bool) -> (f64, f64) {
    if convex {
        (radius + lo, radius + hi)
    } else {
        (radius - hi, radius - lo)
    }
}

/// The base of the cones a sphere's emboss is built from: the tangent plane at `contact` on the
/// sphere about `centre` of `radius`, scaled about the centre to lie past the farther offset of
/// `(lo, hi)` by 1. Returns the scaled contact point and the scale, which a profile drawn in the
/// tangent plane about that point takes too.
#[must_use]
pub fn cone_base(
    centre: [f64; 3],
    radius: f64,
    (lo, hi): (f64, f64),
    contact: [f64; 3],
) -> Option<([f64; 3], f64)> {
    let k = (radius + lo.abs().max(hi.abs()) + 1.0) / radius;
    let origin = v(centre) + (v(contact) - v(centre)) * k;
    let origin: [f64; 3] = origin.into();
    (k.is_finite() && k > 0.0 && origin.iter().all(|c| c.is_finite())).then_some((origin, k))
}

/// The profile loop `l` scaled by `k` about its frame's origin.
#[must_use]
pub fn scaled_loop(l: &Loop2, k: f64) -> Loop2 {
    let s = |p: Vec2| p * k;
    Loop2 {
        segs: l
            .segs
            .iter()
            .map(|seg| match *seg {
                Seg2::Line { a, b } => Seg2::Line { a: s(a), b: s(b) },
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Seg2::Arc {
                    center: s(center),
                    radius: radius * k,
                    start,
                    sweep,
                },
                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                    p0: s(p0),
                    p1: s(p1),
                    p2: s(p2),
                    p3: s(p3),
                },
                Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                    a: s(a),
                    apex: s(apex),
                    b: s(b),
                    w,
                },
                Seg2::Bezier { n, p } => Seg2::Bezier { n, p: p.map(s) },
            })
            .collect(),
    }
}

/// Stop at face edge on a face that does not unroll: how far either side of the tangent plane
/// under the middle of the profiles the face under them can lie. It sags off that plane by at
/// most `reach` times the tangent of the largest lean, whose secant is `1 + stretch`, and the
/// slab `(lo, hi)` adds its own reach; `tol` pads it.
#[must_use]
pub fn sag_band(reach: f64, stretch: f64, (lo, hi): (f64, f64), tol: f64) -> f64 {
    let lean = (crate::det::powi(1.0 + stretch, 2) - 1.0).max(0.0).sqrt();
    reach * lean + lo.abs().max(hi.abs()) + tol * 1e3
}

/// How far a box past a body reaches from `o`, for a body bounded by `min` and `max`: its
/// diagonal, the distance from `o` to `min`, and 1 more.
#[must_use]
pub fn past_reach(min: [f64; 3], max: [f64; 3], o: [f64; 3]) -> f64 {
    v(max).dist(v(min)) + v(o).dist(v(min)) + 1.0
}

/// The lowest and highest heights of `points` above `o` along `direction`; `None` for no points.
#[must_use]
pub fn heights(points: &[[f64; 3]], o: [f64; 3], direction: [f64; 3]) -> Option<(f64, f64)> {
    if points.is_empty() {
        return None;
    }
    Some(
        points
            .iter()
            .map(|p| crate::vector::distance_along(*p, o, direction))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| {
                (l.min(x), h.max(x))
            }),
    )
}

/// Whether a wall face spanning the angles `lo ..= hi` about its axis goes the whole way round.
#[must_use]
pub fn whole_turn((lo, hi): (f64, f64)) -> bool {
    hi - lo > TAU - 1e-9
}

/// Whether a wall face of `radius` spanning the angles `lo ..= hi` from a line of contact starts
/// at that line, within `tol` along the wall: the line is one of its edges.
#[must_use]
pub fn starts_at_contact((lo, hi): (f64, f64), radius: f64, tol: f64) -> bool {
    let seam = tol * 10.0 / radius;
    lo.abs() <= seam || hi.abs() <= seam
}

/// Which way from the line of contact a wall face spanning the angles `lo ..= hi` from it runs:
/// `1.0` towards the frame's tangent, `-1.0` away from it; `None` where it runs both ways or
/// neither.
#[must_use]
pub fn wall_side((lo, hi): (f64, f64), radius: f64, tol: f64) -> Option<f64> {
    let seam = tol * 10.0 / radius;
    match (lo >= -seam, hi <= seam) {
        (true, false) => Some(1.0),
        (false, true) => Some(-1.0),
        _ => None,
    }
}

/// Whether any of `points`, in a plane touching a wall along a line through `contact`, lies past
/// that line by more than `tol` on the wall's `side` (`1.0` along `tangent`, `-1.0` against it):
/// a profile there runs off the plane onto the wall.
#[must_use]
pub fn past_contact(
    points: &[[f64; 3]],
    contact: [f64; 3],
    tangent: [f64; 3],
    side: f64,
    tol: f64,
) -> bool {
    points
        .iter()
        .any(|p| crate::vector::distance_along(*p, contact, tangent) * side > tol)
}

/// The heights above `o` along `axis` of each part of the closed outline `points` that lies past
/// the line through `contact` as [`past_contact`] takes it: of a part's points there, and of where
/// its sides cross that far. Parts the outline joins only on the near side of the line are apart.
#[must_use]
pub fn heights_past(
    points: &[[f64; 3]],
    (contact, tangent, side, tol): ([f64; 3], [f64; 3], f64, f64),
    o: [f64; 3],
    axis: [f64; 3],
) -> Vec<(f64, f64)> {
    let past = |p: [f64; 3]| crate::vector::distance_along(p, contact, tangent) * side - tol;
    // Walked from a point that is not past the line, so no part is cut in two where the outline starts.
    let Some(start) = points.iter().position(|p| past(*p) <= 0.0) else {
        return heights(points, o, axis).into_iter().collect();
    };
    let from = || points.iter().cycle().skip(start);
    let mut parts: Vec<Vec<[f64; 3]>> = Vec::new();
    for (&a, &b) in from().zip(from().skip(1)).take(points.len()) {
        let (at_a, at_b) = (past(a), past(b));
        let crossing = || along(a, from_point(a, b), at_a / (at_a - at_b));
        match (at_a > 0.0, at_b > 0.0) {
            (false, true) => parts.push(vec![crossing(), b]),
            (true, true) => parts.last_mut().into_iter().for_each(|part| part.push(b)),
            (true, false) => parts
                .last_mut()
                .into_iter()
                .for_each(|part| part.push(crossing())),
            (false, false) => {}
        }
    }
    parts
        .iter()
        .filter_map(|part| heights(part, o, axis))
        .collect()
}

/// The point at angle `turn` (from `radial` towards `tangent`) round the wall of `radius` about
/// the axis through `o` along unit `axis`, `height` along it.
#[must_use]
pub fn wall_point(
    o: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    (radial, tangent): ([f64; 3], [f64; 3]),
    turn: f64,
    height: f64,
) -> [f64; 3] {
    let (sin, cos) = crate::det::sin_cos(turn);
    (v(along(o, axis, height)) + (v(radial) * cos + v(tangent) * sin) * radius).into()
}

/// The point `p` as seen from `o`: `p - o`.
#[must_use]
pub fn from_point(o: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    (v(p) - v(o)).into()
}

/// The interval `lo ..= hi` padded by `margin` each way, as its start and length.
#[must_use]
pub fn padded((lo, hi): (f64, f64), margin: f64) -> (f64, f64) {
    (lo - margin, hi - lo + 2.0 * margin)
}

/// The radius a bore's whole wall is built out to for a wrap `depth` deep: past the wall by the
/// depth, and past that by the depth and 1 more.
#[must_use]
pub fn bore_reach(radius: f64, depth: f64) -> f64 {
    radius + 2.0 * depth.abs() + 1.0
}

/// The interval `lo ..= hi` widened by `margin` each way.
#[must_use]
pub fn widened((lo, hi): (f64, f64), margin: f64) -> (f64, f64) {
    (lo - margin, hi + margin)
}

/// How far past what it spans a tool runs for an emboss `depth` deep: the depth and 1 more.
#[must_use]
pub fn depth_margin(depth: f64) -> f64 {
    depth.abs() + 1.0
}

/// The two half spaces either side of the plane through `anchor` square to the unit `normal`, by
/// `band` each way, that hold what lies within `band` of it: a point on each bounding plane and
/// the side kept.
#[must_use]
pub fn band_sides(anchor: [f64; 3], normal: [f64; 3], band: f64) -> [([f64; 3], [f64; 3]); 2] {
    [
        (along(anchor, normal, -band), normal),
        (along(anchor, normal, band), reversed(normal)),
    ]
}

/// Whether the volume `kept` is the whole volume `full`, to the volumes' rounding.
#[must_use]
pub fn same_volume(kept: f64, full: f64) -> bool {
    (full - kept).abs() <= 1e-9 * (1.0 + full.abs())
}

/// The middle of an interval.
#[must_use]
pub fn middle_of((lo, hi): (f64, f64)) -> f64 {
    0.5 * (lo + hi)
}

/// Two unit axes square to `d`, `x × y` along `d`: a plane on them has `d` as its normal. They are
/// the second and third of [`unit_ortho_vectors`](crate::vector::unit_ortho_vectors) with no
/// reference. `None` where it refuses `d`.
#[must_use]
pub fn square_axes(d: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    let [_, x, y] = crate::vector::unit_ortho_vectors(d, None).ok()?;
    Some((x, y))
}

/// The distance between two points.
#[must_use]
pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    v(a).dist(v(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(a: f64, b: f64) -> Loop2 {
        let p = |x, y| Vec2::new(x, y);
        let corners = [p(a, a), p(b, a), p(b, b), p(a, b)];
        Loop2 {
            segs: (0..4)
                .map(|i| Seg2::Line {
                    a: corners[i],
                    b: corners[(i + 1) % 4],
                })
                .collect(),
        }
    }

    #[test]
    fn a_square_has_its_middle_and_reach_at_its_corners() {
        let points = loop_points(&square(1.0, 5.0), 8);
        let mid = bounds_middle(&points).unwrap();
        assert_eq!(mid, [3.0, 3.0]);
        assert!((reach(&points, mid) - 8f64.sqrt()).abs() < 1e-15);
        assert_eq!(bounds_middle(&[]), None);
    }

    #[test]
    fn a_circle_is_bounded_by_its_points_and_scales_about_the_origin() {
        let circle = Loop2 {
            segs: vec![Seg2::Arc {
                center: Vec2::new(2.0, 0.0),
                radius: 1.0,
                start: 0.0,
                sweep: TAU,
            }],
        };
        let points = loop_points(&circle, 4);
        assert_eq!(points.len(), 5);
        let mid = bounds_middle(&points).unwrap();
        assert!((mid[0] - 2.0).abs() < 1e-12 && mid[1].abs() < 1e-12);
        match scaled_loop(&circle, 3.0).segs[0] {
            Seg2::Arc { center, radius, .. } => {
                assert_eq!((center.x, center.y, radius), (6.0, 0.0, 3.0));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_slab_reaches_past_the_face_away_from_the_depth() {
        assert_eq!(slab_reach(1.0, false), (-0.2, 1.0));
        assert_eq!(slab_reach(-1.0, false), (-1.0, 0.2));
        assert_eq!(slab_reach(1.0, true), (-0.2, 1.2));
        // The margin is held between 0.1 and 2.
        assert_eq!(slab_reach(0.1, false), (-0.1, 0.1));
        assert_eq!(slab_reach(-20.0, false), (-20.0, 2.0));
        assert_eq!(offset_radii(10.0, (-0.2, 1.0), true), (9.8, 11.0));
        assert_eq!(offset_radii(10.0, (-0.2, 1.0), false), (9.0, 10.2));
    }

    #[test]
    fn a_cone_base_lies_one_past_the_farther_offset() {
        let (origin, k) = cone_base([0.0; 3], 10.0, (-0.2, 1.0), [0.0, 10.0, 0.0]).unwrap();
        assert!((k - 1.2).abs() < 1e-15);
        assert!((origin[1] - 12.0).abs() < 1e-12);
    }

    #[test]
    fn a_wall_runs_one_way_from_its_line_of_contact() {
        let tol = 1e-8;
        assert_eq!(wall_side((0.0, 3.0), 10.0, tol), Some(1.0));
        assert_eq!(wall_side((-3.0, 0.0), 10.0, tol), Some(-1.0));
        assert_eq!(wall_side((-1.0, 1.0), 10.0, tol), None);
        assert!(starts_at_contact((0.0, 3.0), 10.0, tol));
        assert!(!starts_at_contact((-1.0, 1.0), 10.0, tol));
        assert!(whole_turn((-3.2, 3.2)) && !whole_turn((0.0, 3.0)));
        // The plane y = 10 touches the wall about z of radius 10 along x = 0; the wall runs
        // towards -x. A point at x = -1 lies past the line; one at x = 4 does not.
        let (contact, tangent) = ([0.0, 10.0, 0.0], [-1.0, 0.0, 0.0]);
        assert!(past_contact(
            &[[-1.0, 10.0, 3.0]],
            contact,
            tangent,
            1.0,
            tol
        ));
        assert!(!past_contact(
            &[[4.0, 10.0, 3.0]],
            contact,
            tangent,
            1.0,
            tol
        ));
        let p = wall_point(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            10.0,
            ([0.0, 1.0, 0.0], tangent),
            std::f64::consts::FRAC_PI_2,
            5.0,
        );
        assert!(distance(p, [-10.0, 0.0, 5.0]) < 1e-12);
    }

    #[test]
    fn each_part_of_an_outline_past_a_line_has_its_own_heights() {
        // Past x = 0, towards +x: a comb with two teeth, z = 0 to 2 and z = 8 to 10.
        let past = ([0.0; 3], [1.0, 0.0, 0.0], 1.0, 0.0);
        let z = [0.0, 0.0, 1.0];
        let comb = [
            [-5.0, 0.0],
            [4.0, 0.0],
            [4.0, 2.0],
            [-2.0, 2.0],
            [-2.0, 8.0],
            [4.0, 8.0],
            [4.0, 10.0],
            [-5.0, 10.0],
        ]
        .map(|[x, z]| [x, 0.0, z]);
        // The same wherever the outline starts.
        for start in 0..comb.len() {
            let mut turned = comb;
            turned.rotate_left(start);
            let mut parts = heights_past(&turned, past, [0.0; 3], z);
            parts.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(parts, vec![(0.0, 2.0), (8.0, 10.0)], "from corner {start}");
        }
        // All of it past the line, and none of it.
        let all = comb.map(|[x, y, z]| [x + 6.0, y, z]);
        assert_eq!(heights_past(&all, past, [0.0; 3], z), vec![(0.0, 10.0)]);
        let none = comb.map(|[x, y, z]| [x - 6.0, y, z]);
        assert!(heights_past(&none, past, [0.0; 3], z).is_empty());
        // A side sloping over the line counts from where it crosses.
        let wedge = [[-1.0, 0.0, 0.0], [1.0, 0.0, 2.0], [-1.0, 0.0, 4.0]];
        assert_eq!(heights_past(&wedge, past, [0.0; 3], z), vec![(1.0, 3.0)]);
    }

    #[test]
    fn a_face_leaning_under_the_profiles_widens_the_band() {
        // A stretch of 1/cos 45° - 1 leans 45°: a reach of 2 sags by 2.
        let s = std::f64::consts::SQRT_2 - 1.0;
        assert!((sag_band(2.0, s, (-0.2, 1.0), 0.0) - 3.0).abs() < 1e-12);
        assert_eq!(heights(&[], [0.0; 3], [0.0, 0.0, 1.0]), None);
        assert_eq!(
            heights(
                &[[0.0, 0.0, 2.0], [1.0, 1.0, -1.0]],
                [0.0; 3],
                [0.0, 0.0, 1.0]
            ),
            Some((-1.0, 2.0))
        );
        assert!((past_reach([0.0; 3], [3.0, 4.0, 0.0], [3.0, 4.0, 0.0]) - 11.0).abs() < 1e-12);
        assert_eq!(padded((1.0, 3.0), 0.5), (0.5, 3.0));
        assert_eq!(widened((1.0, 3.0), 0.5), (0.5, 3.5));
        assert_eq!(depth_margin(-2.0), 3.0);
        assert!(same_volume(1.0, 1.0 + 1e-12) && !same_volume(1.0, 1.001));
        let [low, high] = band_sides([0.0; 3], [0.0, 0.0, 1.0], 2.0);
        assert_eq!(low, ([0.0, 0.0, -2.0], [0.0, 0.0, 1.0]));
        assert_eq!(high, ([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]));
        assert_eq!(bore_reach(10.0, -1.0), 13.0);
        assert_eq!(
            frame_normal([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Some([0.0, 0.0, 1.0])
        );
    }

    #[test]
    fn square_axes_are_the_kernels() {
        // What the kernel's square_axes gives for these directions; along y the second
        // reference axis, z, is taken.
        assert_eq!(
            square_axes([0.0, 0.0, 1.0]),
            Some(([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]))
        );
        assert_eq!(
            square_axes([0.0, 0.0, -2.0]),
            Some(([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]))
        );
        assert_eq!(
            square_axes([0.0, 3.0, 0.0]),
            Some(([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]))
        );
        assert_eq!(square_axes([0.0; 3]), None);
        assert_eq!(square_axes([1e-13, 0.0, 0.0]), None);
        for d in [[1.0, 2.0, 3.0], [-0.3, 0.1, 5.0], [1e-3, -7.0, 2.5]] {
            let (x, y) = square_axes(d).unwrap();
            let n = frame_normal(x, y).unwrap();
            let l = distance(d, [0.0; 3]);
            assert!(distance(n, [d[0] / l, d[1] / l, d[2] / l]) < 1e-15, "{d:?}");
        }
    }
}
