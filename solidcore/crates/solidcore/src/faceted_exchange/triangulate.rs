//! Source faces cut into triangles over their own corners: a flat polygon with holes, as an
//! interchange file gives a face, by ear clipping.
//!
//! Unlike mesh reconstruction's cap triangulation, which refuses crossing constraints, this one
//! is tolerant: damaged files have faces whose rings touch or cross themselves, and those are
//! still cut into triangles that hang together along every edge. It adds no corners, and a
//! corner on a straight run may be left out (see [`triangulate`]).

use super::difference::Refusal;
use super::geometry::{relative, signed_area};
use crate::math::det;
use crate::Vec3;

type P2 = [f64; 2];
type P3 = [f64; 3];

/// Twice the signed area of the triangle `a`, `b`, `c`: positive when it turns left.
fn turn(a: P2, b: P2, c: P2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// The squared distance between two points.
fn far2(a: P2, b: P2) -> f64 {
    (b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])
}

/// Each side of a closed ring of point indices, as the indices of its ends.
fn sides(ids: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    ids.iter().copied().zip(ids.iter().copied().cycle().skip(1))
}

/// Triangulate a polygon with holes by ear clipping. Returns the points (the outer ring, then
/// each hole of three points or more, as given) and triangles over them, counter-clockwise.
///
/// What is left when three corners are in a line is no triangle: the one that lies between the
/// other two meets its neighbours part way along their edge, as any vertex on a straight run
/// that was clipped away does, and is joined to them where meshes are joined.
pub fn triangulate(outer: &[P2], holes: &[Vec<P2>]) -> (Vec<P2>, Vec<[u32; 3]>) {
    let mut points: Vec<P2> = outer.to_vec();
    let mut ring: Vec<usize> = (0..outer.len()).collect();
    if signed_area(outer) < 0.0 {
        ring.reverse();
    }
    // Holes run clockwise and join the outer ring through a bridge each.
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for hole in holes.iter().filter(|h| h.len() >= 3) {
        let base = points.len();
        points.extend_from_slice(hole);
        let mut ids: Vec<usize> = (base..base + hole.len()).collect();
        if signed_area(hole) > 0.0 {
            ids.reverse();
        }
        loops.push(ids);
    }
    let at = |i: usize| points.get(i).copied().unwrap_or([f64::NAN; 2]);
    let corner = |ids: &[usize], k: usize| ids.get(k).map_or([f64::NAN; 2], |&i| at(i));
    let reach = |ids: &Vec<usize>| ids.iter().map(|&i| at(i)[0]).fold(f64::MIN, f64::max);
    loops.sort_by(|a, b| reach(b).total_cmp(&reach(a)));
    for next in 0..loops.len() {
        let Some(hole) = loops.get(next) else {
            break;
        };
        let lead = (0..hole.len())
            .max_by(|&a, &b| corner(hole, a)[0].total_cmp(&corner(hole, b)[0]))
            .unwrap_or(0);
        let from = corner(hole, lead);
        // The nearest ring vertex the bridge reaches without crossing an edge.
        let mut order: Vec<usize> = (0..ring.len()).collect();
        let far = |i: usize| far2(from, corner(&ring, i));
        order.sort_by(|&a, &b| far(a).total_cmp(&far(b)));
        let blocked = |to: P2| {
            let crosses =
                |ids: &[usize]| sides(ids).any(|(p, q)| segments_cross(from, to, at(p), at(q)));
            // A bridge through a vertex runs along the ring there.
            let length2 = far2(from, to);
            let through = |ids: &[usize]| {
                ids.iter().any(|&k| {
                    let p = at(k);
                    let along =
                        (p[0] - from[0]) * (to[0] - from[0]) + (p[1] - from[1]) * (to[1] - from[1]);
                    p != from
                        && p != to
                        && along > 0.0
                        && along < length2
                        && turn(from, to, p).abs() <= 1e-9 * length2
                })
            };
            crosses(&ring)
                || through(&ring)
                || loops
                    .get(next..)
                    .unwrap_or(&[])
                    .iter()
                    .any(|other| crosses(other) || through(other))
        };
        // A vertex the ring passes twice (where an earlier bridge left it) is reached from the
        // side the hole lies on: within the corner the ring turns there.
        let faces = |i: usize| {
            let n = ring.len();
            let before = corner(&ring, if i == 0 { n - 1 } else { i - 1 });
            let here = corner(&ring, i);
            let after = corner(&ring, if i + 1 == n { 0 } else { i + 1 });
            if turn(before, here, after) > 0.0 {
                turn(here, from, after) <= 0.0 && turn(here, before, from) <= 0.0
            } else {
                turn(here, from, before) > 0.0 || turn(here, after, from) > 0.0
            }
        };
        let gate = order
            .iter()
            .copied()
            .find(|&i| faces(i) && !blocked(corner(&ring, i)))
            .or_else(|| order.iter().copied().find(|&i| !blocked(corner(&ring, i))))
            .unwrap_or(0);
        let mut joined = ring.get(..=gate).unwrap_or(&[]).to_vec();
        joined.extend(
            hole.get(lead..)
                .unwrap_or(&[])
                .iter()
                .chain(hole.get(..=lead).unwrap_or(&[])),
        );
        joined.extend(ring.get(gate..).unwrap_or(&[]));
        ring = joined;
    }

    // Corners are told from straight runs in numbers near the polygon's own size: a polygon far
    // from the origin would lose them in the noise of large coordinates.
    let low = points
        .iter()
        .fold([f64::MAX; 2], |low, p| [low[0].min(p[0]), low[1].min(p[1])]);
    let high = points.iter().fold([f64::MIN; 2], |high, p| {
        [high[0].max(p[0]), high[1].max(p[1])]
    });
    let near: Vec<P2> = points
        .iter()
        .map(|p| [p[0] - low[0], p[1] - low[1]])
        .collect();
    let spot = |i: usize| near.get(i).copied().unwrap_or([f64::NAN; 2]);
    let size = (high[0] - low[0]).max(high[1] - low[1]).max(0.0);
    // How far a vertex stands off the line through its neighbours before it is a corner (a
    // tenth of a micrometre, a tenth of what points are told apart by: files have faces that are
    // slivers of no width, all their points in a line but for the last digits), and how much of
    // a triangle's doubled area is noise.
    let (off, noise) = ((1e-9 * size).max(1e-4), (1e-12 * size * size).max(1e-14));
    let mut triangles = Vec::new();
    while ring.len() > 3 {
        let n = ring.len();
        let id = |i: usize| ring.get(i).copied().unwrap_or(usize::MAX);
        let before = |i: usize| if i == 0 { n - 1 } else { i - 1 };
        let after = |i: usize| if i + 1 == n { 0 } else { i + 1 };
        let corner = |i: usize| (spot(id(before(i))), spot(id(i)), spot(id(after(i))));
        // How far the vertex stands to the left of the line through its neighbours.
        let lean = |i: usize| {
            let (a, b, c) = corner(i);
            let chord = far2(a, c).sqrt();
            if chord > 0.0 {
                turn(a, b, c) / chord
            } else {
                0.0
            }
        };
        // An ear: a corner that turns left, with no other vertex in its triangle (`within` says
        // how far in: on its edges counts, or only inside). Corners met again at a bridge do not
        // count.
        let ear = |i: usize, within: f64| {
            let (a, b, c) = corner(i);
            lean(i) > off
                && !ring.iter().any(|&k| {
                    let p = spot(k);
                    p != a
                        && p != b
                        && p != c
                        && turn(a, b, p) >= within
                        && turn(b, c, p) >= within
                        && turn(c, a, p) >= within
                })
        };
        // A ring that touches itself may have no ear with nothing on its edges: then a vertex on
        // a straight run goes, then an ear with something on its edge, and of a ring that crosses
        // itself whatever corner turns left, or else any: the triangles still hang together
        // along every edge.
        let (cut, is_ear) = match (0..n).find(|&i| ear(i, 0.0)) {
            Some(i) => (i, true),
            None => match (0..n).find(|&i| lean(i).abs() <= off) {
                Some(i) => (i, false),
                None => (
                    (0..n)
                        .find(|&i| ear(i, noise))
                        .or_else(|| (0..n).find(|&i| lean(i) > off))
                        .unwrap_or(0),
                    true,
                ),
            },
        };
        if is_ear {
            triangles.push([
                id(before(cut)) as u32,
                id(cut) as u32,
                id(after(cut)) as u32,
            ]);
        }
        let mut k = 0;
        ring.retain(|_| {
            let keep = k != cut;
            k += 1;
            keep
        });
    }
    if let &[a, b, c] = ring.as_slice() {
        let longest = [(a, b), (b, c), (c, a)]
            .map(|(p, q)| {
                let (p, q) = (spot(p), spot(q));
                det::hypot(q[0] - p[0], q[1] - p[1])
            })
            .into_iter()
            .fold(0.0, f64::max);
        if longest > 0.0 && turn(spot(a), spot(b), spot(c)).abs() / longest > off {
            triangles.push([a as u32, b as u32, c as u32]);
        }
    }
    (points, triangles)
}

/// Whether two segments cross at a point inside both.
fn segments_cross(a: P2, b: P2, c: P2, d: P2) -> bool {
    if a == c || a == d || b == c || b == d {
        return false;
    }
    let (d1, d2) = (turn(a, b, c), turn(a, b, d));
    let (d3, d4) = (turn(c, d, a), turn(c, d, b));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn face_normal(outer: &[P3]) -> Option<P3> {
    // Newell's normal copes with rings that are only nearly flat.
    let origin = outer.first().copied().unwrap_or([0.; 3]);
    let mut normal = [0.0f64; 3];
    for (p, q) in outer.iter().zip(outer.iter().cycle().skip(1)) {
        let (p, q) = (relative(*p, origin), relative(*q, origin));
        normal[0] += (p[1] - q[1]) * (p[2] + q[2]);
        normal[1] += (p[2] - q[2]) * (p[0] + q[0]);
        normal[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    (len.is_finite() && len >= 1e-12).then(|| normal.map(|c| c / len))
}

/// Correct a marked outer bound that is smaller than another ring, only when constrained
/// triangulation proves that the larger ring encloses all the others as separate holes.
/// The rings must be planar within `precision`; ambiguous or crossing bounds are refused.
/// A marked outer bound with no larger ring is left unchanged, not fully validated.
pub fn repair_outer_bound(
    outer: &mut Vec<P3>,
    holes: &mut [Vec<P3>],
    precision: f64,
) -> Result<bool, Refusal> {
    if !precision.is_finite() || precision <= 0. {
        return Err(Refusal::Invalid);
    }
    if holes.is_empty() {
        return Ok(false);
    }
    let normal = face_normal(outer).ok_or(Refusal::Invalid)?;
    let origin = outer.first().copied().ok_or(Refusal::Invalid)?;
    let axis = normal
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
        .map(|(i, _)| i)
        .ok_or(Refusal::Invalid)?;
    let project = |point: &P3| {
        let [x, y, z] = relative(*point, origin);
        match axis {
            0 => [y, z],
            1 => [z, x],
            _ => [x, y],
        }
    };
    let rings: Vec<Vec<P2>> = std::iter::once(outer.as_slice())
        .chain(holes.iter().map(Vec::as_slice))
        .map(|ring| ring.iter().map(project).collect())
        .collect();
    let areas: Vec<f64> = rings.iter().map(|ring| signed_area(ring)).collect();
    if areas.iter().any(|area| !area.is_finite()) {
        return Err(Refusal::Invalid);
    }
    let (outer_area, hole_areas) = areas.split_first().ok_or(Refusal::Invalid)?;
    let Some((replacement, _)) = hole_areas
        .iter()
        .enumerate()
        .filter(|(_, area)| area.abs() > outer_area.abs())
        .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
    else {
        return Ok(false);
    };
    let normal = Vec3::from(normal);
    if outer.iter().chain(holes.iter().flatten()).any(|point| {
        !point.iter().all(|x| x.is_finite())
            || Vec3::from(relative(*point, origin)).dot(normal).abs() > precision
    }) {
        return Err(Refusal::Invalid);
    }
    let mut points = Vec::new();
    let mut loops = Vec::new();
    for ring in &rings {
        let start = points.len();
        points.extend_from_slice(ring);
        loops.push(start..points.len());
    }
    let triangles =
        crate::mesh_reconstruction::cap::triangulate(&points, &loops).ok_or(Refusal::Invalid)?;
    let mut edges = std::collections::HashMap::<(u32, u32), i32>::new();
    for [a, b, c] in triangles {
        for (a, b) in [(a, b), (b, c), (c, a)] {
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    // Exactly one ring bounds material on its inside; every other ring bounds a hole.
    for (i, (ring, area)) in loops.iter().zip(areas).enumerate() {
        if area == 0. {
            return Err(Refusal::Invalid);
        }
        let winding = if area > 0. { 1 } else { -1 };
        let expected = if i == replacement + 1 {
            winding
        } else {
            -winding
        };
        for (a, b) in ring.clone().zip(ring.clone().cycle().skip(1)) {
            let a = u32::try_from(a).map_err(|_| Refusal::Limit)?;
            let b = u32::try_from(b).map_err(|_| Refusal::Limit)?;
            let net = edges.get(&(a.min(b), a.max(b))).copied().unwrap_or(0);
            if net * (if a < b { 1 } else { -1 }) != expected {
                return Err(Refusal::Invalid);
            }
        }
    }
    std::mem::swap(outer, holes.get_mut(replacement).ok_or(Refusal::Invalid)?);
    Ok(true)
}

/// Triangulate a flat polygon with holes given in space, by projecting it onto its own plane.
/// Returns the points (outer ring, then each hole of three points or more) and triangles over
/// them.
pub fn triangulate_face(
    outer: &[[f64; 3]],
    holes: &[Vec<[f64; 3]>],
) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let origin = outer.first().copied().unwrap_or([0.; 3]);
    let all: Vec<[f64; 3]> = outer
        .iter()
        .chain(holes.iter().filter(|h| h.len() >= 3).flatten())
        .copied()
        .collect();
    let Some(n) = face_normal(outer) else {
        return (all, Vec::new());
    };
    let seed = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = Vec3::from(seed).cross(n.into()).to_array();
    let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let u = u.map(|c| c / ul);
    let v = Vec3::from(n).cross(u.into()).to_array();
    let flat = |p: &[f64; 3]| {
        let p = relative(*p, origin);
        [
            p[0] * u[0] + p[1] * u[1] + p[2] * u[2],
            p[0] * v[0] + p[1] * v[1] + p[2] * v[2],
        ]
    };
    let outer2: Vec<P2> = outer.iter().map(flat).collect();
    let holes2: Vec<Vec<P2>> = holes.iter().map(|h| h.iter().map(flat).collect()).collect();
    let (_, triangles) = triangulate(&outer2, &holes2);
    (all, triangles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_degenerate_face_keeps_the_documented_point_order() {
        let outer = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
        let holes = [
            vec![[3., 0., 0.], [4., 0., 0.]],
            vec![[5., 0., 0.], [6., 0., 0.], [7., 0., 0.]],
        ];
        let (points, triangles) = triangulate_face(&outer, &holes);
        assert_eq!(
            points,
            outer.iter().chain(&holes[1]).copied().collect::<Vec<_>>()
        );
        assert!(triangles.is_empty());
    }

    #[test]
    fn a_mislabeled_outer_bound_is_repaired_without_changing_its_points() {
        for (offset, tilted) in [(0., false), (100_000_000., false), (0., true)] {
            let at = |x, y| {
                if tilted {
                    [x, 0.6 * y, 0.8 * y]
                } else {
                    [offset + x, offset + y, 0.]
                }
            };
            let actual_outer = vec![at(0., 0.), at(10., 0.), at(10., 10.), at(0., 10.)];
            let first_hole = vec![at(2., 2.), at(4., 2.), at(4., 4.), at(2., 4.)];
            let mut outer = first_hole.clone();
            let mut holes = [
                actual_outer.clone(),
                vec![at(6., 6.), at(7., 6.), at(7., 7.), at(6., 7.)],
            ];
            assert_eq!(repair_outer_bound(&mut outer, &mut holes, 1e-4), Ok(true));
            assert_eq!(outer, actual_outer);
            assert_eq!(holes[0], first_hole);
            let (points, triangles) = triangulate_face(&outer, &holes);
            let area = super::super::mesh::Mesh::new(points, triangles).area_mm2();
            assert!((area - 95.).abs() < 1e-6, "{area}");
            assert_eq!(repair_outer_bound(&mut outer, &mut holes, 1e-4), Ok(false));
        }
    }

    #[test]
    fn a_larger_bound_is_not_enough_to_reinterpret_a_face() {
        let square = |x, y, z, side| {
            vec![
                [x, y, z],
                [x + side, y, z],
                [x + side, y + side, z],
                [x, y + side, z],
            ]
        };
        let enclosing = square(0., 0., 0., 10.);
        for (mut outer, mut holes) in [
            (square(20., 2., 0., 2.), vec![enclosing.clone()]),
            (square(-1., 2., 0., 2.), vec![enclosing.clone()]),
            (square(0., 2., 0., 2.), vec![enclosing.clone()]),
            (
                square(2., 2., 0., 2.),
                vec![enclosing.clone(), square(20., 2., 0., 1.)],
            ),
            (square(2., 2., 1., 2.), vec![enclosing]),
        ] {
            let before = (outer.clone(), holes.clone());
            assert_eq!(
                repair_outer_bound(&mut outer, &mut holes, 1e-4),
                Err(Refusal::Invalid)
            );
            assert_eq!((outer, holes), before);
        }
    }

    #[test]
    fn a_face_with_aligned_corners_and_holes_is_cut_into_its_own_area() {
        // A T far from the origin, with vertices on its straight runs and two holes whose
        // corners line up with them and with each other: triangles that overlap, or lie outside
        // it, would add up to more than its area.
        let at = |x: f64, y: f64| [27_000.0 + x, -8_000.0 + y];
        let outer = vec![
            at(0., 0.),
            at(100., 0.),
            at(200., 0.),
            at(300., 0.),
            at(300., 100.),
            at(200., 100.),
            at(200., 300.),
            at(100., 300.),
            at(100., 100.),
            at(0., 100.),
        ];
        let holes = vec![
            vec![at(120., 20.), at(180., 20.), at(180., 80.), at(120., 80.)],
            vec![
                at(120., 120.),
                at(180., 120.),
                at(180., 280.),
                at(120., 280.),
            ],
        ];
        let (points, triangles) = triangulate(&outer, &holes);
        let area = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            turn(a, b, c) / 2.0
        };
        assert!(
            triangles.iter().all(|t| area(t) > -1e-6),
            "a triangle turns the wrong way"
        );
        let whole: f64 = triangles.iter().map(area).sum();
        assert!(
            (whole - (300.0 * 100.0 + 100.0 * 200.0 - 60.0 * 60.0 - 60.0 * 160.0)).abs() < 1e-6,
            "{whole}"
        );
        // And they hang together: every edge inside is shared by two, running opposite ways.
        let mut ways: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
        for t in &triangles {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *ways.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
        assert!(ways.values().all(|n| n.abs() <= 1));
    }

    #[test]
    fn a_face_with_corners_that_are_not_numbers_does_not_panic() {
        // A damaged file's corners: some not numbers or past any size, in faces of many sizes,
        // so that sorting them by a comparison that is not an order would be noticed.
        for n in 8..80 {
            for every in 2..6 {
                let outer: Vec<P2> = (0..n)
                    .map(|k| {
                        let a = f64::from(k) / f64::from(n) * std::f64::consts::TAU;
                        match k % every {
                            0 => [f64::NAN, 0.0],
                            1 if every > 3 => [f64::INFINITY, f64::NEG_INFINITY],
                            _ => [1000.0 * det::cos(a), 1000.0 * det::sin(a)],
                        }
                    })
                    .collect();
                let hole = vec![
                    [-100.0, -100.0],
                    [-100.0, 100.0],
                    [100.0, 100.0],
                    [100.0, -100.0],
                ];
                let _ = triangulate(&outer, &[hole]);
            }
        }
    }

    #[test]
    fn a_tilted_face_with_a_hole_keeps_its_points_and_area() {
        // A square with a square hole, standing on a slant: the triangles tile the ring.
        let tilt = |x: f64, y: f64| [x, 0.6 * y, 0.8 * y];
        let outer = vec![tilt(0., 0.), tilt(10., 0.), tilt(10., 10.), tilt(0., 10.)];
        let holes = vec![
            vec![tilt(2., 2.), tilt(2., 4.), tilt(4., 4.), tilt(4., 2.)],
            vec![tilt(5., 5.), tilt(6., 5.)],
        ];
        let (points, triangles) = triangulate_face(&outer, &holes);
        assert_eq!(points.len(), 8, "the hole of two points is left out");
        let area: f64 = triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| Vec3::from(points[i as usize]));
                (b - a).cross(c - a).length() / 2.0
            })
            .sum();
        assert!((area - 96.0).abs() < 1e-9, "{area}");
    }
}
