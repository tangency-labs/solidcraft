//! Nesting's refusals the fill's ops tests do not reach (a hole within a hole; an opening deeper
//! than its rim is wide, as a tube drilled across from both walls) and the seams' ends (the ring's
//! start pair; the pieces' chain, a loop of one vertex leaving one end free, every vertex one
//! seam's end at most; a seam across a third island refused). Loops are polygons of lines.

use super::*;
use crate::math::det;
use std::f64::consts::PI;

/// The line from `a` to `b` as a curve of degree 1 on `[0, 1]`.
fn line(a: Vec3, b: Vec3) -> Curve {
    Curve::new(
        vec![
            CPoint::new(a.x, a.y, a.z, 1.0),
            CPoint::new(b.x, b.y, b.z, 1.0),
        ],
        1,
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap()
}

/// The closed polygon through `points`, one line per side.
fn polygon(points: &[Vec3]) -> Vec<Curve> {
    (0..points.len())
        .map(|i| line(points[i], points[(i + 1) % points.len()]))
        .collect()
}

/// The closed polygon through `points` as one curve of degree 1 (its one vertex the first point).
fn one_edge(points: &[Vec3]) -> Curve {
    let mut ctrl: Vec<CPoint> = points
        .iter()
        .map(|p| CPoint::new(p.x, p.y, p.z, 1.0))
        .collect();
    ctrl.push(ctrl[0]);
    let k = ctrl.len();
    let mut knots = vec![0.0];
    knots.extend((0..k).map(|i| i as f64));
    knots.push((k - 1) as f64);
    Curve::new(ctrl, 1, knots).unwrap()
}

/// `count` points round a circle of radius `r` about `c`, in the plane square to `axis` (z or y),
/// anticlockwise about it, from angle `from`.
fn round(c: Vec3, r: f64, count: usize, from: f64, axis_y: bool) -> Vec<Vec3> {
    (0..count)
        .map(|k| {
            let (s, co) = det::sin_cos(from + 2.0 * PI * k as f64 / count as f64);
            if axis_y {
                c + Vec3::new(r * co, 0.0, -r * s)
            } else {
                c + Vec3::new(r * co, r * s, 0.0)
            }
        })
        .collect()
}

fn walked(curves: &[Curve]) -> Vec<(&Curve, bool)> {
    curves.iter().map(|c| (c, true)).collect()
}

/// A hole within a hole: octagons of radius 10, 5 and 2 about the origin in `z = 0`: the middle
/// one holds the smallest. A tube drilled across from both walls: an octagon of radius 5 in
/// `y = 0` and one of radius 3 in `y = −20`, both square to y: seen along y one holds the other,
/// but they lie 20 apart along it, more than the rim's width 10 (`SHALLOW`): deep, two openings.
#[test]
fn a_hole_within_a_hole_and_a_deep_pick_are_refused() {
    let o = Vec3::new(0.0, 0.0, 0.0);
    let [rim, hole, inner] = [10.0, 5.0, 2.0].map(|r| polygon(&round(o, r, 8, 0.0, false)));
    let loops = vec![walked(&rim), walked(&hole), walked(&inner)];
    assert_eq!(
        loop_nesting(&loops, None).unwrap(),
        Nesting::Nested { hole: 1, inner: 2 }
    );
    let near = polygon(&round(o, 5.0, 8, 0.0, true));
    let far = polygon(&round(Vec3::new(0.0, -20.0, 0.0), 3.0, 8, 0.0, true));
    let loops = vec![walked(&near), walked(&far)];
    assert_eq!(
        loop_nesting(&loops, None).unwrap(),
        Nesting::Deep { outer: 0, apart: 1 }
    );
}

/// The seams' ends. One hole: a square of side 20 and a square island of side 4 about (3, 3)
/// inside it: the start pair is the nearest pair of vertices, the rim's corner (10, 10) and the
/// island's (5, 5).
///
/// Three holes in an octagonal rim of radius 30: two squares of side 4 about (−12, 0) and (12, 0),
/// and a loop of one edge (one vertex) about (0, 12). Four seams in a chain from the rim through
/// every hole back to it; each hole's two ends differ, the one-vertex hole leaves one end to the
/// layout (`None`), and no vertex is two seams' end.
///
/// A seam across an island: a rim of one edge whose one vertex is (0, 30), an island of side 4 at
/// the origin and a bar from (−20, 10) to (20, 12) between them. The holes' order puts the island
/// first, and the rim's one vertex is the first seam's end: straight from (0, 30) to the island it
/// would cut through the bar: refused naming the seam and the bar.
#[test]
fn seams_end_at_vertices_in_a_chain_clear_of_other_islands() {
    let square = |c: Vec3, h: f64| {
        vec![
            c + Vec3::new(h, h, 0.0),
            c + Vec3::new(-h, h, 0.0),
            c + Vec3::new(-h, -h, 0.0),
            c + Vec3::new(h, -h, 0.0),
        ]
    };
    // one hole
    let rim = square(Vec3::new(0.0, 0.0, 0.0), 10.0);
    let island: Vec<Vec3> = square(Vec3::new(3.0, 3.0, 0.0), 2.0)
        .into_iter()
        .rev()
        .collect();
    let (rc, ic) = (polygon(&rim), polygon(&island));
    let pick = opening_seams(
        &[rim.clone(), island.clone()],
        &[walked(&rc), walked(&ic)],
        None,
    )
    .unwrap();
    assert_eq!(
        pick,
        SeamPick::Ends(vec![SeamEnds {
            loops: [0, 1],
            ends: [Some(0), Some(3)]
        }])
    );
    // three holes
    let rim = round(Vec3::new(0.0, 0.0, 0.0), 30.0, 8, 0.0, false);
    let a: Vec<Vec3> = square(Vec3::new(-12.0, 0.0, 0.0), 2.0)
        .into_iter()
        .rev()
        .collect();
    let b: Vec<Vec3> = square(Vec3::new(12.0, 0.0, 0.0), 2.0)
        .into_iter()
        .rev()
        .collect();
    let c_pts: Vec<Vec3> = round(Vec3::new(0.0, 12.0, 0.0), 2.0, 6, 0.0, false)
        .into_iter()
        .rev()
        .collect();
    let (rc, ac, bc) = (polygon(&rim), polygon(&a), polygon(&b));
    let cc = [one_edge(&c_pts)];
    let vertices = vec![rim.clone(), a.clone(), b.clone(), vec![c_pts[0]]];
    let curves = vec![walked(&rc), walked(&ac), walked(&bc), walked(&cc)];
    let SeamPick::Ends(seams) = opening_seams(&vertices, &curves, None).unwrap() else {
        panic!("the seams cross an island");
    };
    assert_eq!(seams.len(), 4);
    let chain: Vec<usize> = seams.iter().map(|s| s.loops[0]).collect();
    assert_eq!(chain[0], 0);
    assert_eq!(seams[3].loops[1], 0);
    let mut sorted = chain.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, [0, 1, 2, 3], "every hole visited once: {chain:?}");
    for w in seams.windows(2) {
        assert_eq!(w[0].loops[1], w[1].loops[0]);
    }
    let mut used = std::collections::BTreeSet::new();
    for s in &seams {
        for (l, e) in s.loops.iter().zip(s.ends) {
            match e {
                Some(v) => assert!(used.insert((*l, v)), "vertex {v} of loop {l} twice"),
                None => assert_eq!(*l, 3, "only the one-vertex hole leaves an end free"),
            }
        }
    }
    // a seam across an island
    let rim = round(Vec3::new(0.0, 0.0, 0.0), 30.0, 8, PI / 2.0, false);
    let island: Vec<Vec3> = square(Vec3::new(0.0, 0.0, 0.0), 2.0)
        .into_iter()
        .rev()
        .collect();
    let bar = vec![
        Vec3::new(20.0, 12.0, 0.0),
        Vec3::new(20.0, 10.0, 0.0),
        Vec3::new(-20.0, 10.0, 0.0),
        Vec3::new(-20.0, 12.0, 0.0),
    ];
    let rc = [one_edge(&rim)];
    let (ic, bc) = (polygon(&island), polygon(&bar));
    let vertices = vec![vec![rim[0]], island.clone(), bar.clone()];
    let curves = vec![walked(&rc), walked(&ic), walked(&bc)];
    assert_eq!(
        opening_seams(&vertices, &curves, None).unwrap(),
        SeamPick::Crosses {
            seam: [0, 1],
            other: 2
        }
    );
}
