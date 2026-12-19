//! Whether a triangle mesh whose points move turns a triangle over on the way, and how far each
//! point of a surface moves where it has no normal of its own.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // `!(x > y)`: a NaN must take the refusing branch

use std::collections::{BTreeMap, HashSet};

use crate::det;
use crate::vec_geom::Vec3Geom as _;
use crate::vector::solid_angle_terms;
use cad_values::Vec3;

/// Whether the triangle `[a, b, c]` faces along `n`: its normal (by its winding) leans toward it.
#[must_use]
pub fn faces_along([a, b, c]: [Vec3; 3], n: Vec3) -> bool {
    (b - a).cross(c - a).dot(n) > 0.0
}

/// Whether every triangle of `triangles` that `on` takes (by its place) faces along `n` at the
/// points `positions`; a triangle with a corner past `positions` does not.
#[must_use]
pub fn all_face_along(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    on: impl Fn(usize) -> bool,
    n: Vec3,
) -> bool {
    triangles
        .iter()
        .enumerate()
        .filter(|(i, _)| on(*i))
        .all(|(_, t)| corners(positions, *t).is_some_and(|t| faces_along(t, n)))
}

fn corners(ps: &[Vec3], t: [u32; 3]) -> Option<[Vec3; 3]> {
    Some([
        *ps.get(t[0] as usize)?,
        *ps.get(t[1] as usize)?,
        *ps.get(t[2] as usize)?,
    ])
}

/// The share in [0, 1] of the move from `from` to `to` at which the first triangle that `on` takes
/// (by its place in `triangles`) turns over: its normal leaves the side of its normal before the
/// move. `None` when none does, not even as the move ends.
#[must_use]
pub fn fold_limit(
    from: &[Vec3],
    to: &[Vec3],
    triangles: &[[u32; 3]],
    on: impl Fn(usize) -> bool,
) -> Option<f64> {
    let mut limit: Option<f64> = None;
    for (i, t) in triangles.iter().enumerate() {
        if !on(i) {
            continue;
        }
        let (Some(before), Some(after)) = (corners(from, *t), corners(to, *t)) else {
            continue;
        };
        let s = folds_at(before, after);
        if s <= 1.0 {
            limit = Some(limit.map_or(s, |l| l.min(s)));
        }
    }
    limit
}

/// The share of the move from `from` to `to` at which a triangle turns over; infinite when it does
/// not (or has no area to turn).
#[must_use]
pub fn folds_at([a, b, c]: [Vec3; 3], [a1, b1, c1]: [Vec3; 3]) -> f64 {
    // Sides at share s: e(s) = e0 + s de; the normal (e1 × e2)(s) is quadratic in s, and so is
    // its dot with the normal before the move: q(s) = k0 + k1 s + k2 s².
    let (e1, e2) = (b - a, c - a);
    let (d1, d2) = ((b1 - a1) - e1, (c1 - a1) - e2);
    let n0 = e1.cross(e2);
    let k0 = n0.dot(n0);
    if !(k0 > 0.0) {
        return f64::INFINITY;
    }
    let k1 = (e1.cross(d2) + d1.cross(e2)).dot(n0);
    let k2 = d1.cross(d2).dot(n0);
    first_root(k0, k1, k2)
}

/// The smallest root above 0 of k0 + k1 s + k2 s² (k0 > 0); infinite when there is none.
#[must_use]
pub fn first_root(k0: f64, k1: f64, k2: f64) -> f64 {
    if k2.abs() <= 1e-12 * (k0.abs() + k1.abs()) {
        return if k1 < 0.0 { -k0 / k1 } else { f64::INFINITY };
    }
    let disc = k1 * k1 - 4.0 * k2 * k0;
    if disc < 0.0 {
        return f64::INFINITY;
    }
    // The root whose two terms add, and the other from the product of the two (k0 / k2): taken as
    // a difference it would lose its digits where k1 is much the largest.
    let q = -(k1 + disc.sqrt().copysign(k1)) / 2.0;
    [q / k2, k0 / q]
        .into_iter()
        .filter(|s| *s > 0.0)
        .fold(f64::INFINITY, f64::min)
}

/// How a point of a surface moves when raised.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Along its unit normal.
    Normal(Vec3),
    /// It has no normal (a cone's tip): along the way [`tip_direction`] gives, if any.
    Tip(Option<Vec3>),
}

/// How a point whose normal is `normal` (of any length, or none) moves: along it scaled to unit
/// length, or where it has no length, as `tip` says.
pub fn point_way(normal: Vec3, tip: impl FnOnce() -> Option<Vec3>) -> Way {
    match normal.normalized() {
        Some(n) => Way::Normal(n),
        None => Way::Tip(tip()),
    }
}

/// The way the point `tip` of a surface moves where it has no normal of its own (a cone's tip),
/// given the triangles round it that `on` takes: along the middle of their normals (each weighed by
/// its angle at the tip), so much farther than one unit that the tip stays a tip of the sides
/// round it, each moved by one unit along its own normal; at most `most` units. `None` where those
/// normals have no middle.
#[must_use]
pub fn tip_direction(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    on: impl Fn(usize) -> bool,
    tip: usize,
    most: f64,
) -> Option<Vec3> {
    let round: Vec<(Vec3, f64)> = triangles
        .iter()
        .enumerate()
        .filter(|(i, _)| on(*i))
        .filter_map(|(_, t)| {
            let (p, a, b) = super::turns(*t)
                .into_iter()
                .find(|turn| turn.0 as usize == tip)?;
            let at = |i: u32| positions.get(i as usize).copied();
            let (p, a, b) = (at(p)?, at(a)?, at(b)?);
            let normal = (a - p).cross(b - p);
            let angle = det::atan2(normal.len(), (a - p).dot(b - p));
            Some((normal.normalized()?, angle))
        })
        .collect();
    let middle = (round.iter().fold(Vec3::ZERO, |s, (n, w)| s + *n * *w)).normalized()?;
    let (lean, all) = round.iter().fold((0.0, 0.0), |(s, all), (n, w)| {
        (s + (*n).dot(middle) * w, all + w)
    });
    let lean = lean / all;
    (lean > 0.0).then(|| middle * (1.0 / lean).min(most))
}

/// For each of `points` points, whether it lies on a triangle that `inside` takes (by its place in
/// `triangles`) and on none that it does not: the points that move with a part of a mesh, its
/// border with the rest staying.
#[must_use]
pub fn inner_points(
    points: usize,
    triangles: &[[u32; 3]],
    inside: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let (mut on, mut elsewhere) = (vec![false; points], vec![false; points]);
    for (i, t) in triangles.iter().enumerate() {
        let marks = if inside(i) { &mut on } else { &mut elsewhere };
        for &p in t {
            if let Some(m) = marks.get_mut(p as usize) {
                *m = true;
            }
        }
    }
    on.iter()
        .zip(&elsewhere)
        .map(|(on, out)| *on && !*out)
        .collect()
}

/// For each of `points` points, the shell it is on: the same number for two points exactly when
/// `triangles` lead from one to the other over points they share.
#[must_use]
pub fn shells(points: usize, triangles: &[[u32; 3]]) -> Vec<usize> {
    fn root(of: &mut [usize], mut i: usize) -> usize {
        while let Some(&up) = of.get(i).filter(|up| **up != i) {
            // Each point looked up is hung on its grandparent, so the way up stays short.
            let over = of.get(up).copied().unwrap_or(up);
            if let Some(x) = of.get_mut(i) {
                *x = over;
            }
            i = over;
        }
        i
    }
    let mut of: Vec<usize> = (0..points).collect();
    for t in triangles {
        for (a, b, _) in super::turns(*t) {
            let (a, b) = (root(&mut of, a as usize), root(&mut of, b as usize));
            if let Some(x) = of.get_mut(a.max(b)) {
                *x = a.min(b);
            }
        }
    }
    for i in 0..points {
        let r = root(&mut of, i);
        if let Some(x) = of.get_mut(i) {
            *x = r;
        }
    }
    of
}

/// The outermost points along each axis of every shell of `still` (by its number in `shells`,
/// [`shells`]'s) that no triangle of `moved` is on, each with its shell: at most six of one shell,
/// and not all on one plane unless the shell is.
#[must_use]
pub fn shells_apart(
    points: &[Vec3],
    shells: &[usize],
    moved: &[[u32; 3]],
    still: &[[u32; 3]],
) -> Vec<(usize, Vec3)> {
    let shell = |i: u32| shells.get(i as usize).copied();
    let moving: HashSet<usize> = moved.iter().filter_map(|t| shell(t[0])).collect();
    let mut ends: BTreeMap<usize, [Vec3; 6]> = BTreeMap::new();
    for i in still.iter().flatten() {
        let (Some(s), Some(p)) = (shell(*i), points.get(*i as usize)) else {
            continue;
        };
        if moving.contains(&s) {
            continue;
        }
        let e = ends.entry(s).or_insert([*p; 6]);
        let along: [fn(Vec3) -> f64; 3] = [|p| p.x, |p| p.y, |p| p.z];
        for ([low, high], at) in e.as_chunks_mut::<2>().0.iter_mut().zip(along) {
            if at(*p) < at(*low) {
                *low = *p;
            }
            if at(*p) > at(*high) {
                *high = *p;
            }
        }
    }
    let mut apart: Vec<(usize, Vec3)> = Vec::new();
    for (s, e) in ends {
        for p in e {
            if !apart.contains(&(s, p)) {
                apart.push((s, p));
            }
        }
    }
    apart
}

/// Whether the surface `triangles`, its points moving from `from` to `to` with those on its rim
/// staying, goes over one of `at`: the point is then between where the surface was and where it
/// is. One the surface only touches is not.
#[must_use]
pub fn goes_over(
    from: &[Vec3],
    to: &[Vec3],
    triangles: &[[u32; 3]],
    at: impl IntoIterator<Item = Vec3>,
) -> bool {
    let mut at = at.into_iter().peekable();
    if at.peek().is_none() {
        return false;
    }
    let pairs: Vec<[[Vec3; 3]; 2]> = triangles
        .iter()
        .filter_map(|t| Some([corners(from, *t)?, corners(to, *t)?]))
        .collect();
    let (low, high) = pairs.iter().flatten().flatten().fold(
        (
            Vec3::new(1.0, 1.0, 1.0) * f64::INFINITY,
            Vec3::new(1.0, 1.0, 1.0) * f64::NEG_INFINITY,
        ),
        |(low, high), p| (low.min(*p), high.max(*p)),
    );
    at.filter(|p| p.min(high).max(low) == *p).any(|p| {
        // The surface where it is and, turned round, where it was close on each other at the rim:
        // seen from between them they fill the whole sphere (4 π), from elsewhere nothing, and
        // from a point on one of them half.
        let seen: f64 = pairs
            .iter()
            .map(|[was, is]| solid_angle(p, *is) - solid_angle(p, *was))
            .sum();
        seen.abs() > 3.0 * std::f64::consts::PI
    })
}

/// How much of the sphere round `p` the triangle covers (of 4 π), its sign by the side seen; 0 in
/// its plane.
fn solid_angle(p: Vec3, corners: [Vec3; 3]) -> f64 {
    let (over, under) = solid_angle_terms(corners.map(|q| (q - p).into()));
    if over == 0.0 {
        0.0
    } else {
        2.0 * det::atan2(over, under)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A triangle whose corner is dragged across its opposite side turns over halfway there.
    #[test]
    fn a_corner_dragged_across_turns_the_triangle_over_halfway() {
        let flat = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)];
        let across = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0)];
        assert!((folds_at(flat, across) - 0.5).abs() < 1e-12);
        let lifted = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 5.0)];
        assert_eq!(folds_at(flat, lifted), f64::INFINITY);
        let ps = [flat.as_slice(), &[v(0.0, -1.0, 0.0)]].concat();
        let to = [flat[0], flat[1], v(0.0, -1.0, 0.0), v(0.0, -1.0, 0.0)];
        let limit = |to: &[Vec3], on: bool| fold_limit(&ps, to, &[[0, 1, 2]], |_| on);
        assert!((limit(&to, true).unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(limit(&to, false), None);
        // Folded flat just as the move ends is a fold too; short of it is none.
        let end = |y: f64| [flat[0], flat[1], v(0.0, y, 0.0), v(0.0, -1.0, 0.0)];
        assert_eq!(limit(&end(0.0), true), Some(1.0));
        assert_eq!(limit(&end(0.25), true), None);
    }

    /// The smallest root above 0, however much larger the other is: s² − 10⁹ s + 1 has 10⁻⁹ and
    /// 10⁹ (to 1 part in 10¹⁸); (s − 2)(s − 3) has 2; s² + 1 and (s + 1)(s + 2) have none.
    #[test]
    fn the_first_root_keeps_its_digits_beside_a_large_one() {
        assert!((first_root(1.0, -1e9, 1.0) * 1e9 - 1.0).abs() < 1e-12);
        assert!((first_root(6.0, -5.0, 1.0) - 2.0).abs() < 1e-12);
        assert!((first_root(1.0, 0.0, -4.0) - 0.5).abs() < 1e-12);
        assert_eq!(first_root(1.0, 0.0, 1.0), f64::INFINITY);
        assert_eq!(first_root(2.0, 3.0, 1.0), f64::INFINITY);
    }

    /// Two triangles sharing a point are one shell, a third apart from them another.
    #[test]
    fn triangles_that_share_a_point_are_one_shell() {
        let of = shells(9, &[[4, 5, 6], [0, 1, 2], [2, 3, 8]]);
        assert!([1, 2, 3, 8].iter().all(|&i| of[i] == of[0]), "{of:?}");
        assert!(of[4] == of[5] && of[5] == of[6] && of[4] != of[0] && of[7] != of[0]);
    }

    /// A square raised 3 in its middle, its rim staying, goes over a point 1 above the middle and over
    /// none 4 above it, 1 below it or on it, nor over one beside the pyramid it makes. Of two
    /// shells, only the one nothing moves on is apart, with its outermost points.
    #[test]
    fn a_surface_goes_over_what_is_between() {
        let mut from = vec![
            v(-5.0, -5.0, 0.0),
            v(5.0, -5.0, 0.0),
            v(5.0, 5.0, 0.0),
            v(-5.0, 5.0, 0.0),
            v(0.0, 0.0, 0.0),
        ];
        let square = [[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]];
        let mut to = from.clone();
        to[4].z = 3.0;
        let over = |p: Vec3| goes_over(&from, &to, &square, [p]);
        assert!(over(v(0.1, 0.2, 1.0)) && over(v(-1.0, 1.5, 0.5)));
        for p in [
            v(0.1, 0.2, 4.0),
            v(0.1, 0.2, -1.0),
            v(1.0, 2.0, 0.0),
            v(4.0, 0.0, 2.0),
            v(9.0, 0.0, 1.0),
        ] {
            assert!(!over(p), "{p:?}");
        }
        assert!(!goes_over(&from, &to, &square, []));
        from.extend([
            v(0.0, 0.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(0.0, 1.0, 2.0),
            v(0.1, 0.1, 1.1),
        ]);
        let shells = shells(9, &[square.as_slice(), &[[5, 6, 7], [5, 7, 8]]].concat());
        let apart = shells_apart(&from, &shells, &square, &[[5, 6, 7], [5, 7, 8]]);
        assert!(apart.iter().all(|(s, _)| *s == shells[5]), "{apart:?}");
        assert_eq!(
            apart.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
            [from[5], from[6], from[7]]
        );
    }

    /// A cone's tip moves along its axis, farther than a unit by as much as its sides lean.
    #[test]
    fn a_cone_tip_moves_along_its_axis() {
        let mut ps = vec![v(0.0, 0.0, 1.0)];
        let n = 8u32;
        for k in 0..n {
            let a = std::f64::consts::TAU * f64::from(k) / f64::from(n);
            ps.push(v(det::cos(a), det::sin(a), 0.0));
        }
        let tris: Vec<[u32; 3]> = (0..n).map(|k| [0, 1 + k, 1 + (k + 1) % n]).collect();
        let way = tip_direction(&ps, &tris, |_| true, 0, 4.0).unwrap();
        assert!(
            way.x.abs() < 1e-9 && way.y.abs() < 1e-9 && way.z > 1.0,
            "{way:?}"
        );
        assert!(tip_direction(&ps, &tris, |_| false, 0, 4.0).is_none());
    }

    /// The points that move are those on the part and on nothing else.
    #[test]
    fn inner_points_leave_the_border_out() {
        let tris = [[0, 1, 2], [1, 3, 2]];
        assert_eq!(
            inner_points(4, &tris, |i| i == 0),
            [true, false, false, false]
        );
    }
}
