//! The prism family: planar region booleans and extrusion, prism sections and equivalence.
//! Moved from SolidCraft's `crates/kernel/src/prism.rs` and `prism_measure.rs` tests (see
//! notes-f-prism/TESTS.md for each move). The oracles are closed forms; the tests compute them
//! with the maths the library itself may not use.
#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_methods,
    clippy::float_cmp
)]

mod common;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI, TAU};

use solidcore::math::det;
use solidcore_ops::prism::bridge_walls;
use solidcore_ops::prism::plane_section_regions_within;
use solidcore_ops::prism::section_measure;
use solidcore_ops::prism::{
    extrude_planar_regions, fill_channel, fitted_loop, loop_crosses_itself, loop_distance,
    loop_holds, planar_faces_on, planar_regions_boolean, plane_section_regions, prism_equivalent,
    prism_section, region_area, region_place, regions_overlap, segment_crossings, Contour,
    FillFailure, FillOptions, FillSide, PrismSection, RegionPlace,
};
use solidcore_ops::{
    blend, make_box, make_cone, make_cylinder, session, Blend, Body, BooleanOp, CheckLevel,
    Corners, Error,
};
use solidcore_ops::{make_sphere, make_torus};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn rectangle(a: Vec2, b: Vec2) -> Region2 {
    Region2 {
        outer: Loop2::polygon(&[a, v(b.x, a.y), b, v(a.x, b.y)]),
        holes: vec![],
    }
}

fn area(r: &Region2) -> f64 {
    region_area(r).unwrap().value
}

fn loop_area(l: &Loop2) -> f64 {
    area(&Region2 {
        outer: l.clone(),
        holes: vec![],
    })
}

fn start(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, .. } | Seg2::Conic { a, .. } => a,
        Seg2::Arc {
            center,
            radius,
            start,
            ..
        } => v(
            center.x + radius * det::cos(start),
            center.y + radius * det::sin(start),
        ),
        Seg2::Cubic { p0, .. } => p0,
        Seg2::Bezier { p, .. } => p[0],
    }
}

fn end(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { b, .. } | Seg2::Conic { b, .. } => b,
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => v(
            center.x + radius * det::cos(start + sweep),
            center.y + radius * det::sin(start + sweep),
        ),
        Seg2::Cubic { p3, .. } => p3,
        Seg2::Bezier { n, p } => p[usize::from(n)],
    }
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    det::hypot(a.x - b.x, a.y - b.y)
}

/// A line's or arc's length.
fn length(s: &Seg2) -> f64 {
    match *s {
        Seg2::Arc { radius, sweep, .. } => radius * sweep.abs(),
        _ => dist(start(s), end(s)),
    }
}

fn reversed(s: &Seg2) -> Seg2 {
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center,
            radius,
            start: start + sweep,
            sweep: -sweep,
        },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic {
            a: b,
            apex,
            b: a,
            w,
        },
        other => panic!("{other:?}"),
    }
}

fn closed(l: &Loop2, tol: f64) -> bool {
    l.segs
        .iter()
        .zip(l.segs.iter().cycle().skip(1))
        .all(|(a, b)| dist(end(a), start(b)) <= tol)
}

fn is_line_or_arc(s: &Seg2) -> bool {
    matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })
}

fn same_seg(a: &Seg2, b: &Seg2) -> bool {
    match (a, b) {
        (
            Seg2::Conic { a, apex, b, w },
            Seg2::Conic {
                a: c,
                apex: x,
                b: d,
                w: u,
            },
        ) => {
            dist(*a, *c) < 1e-9
                && dist(*apex, *x) < 1e-9
                && dist(*b, *d) < 1e-9
                && (w - u).abs() < 1e-12
        }
        _ => a == b,
    }
}

#[test]
fn shared_arc_line_endpoint_roundoff_does_not_open_a_union() {
    all_fixes();
    let a = Region2 {
        outer: Loop2::polygon(&[v(-2., 0.), v(2., 0.), v(2., 2.), v(-2., 2.)]),
        holes: vec![],
    };
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
        a: v(a.0, a.1),
        b: v(b.0, b.1),
    };
    for epsilon in [-4e-14, 4e-14] {
        let b = Region2 {
            outer: Loop2 {
                segs: vec![
                    line((1.15, epsilon), (-1.15, -epsilon)),
                    Seg2::Arc {
                        center: v(-1.35, epsilon),
                        radius: 0.2,
                        start: 0.,
                        sweep: -FRAC_PI_2,
                    },
                    line((-1.35, -0.2), (-2.4, -0.2)),
                    line((-2.4, -0.2), (-2.4, -1.)),
                    line((-2.4, -1.), (2.4, -1.)),
                    line((2.4, -1.), (2.4, -0.2)),
                    line((2.4, -0.2), (1.35, -0.2)),
                    Seg2::Arc {
                        center: v(1.35, -epsilon),
                        radius: 0.2,
                        start: -FRAC_PI_2,
                        sweep: -FRAC_PI_2,
                    },
                ],
            },
            holes: vec![],
        };
        let result = planar_regions_boolean(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b),
            BooleanOp::Union,
            1e-5,
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        assert!(closed(&result[0].outer, 1e-4));
        assert!((area(&result[0]) - area(&a) - area(&b)).abs() < 1e-6);
    }
}

#[test]
fn a_ledge_shorter_than_the_tolerance_reads_back_as_one_region() {
    all_fixes();
    let ledged = Region2 {
        outer: Loop2::polygon(
            &[
                (100.0, 3.0),
                (100.0, 3.0001),
                (97.0, 3.0001),
                (97.0, 60.0),
                (0.0, 60.0),
                (0.0, 3.0),
            ]
            .map(|(x, y)| v(x, y)),
        ),
        holes: vec![],
    };
    let below = rectangle(v(0.0, -12.0), v(100.0, 0.0));
    let out = planar_regions_boolean(
        std::slice::from_ref(&ledged),
        std::slice::from_ref(&below),
        BooleanOp::Union,
        1e-7,
    )
    .unwrap();
    assert_eq!(out.len(), 2, "{out:?}");
    let top = out
        .iter()
        .find(|r| loop_holds(&r.outer, v(50.0, 30.0)) == Some(true))
        .unwrap();
    assert!(
        top.outer.segs.len() == 6 && closed(&top.outer, 1e-9),
        "{top:?}"
    );
    assert!((area(top) - area(&ledged)).abs() < 1e-9, "{}", area(top));
}

/// A 10 × 1 block with a strip `w` wide standing on one end up to y = 30, the end face of a
/// widened sheet-metal wall (SolidCraft #24489): the strip's end is an edge no longer than the
/// tolerance where `w` is no wider than it. The outline intersected or united with itself, from
/// each of its starts, reads back whole, strip and all.
#[test]
fn a_strip_no_wider_than_the_tolerance_reads_back_whole() {
    all_fixes();
    for w in [0.0002, 0.0005, 0.001] {
        for tol in [1e-4, 2.6e-4, 1e-3] {
            for right in [false, true] {
                let at = |x: f64, y: f64| if right { v(10.0 - x, y) } else { v(x, y) };
                let mut corners = vec![
                    at(0.0, 0.0),
                    at(10.0, 0.0),
                    at(10.0, 1.0),
                    at(w, 1.0),
                    at(w, 30.0),
                    at(0.0, 30.0),
                ];
                if right {
                    corners.reverse();
                }
                let r = Region2 {
                    outer: Loop2::polygon(&corners),
                    holes: vec![],
                };
                for s in 0..corners.len() {
                    let mut turned = corners.clone();
                    turned.rotate_left(s);
                    let other = Region2 {
                        outer: Loop2::polygon(&turned),
                        holes: vec![],
                    };
                    for op in [BooleanOp::Intersect, BooleanOp::Union] {
                        let out = planar_regions_boolean(
                            std::slice::from_ref(&r),
                            std::slice::from_ref(&other),
                            op,
                            tol,
                        )
                        .unwrap_or_else(|e| {
                            panic!("w {w} tol {tol} right {right} start {s} {op:?}: {e:?}")
                        });
                        assert_eq!(out.len(), 1, "w {w} tol {tol} {op:?}: {out:?}");
                        assert!(closed(&out[0].outer, 1e-12), "{out:?}");
                        assert!(
                            (area(&out[0]) - (10.0 + 29.0 * w)).abs() < 1e-9,
                            "w {w} tol {tol} {op:?}: {}",
                            area(&out[0])
                        );
                    }
                }
            }
        }
    }
}

/// A rectangle with a vertex in line with its right edge a hair beside a strip's edge, the
/// strip cut out of it (a sheet-metal fold's bend zone, SolidCraft #23209): the boolean takes
/// the vertex and the strip's corner for one, and the result closes exactly where an edge of
/// the outline meets one of the strip, so a boolean at a finer tolerance takes it as it is.
#[test]
fn a_vertex_a_hair_beside_a_strip_edge_leaves_its_band_closed() {
    all_fixes();
    let (edge, width) = (26.952_655_126_018, 6.094_689_747_964);
    for d in [2e-7, -2e-7, 1e-6, -1e-6, 1e-5, -1e-5] {
        let plate = Region2 {
            outer: Loop2::polygon(&[
                v(0.0, 0.0),
                v(200.0, 0.0),
                v(200.0, edge + d),
                v(200.0, 100.0),
                v(0.0, 100.0),
            ]),
            holes: vec![],
        };
        let strip = rectangle(v(-1000.0, edge), v(1000.0, edge + width));
        // The tolerance the fold reads its band at: the plate's size over a billion.
        let tol = det::hypot(100.0_f64, 200.0) * 1e-9;
        let band = planar_regions_boolean(
            std::slice::from_ref(&plate),
            std::slice::from_ref(&strip),
            BooleanOp::Intersect,
            tol,
        )
        .unwrap();
        assert_eq!(band.len(), 1, "{d:e}: {band:?}");
        assert!(closed(&band[0].outer, 1e-12), "{d:e}: {band:?}");
        assert!(
            (area(&band[0]) - 200.0 * width).abs() < 200.0 * d.abs(),
            "{d:e}: {}",
            area(&band[0])
        );
        let left = planar_regions_boolean(
            std::slice::from_ref(&plate),
            &band,
            BooleanOp::Subtract,
            1e-9,
        )
        .unwrap();
        let kept: f64 = left.iter().map(area).sum();
        assert!(
            (kept - 200.0 * (100.0 - width)).abs() < 200.0 * d.abs() + 1e-6,
            "{d:e}: {kept}"
        );
    }
}

/// The flange outline of SolidCraft's `a_cut_passing_a_hair_off_a_flange_corner_builds`, and
/// its corner V = (left, top) the cuts below pass near.
fn flange_outline() -> ([Vec2; 4], Vec2) {
    let x0 = 4.0 - 0.398_229_715_025_710_36;
    let (left, right, top) = (x0 - 30.0, x0 - 4.0, 98.0 - 2f64.sqrt());
    (
        [v(right, top), v(left, top), v(left, 0.0), v(right, 0.0)],
        v(left, top),
    )
}

/// The cut of the same test, whose taper runs from its foot on the flange's bottom edge to
/// its head: `along`, the head lies on the flange's side line x = left, `d` above the corner
/// (below for d < 0); otherwise the head is 1 above the flange's top and the taper passes
/// the corner `d` to its left along y = top (to its right for d < 0). Counter-clockwise,
/// foot first, head second.
fn flange_cut(d: f64, along: bool) -> [Vec2; 5] {
    let x0 = 4.0 - 0.398_229_715_025_710_36;
    let c = 98.0 - 2f64.sqrt();
    let to2 = |y: f64, z: f64| v(x0 - z, y);
    let (y, z) = if along {
        (c + d, 30.0)
    } else {
        (c + 1.0, 10.0 + (c + 1.0) * (20.0 + d) / c)
    };
    [
        to2(0.0, 10.0),
        to2(y, z),
        to2(y, 35.0),
        to2(-5.0, 35.0),
        to2(-5.0, 10.0),
    ]
}

/// A polygon's signed area (positive counter-clockwise), the shoelace formula.
fn polygon_area(p: &[Vec2]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i].x * p[(i + 1) % n].y - p[(i + 1) % n].x * p[i].y)
        .sum::<f64>()
        / 2.0
}

/// The part of polygon `p` on the left of the directed line through `a` and `b`
/// (Sutherland-Hodgman, one clip edge), points closer than 1e-12 to the last one dropped.
fn clip_left(p: &[Vec2], a: Vec2, b: Vec2) -> Vec<Vec2> {
    let side = |q: Vec2| (b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x);
    let mut out: Vec<Vec2> = Vec::new();
    let mut push = |q: Vec2| {
        if out.last().is_none_or(|&l| dist(l, q) > 1e-12) {
            out.push(q);
        }
    };
    for i in 0..p.len() {
        let (q, r) = (p[i], p[(i + 1) % p.len()]);
        let (sq, sr) = (side(q), side(r));
        if sq >= 0.0 {
            push(q);
        }
        if (sq >= 0.0) != (sr >= 0.0) {
            let t = sq / (sq - sr);
            push(v(q.x + t * (r.x - q.x), q.y + t * (r.y - q.y)));
        }
    }
    if out.len() > 1 && dist(out[0], *out.last().unwrap()) <= 1e-12 {
        out.pop();
    }
    out
}

/// Where the line through `a` and `b` meets the line through `p` with direction `u`.
fn meet(a: Vec2, b: Vec2, p: Vec2, u: Vec2) -> Vec2 {
    let w = v(b.x - a.x, b.y - a.y);
    let t = ((p.x - a.x) * u.y - (p.y - a.y) * u.x) / (w.x * u.y - w.y * u.x);
    v(a.x + t * w.x, a.y + t * w.y)
}

/// The exact flange-and-cut booleans (intersection, flange minus cut, union) as polygons:
/// the cut and the flange are convex, the cut's only edge inside the flange is the taper, so
/// the intersection is the cut clipped by the flange, the difference the flange clipped to
/// the right of the taper, and the union the cut with its taper replaced by the
/// difference's boundary from the foot round to where the taper leaves the flange.
fn flange_cut_exact(flange: &[Vec2; 4], cut: &[Vec2; 5]) -> [Vec<Vec2>; 3] {
    let (foot, head) = (cut[0], cut[1]);
    let mut inter = cut.to_vec();
    for i in 0..4 {
        inter = clip_left(&inter, flange[i], flange[(i + 1) % 4]);
    }
    let mut rest = clip_left(flange, head, foot);
    let at_foot = rest.iter().position(|&q| dist(q, foot) <= 1e-12).unwrap();
    rest.rotate_left(at_foot);
    let mut union = rest.clone();
    if dist(*union.last().unwrap(), head) > 1e-12 {
        union.push(head);
    }
    union.extend_from_slice(&cut[2..]);
    [inter, rest, union]
}

/// How far the area of a tolerant result may differ from the exact polygon `exact`: the
/// exact points near the corner V that one intersection tolerance `tx` cannot tell apart
/// (V, and where the taper meets the side line x = left or the top line y = top, or its
/// head, each within the stretch tx / sin(angle) of V along its line, when the taper passes
/// within tx of V) may become one vertex anywhere among them, so each exact vertex within
/// their diameter δ of V moves at most δ. Moving vertex `p_i` by δ changes the area by at
/// most `δ |p_(i+1) - p_(i-1)| / 2`.
fn sliver_bound(exact: &[Vec2], corner: Vec2, foot: Vec2, head: Vec2, tx: f64) -> f64 {
    let w = v(head.x - foot.x, head.y - foot.y);
    let len = det::hypot(w.x, w.y);
    let off = ((corner.x - foot.x) * w.y - (corner.y - foot.y) * w.x).abs() / len;
    if off > tx {
        return 0.0;
    }
    let mut near = vec![corner];
    for (u, p) in [
        (v(0.0, 1.0), meet(foot, head, corner, v(0.0, 1.0))),
        (v(1.0, 0.0), meet(foot, head, corner, v(1.0, 0.0))),
        (v(0.0, 0.0), head),
    ] {
        let sine = if u.x == 0.0 && u.y == 0.0 {
            1.0
        } else {
            (w.x * u.y - w.y * u.x).abs() / len
        };
        if dist(p, corner) <= tx / sine {
            near.push(p);
        }
    }
    let delta = near
        .iter()
        .flat_map(|&p| near.iter().map(move |&q| dist(p, q)))
        .fold(0.0, f64::max);
    let n = exact.len();
    (0..n)
        .filter(|&i| dist(exact[i], corner) <= delta)
        .map(|i| delta * dist(exact[(i + 1) % n], exact[(i + n - 1) % n]) / 2.0)
        .sum()
}

/// A flange's outline intersected with a cut whose taper passes 9.8e-6 off the flange's top
/// corner (SolidCraft's `a_cut_passing_a_hair_off_a_flange_corner_builds`, one of its calls,
/// on a kernel with no fixes). The taper meets the flange's side 4.83e-5 below the corner,
/// within the near-tangent stretch where the taper and the side lie within one intersection
/// tolerance of each other, so the side's piece between the crossing and the corner runs
/// along the taper. The intersection is one triangle under the taper, its apex on the side
/// between the taper's crossing and the corner, and its area that of the triangle with that
/// apex.
#[test]
fn a_taper_passing_a_hair_off_a_corner_intersects_to_one_triangle() {
    session::set_thread_fixes(Vec::<&str>::new()).unwrap();
    let ([right_top, _, left_bottom, _], corner) = flange_outline();
    let flange = Region2 {
        outer: Loop2::polygon(&flange_outline().0),
        holes: vec![],
    };
    let cut_pts = flange_cut(1e-5, false);
    let (foot, head) = (cut_pts[0], cut_pts[1]);
    let cut = Region2 {
        outer: Loop2::polygon(&cut_pts),
        holes: vec![],
    };
    // the taper meets x = left at y = crossing (computed here, as the oracle)
    let crossing = meet(foot, head, corner, v(0.0, 1.0)).y;
    assert!(
        crossing < corner.y && corner.y - crossing < 5e-5,
        "{crossing}"
    );
    let out = planar_regions_boolean(&[flange], &[cut], BooleanOp::Intersect, 1e-7).unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    let tri = &out[0];
    assert!(tri.holes.is_empty(), "{tri:?}");
    assert_eq!(tri.outer.segs.len(), 3, "{tri:?}");
    assert!(closed(&tri.outer, 1e-9), "{tri:?}");
    let corners: Vec<Vec2> = tri.outer.segs.iter().map(start).collect();
    let near = |p: Vec2| corners.iter().any(|&c| dist(c, p) <= 1e-9);
    assert!(near(foot) && near(left_bottom), "{corners:?}");
    let apex = corners
        .iter()
        .copied()
        .find(|c| c.y > 1.0)
        .unwrap_or_else(|| panic!("{corners:?}"));
    assert!(
        (apex.x - corner.x).abs() <= 1e-9 && apex.y >= crossing - 1e-9 && apex.y <= corner.y + 1e-9,
        "{apex:?}"
    );
    // the area of the triangle with that apex, within the bounds the apex's range gives it
    let half_base = (foot.x - corner.x) / 2.0;
    let got = area(tri);
    assert!((got - half_base * apex.y).abs() < 1e-9, "{got}");
    assert!(
        got >= half_base * crossing - 1e-9 && got <= half_base * corner.y + 1e-9,
        "{got}"
    );
    assert!(right_top.x > foot.x);
}

/// The flange and the cut of the test above, with the taper's head moved `d` along the
/// flange's side or past its corner (11 offsets, both ways, the three booleans: 66 planar
/// booleans on a kernel with no fixes). Each builds one region bounded by line segments that
/// end within one intersection tolerance of each other (a tolerant result's curve ends lie
/// within it of their shared vertex), and the polygon of its vertices has the exact polygon
/// boolean's area (computed here from the vertices: a convex clip) to rounding when the
/// taper passes the corner farther than one intersection tolerance, and within the sliver
/// the tolerance cannot resolve (`sliver_bound`) when it passes closer.
#[test]
fn a_taper_near_a_flange_corner_cuts_to_the_exact_area_or_within_its_sliver() {
    session::set_thread_fixes(Vec::<&str>::new()).unwrap();
    let tx = solidcore::kernel::Kernel::default().tolerances.xsect_tol_3d;
    let (flange_pts, corner) = flange_outline();
    let flange = Region2 {
        outer: Loop2::polygon(&flange_pts),
        holes: vec![],
    };
    let mut failures = Vec::new();
    for d in [
        0.0, 1e-5, -1e-5, 3e-5, -3e-5, 1e-4, -1e-4, 1.2e-4, -1.2e-4, 1e-3, -1e-3,
    ] {
        for along in [true, false] {
            let cut_pts = flange_cut(d, along);
            let cut = Region2 {
                outer: Loop2::polygon(&cut_pts),
                holes: vec![],
            };
            let exact = flange_cut_exact(&flange_pts, &cut_pts);
            for (op, exact) in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Union]
                .into_iter()
                .zip(exact)
            {
                let want = polygon_area(&exact);
                let bound = sliver_bound(&exact, corner, cut_pts[0], cut_pts[1], tx) + 1e-9;
                let case = format!("d = {d:e}, along = {along}, {op:?}");
                match planar_regions_boolean(
                    std::slice::from_ref(&flange),
                    std::slice::from_ref(&cut),
                    op,
                    1e-7,
                ) {
                    Ok(out) => {
                        let corners: Vec<Vec2> = out
                            .iter()
                            .flat_map(|r| r.outer.segs.iter().map(start))
                            .collect();
                        let got = polygon_area(&corners);
                        let ok = out.len() == 1
                            && out[0].holes.is_empty()
                            && out[0]
                                .outer
                                .segs
                                .iter()
                                .all(|s| matches!(s, Seg2::Line { .. }))
                            && closed(&out[0].outer, tx)
                            && (got - want).abs() <= bound;
                        if !ok {
                            failures.push(format!(
                                "{case}: {} regions, area {got:.12}, exact {want:.12}, off {:e}, bound {bound:e}: {out:?}",
                                out.len(),
                                got - want
                            ));
                        }
                    }
                    Err(e) => failures.push(format!("{case}: refused: {e:?}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

#[test]
fn compound_planar_extrusion_normalizes_overlap_and_retains_islands() {
    all_fixes();
    let plane = Plane::XY;
    let a = rectangle(Vec2::ZERO, v(10.0, 10.0));
    let b = rectangle(v(5.0, 0.0), v(15.0, 10.0));
    let body = extrude_planar_regions(&plane, &[a.clone(), b], 0.0, 2.0).unwrap();
    assert!((volume(&body) - 300.0).abs() < 1e-6);
    let inner = Region2 {
        outer: Loop2::circle(v(5.0, 5.0), 2.0),
        holes: vec![],
    };
    let body = extrude_planar_regions(&plane, &[a.clone(), inner.clone()], 0.0, 2.0).unwrap();
    assert!((volume(&body) - 200.0).abs() < 1e-6);
    let mut hole = Loop2::circle(v(5.0, 5.0), 3.0);
    hole.segs = hole.segs.iter().map(reversed).collect();
    let annulus = Region2 {
        outer: a.outer,
        holes: vec![hole],
    };
    let body = extrude_planar_regions(&plane, &[annulus, inner], 0.0, 2.0).unwrap();
    let expected = (100.0 - PI * 5.0) * 2.0;
    assert!((volume(&body) - expected).abs() < 0.1);
    assert_eq!(body.solid_count().unwrap(), 2);
    let a = rectangle(Vec2::ZERO, v(10.0, 10.0));
    let b = rectangle(v(10.0, 10.0), v(20.0, 20.0));
    assert!(matches!(
        extrude_planar_regions(&plane, &[a, b], 0.0, 2.0),
        Err(Error::Unsupported(_))
    ));
    let circles = [Vec2::ZERO, v(10.0, 0.0)].map(|center| Region2 {
        outer: Loop2::circle(center, 5.0),
        holes: vec![],
    });
    assert!(extrude_planar_regions(&plane, &circles, 0.0, 2.0).is_err());
}

/// An ellipse about `c` with semi-axes `a` (along x) and `b`, as four exact conics.
fn ellipse(c: Vec2, a: f64, b: f64) -> Loop2 {
    let corners = [c + v(a, 0.0), c + v(0.0, b), c - v(a, 0.0), c - v(0.0, b)];
    Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Conic {
                a: corners[i],
                apex: corners[i] + corners[(i + 1) % 4] - c,
                b: corners[(i + 1) % 4],
                w: FRAC_1_SQRT_2,
            })
            .collect(),
    }
}

/// #19690: a 20 x 10 plate at (1, 1) with a half-disc notch of radius 2 in its bottom edge, and
/// a cubic `d` = 1.76207e-5 long between the notch's end and a vertex of the edge, as a notch
/// whose wall passes a hair from a spline outline's seam leaves. At the sheet body's own
/// tolerance, 7.888224e-5 (ten times it is 45 times `d`), the region crossed with a larger
/// rectangle is the plate less the notch, 200 - 2 pi; the cubic's own bulge, `d^2 / 20`, is
/// finer than that tolerance. Before, the cubic was split off the outline as a loop of its own
/// and the boolean refused it.
#[test]
fn an_outline_with_a_segment_shorter_than_the_tolerance_crosses_a_region() {
    all_fixes();
    let d = 1.762_07e-5;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let (x, y) = (12.0, 1.0);
    let notched = Region2 {
        outer: Loop2 {
            segs: vec![
                line(v(1.0, 1.0), v(8.0, 1.0)),
                Seg2::Arc {
                    center: v(10.0, 1.0),
                    radius: 2.0,
                    start: PI,
                    sweep: -PI,
                },
                Seg2::Cubic {
                    p0: v(x, y),
                    p1: v(x + d / 3.0, y + d / 10.0),
                    p2: v(x + d * 2.0 / 3.0, y + d / 10.0),
                    p3: v(x + d, y),
                },
                line(v(x + d, y), v(21.0, 1.0)),
                line(v(21.0, 1.0), v(21.0, 11.0)),
                line(v(21.0, 11.0), v(1.0, 11.0)),
                line(v(1.0, 11.0), v(1.0, 1.0)),
            ],
        },
        holes: vec![],
    };
    let panel = rectangle(Vec2::ZERO, v(22.0, 12.0));
    let exact = 200.0 - 2.0 * PI;
    let out = planar_regions_boolean(
        std::slice::from_ref(&notched),
        std::slice::from_ref(&panel),
        BooleanOp::Intersect,
        7.888_224e-5,
    )
    .unwrap();
    assert!(out.len() == 1 && out[0].holes.is_empty(), "{out:?}");
    assert!(
        (area(&out[0]) - exact).abs() < 1e-9,
        "{} vs {exact}",
        area(&out[0])
    );
}

/// #25850: a closed-corner bend face's chart (`490.8 x pi/2`) has two ~1 um outward diagonal
/// corner steps along its top edge, shorter than both the sheet's read tolerance (~1.1e-3) and
/// the face builder's tolerance (1e-5). Intersecting and cutting it with a covering rectangle
/// previously failed with status 1001 (`LoopWithoutNormal`) because `order_curves_into_loops`
/// skipped the outward step and left it as a collinear single-curve loop.
#[test]
fn an_outline_with_outward_sub_tolerance_steps_intersects_and_cuts_cleanly() {
    all_fixes();
    let dy = 2.1739e-7;
    let y0 = -PI;
    let y1 = -FRAC_PI_2;
    let bend_chart = Region2 {
        outer: Loop2::polygon(&[
            v(490.8, y0),
            v(490.8, y1),
            v(490.55, y1),
            v(490.549_999, y1 + dy),
            v(0.250_001, y1 + dy),
            v(0.25, y1),
            v(0.0, y1),
            v(0.0, y0),
        ]),
        holes: vec![],
    };
    let exact = area(&bend_chart);
    // The 2.17e-7 bump is 50x finer than the face builder's 1e-5 B-rep tolerance, so the 2D
    // boolean may either retain or absorb its 490.3 * dy (~1.07e-4) sliver.
    let sliver = 490.8 * dy + 1e-6;
    let cover = rectangle(v(-1.0, y0 - 0.1), v(492.0, y1 + 0.1));
    let half = rectangle(v(0.0, y0 - 0.1), v(245.4, y1 + 0.1));
    let tol = 1.118_749e-3;

    let inter = planar_regions_boolean(
        std::slice::from_ref(&bend_chart),
        std::slice::from_ref(&cover),
        BooleanOp::Intersect,
        tol,
    )
    .unwrap();
    assert!(inter.len() == 1 && inter[0].holes.is_empty(), "{inter:?}");
    assert!(
        (area(&inter[0]) - exact).abs() < sliver,
        "{} vs {exact}",
        area(&inter[0])
    );

    let cut = planar_regions_boolean(
        std::slice::from_ref(&bend_chart),
        std::slice::from_ref(&half),
        BooleanOp::Subtract,
        tol,
    )
    .unwrap();
    assert!(cut.len() == 1 && cut[0].holes.is_empty(), "{cut:?}");
    assert!(
        (area(&cut[0]) - 0.5 * exact).abs() < sliver,
        "{} vs {}",
        area(&cut[0]),
        0.5 * exact
    );
}

#[test]
fn free_form_cut_outs_stay_exact_whole_or_cut() {
    all_fixes();
    let plate = rectangle(Vec2::ZERO, v(100.0, 60.0));
    let hole = Region2 {
        outer: ellipse(v(40.0, 30.0), 15.0, 8.0),
        holes: vec![],
    };
    let out = planar_regions_boolean(
        std::slice::from_ref(&plate),
        std::slice::from_ref(&hole),
        BooleanOp::Subtract,
        1e-7,
    )
    .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].holes.len(), 1);
    // the whole ellipse comes back as its four exact conics, running as a hole (clockwise)
    let h = &out[0].holes[0];
    assert_eq!(h.segs.len(), 4);
    assert!(
        h.segs
            .iter()
            .all(|s| hole.outer.segs.iter().any(|t| same_seg(&reversed(s), t))),
        "{h:?}"
    );
    assert!(loop_area(h) < 0.0);
    let exact = 6000.0 - PI * 15.0 * 8.0;
    assert!(
        (area(&out[0]) - exact).abs() < 1e-9,
        "{} vs {exact}",
        area(&out[0])
    );
    // what the cut takes is the ellipse, whole and exact, counter-clockwise
    let taken = planar_regions_boolean(
        std::slice::from_ref(&plate),
        std::slice::from_ref(&hole),
        BooleanOp::Intersect,
        1e-7,
    )
    .unwrap();
    assert!(
        taken.len() == 1
            && taken[0]
                .outer
                .segs
                .iter()
                .all(|s| hole.outer.segs.iter().any(|t| same_seg(s, t))),
        "{taken:?}"
    );
    // an ellipse centred on the plate's edge makes a notch of exactly half the ellipse
    let over = Region2 {
        outer: ellipse(v(100.0, 30.0), 15.0, 8.0),
        holes: vec![],
    };
    let out = planar_regions_boolean(
        std::slice::from_ref(&plate),
        std::slice::from_ref(&over),
        BooleanOp::Subtract,
        1e-7,
    )
    .unwrap();
    assert_eq!(out.len(), 1);
    assert!(out[0].holes.is_empty() && !out[0].outer.segs.iter().all(is_line_or_arc));
    let notched = 6000.0 - PI * 15.0 * 8.0 / 2.0;
    assert!(
        (area(&out[0]) - notched).abs() < 1e-6,
        "{} vs {notched}",
        area(&out[0])
    );
    // two ellipses that overlap join into one outline of their conics; apart, both stay whole
    let beside = |dx: f64| Region2 {
        outer: ellipse(v(40.0 + dx, 30.0), 15.0, 8.0),
        holes: vec![],
    };
    let joined = planar_regions_boolean(
        std::slice::from_ref(&hole),
        &[beside(20.0)],
        BooleanOp::Union,
        1e-7,
    )
    .unwrap();
    assert!(
        joined.len() == 1 && joined[0].outer.segs.iter().all(|s| !is_line_or_arc(s)),
        "{joined:?}"
    );
    let apart = planar_regions_boolean(
        std::slice::from_ref(&hole),
        &[beside(40.0)],
        BooleanOp::Union,
        1e-7,
    )
    .unwrap();
    assert!(
        apart.len() == 2 && apart.iter().all(|r| r.outer.segs.len() == 4),
        "{apart:?}"
    );
    // the flat material extrudes with the exact elliptic wall: four conic faces, two caps
    let cut = planar_regions_boolean(&[plate], &[hole], BooleanOp::Subtract, 1e-7).unwrap();
    let body = extrude_planar_regions(&Plane::XY, &cut, 0.0, 2.0).unwrap();
    assert_eq!(body.counts().unwrap()[0], 4 + 4 + 2);
    let vol = volume(&body);
    assert!((vol - exact * 2.0).abs() < 1e-3 * exact, "{vol}");
}

#[test]
fn free_form_loops_that_are_not_finite_are_refused() {
    all_fixes();
    let plate = rectangle(Vec2::ZERO, v(100.0, 60.0));
    let mut bad = ellipse(v(40.0, 30.0), 15.0, 8.0);
    let (a, b) = (start(&bad.segs[1]), end(&bad.segs[1]));
    bad.segs[1] = Seg2::Conic {
        a,
        apex: v(f64::NAN, 0.0),
        b,
        w: 1.0,
    };
    let e = planar_regions_boolean(
        std::slice::from_ref(&plate),
        &[Region2 {
            outer: bad,
            holes: vec![],
        }],
        BooleanOp::Subtract,
        1e-7,
    )
    .unwrap_err();
    assert!(e.to_string().contains("free-form"), "{e}");
}

#[test]
fn many_small_cut_outs_far_apart_cut_as_before() {
    all_fixes();
    let plate = rectangle(Vec2::ZERO, v(2000.0, 20.0));
    let holes: Vec<Region2> = (0..400)
        .map(|i| Region2 {
            outer: Loop2::circle(v(2.5 + 5.0 * f64::from(i), 10.0), 1.8),
            holes: vec![],
        })
        .collect();
    let out = planar_regions_boolean(&[plate], &holes, BooleanOp::Subtract, 1e-7).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].holes.len(), 400);
    let exact = 40_000.0 - 400.0 * PI * 1.8 * 1.8;
    assert!((area(&out[0]) - exact).abs() < 1e-6, "{}", area(&out[0]));
}

/// Loops close only within the chaining tolerance: a neighbour with an edge level with a gap of
/// one joins the square instead of being dropped as if it lay inside it.
#[test]
fn ray_parity_closes_the_gaps_chaining_leaves() {
    all_fixes();
    let gap = 1e-13;
    let square = Loop2 {
        segs: vec![
            Seg2::Line {
                a: v(0.0, 0.0),
                b: v(10.0, 0.0),
            },
            Seg2::Line {
                a: v(10.0, 0.0),
                b: v(10.0, 10.0),
            },
            Seg2::Line {
                a: v(10.0, 10.0),
                b: v(0.0, 10.0),
            },
            Seg2::Line {
                a: v(0.0, 10.0),
                b: v(0.0, 5.0 + gap),
            },
            Seg2::Line {
                a: v(0.0, 5.0),
                b: v(0.0, 0.0),
            },
        ],
    };
    let a = Region2 {
        outer: square,
        holes: vec![],
    };
    let b = rectangle(v(-4.0, 2.0), v(0.0, 5.0));
    let union = planar_regions_boolean(&[a], &[b], BooleanOp::Union, 1e-7).unwrap();
    assert_eq!(union.len(), 1);
    assert!(
        (area(&union[0]).abs() - 112.0).abs() < 1e-9,
        "{}",
        area(&union[0])
    );
}

/// Edges on one line within the tolerance, a hair from parallel, are one edge of the result:
/// where they meet is no corner.
#[test]
fn overlapping_lines_a_hair_from_parallel_do_not_cross() {
    all_fixes();
    let square = rectangle(Vec2::ZERO, v(10.0, 10.0));
    let quad = |meet: f64, far: f64| {
        let on = |x: f64| v(x, (meet - x) * 1e-9);
        let mut corners = [on(4.0), on(14.0), v(14.0, far), v(4.0, far)];
        if far < 0.0 {
            corners.reverse();
        }
        Region2 {
            outer: Loop2::polygon(&corners),
            holes: vec![],
        }
    };
    let lengths = |r: &Region2| {
        let mut all: Vec<f64> = r.outer.segs.iter().map(length).collect();
        all.sort_by(f64::total_cmp);
        all
    };
    let same = |got: &[f64], want: &[f64]| {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6)
    };
    for meet in [10.0 - 5e-8, 7.0] {
        let below = quad(meet, -5.0);
        let cut = planar_regions_boolean(
            std::slice::from_ref(&square),
            std::slice::from_ref(&below),
            BooleanOp::Subtract,
            1e-7,
        )
        .unwrap();
        assert_eq!(cut.len(), 1, "{meet}");
        assert!(
            same(&lengths(&cut[0]), &[10.0, 10.0, 10.0, 10.0]),
            "{meet}: cut edges {:?}",
            lengths(&cut[0])
        );
        assert!(
            (area(&cut[0]) - 100.0).abs() < 1e-6,
            "{meet}: {}",
            area(&cut[0])
        );
        let flush = quad(meet, 5.0);
        let union = planar_regions_boolean(
            std::slice::from_ref(&square),
            std::slice::from_ref(&flush),
            BooleanOp::Union,
            1e-7,
        )
        .unwrap_or_else(|e| panic!("{meet}: union {e}"));
        assert_eq!(union.len(), 1, "{meet}");
        assert!(
            same(&lengths(&union[0]), &[4.0, 5.0, 5.0, 10.0, 10.0, 14.0]),
            "{meet}: union edges {:?}",
            lengths(&union[0])
        );
        assert!(
            (area(&union[0]) - 120.0).abs() < 1e-6,
            "{meet}: {}",
            area(&union[0])
        );
    }
}

/// A tool smaller than a display chord's sagitta between the circle and the chord is cut, not
/// lost: the booleans never read the circle as a polyline.
#[test]
fn tiny_tool_between_circle_and_display_chord_is_not_lost() {
    all_fixes();
    let circle = Region2 {
        outer: Loop2::circle(Vec2::ZERO, 10.0),
        holes: vec![],
    };
    // a chord of 1e-3 sagitta spans 2 sqrt(2 r s) of arc: the square sits outside that chord
    let half_angle = (2.0 * 10.0 * 1e-3_f64).sqrt() / 10.0;
    let at = v(det::cos(half_angle), det::sin(half_angle)) * 9.9998;
    let half = v(0.000025, 0.000025);
    let square = rectangle(at - half, at + half);
    assert!(9.9998 + 0.000025 * 2.0_f64.sqrt() < 10.0);
    assert!(
        9.9998 - 0.000025 * 2.0_f64.sqrt() > 10.0 * det::cos(half_angle),
        "outside the chord"
    );
    let cut = planar_regions_boolean(
        std::slice::from_ref(&circle),
        std::slice::from_ref(&square),
        BooleanOp::Subtract,
        1e-7,
    )
    .unwrap();
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].holes.len(), 1);
    assert!((loop_area(&cut[0].holes[0]).abs() - 2.5e-9).abs() < 1e-13);
    let intersect =
        planar_regions_boolean(&[circle], &[square], BooleanOp::Intersect, 1e-7).unwrap();
    assert_eq!(intersect.len(), 1);
    assert!((area(&intersect[0]) - 2.5e-9).abs() < 1e-13);
}

/// A 200 x 37 plate turned by `theta` about the origin, and the fillet region of one of its
/// corners: an arc of radius `r` tangent to both edges, closed by two lines meeting `reach` out.
fn plate_and_corner_fillet(theta: f64, r: f64, reach: f64) -> (Region2, Region2) {
    let (sn, cs) = det::sin_cos(theta);
    let rot = |x: f64, y: f64| v(x * cs - y * sn, x * sn + y * cs);
    let (w, lo, hi) = (200.0, -40.25, -3.25);
    let plate = Region2 {
        outer: Loop2::polygon(&[rot(0.0, hi), rot(0.0, lo), rot(w, lo), rot(w, hi)]),
        holes: vec![],
    };
    let arc = Seg2::Arc {
        center: rot(w - r, lo + r),
        radius: r,
        start: theta,
        sweep: -FRAC_PI_2,
    };
    let out = rot(w + reach, lo - reach);
    let cut = Region2 {
        outer: Loop2 {
            segs: vec![
                arc,
                Seg2::Line {
                    a: end(&arc),
                    b: out,
                },
                Seg2::Line {
                    a: out,
                    b: start(&arc),
                },
            ],
        },
        holes: vec![],
    };
    (plate, cut)
}

/// A line and an arc that touch meet at one point: the cut leaves no hairline edge along the
/// plate's edge past the arc's end, at every turn of the plate.
#[test]
fn an_arc_tangent_to_the_edges_it_ends_on_leaves_no_hairline_edges() {
    all_fixes();
    for k in 0..=360 {
        let theta = (f64::from(k) * 0.25).to_radians();
        for r in [2.0, 0.5, 25.0] {
            let (plate, cut) = plate_and_corner_fillet(theta, r, 0.4);
            let out = planar_regions_boolean(
                std::slice::from_ref(&plate),
                std::slice::from_ref(&cut),
                BooleanOp::Subtract,
                1e-7,
            )
            .unwrap_or_else(|e| panic!("{k} r {r}: {e}"));
            assert_eq!(out.len(), 1, "{k} r {r}");
            let lp = &out[0].outer;
            let shortest = lp.segs.iter().map(length).fold(f64::MAX, f64::min);
            let arcs = lp
                .segs
                .iter()
                .filter(|s| matches!(s, Seg2::Arc { .. }))
                .count();
            assert!(
                out[0].holes.is_empty() && lp.segs.len() == 5 && arcs == 1 && shortest > 0.5,
                "{k} r {r}: {} edges, shortest {shortest:e}",
                lp.segs.len()
            );
            let want = 200.0 * 37.0 - r * r * (1.0 - FRAC_PI_4);
            assert!(
                (area(&out[0]) - want).abs() < 1e-9,
                "{k} r {r}: {} vs {want}",
                area(&out[0])
            );
            let taken = planar_regions_boolean(
                std::slice::from_ref(&plate),
                std::slice::from_ref(&cut),
                BooleanOp::Intersect,
                1e-7,
            )
            .unwrap();
            assert!(
                taken.len() == 1 && taken[0].outer.segs.len() == 3,
                "{k} r {r}: {taken:?}"
            );
            assert!(
                (area(&taken[0]) - r * r * (1.0 - FRAC_PI_4)).abs() < 1e-9,
                "{k} r {r}"
            );
        }
    }
}

/// A plate whose bottom edge bends up by `slope` over its last 5 mm, and a strip below its
/// straight 50 mm, its corners on that edge rounded to the nanometre and moved by `off`; both
/// turned by `theta`.
fn plate_and_strip_by_a_bent_edge(theta: f64, slope: f64, off: Vec2) -> (Region2, Region2) {
    let (sn, cs) = det::sin_cos(theta);
    let rot = |x: f64, y: f64| v(x * cs - y * sn, x * sn + y * cs);
    let nm = |p: Vec2| v((p.x * 1e9).round() / 1e9, (p.y * 1e9).round() / 1e9) + off;
    let plate = [
        rot(95.0, 50.0 + 5.0 * slope),
        rot(100.0, 50.0),
        rot(150.0, 50.0),
        rot(150.0, 80.0),
        rot(95.0, 80.0),
    ];
    let strip = [
        nm(rot(100.0, 50.0)),
        rot(100.0, 47.0),
        rot(150.0, 47.0),
        nm(rot(150.0, 50.0)),
    ];
    (
        Region2 {
            outer: Loop2::polygon(&plate),
            holes: vec![],
        },
        Region2 {
            outer: Loop2::polygon(&strip),
            holes: vec![],
        },
    )
}

/// The bent piece of the plate's edge crosses the strip's edge short of their shared corner: the
/// union is the plate and the strip whole, six edges, no sliver.
#[test]
fn a_bent_edge_crossing_its_neighbour_by_their_corner_leaves_no_sliver() {
    all_fixes();
    let union_is_whole = |(plate, strip): (Region2, Region2), what: &str| {
        let want = area(&plate) + area(&strip);
        for (a, b) in [(&plate, &strip), (&strip, &plate)] {
            let out = planar_regions_boolean(
                std::slice::from_ref(a),
                std::slice::from_ref(b),
                BooleanOp::Union,
                1e-7,
            )
            .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(out.len(), 1, "{what}: {out:?}");
            let lp = &out[0].outer;
            let shortest = lp.segs.iter().map(length).fold(f64::MAX, f64::min);
            assert!(
                out[0].holes.is_empty() && lp.segs.len() == 6 && shortest > 2.9,
                "{what}: {} edges, shortest {shortest:e}",
                lp.segs.len()
            );
            assert!(
                (area(&out[0]) - want).abs() < 1e-6,
                "{what}: {} vs {want}",
                area(&out[0])
            );
        }
    };
    for k in 0..360 {
        for slope in [0.01, 0.001] {
            union_is_whole(
                plate_and_strip_by_a_bent_edge(
                    (f64::from(k) * 0.25).to_radians(),
                    slope,
                    Vec2::ZERO,
                ),
                &format!("{k} slope {slope}"),
            );
        }
    }
    for k in 0..16 {
        for d in [1e-9, 4e-9] {
            let a = f64::from(k) * TAU / 16.0;
            let off = v(det::cos(a) * d, det::sin(a) * d);
            union_is_whole(
                plate_and_strip_by_a_bent_edge(0.0, 0.01, off),
                &format!("off {off:?}"),
            );
        }
    }
}

/// Two disjoint squares intersect in nothing: the kernel's 2D boolean answers with a sheet of no
/// faces, which is an empty result, not a sheet to read back (that refused with a query failure).
#[test]
fn disjoint_squares_intersect_in_nothing() {
    let a = rectangle(v(0., 0.), v(10., 10.));
    let b = rectangle(v(20., 0.), v(30., 10.));
    for (x, y) in [(&a, &b), (&b, &a)] {
        let out = planar_regions_boolean(
            std::slice::from_ref(x),
            std::slice::from_ref(y),
            BooleanOp::Intersect,
            1e-7,
        );
        assert_eq!(out, Ok(vec![]));
    }
    let union = planar_regions_boolean(
        std::slice::from_ref(&a),
        std::slice::from_ref(&b),
        BooleanOp::Union,
        1e-7,
    )
    .unwrap();
    assert_eq!(union.len(), 2);
    assert!(union.iter().all(|r| (area(r) - 100.0).abs() < 1e-9));
}

/// A closed outline in z = 0.
type Outline = Vec<solidcore_ops::sweep::Curve>;

/// The outline of the rectangle [x0, x1] x [y0, y1] of z = 0, counter-clockwise from (x0, y0).
fn rectangle_curves(x0: f64, y0: f64, x1: f64, y1: f64) -> Outline {
    let p = [[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]];
    (0..4)
        .map(|i| solidcore_ops::sweep::Curve::Line {
            start: p[i],
            end: p[(i + 1) % 4],
        })
        .collect()
}

/// The circle of radius `r` about (x, y) in z = 0, counter-clockwise from angle `start`.
fn circle_curve(x: f64, y: f64, r: f64, start: f64) -> solidcore_ops::sweep::Curve {
    solidcore_ops::sweep::Curve::Arc {
        center: [x, y, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start,
        end: start + TAU,
    }
}

/// The area left of the `stock` outline's face less the `tool`'s faces in 2D, the tool one sheet
/// of a planar face per closed outline (`planar_faces`), not united first: how `PCBCraft` builds
/// the copper it cuts from a board, so faces that touch at a point keep a vertex each there.
/// `None` for an empty result.
fn cut_by_faces(
    stock: &[solidcore_ops::sweep::Curve],
    tool: &[solidcore_ops::sweep::Curve],
) -> Result<Option<f64>, Error> {
    let stock = solidcore_ops::sweep::planar_faces(stock)?;
    let tool = solidcore_ops::sweep::planar_faces(tool)?;
    solidcore_ops::boolean::boolean2d(stock, tool, BooleanOp::Subtract)?
        .map(|b| b.area(1e-9))
        .transpose()
}

/// The tool of a unit square and a circle of radius 0.5 about (1.5, 0.5), which touches the
/// square's right side at its middle, (1, 0.5), cut from the face [-1, 3] x [-1, 2]. The two
/// faces touch at a point and overlap nowhere, so the cut takes both whole: 12 - 1 - pi / 4 is
/// left, wherever the circle starts ([`tool_faces_touching_at_a_point_cut_both_whole`],
/// [`tool_faces_touching_inside_an_edge_or_at_a_vertex_cut_both_whole`]).
fn touching_square_and_circle(start: f64) -> (Outline, Outline, f64) {
    let mut tool = rectangle_curves(0.0, 0.0, 1.0, 1.0);
    tool.push(circle_curve(1.5, 0.5, 0.5, start));
    (
        rectangle_curves(-1.0, -1.0, 3.0, 2.0),
        tool,
        12.0 - 1.0 - FRAC_PI_4,
    )
}

/// [`touching_square_and_circle`] with the circle from angle 0 is cut right.
#[test]
fn tool_faces_touching_at_a_point_cut_both_whole() {
    all_fixes();
    let (stock, tool, want) = touching_square_and_circle(0.0);
    let left = cut_by_faces(&stock, &tool).unwrap().unwrap();
    assert!((left - want).abs() < 1e-9 * want, "{left}, want {want}");
}

/// [`touching_square_and_circle`] with the circle starting at pi / 2 (the touch inside its edge)
/// or at pi (its vertex at the touch) is cut right too: 12 - 1 - pi / 4 is left. The 2D boolean
/// gave no faces at all, an empty result (tangency-labs/solidcraft#27249), until
/// `boolean2d` united the tool's faces that meet first, so that they share a vertex at the touch.
#[test]
fn tool_faces_touching_inside_an_edge_or_at_a_vertex_cut_both_whole() {
    all_fixes();
    for start in [FRAC_PI_2, PI] {
        let (stock, tool, want) = touching_square_and_circle(start);
        let left = cut_by_faces(&stock, &tool).unwrap().unwrap();
        assert!(
            (left - want).abs() < 1e-9 * want,
            "circle from {start}: {left}, want {want}"
        );
    }
}

/// `PCBCraft`'s cut that is refused: the face (-5, -2)-(2, 6) less squares of side 0.9 about
/// (-2.9, 1.05) and (-1.5, 1.05) and a circle of radius 0.25 about (-2.2, 1.05) from angle 0,
/// which touches the left square's right side and the right square's left side at their middles,
/// (-2.45, 1.05) inside its edge and (-1.95, 1.05) at its vertex. Nothing overlaps, so the cut
/// takes all three whole: 7 x 8 less 2 (0.9^2) and pi 0.25^2, 56 - 1.62 - pi / 16, is left.
/// The 2D boolean refused it: "solidcore failed (status 1001)", the kernel's reason
/// "`boolean::topology_intersector::p1::record`: relating the operands' entities failed: an
/// entity of the B-rep is related to an entity and was asked for an entity: another entity is
/// already related to the other one" (tangency-labs/solidcraft#27249), until `boolean2d`
/// united the tool's faces that meet first. The left square and the circle alone are cut right
/// as well.
#[test]
fn tool_faces_touching_at_two_points_cut_all_three_whole() {
    all_fixes();
    let mut tool = rectangle_curves(-3.35, 0.6, -2.45, 1.5);
    tool.push(circle_curve(-2.2, 1.05, 0.25, 0.0));
    tool.extend(rectangle_curves(-1.95, 0.6, -1.05, 1.5));
    let want = 56.0 - 2.0 * 0.81 - PI / 16.0;
    let left = cut_by_faces(&rectangle_curves(-5.0, -2.0, 2.0, 6.0), &tool)
        .unwrap()
        .unwrap();
    assert!((left - want).abs() < 1e-9 * want, "{left}, want {want}");
    // the left square and the circle alone: 56 - 0.81 - pi / 16
    let mut pair = rectangle_curves(-3.35, 0.6, -2.45, 1.5);
    pair.push(circle_curve(-2.2, 1.05, 0.25, 0.0));
    let want = 56.0 - 0.81 - PI / 16.0;
    let left = cut_by_faces(&rectangle_curves(-5.0, -2.0, 2.0, 6.0), &pair)
        .unwrap()
        .unwrap();
    assert!(
        (left - want).abs() < 1e-9 * want,
        "pair: {left}, want {want}"
    );
}

/// [`touching_square_and_circle`]'s tool with the circle from pi / 2, intersected with and
/// united to its stock (which holds it): the intersection is the tool itself, 1 + pi / 4, and
/// the union the stock, 12. Both run into the touch as the cut does, and both are answered
/// after `boolean2d` unites the tool's faces that meet (tangency-labs/solidcraft#27249).
#[test]
fn tool_faces_touching_at_a_point_intersect_and_unite_whole() {
    all_fixes();
    let (stock, tool, _) = touching_square_and_circle(FRAC_PI_2);
    for (op, want) in [
        (BooleanOp::Intersect, 1.0 + FRAC_PI_4),
        (BooleanOp::Union, 12.0),
    ] {
        let s = solidcore_ops::sweep::planar_faces(&stock).unwrap();
        let t = solidcore_ops::sweep::planar_faces(&tool).unwrap();
        let area = solidcore_ops::boolean::boolean2d(s, t, op)
            .unwrap()
            .unwrap()
            .area(1e-9)
            .unwrap();
        assert!(
            (area - want).abs() < 1e-9 * want,
            "{op:?}: {area}, want {want}"
        );
    }
}

/// The stock touching itself instead of the tool: [`touching_square_and_circle`]'s square and
/// circle from pi / 2 as the stock, one sheet of a face each, and the tool [0.5, 3] x [-1, 2],
/// which takes the square's right half and all of the circle. The cut leaves the square's
/// left half, 0.5; the intersection is the rest, 0.5 + pi / 4. `boolean2d` unites the stock's
/// touching faces too (tangency-labs/solidcraft#27249).
#[test]
fn stock_faces_touching_at_a_point_cut_and_intersect_whole() {
    all_fixes();
    let (_, stock, _) = touching_square_and_circle(FRAC_PI_2);
    for (op, want) in [
        (BooleanOp::Subtract, 0.5),
        (BooleanOp::Intersect, 0.5 + FRAC_PI_4),
    ] {
        let s = solidcore_ops::sweep::planar_faces(&stock).unwrap();
        let t = solidcore_ops::sweep::planar_faces(&rectangle_curves(0.5, -1.0, 3.0, 2.0)).unwrap();
        let area = solidcore_ops::boolean::boolean2d(s, t, op)
            .unwrap()
            .unwrap()
            .area(1e-9)
            .unwrap();
        assert!(
            (area - want).abs() < 1e-9 * want,
            "{op:?}: {area}, want {want}"
        );
    }
}

/// A tool whose faces' boxes meet though the faces do not: a circle of radius 1 about the
/// origin and the square [0.8, 1.2]^2 inside its box's corner, 1.13 from the centre at its
/// nearest. The face [-2, 2]^2 less both, 16 - pi - 0.16, is left (that the two faces are not
/// grouped for a union is [`faces_that_touch_through_another_are_one_group`]'s).
#[test]
fn tool_faces_whose_boxes_meet_but_not_they_cut_both_whole() {
    all_fixes();
    let mut tool = vec![circle_curve(0.0, 0.0, 1.0, 0.0)];
    tool.extend(rectangle_curves(0.8, 0.8, 1.2, 1.2));
    let left = cut_by_faces(&rectangle_curves(-2.0, -2.0, 2.0, 2.0), &tool)
        .unwrap()
        .unwrap();
    let want = 16.0 - PI - 0.16;
    assert!((left - want).abs() < 1e-9 * want, "{left}, want {want}");
}

/// The faces of a sheet that touch with their boundaries apart, as `boolean2d` groups them
/// before uniting each group (`faces_that_meet`, tangency-labs/solidcraft#27249): unit squares
/// A at [0, 1], B at [1, 2] touching A along its right side, C at [2, 3] touching B but not A,
/// and D at [5, 6] apart from all three; and, at x = 10, a circle of radius 1 with the square
/// [10.8, 11.2] x [0.8, 1.2] in its box's corner, 1.13 from its centre: their boxes meet, the
/// faces do not. A, B and C touch through B and are one group; D, the circle and the square
/// are groups of their own. A square and a circle that touch at a point, united first, share
/// their vertex there: they are related where they meet, and are two groups.
#[test]
fn faces_that_touch_through_another_are_one_group() {
    all_fixes();
    let mut outlines = Vec::new();
    for x in [0.0, 1.0, 2.0, 5.0] {
        outlines.extend(rectangle_curves(x, 0.0, x + 1.0, 1.0));
    }
    outlines.push(circle_curve(10.0, 0.0, 1.0, 0.0));
    outlines.extend(rectangle_curves(10.8, 0.8, 11.2, 1.2));
    let sheet = solidcore_ops::sweep::planar_faces(&outlines).unwrap();
    // the record and its order: record face `i` is the kernel face `order.faces[i]`
    let (rec, order) = sheet.to_record().unwrap();
    let groups = session::run("faces_that_meet", |k| {
        let g = sheet.lock();
        solidcore::boolean::api_brep::faces_that_meet(k, &g, &order.faces).map(Some)
    })
    .unwrap()
    .unwrap();
    // the least x of record face `i`'s vertices
    let x_of = |i: usize| {
        rec.faces[i]
            .loops
            .iter()
            .flat_map(|l| match l {
                solidcore_record::brep::Loop::Edges { edges } => edges.clone(),
                solidcore_record::brep::Loop::Vertex { .. } => Vec::new(),
            })
            .map(|oe| rec.vertices[rec.edges[oe.edge as usize].vertices[0] as usize].point[0])
            .fold(f64::INFINITY, f64::min)
    };
    let mut named: Vec<Vec<f64>> = groups
        .iter()
        .map(|group| {
            let mut xs: Vec<f64> = group.iter().map(|&i| x_of(i)).collect();
            xs.sort_by(f64::total_cmp);
            xs
        })
        .collect();
    named.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(
        named,
        // the circle's one vertex, where it starts, is at x = 11
        vec![vec![0.0, 1.0, 2.0], vec![5.0], vec![10.8], vec![11.0]]
    );
    // united first: the square and the circle share their vertex at the touch
    let square = solidcore_ops::sweep::planar_faces(&rectangle_curves(0.0, 0.0, 1.0, 1.0)).unwrap();
    let circle = solidcore_ops::sweep::planar_faces(&[circle_curve(1.5, 0.5, 0.5, PI)]).unwrap();
    let united = solidcore_ops::boolean::boolean2d(square, circle, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let (_, order) = united.to_record().unwrap();
    let groups = session::run("faces_that_meet", |k| {
        let g = united.lock();
        solidcore::boolean::api_brep::faces_that_meet(k, &g, &order.faces).map(Some)
    })
    .unwrap()
    .unwrap();
    assert_eq!(groups, vec![vec![0], vec![1]]);
}

/// The chain of [`faces_that_touch_through_another_are_one_group`] used as a tool: unit squares
/// A at [0, 1], B at [1, 2] and C at [2, 3] (A and C touch only through B) and D at [5, 6],
/// all on y in [0, 1], against the stock [-1, 7] x [-1, 2] (8 x 3 = 24), which holds them all.
/// They overlap nowhere, so a cut leaves 24 - 4 = 20, the intersection is the four squares, 4,
/// and the union the stock, 24. The chain is united first as one group; this keeps that union
/// from refusing input that built before it (tangency-labs/solidcraft#27249).
#[test]
fn a_chain_of_faces_touching_through_another_cuts_intersects_and_unites_whole() {
    all_fixes();
    let mut tool = Vec::new();
    for x in [0.0, 1.0, 2.0, 5.0] {
        tool.extend(rectangle_curves(x, 0.0, x + 1.0, 1.0));
    }
    let stock = rectangle_curves(-1.0, -1.0, 7.0, 2.0);
    for (op, want) in [
        (BooleanOp::Subtract, 20.0),
        (BooleanOp::Intersect, 4.0),
        (BooleanOp::Union, 24.0),
    ] {
        let s = solidcore_ops::sweep::planar_faces(&stock).unwrap();
        let t = solidcore_ops::sweep::planar_faces(&tool).unwrap();
        let area = solidcore_ops::boolean::boolean2d(s, t, op)
            .unwrap()
            .map_or(0.0, |b| b.area(1e-9).unwrap());
        assert!(
            (area - want).abs() < 1e-9 * want,
            "{op:?}: {area}, want {want}"
        );
    }
}

/// Two parallelograms of a sheet with long diagonal sides close to each other: the lower,
/// (0, 0), (100, 100), (100, 101), (0, 1), and the upper, the same moved up by 1.1, so the
/// lower one's top side and the upper one's bottom side run along (1, 1) 0.1 apart (0.07
/// across) for 141. The proof that the two sides are apart runs out of pieces there
/// (tangency-labs/solidcraft#27249), so the sides are intersected: they meet nowhere, and
/// `faces_that_meet` keeps the two faces apart, with no union. A stock [-10, 110] x
/// [-10, 112] cut by the pair loses each one's area, 100.
#[test]
fn faces_with_long_close_diagonal_sides_are_not_grouped() {
    all_fixes();
    let parallelogram = |dy: f64| -> Outline {
        let p = [
            [0.0, dy],
            [100.0, 100.0 + dy],
            [100.0, 101.0 + dy],
            [0.0, 1.0 + dy],
        ];
        (0..4)
            .map(|i| solidcore_ops::sweep::Curve::Line {
                start: [p[i][0], p[i][1], 0.0],
                end: [p[(i + 1) % 4][0], p[(i + 1) % 4][1], 0.0],
            })
            .collect()
    };
    let outlines: Outline = parallelogram(0.0)
        .into_iter()
        .chain(parallelogram(1.1))
        .collect();
    let tool = solidcore_ops::sweep::planar_faces(&outlines).unwrap();
    let (_, order) = tool.to_record().unwrap();
    let groups = session::run("faces_that_meet", |k| {
        let g = tool.lock();
        solidcore::boolean::api_brep::faces_that_meet(k, &g, &order.faces).map(Some)
    })
    .unwrap()
    .unwrap();
    assert_eq!(groups, vec![vec![0], vec![1]]);
    let stock =
        solidcore_ops::sweep::planar_faces(&rectangle_curves(-10.0, -10.0, 110.0, 112.0)).unwrap();
    let left = solidcore_ops::boolean::boolean2d(stock, tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
        .area(1e-9)
        .unwrap();
    let want = 120.0 * 122.0 - 200.0;
    assert!((left - want).abs() < 1e-9 * want, "{left}, want {want}");
}

/// Whether `a` and `b` are the same regions in the same order: loop for loop, segment for
/// segment of the same kind, every number within 1e-12.
fn same_regions(a: &[Region2], b: &[Region2]) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= 1e-12;
    let pt = |p: Vec2, q: Vec2| near(p.x, q.x) && near(p.y, q.y);
    let seg = |s: &Seg2, t: &Seg2| match (*s, *t) {
        (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => pt(a, c) && pt(b, d),
        (
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
            Seg2::Arc {
                center: c,
                radius: r,
                start: s0,
                sweep: w,
            },
        ) => pt(center, c) && near(radius, r) && near(start, s0) && near(sweep, w),
        _ => same_seg(s, t),
    };
    let lp = |l: &Loop2, m: &Loop2| {
        l.segs.len() == m.segs.len() && l.segs.iter().zip(&m.segs).all(|(s, t)| seg(s, t))
    };
    a.len() == b.len()
        && a.iter().zip(b).all(|(r, q)| {
            lp(&r.outer, &q.outer)
                && r.holes.len() == q.holes.len()
                && r.holes.iter().zip(&q.holes).all(|(h, g)| lp(h, g))
        })
}

/// The result of a planar boolean comes in one canonical order whatever order its operands came
/// in: each loop starts at its smallest start point (x, then y), holes and regions sorted by that
/// point, and every arc starts at an angle in (-π, π].
#[test]
fn shuffled_operands_give_the_same_regions() {
    let circle = |c: Vec2, r: f64, start: f64| Loop2 {
        segs: vec![
            Seg2::Arc {
                center: c,
                radius: r,
                start,
                sweep: PI,
            },
            Seg2::Arc {
                center: c,
                radius: r,
                start: start + PI,
                sweep: PI,
            },
        ],
    };
    let mut ring = rectangle(v(0., 0.), v(20., 20.));
    ring.holes = vec![circle(v(6., 6.), 2., PI), circle(v(14., 14.), 3., 0.5)];
    let a = vec![
        ring,
        rectangle(v(30., 0.), v(40., 10.)),
        Region2 {
            outer: circle(v(60., 5.), 5., -PI),
            holes: vec![],
        },
    ];
    let b = vec![rectangle(v(15., -5.), v(65., 3.))];
    // the same regions: in another order, each loop turned to start elsewhere, holes swapped
    let turned = |l: &Loop2, n: usize| {
        let mut segs = l.segs.clone();
        let len = segs.len();
        segs.rotate_left(n % len);
        Loop2 { segs }
    };
    let shuffled: Vec<Region2> = a
        .iter()
        .rev()
        .map(|r| Region2 {
            outer: turned(&r.outer, 1),
            holes: r.holes.iter().rev().map(|h| turned(h, 1)).collect(),
        })
        .collect();
    for op in [BooleanOp::Union, BooleanOp::Subtract, BooleanOp::Intersect] {
        let one = planar_regions_boolean(&a, &b, op, 1e-7).unwrap();
        let two = planar_regions_boolean(&shuffled, &b, op, 1e-7).unwrap();
        let three = planar_regions_boolean(&b, &shuffled, op, 1e-7).unwrap();
        assert!(!one.is_empty());
        // the same regions, loops and segments in the same order; the numbers differ only by
        // the rounding of the operands' other order (well under 1e-12 here)
        assert!(same_regions(&one, &two), "{op:?}: {one:?} {two:?}");
        if op != BooleanOp::Subtract {
            assert!(same_regions(&one, &three), "{op:?}: {one:?} {three:?}");
        }
        let loops: Vec<&Loop2> = one
            .iter()
            .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
            .collect();
        for l in &loops {
            let first = start(&l.segs[0]);
            assert!(l.segs.iter().all(|s| {
                let p = start(s);
                (first.x, first.y) <= (p.x, p.y)
            }));
            for s in &l.segs {
                if let Seg2::Arc { start, .. } = *s {
                    assert!(start > -PI && start <= PI, "{start}");
                }
            }
        }
        let firsts: Vec<(f64, f64)> = one
            .iter()
            .map(|r| {
                let p = start(&r.outer.segs[0]);
                (p.x, p.y)
            })
            .collect();
        assert!(firsts.windows(2).all(|w| w[0] <= w[1]), "{firsts:?}");
    }
}

/// The canonical order does not hang on rounding noise. Two regions whose leftmost edges are
/// vertical, at x values that differ by one ulp only, one way round and then the other: compared
/// exactly, the smaller x would pick each loop's start corner and the regions' order. On the grid
/// of the tolerance the x values are equal, so y decides: each loop starts at its lower left
/// corner and the lower region comes first, in both variants.
#[test]
fn leftmost_points_a_rounding_apart_keep_one_order() {
    let ulp = f64::EPSILON;
    let variant = |lo: f64, hi: f64| {
        // lower region: left edge from (lo, 0) to (hi, 4); upper one: from (hi, 10) to (lo, 14)
        let lower = Region2 {
            outer: Loop2::polygon(&[v(lo, 0.), v(5., 0.), v(5., 4.), v(hi, 4.)]),
            holes: vec![],
        };
        let upper = Region2 {
            outer: Loop2::polygon(&[v(hi, 10.), v(5., 10.), v(5., 14.), v(lo, 14.)]),
            holes: vec![],
        };
        let far = rectangle(v(100., 0.), v(110., 10.));
        planar_regions_boolean(&[upper, lower], &[far], BooleanOp::Union, 1e-7).unwrap()
    };
    let one = variant(1.0 + ulp, 1.0);
    let two = variant(1.0, 1.0 + ulp);
    for out in [&one, &two] {
        assert_eq!(out.len(), 3);
        let firsts: Vec<Vec2> = out.iter().map(|r| start(&r.outer.segs[0])).collect();
        for (p, y) in firsts.iter().zip([0., 10., 0.]) {
            assert_eq!(p.y, y, "{firsts:?}");
        }
        assert!((firsts[0].x - 1.0).abs() <= ulp && (firsts[1].x - 1.0).abs() <= ulp);
    }
    assert!(same_regions(&one, &two), "{one:?} {two:?}");
}

/// The canonical order does not split the grid cell at zero. Two regions whose leftmost edges are
/// vertical and straddle x = 0 by a hair (`-d` and `d`, `d` far under the tolerance), one way
/// round and then the other: `-d` rounds to the cell -0, which `total_cmp` orders before the
/// cell 0 of `d`, so the corner at `-d` would start each loop whatever its y. Both x values lie
/// in the one cell at zero, so y decides: each loop starts at its lower left corner and the
/// lower region comes first, in both variants.
#[test]
fn leftmost_points_straddling_zero_keep_one_order() {
    let d = 1e-15;
    let variant = |lo: f64, hi: f64| {
        // lower region: left edge from (lo, 0) to (hi, 4); upper one: from (hi, 10) to (lo, 14)
        let lower = Region2 {
            outer: Loop2::polygon(&[v(lo, 0.), v(5., 0.), v(5., 4.), v(hi, 4.)]),
            holes: vec![],
        };
        let upper = Region2 {
            outer: Loop2::polygon(&[v(hi, 10.), v(5., 10.), v(5., 14.), v(lo, 14.)]),
            holes: vec![],
        };
        let far = rectangle(v(100., 0.), v(110., 10.));
        planar_regions_boolean(&[upper, lower], &[far], BooleanOp::Union, 1e-7).unwrap()
    };
    let one = variant(-d, d);
    let two = variant(d, -d);
    for out in [&one, &two] {
        assert_eq!(out.len(), 3);
        let firsts: Vec<Vec2> = out.iter().map(|r| start(&r.outer.segs[0])).collect();
        for (p, y) in firsts.iter().zip([0., 10., 0.]) {
            assert_eq!(p.y, y, "{firsts:?}");
        }
        assert!(
            firsts[0].x.abs() <= d && firsts[1].x.abs() <= d,
            "{firsts:?}"
        );
    }
}

/// Planar booleans SolidCraft's sheet tests make (a channel engraved, a sheet with small bends
/// and holes, a sheet perforated with a thousand round holes: each operand pair recorded from the
/// call), where a face of one operand lies far from the other's plane face. The 2D boolean
/// rebuilds the faces on the first face's plane after growing it to cover them, and a plane grew
/// only 100 of its widths: the faces beyond were rebuilt on a plane that did not hold them
/// (WR-536), and the call failed (1001, 1006, 1007, or an edge off the plane). Each case's union,
/// intersection and both differences now build, closed, and their areas agree: the union is the
/// two differences and the intersection, which share no area, and it is also the operands' areas
/// (from the inputs) less the intersection's: area(A) + area(B) - area(A and B).
#[test]
fn far_faces_of_recorded_sheet_cuts_build_and_their_areas_agree() {
    use std::io::BufRead;
    #[derive(serde::Deserialize)]
    struct Case {
        test: String,
        tol: f64,
        a: Vec<Region2>,
        b: Vec<Region2>,
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/planar_regions_far_faces.jsonl.gz"
    );
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap());
    let mut n = 0;
    for line in std::io::BufReader::new(gz).lines() {
        let c: Case = serde_json::from_str(&line.unwrap()).unwrap();
        let run = |x: &[Region2], y: &[Region2], op| {
            let out = planar_regions_boolean(x, y, op, c.tol)
                .unwrap_or_else(|e| panic!("case {n} ({}), {op:?}: {e:?}", c.test));
            for l in out
                .iter()
                .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
            {
                assert!(closed(l, c.tol * 10.0), "case {n} ({}), {op:?}", c.test);
            }
            out.iter().map(area).sum::<f64>()
        };
        let union = run(&c.a, &c.b, BooleanOp::Union);
        let common = run(&c.a, &c.b, BooleanOp::Intersect);
        let a_less_b = run(&c.a, &c.b, BooleanOp::Subtract);
        let b_less_a = run(&c.b, &c.a, BooleanOp::Subtract);
        let parts = a_less_b + b_less_a + common;
        assert!(
            (union - parts).abs() <= 1e-9 * union,
            "case {n} ({}): union {union}, parts {parts}",
            c.test
        );
        // the operands' own areas, from the inputs: a result that drops faces (far ones, say)
        // loses their area from the union and from the differences alike, which the check above
        // cannot see
        let area_a = c.a.iter().map(area).sum::<f64>();
        let area_b = c.b.iter().map(area).sum::<f64>();
        let whole = area_a + area_b - common;
        assert!(
            (union - whole).abs() <= 1e-9 * (area_a + area_b),
            "case {n} ({}): union {union}, area(A) + area(B) - area(A and B) {whole}",
            c.test
        );
        n += 1;
    }
    assert_eq!(n, 35);
}

#[test]
fn planar_region_api_rejects_hostile_values_and_budgets() {
    all_fixes();
    let plate = rectangle(Vec2::ZERO, v(10.0, 10.0));
    for tolerance in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert_eq!(
            planar_regions_boolean(
                std::slice::from_ref(&plate),
                &[],
                BooleanOp::Union,
                tolerance
            ),
            Err(Error::Argument)
        );
    }
    let mut bad = plate.clone();
    bad.outer.segs[0] = Seg2::Line {
        a: v(f64::NAN, 0.0),
        b: Vec2::X,
    };
    assert!(matches!(
        planar_regions_boolean(&[bad], &[], BooleanOp::Union, 1e-7),
        Err(Error::Profile(_))
    ));
    let many = vec![plate; solidcore::prism::profile::MAX_SEGMENTS / 4 + 1];
    assert!(matches!(
        planar_regions_boolean(&many, &[], BooleanOp::Union, 1e-7),
        Err(Error::Profile(_))
    ));
}

#[test]
fn planar_profile_refusal_counts_segments_across_operands() {
    // A rectangle with 8,189 segments along its lower edge and three other sides.
    let points: Vec<_> = (0..=8_189)
        .map(|x| v(f64::from(x), 0.0))
        .chain([v(8_189.0, 2.0), v(0.0, 2.0)])
        .collect();
    let plate = Region2 {
        outer: Loop2::polygon(&points),
        holes: vec![],
    };
    let kept =
        planar_regions_boolean(std::slice::from_ref(&plate), &[], BooleanOp::Union, 1e-7).unwrap();
    assert_eq!(kept.as_slice(), std::slice::from_ref(&plate));

    // A second rectangle with a split side adds five segments.
    let other = Region2 {
        outer: Loop2::polygon(&[
            v(0.0, 3.0),
            v(1.0, 3.0),
            v(2.0, 3.0),
            v(2.0, 4.0),
            v(0.0, 4.0),
        ]),
        holes: vec![],
    };
    // The limit check stops at the second rectangle, before counting the third.
    let later = rectangle(v(0.0, 5.0), v(2.0, 6.0));
    let error =
        planar_regions_boolean(&[plate], &[other, later], BooleanOp::Union, 1e-7).unwrap_err();
    assert_eq!(
        error.to_string(),
        "planar profile refused: at least 8197 segments, past the limit of 8192. Simplify the profile."
    );
}

#[test]
fn planar_profile_refusal_identifies_an_empty_hole() {
    let mut plate = rectangle(Vec2::ZERO, v(12.0, 10.0));
    plate.holes.push(Loop2 { segs: vec![] });
    let error = planar_regions_boolean(&[plate], &[], BooleanOp::Union, 1e-7).unwrap_err();
    assert_eq!(
        error.to_string(),
        "planar profile refused: loop 2 is empty. Remove it or give it a closed boundary."
    );
}

#[test]
fn planar_profile_refusal_identifies_the_open_join() {
    let mut plate = rectangle(Vec2::ZERO, v(12.0, 10.0));
    let mut hole = rectangle(v(2.0, 2.0), v(4.0, 4.0)).outer;
    // The first segment stops 1 mm before the start of the second.
    hole.segs[0] = Seg2::Line {
        a: v(2.0, 2.0),
        b: v(3.0, 2.0),
    };
    plate.holes.push(hole);
    let error = planar_regions_boolean(&[plate], &[], BooleanOp::Union, 1e-7).unwrap_err();
    assert_eq!(
        error.to_string(),
        "planar profile refused: loop 2 does not close after segment 1. Join the adjacent ends."
    );
}

#[test]
fn a_prism_section_does_not_depend_on_the_query_frame_origin() {
    all_fixes();
    let body = make_cylinder([50.0, 50.0, -3.0], 5.0, 6.0).unwrap();
    let exact_volume = 150.0 * PI;
    for offset in [0.0, 300.0, 1000.0, 10000.0, -10000.0] {
        let plane = Plane {
            origin: Vec3::new(offset, offset, 7.0),
            ..Plane::XY
        };
        let section = prism_section(&body, &plane)
            .unwrap()
            .unwrap_or_else(|| panic!("the same cylinder is a prism at origin {offset}"));
        assert!((section.lo + 10.0).abs() <= section.tolerance);
        assert!((section.hi + 4.0).abs() <= section.tolerance);
        assert!(section.volume.lo <= exact_volume && exact_volume <= section.volume.hi);
        assert!(section.region.holes.is_empty());
        for segment in &section.region.outer.segs {
            let Seg2::Arc { center, radius, .. } = segment else {
                panic!("a cylinder's section is circular: {segment:?}");
            };
            assert!((center.x + offset - 50.0).abs() < 1e-8);
            assert!((center.y + offset - 50.0).abs() < 1e-8);
            assert!((radius - 5.0).abs() < 1e-8);
        }
    }
    for offset in [1e20, f64::MAX] {
        let plane = Plane {
            origin: Vec3::new(offset, offset, 7.0),
            ..Plane::XY
        };
        assert!(prism_section(&body, &plane).unwrap().is_none());
    }
    let moved = make_cylinder([500.0, 500.0, -3.0], 5.0, 6.0).unwrap();
    let plane = Plane {
        origin: Vec3::new(500.0, 500.0, 0.0),
        ..Plane::XY
    };
    let section = prism_section(&moved, &plane).unwrap().unwrap();
    assert!((section.lo + 3.0).abs() <= section.tolerance);
    assert!((section.hi - 3.0).abs() <= section.tolerance);
    assert!(section.volume.lo <= exact_volume && exact_volume <= section.volume.hi);
}

#[test]
fn a_prism_section_refuses_a_wall_displaced_from_its_caps() {
    use solidcore_record::brep::Surface;

    all_fixes();
    let body = make_cylinder([50.0, 50.0, -3.0], 5.0, 6.0).unwrap();
    let (mut record, _) = body.to_record().unwrap();
    let wall = record
        .faces
        .iter_mut()
        .find(|face| matches!(face.surface, Surface::Cylinder { .. }))
        .unwrap();
    let Surface::Cylinder { frame, .. } = &mut wall.surface else {
        unreachable!()
    };
    frame.origin[2] += 1000.0;
    let Some(Surface::RationalSpline { homogeneous, .. }) = wall.nurbs.as_deref_mut() else {
        panic!("the cylinder's wall has a rational net")
    };
    for p in homogeneous.iter_mut().flatten() {
        p[2] += 1000.0 * p[3];
    }
    let (displaced, _) = Body::from_record(&record, true).unwrap();
    assert!(prism_section(&displaced, &Plane::XY).unwrap().is_none());
}

/// A box cut by a cylinder through it, moved: a prism along its moved axis, and the same prism
/// as itself moved the same way; the drilled box against a box drilled wider is not.
#[test]
fn a_drilled_box_moved_is_the_prism_it_was() {
    all_fixes();
    let drilled = |r: f64| {
        let stock = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
        let cutter = make_cylinder([10.0, 10.0, -1.0], r, 12.0).unwrap();
        solidcore_ops::boolean::boolean(stock, cutter, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let source = drilled(6.0);
    let s: PrismSection = prism_section(&source, &Plane::XY)
        .unwrap()
        .expect("a drilled box is a prism");
    let exact = 4000.0 - 360.0 * PI;
    assert!(
        s.volume.lo <= exact && s.volume.hi >= exact,
        "{:?}",
        s.volume
    );
    assert!(s.lo.abs() <= s.tolerance && (s.hi - 10.0).abs() <= s.tolerance);
    let twin = drilled(6.0);
    assert_eq!(prism_equivalent(&source, &twin).unwrap(), Some(true));
    assert_eq!(prism_equivalent(&source, &source).unwrap(), Some(true));
    assert_eq!(
        prism_equivalent(&source, &drilled(6.0001)).unwrap(),
        Some(false)
    );
    // turned 0.7 rad about (1, 2, 3) through the origin, and moved: still the same prism
    let (c, sn) = (det::cos(0.7_f64), det::sin(0.7_f64));
    let n = {
        let l = 14.0_f64.sqrt();
        [1.0 / l, 2.0 / l, 3.0 / l]
    };
    let mut m = [[0.0; 4]; 4];
    for (i, row) in m.iter_mut().enumerate().take(3) {
        for (j, x) in row.iter_mut().enumerate().take(3) {
            let id = if i == j { 1.0 } else { 0.0 };
            let cross = match (i, j) {
                (0, 1) => n[2],
                (0, 2) => -n[1],
                (1, 0) => -n[2],
                (1, 2) => n[0],
                (2, 0) => n[1],
                (2, 1) => -n[0],
                _ => 0.0,
            };
            // column-major: m[column][row]
            *x = c * id + (1.0 - c) * n[i] * n[j] + sn * cross;
        }
    }
    m[3] = [30.0, 20.0, 10.0, 1.0];
    let moved = source.copy().unwrap();
    moved.transform(&m).unwrap();
    let twin_moved = twin.copy().unwrap();
    twin_moved.transform(&m).unwrap();
    assert_eq!(prism_equivalent(&moved, &twin_moved).unwrap(), Some(true));
    assert!(
        prism_section(&moved, &Plane::XY).unwrap().is_none(),
        "not along z once turned"
    );
}

#[test]
fn loop_holds_a_point_on_an_edge_line_off_the_loop() {
    let sq = Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
    assert_eq!(loop_holds(&sq, v(-1.0, 0.0)), Some(false));
    assert_eq!(loop_holds(&sq, v(11.0, 10.0)), Some(false));
    assert_eq!(loop_holds(&sq, v(5.0, 5.0)), Some(true));
    assert_eq!(loop_holds(&sq, v(5.0, 0.0)), None);
}

/// The distance to a loop's segment is exact for a line and an arc and none for a free-form
/// curve, so a caller measuring a clearance to a loop knows which segments it could not measure.
#[test]
fn segment_distance_is_exact_for_lines_and_arcs_and_none_for_curves() {
    use solidcore_ops::prism::segment_distance;
    let line = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 0.0),
    };
    assert_eq!(segment_distance(&line, v(5.0, 3.0)), Some(3.0));
    assert_eq!(segment_distance(&line, v(-3.0, 4.0)), Some(5.0));
    let arc = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 5.0,
        start: 0.0,
        sweep: FRAC_PI_2,
    };
    assert_eq!(segment_distance(&arc, v(10.0, 0.0)), Some(5.0));
    let curve = Seg2::Cubic {
        p0: v(0.0, 0.0),
        p1: v(1.0, 2.0),
        p2: v(3.0, 2.0),
        p3: v(4.0, 0.0),
    };
    assert_eq!(segment_distance(&curve, v(2.0, 5.0)), None);
    assert_eq!(segment_distance(&line, v(f64::NAN, 0.0)), None);
    // A whole circle hole is the distance to its rim: the sheet's holes are measured so.
    let hole = Loop2::circle(v(30.0, 40.0), 2.125);
    let to_rim = hole
        .segs
        .iter()
        .filter_map(|s| segment_distance(s, v(30.0, 36.0)))
        .fold(f64::INFINITY, f64::min);
    assert!((to_rim - (4.0 - 2.125)).abs() < 1e-12, "{to_rim}");
}

/// A hole in the flat is one hole when its centre and radius agree within the tolerance, and a note
/// naming it stands beside it, level with its centre.
#[test]
fn a_hole_is_told_from_another_and_named_beside_itself() {
    use solidcore_ops::prism::{note_beside, same_circle};
    let hole = (v(30.0, 40.0), 2.125);
    assert!(same_circle(hole, (v(30.0 + 5e-7, 40.0), 2.125), 1e-6));
    assert!(!same_circle(hole, (v(30.0 + 2e-6, 40.0), 2.125), 1e-6));
    assert!(!same_circle(hole, (v(30.0, 40.0), 2.125 + 2e-6), 1e-6));
    let at = note_beside(hole, 3.0);
    assert_eq!((at.x, at.y), (30.0 + 2.125 + 1.5, 40.0 - 1.5));
}

#[test]
fn directed_planar_sweep_preserves_record_coordinates() {
    let center = v(10.0, 20.0);
    assert_eq!(
        solidcore_ops::prism::counterclockwise_sweep(center, v(12.0, 20.0), v(10.0, 23.0)),
        Some(FRAC_PI_2)
    );
    assert_eq!(
        solidcore_ops::prism::counterclockwise_sweep(center, center, v(10.0, 23.0)),
        None
    );
}

#[test]
fn line_family_record_admission_bounds_conversion_before_geometry() {
    use solidcore_ops::profile::clip_line_family;
    use solidcore_record::profile::line_family::{Invalid, LineFamily};
    let families = [LineFamily {
        angle: FRAC_PI_4,
        origin: v(0.0, 0.0),
        delta_x: 0.0,
        delta_y: 1.0,
        dashes: Vec::new(),
    }];
    let line = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(1.0, 0.0),
    };
    let mut region = Region2 {
        outer: Loop2 {
            segs: vec![line; solidcore::prism::profile::line_family::MAX_INPUT_PIECES + 1],
        },
        holes: Vec::new(),
    };
    assert_eq!(
        clip_line_family(&families, &region),
        Err(Invalid("input piece budget exhausted"))
    );
    region.outer.segs.pop();
    assert_ne!(
        clip_line_family(&families, &region),
        Err(Invalid("input piece budget exhausted")),
        "the exact ceiling remains inclusive"
    );
    let outer_circle = Loop2::circle(v(0.0, 0.0), 5.0);
    region = Region2 {
        outer: outer_circle.clone(),
        holes: vec![
            Loop2::circle(v(-2.0, 0.0), 1.0),
            Loop2::circle(v(2.0, 0.0), 1.0),
        ],
    };
    assert!(
        clip_line_family(&families, &region).is_ok_and(|marks| !marks.is_empty()),
        "multiple disjoint circular holes inside a circular outer boundary must hatch"
    );
    region = Region2 {
        outer: outer_circle,
        holes: vec![Loop2::default(); solidcore::prism::profile::line_family::MAX_INPUT_PIECES + 1],
    };
    assert_eq!(
        clip_line_family(&families, &region),
        Err(Invalid("too many region holes"))
    );
    region = Region2 {
        outer: Loop2 {
            segs: vec![line; 3],
        },
        holes: vec![Loop2::default(); solidcore::prism::profile::line_family::MAX_INPUT_PIECES + 1],
    };
    assert_eq!(
        clip_line_family(&families, &region),
        Err(Invalid("too many region holes"))
    );
}

/// The section fit as Convert Mesh takes it (moved from SolidCraft's `mesh_convert.rs`
/// `planar_boxes_are_exact_and_coarse_polygons_are_not_rounded`): a hexagon keeps its six sides,
/// sixteen nodes too coarse for 0.001 keep sixteen, and within 0.2 they are the exact circle, one
/// arc of one full turn round the centre at the radius.
#[test]
fn coarse_section_polygons_are_not_rounded_and_a_fine_one_is_the_exact_circle() {
    let ring = |n: usize| -> Vec<Vec2> {
        (0..n)
            .map(|i| {
                let angle = i as f64 * TAU / n as f64;
                v(det::cos(angle) * 10., det::sin(angle) * 10.)
            })
            .collect()
    };
    assert_eq!(fitted_loop(&ring(6), 1., 1e-6).unwrap().segs.len(), 6);
    assert_eq!(fitted_loop(&ring(16), 0.001, 1e-6).unwrap().segs.len(), 16);
    let fitted = fitted_loop(&ring(16), 0.2, 1e-6).unwrap();
    let [Seg2::Arc {
        center,
        radius,
        sweep,
        ..
    }] = fitted.segs.as_slice()
    else {
        panic!("not one arc: {fitted:?}")
    };
    assert!(
        det::hypot(center.x, center.y) < 1e-9 && (radius - 10.).abs() < 1e-9,
        "centre {center:?}, radius {radius}"
    );
    assert!((sweep.abs() - TAU).abs() < 1e-9, "sweep {sweep}");
}

/// The point of the circle about `c` of radius `r` at angle `deg` (degrees).
fn on_circle(c: Vec2, r: f64, deg: f64) -> Vec2 {
    let a = deg.to_radians();
    v(c.x + r * det::cos(a), c.y + r * det::sin(a))
}

/// A circle about `c` of radius `r` as two arcs, counter-clockwise, meeting at the angles `a`
/// and `b` (degrees, `a < b < a + 360`), the first starting at `start` (radians: `a` or `a`
/// plus whole turns).
fn circle_as_two_arcs(c: Vec2, r: f64, a: f64, b: f64, start: f64) -> Loop2 {
    let sweep = (b - a).to_radians();
    Loop2 {
        segs: vec![
            Seg2::Arc {
                center: c,
                radius: r,
                start,
                sweep,
            },
            Seg2::Arc {
                center: c,
                radius: r,
                start: start + sweep,
                sweep: TAU - sweep,
            },
        ],
    }
}

/// `l` with its segments' start points each within `1e-9` of one of `want`, every point of
/// `want` reached, and its arcs on the circle about `c` of radius `r` (within `1e-9`).
fn starts_at(l: &Loop2, want: &[Vec2], c: Vec2, r: f64) {
    assert_eq!(l.segs.len(), want.len(), "{l:?}");
    for p in want {
        assert!(
            l.segs.iter().any(|s| dist(start(s), *p) <= 1e-9),
            "no segment starts at {p:?}: {l:?}"
        );
    }
    for s in &l.segs {
        if let Seg2::Arc { center, radius, .. } = *s {
            assert!(
                dist(center, c) <= 1e-9 && (radius - r).abs() <= 1e-9,
                "{s:?}"
            );
        }
    }
    assert!(closed(l, 1e-9), "{l:?}");
}

/// A circle cut from a plate as two arcs of one circle keeps both points where they meet,
/// wherever they lie: each arc goes into the boolean as a curve of its own, so the vertex
/// between them is not taken for one inside a single edge (#15475 had both arcs on one circle
/// curve, and the boolean merged them).
#[test]
fn a_hole_drawn_as_two_arcs_keeps_both_points_where_they_meet() {
    let plate = rectangle(v(0.0, 0.0), v(100.0, 60.0));
    let c = v(40.0, 30.0);
    for (a, b) in [
        (30.0, 120.0),
        (-100.0, 10.0),
        (170.0, 260.0),
        (38.287, 218.287),
    ] {
        let hole = Region2 {
            outer: circle_as_two_arcs(c, 5.0, a, b, f64::to_radians(a)),
            holes: vec![],
        };
        let out = planar_regions_boolean(
            std::slice::from_ref(&plate),
            std::slice::from_ref(&hole),
            BooleanOp::Subtract,
            1e-7,
        )
        .unwrap();
        assert_eq!(out.len(), 1, "{a} {b}: {out:?}");
        let r = &out[0];
        // 4 lines and the 2 arcs: 6 edges
        assert_eq!(
            r.outer.segs.len() + r.holes.iter().map(|h| h.segs.len()).sum::<usize>(),
            6
        );
        assert_eq!(r.holes.len(), 1, "{a} {b}: {r:?}");
        starts_at(
            &r.holes[0],
            &[on_circle(c, 5.0, a), on_circle(c, 5.0, b)],
            c,
            5.0,
        );
        assert!(loop_area(&r.holes[0]) < 0.0, "a hole runs clockwise");
    }
}

/// The strip and holes the sheet's Recognize passes: four round holes of 10, 4, 2 and 1 mm,
/// each two clockwise half circles starting a whole turn past their angle (6.896 rad), the
/// strip intersected with itself. The 0.5 mm hole's arcs ran past 360° on #15475's circle and
/// the strip failed (`topology::brep::p7: loop does not close`); each half is now a circle of
/// its own trimmed from 0. The result is the strip as it was: the four holes meet where their
/// halves did, and the solid it extrudes to is valid with its closed-form volume.
#[test]
fn a_strip_with_small_holes_starting_past_a_whole_turn_intersects_to_itself() {
    let holes = [
        (v(198.0, 50.0), 5.000000000000001, 6.896185307179585),
        (
            v(395.9999999999999, 49.99999999999987),
            2.000000000000154,
            6.896185307179607,
        ),
        (v(594.0, 50.0), 1.0000000000000582, 6.896185307179572),
        (
            v(792.0000000000001, 50.00000000000005),
            0.49999999999981515,
            6.896185307179681,
        ),
    ];
    let loops = || -> Vec<Loop2> {
        holes
            .iter()
            .map(|&(c, r, s)| Loop2 {
                segs: vec![
                    Seg2::Arc {
                        center: c,
                        radius: r,
                        start: s,
                        sweep: -PI,
                    },
                    Seg2::Arc {
                        center: c,
                        radius: r,
                        start: s - PI,
                        sweep: -PI,
                    },
                ],
            })
            .collect()
    };
    let corners = [v(0.0, 0.0), v(990.0, 0.0), v(990.0, 100.0), v(0.0, 100.0)];
    let a = Region2 {
        outer: Loop2::polygon(&corners),
        holes: loops(),
    };
    let b = Region2 {
        outer: Loop2::polygon(&[corners[3], corners[0], corners[1], corners[2]]),
        holes: loops(),
    };
    for tol in [9.950381902218627e-4, 1e-7] {
        let out = planar_regions_boolean(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b),
            BooleanOp::Intersect,
            tol,
        )
        .unwrap();
        assert_eq!(out.len(), 1, "{tol}: {out:?}");
        assert_eq!(out[0].holes.len(), 4, "{tol}: {out:?}");
        for &(c, r, s) in &holes {
            let deg = s.to_degrees();
            let h = out[0]
                .holes
                .iter()
                .find(|h| {
                    h.segs
                        .iter()
                        .all(|x| matches!(*x, Seg2::Arc { center, .. } if dist(center, c) <= 1e-9))
                })
                .unwrap_or_else(|| panic!("{tol}: no hole about {c:?}: {out:?}"));
            starts_at(
                h,
                &[on_circle(c, r, deg), on_circle(c, r, deg - 180.0)],
                c,
                r,
            );
        }
        let body = extrude_planar_regions(&Plane::XY, &out, 0.0, 1.0).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{tol}: {report}");
        let want = 990.0 * 100.0 - PI * holes.iter().map(|h| h.1 * h.1).sum::<f64>();
        // the volume asked to a relative accuracy of 1e-8
        assert!(
            (volume(&body) - want).abs() <= 1e-8 * want,
            "{tol}: {} vs {want}",
            volume(&body)
        );
    }
}

/// A round notch over a plate's edge, its circle drawn as two arcs meeting twice inside the
/// plate (at -120° and -60°): the notch's outline is the circle's lower half from where it
/// crosses the edge (0° and 180°), through both meeting points, as three arcs.
#[test]
fn a_round_notch_drawn_as_two_arcs_keeps_their_meeting_points_on_its_outline() {
    let plate = rectangle(v(0.0, 0.0), v(100.0, 60.0));
    let c = v(50.0, 60.0);
    let notch = Region2 {
        outer: circle_as_two_arcs(c, 8.0, -120.0, -60.0, f64::to_radians(-120.0)),
        holes: vec![],
    };
    let out = planar_regions_boolean(
        std::slice::from_ref(&plate),
        std::slice::from_ref(&notch),
        BooleanOp::Subtract,
        1e-7,
    )
    .unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].holes.is_empty(), "{out:?}");
    let outer = &out[0].outer;
    let arcs: Vec<&Seg2> = outer
        .segs
        .iter()
        .filter(|s| matches!(s, Seg2::Arc { .. }))
        .collect();
    assert_eq!(arcs.len(), 3, "{outer:?}");
    // 5 lines (the plate's bottom and sides, its top on either side of the notch) and 3 arcs
    assert_eq!(outer.segs.len(), 8, "{outer:?}");
    for deg in [0.0, -60.0, -120.0] {
        let p = on_circle(c, 8.0, deg);
        let s = arcs
            .iter()
            .find(|s| dist(start(s), p) <= 1e-9)
            .unwrap_or_else(|| panic!("no arc starts at {deg}°: {outer:?}"));
        let Seg2::Arc {
            center,
            radius,
            sweep,
            ..
        } = **s
        else {
            panic!("{s:?}")
        };
        assert!(
            dist(center, c) <= 1e-9 && (radius - 8.0).abs() <= 1e-9,
            "{s:?}"
        );
        assert!((sweep + FRAC_PI_3).abs() <= 1e-9, "{deg}°: {s:?}");
    }
    assert!(closed(outer, 1e-9), "{outer:?}");
    let want = 6000.0 - PI * 64.0 / 2.0;
    assert!(
        (area(&out[0]) - want).abs() <= 1e-9 * want,
        "{}",
        area(&out[0])
    );
}

/// A face strays across a direction by its tilt over its own size (the diagonal of its tight
/// box), in closed form: on a Y-groove plate swept along z the walls not at all, each cap by
/// twice its diagonal, the 30° bevel across x by √3 times its own diagonal, the top not at all;
/// a cylinder's side along its axis not at all and across it by four times its box diagonal; a
/// wide thin disc's caps by their whole diameter (a cap's only vertex is its seam's, brett19 on
/// #21614); a ruled spline net along its rulings not at all, short or long, and across a tilt by
/// twice its height times the tilt's sine; any finite scale of a direction as the unit one; zero
/// no bound; NaN and a face past the faces refused.
#[test]
fn a_face_strays_across_a_direction_by_its_tilt_over_its_own_size() {
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let close = |got: f64, want: f64, what: &str| {
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} != {want}");
    };
    let t = det::tan(30.0_f64.to_radians());
    let top = 0.5 + 7.0 * t;
    let corners = [
        v(-40.0, 0.0),
        v(-40.0, -8.0),
        v(-0.5, -8.0),
        v(-0.5, -7.0),
        v(-top, 0.0),
    ];
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    let plate = extrude_planar_regions(&Plane::XY, &[region], 0.0, 120.0).unwrap();
    let (_, order) = plate.to_record().unwrap();
    let normal = |f: usize| plate.face_plane_normal(&order, f).unwrap().unwrap().value;
    let stray = |f: usize, d: [f64; 3]| plate.face_straying(&order, f, d).unwrap().unwrap();
    let cap = (det::powi(39.5_f64, 2) + det::powi(8.0_f64, 2)).sqrt();
    let bevel = (det::powi(7.0 * t, 2) + det::powi(7.0_f64, 2) + det::powi(120.0_f64, 2)).sqrt();
    let (mut caps, mut bevels, mut tops) = (0, 0, 0);
    for f in 0..order.faces.len() {
        let n = normal(f);
        let along = stray(f, [0.0, 0.0, 1.0]);
        if n[2].abs() > 0.99 {
            caps += 1;
            close(along, 2.0 * cap, "cap");
            continue;
        }
        assert!(along <= zone, "face {f}: {along}");
        let across = stray(f, [1.0, 0.0, 0.0]);
        if n[1] > 0.99 {
            tops += 1;
            assert!(across <= zone, "top: {across}");
        } else if n[0] > 0.1 && n[1] > 0.1 {
            bevels += 1;
            close(across, 3.0_f64.sqrt() * bevel, "bevel");
        }
    }
    assert_eq!((caps, bevels, tops), (2, 1, 1));
    // any finite scale of a direction gives the unit direction's bound
    let f = (0..order.faces.len())
        .find(|&f| normal(f)[0] > 0.1 && normal(f)[1] > 0.1)
        .unwrap();
    let unit = stray(f, [1.0, 0.0, 0.0]);
    for scale in [7.0, 1e200, 1e-200] {
        let scaled = stray(f, [scale, 0.0, 0.0]);
        assert!(
            (scaled - unit).abs() <= 1e-12 * unit,
            "{scale}: {scaled} != {unit}"
        );
    }
    assert_eq!(plate.face_straying(&order, f, [0.0; 3]).unwrap(), None);
    assert!(matches!(
        plate.face_straying(&order, f, [f64::NAN, 0.0, 1.0]),
        Err(Error::Argument)
    ));
    assert!(matches!(
        plate.face_straying(&order, order.faces.len(), [0.0, 0.0, 1.0]),
        Err(Error::Argument)
    ));

    // a cylinder of radius 5 and height 20: its side's box diagonal is √600
    let cylinder = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let (_, order) = cylinder.to_record().unwrap();
    let side = (0..order.faces.len())
        .find(|&f| cylinder.face_plane_normal(&order, f).unwrap().is_none())
        .unwrap();
    let along = cylinder
        .face_straying(&order, side, [0.0, 0.0, 1.0])
        .unwrap()
        .unwrap();
    assert!(along <= zone, "{along}");
    let across = cylinder
        .face_straying(&order, side, [1.0, 0.0, 0.0])
        .unwrap()
        .unwrap();
    close(across, 4.0 * 600.0_f64.sqrt(), "side across x");

    // a disc of radius 1000 and height 1, d 4e-6 off its plane: a line along d across a cap
    // leaves it by 8e-3, so each cap is far from straight (its vertex box would have said 1)
    let disc = make_cylinder([0.0; 3], 1000.0, 1.0).unwrap();
    let (_, order) = disc.to_record().unwrap();
    let d = [1.0, 0.0, 4e-6];
    let mut flat = 0;
    for f in 0..order.faces.len() {
        if disc.face_plane_normal(&order, f).unwrap().is_some() {
            flat += 1;
            let got = disc.face_straying(&order, f, d).unwrap().unwrap();
            close(got, 2.0 * 8.0_f64.sqrt() * 1000.0 * 4e-6, "disc cap");
        }
    }
    assert_eq!(flat, 2);

    // a plain ruled spline net (brett19 on #21614): a degree-1 loft between a cubic at z = 0 and
    // the same cubic at z = h runs straight along its rulings, however short they are against
    // its width, and strays across a direction tilted θ off them by 2·h·sin θ
    let ruled = |width: f64, h: f64| {
        let cubic = |z: f64| solidcore_ops::sweep::Curve::Nurbs {
            degree: 3,
            points: vec![
                [0.0, 0.0, z, 1.0],
                [0.3 * width, 0.2 * width, z, 1.0],
                [0.7 * width, -0.2 * width, z, 1.0],
                [width, 0.0, z, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let sheet =
            solidcore_ops::sweep::loft(&[vec![cubic(0.0)], vec![cubic(h)]], 1, false).unwrap();
        let (_, order) = sheet.to_record().unwrap();
        assert_eq!(order.faces.len(), 1);
        (sheet, order)
    };
    for (width, h) in [(10.0, 10.0), (10.0, 1.0), (1000.0, 1.0)] {
        let (sheet, order) = ruled(width, h);
        let along = sheet
            .face_straying(&order, 0, [0.0, 0.0, 1.0])
            .unwrap()
            .unwrap();
        assert!(along <= zone, "ruled {width} x {h}: {along}");
    }
    let (sheet, order) = ruled(10.0, 10.0);
    let tilted = sheet
        .face_straying(&order, 0, [1e-3, 0.0, 1.0])
        .unwrap()
        .unwrap();
    let sin = 1e-3 / (1.0 + 1e-6_f64).sqrt();
    close(tilted, 2.0 * 10.0 * sin, "ruled, tilted");
}

/// The record faces of `body` whose outward plane normal is `n` (within 1e-9 per component).
fn faces_facing(body: &Body, order: &solidcore_ops::Order, n: [f64; 3]) -> Vec<usize> {
    (0..order.faces.len())
        .filter(|&f| {
            body.face_plane_normal(order, f)
                .unwrap()
                .is_some_and(|m| m.value.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-9))
        })
        .collect()
}

/// The edges faces `a` and `b` of `body` share.
fn shared_edges(body: &Body, order: &solidcore_ops::Order, a: usize, b: usize) -> Vec<usize> {
    let ea = body.rim_edges(order, &[a]).unwrap();
    let eb = body.rim_edges(order, &[b]).unwrap();
    ea.into_iter().filter(|e| eb.contains(e)).collect()
}

/// An L-shaped plate seen from above (brett19's probe on #22033): its top face runs from x = -40
/// to -1 for z in 0..120 and on to x = 200 for z in 120..240, so the face's centroid (x about 66)
/// lies past its edge at x = -1. The direction into the top face from that edge is -x all the
/// same, and into the wall below it is down; an edge that does not bound the face is refused.
#[test]
fn the_direction_into_a_face_comes_from_its_loop_not_its_centroid() {
    all_fixes();
    let above = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let outline = [
        v(-40.0, 0.0),
        v(-1.0, 0.0),
        v(-1.0, 120.0),
        v(200.0, 120.0),
        v(200.0, 240.0),
        v(-40.0, 240.0),
    ];
    let region = Region2 {
        outer: Loop2::polygon(&outline),
        holes: vec![],
    };
    let plate = extrude_planar_regions(&above, &[region], 0.0, 8.0).unwrap();
    let (_, order) = plate.to_record().unwrap();
    let top = faces_facing(&plate, &order, [0.0, 1.0, 0.0]);
    assert_eq!(top.len(), 1, "{top:?}");
    let top = top[0];
    let centroid = plate.face_centroid(&order, top, 1e-8).unwrap().centroid;
    assert!(centroid[0] > 60.0, "{centroid:?}");
    let wall = faces_facing(&plate, &order, [1.0, 0.0, 0.0])
        .into_iter()
        .find(|&f| {
            shared_edges(&plate, &order, f, top)
                .iter()
                .any(|&e| (plate.edge_middle(&order, e).unwrap()[0] + 1.0).abs() < 1e-9)
        })
        .unwrap();
    let toe = shared_edges(&plate, &order, wall, top);
    assert_eq!(toe.len(), 1, "{toe:?}");
    let near = |got: [f64; 3], want: [f64; 3]| {
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{got:?} != {want:?}"
        );
    };
    near(
        plate.edge_inward(&order, toe[0], top).unwrap(),
        [-1.0, 0.0, 0.0],
    );
    near(
        plate.edge_inward(&order, toe[0], wall).unwrap(),
        [0.0, -1.0, 0.0],
    );
    let bottom = faces_facing(&plate, &order, [0.0, -1.0, 0.0])[0];
    assert!(matches!(
        plate.edge_inward(&order, toe[0], bottom),
        Err(Error::Argument)
    ));
}

/// The direction faces run straight along: a plane pair gives it (on one body or two, in any
/// order); a cylinder gives its axis where the planes are parallel or there are none; a face
/// across the only direction is not straight; parallel planes alone give none.
#[test]
fn faces_run_straight_along_a_plane_pair_or_else_a_cylinder_axis() {
    use solidcore_ops::measure::{straight_direction, Straight, StraightBy};
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, ao) = a.to_record().unwrap();
    let b = make_box([20.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, bo) = b.to_record().unwrap();
    let top = faces_facing(&a, &ao, [0.0, 0.0, 1.0])[0];
    let side = faces_facing(&b, &bo, [-1.0, 0.0, 0.0])[0];
    // +z and -x: their cross product is along y
    let along = |got: Straight, want: [f64; 3]| match got {
        Straight::Along { direction, .. } => assert!(
            direction
                .iter()
                .zip(want)
                .all(|(p, q)| (p - q).abs() < 1e-12),
            "{direction:?}"
        ),
        other => panic!("not straight along {want:?}: {other:?}"),
    };
    let one = straight_direction(&[(&a, &ao, top), (&b, &bo, side)]).unwrap();
    along(one, [0.0, 1.0, 0.0]);
    assert!(matches!(
        one,
        Straight::Along {
            by: StraightBy::Planes(..),
            ..
        }
    ));
    assert_eq!(
        straight_direction(&[(&b, &bo, side), (&a, &ao, top)]).unwrap(),
        match one {
            Straight::Along { direction, .. } => Straight::Along {
                direction,
                by: StraightBy::Planes(1, 0),
            },
            other => other,
        }
    );
    // two parallel faces give no direction
    let bottom = faces_facing(&a, &ao, [0.0, 0.0, -1.0])[0];
    assert_eq!(
        straight_direction(&[(&a, &ao, top), (&a, &ao, bottom)]).unwrap(),
        Straight::Undetermined
    );
    // a cylinder's side: along its axis; with its cap, the cap is across it
    let c = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
    let (_, co) = c.to_record().unwrap();
    let round = (0..co.faces.len())
        .find(|&f| c.face_plane_normal(&co, f).unwrap().is_none())
        .unwrap();
    let cap = faces_facing(&c, &co, [0.0, 0.0, 1.0])[0];
    let got = straight_direction(&[(&c, &co, round)]).unwrap();
    along(got, [0.0, 0.0, 1.0]);
    assert!(matches!(
        got,
        Straight::Along {
            by: StraightBy::Axis(0),
            ..
        }
    ));
    assert_eq!(
        straight_direction(&[(&c, &co, round), (&c, &co, cap)]).unwrap(),
        Straight::NotStraight { face: 1 }
    );
}

/// `body` with its planes `faces` each written as the bilinear B-spline patch of its corners, as
/// some IGES and STEP writers do, the patch's first corner lifted by `lift` along its normal. The
/// (u, v) stay the plane's, so the trims stay as they are.
fn as_nets(body: &Body, faces: &[usize], lift: f64) -> (Body, solidcore_ops::Order) {
    use solidcore_ops::measure::FaceRun;
    use solidcore_record::brep::Surface;
    let (mut record, _) = body.to_record().unwrap();
    for &f in faces {
        let face = &mut record.faces[f];
        let Surface::Plane {
            origin: o,
            u_axis: u,
            v_axis: v,
        } = face.surface
        else {
            panic!("{:?}", face.surface);
        };
        let [[u0, u1], [v0, v1]] = face.domain;
        let n = unit3(cross(u, v));
        let at =
            |a: f64, b: f64, up: f64| [0, 1, 2].map(|i| o[i] + a * u[i] + b * v[i] + up * n[i]);
        face.surface = Surface::Spline {
            u_knots: vec![u0, u0, u1, u1],
            v_knots: vec![v0, v0, v1, v1],
            points: vec![
                vec![at(u0, v0, lift), at(u0, v1, 0.0)],
                vec![at(u1, v0, 0.0), at(u1, v1, 0.0)],
            ],
        };
    }
    let (body, order) = Body::from_record(&record, true).unwrap();
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    for &f in faces {
        // read back as a net, not as the plane it lies along
        assert_eq!(body.face_run(&order, f, zone).unwrap(), FaceRun::Other);
    }
    (body, order)
}

/// A box whose six planes are written as bilinear B-spline patches: its +x and +y faces run along
/// z, as the box's planes do, and +x and -x alone give no direction. Along (0, 1, 1), in its plane
/// but along neither of the net's directions, the +x face is straight too.
#[test]
fn flat_faces_written_as_b_splines_give_a_direction_as_planes_do() {
    use solidcore_ops::measure::{straight_direction, Straight, StraightBy};
    all_fixes();
    let plain = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, po) = plain.to_record().unwrap();
    let face = |n: [f64; 3]| faces_facing(&plain, &po, n)[0];
    let (px, py, nx) = (
        face([1.0, 0.0, 0.0]),
        face([0.0, 1.0, 0.0]),
        face([-1.0, 0.0, 0.0]),
    );
    let (body, order) = as_nets(&plain, &[0, 1, 2, 3, 4, 5], 0.0);
    let got = straight_direction(&[(&body, &order, px), (&body, &order, py)]).unwrap();
    let Straight::Along { direction, by } = got else {
        panic!("{got:?}");
    };
    assert!(matches!(by, StraightBy::Planes(..)), "{by:?}");
    assert!((direction[2] - 1.0).abs() < 1e-12, "{direction:?}");
    assert_eq!(
        straight_direction(&[(&body, &order, px), (&body, &order, nx)]).unwrap(),
        Straight::Undetermined
    );
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let strays = body
        .face_straying(&order, px, [0.0, 1.0, 1.0])
        .unwrap()
        .unwrap();
    assert!(strays <= zone, "{strays}");
}

/// The +x face of a box 20 wide as a net with one corner lifted, against the plane opposite it: the
/// net's normal tilts by the lift over twice each side (3.0e-8, 4.8e-7 and 1.0e-7 in all), far less
/// than faces 20 wide may tilt within the zone, so they give no direction. The first with the +y
/// face gives z, within the net's tilt.
#[test]
fn a_rounded_net_and_the_plane_opposite_give_no_direction() {
    use solidcore_ops::measure::{straight_direction, Straight};
    all_fixes();
    for (h, lift) in [(30.0, 1e-6), (30.0, 1.6e-5), (1000.0, 4e-6)] {
        let plain = make_box([0.0, 0.0, 0.0], [10.0, 20.0, h]).unwrap();
        let (_, po) = plain.to_record().unwrap();
        let face = |n: [f64; 3]| faces_facing(&plain, &po, n)[0];
        let (px, py, nx) = (
            face([1.0, 0.0, 0.0]),
            face([0.0, 1.0, 0.0]),
            face([-1.0, 0.0, 0.0]),
        );
        let (body, order) = as_nets(&plain, &[px], lift);
        for pair in [[px, nx], [nx, px]] {
            assert_eq!(
                straight_direction(&pair.map(|f| (&body, &order, f))).unwrap(),
                Straight::Undetermined,
                "{h} {lift}"
            );
        }
        if lift > 1e-6 {
            continue;
        }
        let got = straight_direction(&[(&body, &order, px), (&body, &order, py)]).unwrap();
        let Straight::Along { direction, .. } = got else {
            panic!("{got:?}");
        };
        assert!((direction[2] - 1.0).abs() < 1e-12, "{direction:?}");
    }
}

/// A net never takes the place of a plane pair that gives a direction. A seam 10 long along z: a
/// net 100 x 10 facing y with one corner lifted 4e-6, a plane as large facing y, and two planes at
/// 30 degrees to them. The planes give z, along which the net's rows stray 2 x 4e-6, within the
/// zone. The net's normal tilts 4e-6 / 20 = 2e-7 along z, and its cross product with a plane leans
/// as much, by which the plane facing y would stray 2 x 100.5 x 2e-7 = 4e-5.
#[test]
fn a_net_does_not_take_the_place_of_a_plane_pair() {
    use solidcore_ops::measure::{straight_direction, Straight};
    all_fixes();
    let wide = make_box([0.0, 0.0, 0.0], [100.0, 5.0, 10.0]).unwrap();
    let (_, wo) = wide.to_record().unwrap();
    let top = faces_facing(&wide, &wo, [0.0, 1.0, 0.0])[0];
    let (net, no) = as_nets(&wide, &[top], 4e-6);
    let cos = 0.75_f64.sqrt();
    let left = plate_facing([cos, 0.5, 0.0], [0.0, 0.0, 1.0]);
    let right = plate_facing([-cos, 0.5, 0.0], [0.0, 0.0, 1.0]);
    let got = straight_direction(&[
        (&net, &no, top),
        (&wide, &wo, top),
        (&left.0, &left.1, left.2),
        (&right.0, &right.1, right.2),
    ])
    .unwrap();
    let Straight::Along { direction, .. } = got else {
        panic!("{got:?}");
    };
    // z itself, not the 2e-7 off it that the net's normal gives
    assert!(
        direction[0].abs() < 1e-9 && direction[1].abs() < 1e-9,
        "{direction:?}"
    );
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit3(a: [f64; 3]) -> [f64; 3] {
    let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|c| c / n)
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// A 10 by 10 plate 1 thick whose top faces `n`, its sides along `x` (square to `n`) and `n × x`,
/// and the record index of its top face.
fn plate_facing(n: [f64; 3], x: [f64; 3]) -> (Body, solidcore_ops::Order, usize) {
    plate_of(n, x, [10.0, 10.0])
}

/// [`plate_facing`], `size` along its two sides.
fn plate_of(n: [f64; 3], x: [f64; 3], size: [f64; 2]) -> (Body, solidcore_ops::Order, usize) {
    let (n, x) = (unit3(n), unit3(x));
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: vec3(x),
        y: vec3(cross(n, x)),
    };
    let outline = rectangle(v(0.0, 0.0), v(size[0], size[1]));
    let body = extrude_planar_regions(&plane, &[outline], 0.0, 1.0).unwrap();
    let (_, order) = body.to_record().unwrap();
    let top = faces_facing(&body, &order, n);
    assert_eq!(top.len(), 1, "{top:?}");
    (body, order, top[0])
}

/// brett19's probe on #22066: three 10 mm faces off the world axes, each tilted off square to y by
/// 0.9 of what the zone allows. y proves all three straight; the cross product of the two furthest
/// from parallel does not prove the third, so the answer is a direction inside every face's band.
#[test]
fn faces_tilted_within_the_zone_run_along_a_direction_inside_every_band() {
    use solidcore_ops::measure::{straight_direction, Straight, StraightBy};
    all_fixes();
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let alpha = 0.9 * zone / (2.0 * 10.0 * 2.0_f64.sqrt());
    let a = plate_facing([0.0, alpha, 1.0], [1.0, 0.0, 0.0]);
    let b = plate_facing([1.0, alpha, 0.0], [0.0, 0.0, 1.0]);
    let c = plate_facing([1.0, -alpha, 1.0], [1.0, 0.0, -1.0]);
    let faces = [(&a.0, &a.1, a.2), (&b.0, &b.1, b.2), (&c.0, &c.1, c.2)];
    for (body, order, face) in faces {
        let e = body
            .face_straying(order, face, [0.0, 1.0, 0.0])
            .unwrap()
            .unwrap();
        assert!(e <= zone, "{e}");
    }
    let got = straight_direction(&faces).unwrap();
    let Straight::Along { direction, by } = got else {
        panic!("{got:?}");
    };
    assert_eq!(by, StraightBy::Bands, "{got:?}");
    assert!((direction[1] - 1.0).abs() < 1e-12, "{direction:?}");
    for (body, order, face) in faces {
        let e = body.face_straying(order, face, direction).unwrap().unwrap();
        assert!(e <= zone, "{e}");
    }
}

/// Faces 20 wide and `h` long, one facing -x and one +x with its normal tilted as a corner lifted
/// by `lift` tilts it (the lift over twice each side: 1.0e-7, 4.8e-7 and 3.0e-9 in all): they lie
/// within the zone of parallel planes, so alone they give no direction, where the cross product of
/// their normals is a slanted one. A face across them gives z.
#[test]
fn opposite_faces_off_parallel_by_rounding_give_no_direction() {
    use solidcore_ops::measure::{straight_direction, FaceRun, Straight};
    all_fixes();
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    // the width a plane's tilt was taken from
    let width = |(body, order, face): &(Body, solidcore_ops::Order, usize)| {
        let FaceRun::Plane { tilt, .. } = body.face_run(order, *face, zone).unwrap() else {
            panic!("a plane");
        };
        2.0 * zone / tilt
    };
    for (h, lift) in [(1000.0, 4e-6), (30.0, 1.6e-5), (30.0, 1e-7)] {
        let facing = |n: [f64; 3]| plate_of(n, cross(n, [0.0, 1.0, 0.0]), [h, 20.0]);
        let a = facing([1.0, lift / 40.0, lift / (2.0 * h)]);
        let b = facing([-1.0, 0.0, 0.0]);
        let c = plate_of([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [h, 20.0]);
        // the altitude on the diagonal: 16.64 at 30 long, 19.996 at 1000, never over 20
        for w in [width(&a), width(&b), width(&c)] {
            assert!(w > 16.6 && w <= 20.0, "{h} {lift}: {w}");
        }
        let [a, b, c] = [(&a.0, &a.1, a.2), (&b.0, &b.1, b.2), (&c.0, &c.1, c.2)];
        for pair in [[a, b], [b, a]] {
            assert_eq!(
                straight_direction(&pair).unwrap(),
                Straight::Undetermined,
                "{h} {lift}"
            );
        }
        let got = straight_direction(&[a, b, c]).unwrap();
        let Straight::Along { direction, .. } = got else {
            panic!("{h} {lift}: {got:?}");
        };
        assert!((direction[2] - 1.0).abs() < 1e-12, "{h} {lift}: {got:?}");
    }
    // a disc of radius 5, with one vertex: 5 of its 10 across, from points round its edge
    let round = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
    let (_, order) = round.to_record().unwrap();
    let cap = faces_facing(&round, &order, [0.0, 0.0, 1.0])[0];
    let w = width(&(round, order, cap));
    assert!(w > 4.9 && w <= 10.0, "{w}");
}

/// Flipped senses on #22066: the faces +x, +y and -x of a box, and the same with the first and
/// last swapped, give the same direction and name the same positions. +x and -x share one
/// canonical normal, so the pair names the first of them passed (the review bot on #22066): +x
/// in the first call, -x in the second.
#[test]
fn flipped_senses_give_the_same_direction_and_name_the_first_of_tied_faces() {
    use solidcore_ops::measure::{straight_direction, Straight, StraightBy};
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, ao) = a.to_record().unwrap();
    let face = |n: [f64; 3]| faces_facing(&a, &ao, n)[0];
    let (px, py, nx) = (
        face([1.0, 0.0, 0.0]),
        face([0.0, 1.0, 0.0]),
        face([-1.0, 0.0, 0.0]),
    );
    let named = |inputs: [usize; 3]| {
        let faces: Vec<_> = inputs.iter().map(|&f| (&a, &ao, f)).collect();
        match straight_direction(&faces).unwrap() {
            Straight::Along {
                direction,
                by: StraightBy::Planes(i, j),
            } => (direction, [inputs[i], inputs[j]]),
            got => panic!("{got:?}"),
        }
    };
    assert_eq!(named([px, py, nx]), ([0.0, 0.0, 1.0], [py, px]));
    assert_eq!(named([nx, py, px]), ([0.0, 0.0, 1.0], [py, nx]));
}

/// The review bot on #22066: a face with no band (a ruled spline net whose rulings lean 1e-3 off z)
/// strays along z, the direction of a box's +x and +y faces, which is inside both their bands.
/// That proves no refusal, so the answer is `Undecided`, not `NotStraight` naming the net.
#[test]
fn a_face_with_no_band_that_strays_is_undecided_not_refused() {
    use solidcore_ops::measure::{straight_direction, Straight};
    all_fixes();
    let a = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let (_, ao) = a.to_record().unwrap();
    let (px, py) = (
        faces_facing(&a, &ao, [1.0, 0.0, 0.0])[0],
        faces_facing(&a, &ao, [0.0, 1.0, 0.0])[0],
    );
    let cubic = |z: f64, dx: f64| solidcore_ops::sweep::Curve::Nurbs {
        degree: 3,
        points: vec![
            [dx, 0.0, z, 1.0],
            [3.0 + dx, 2.0, z, 1.0],
            [7.0 + dx, -2.0, z, 1.0],
            [10.0 + dx, 0.0, z, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let sheet =
        solidcore_ops::sweep::loft(&[vec![cubic(0.0, 0.0)], vec![cubic(10.0, 0.01)]], 1, false)
            .unwrap();
    let (_, so) = sheet.to_record().unwrap();
    assert_eq!(so.faces.len(), 1);
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let strays = sheet
        .face_straying(&so, 0, [0.0, 0.0, 1.0])
        .unwrap()
        .unwrap();
    assert!(strays > zone, "{strays}");
    let got = straight_direction(&[(&a, &ao, px), (&a, &ao, py), (&sheet, &so, 0)]).unwrap();
    assert_eq!(got, Straight::Undecided, "{got:?}");
}

/// A plate off the world axes with a square hole: from the edge where its top meets a wall of the
/// hole (a face whose use runs the other way round), the way into the top is away from the hole
/// and into the wall is down. A cylinder's seam, with its face on both sides, is refused.
#[test]
fn the_direction_into_a_face_off_the_axes_and_at_a_hole_and_a_seam_refused() {
    all_fixes();
    let (ex, ey) = ([2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0], unit3([-1.0, 2.0, 0.0]));
    let n = cross(ex, ey);
    let plane = Plane {
        origin: Vec3::new(3.0, -2.0, 7.0),
        x: vec3(ex),
        y: vec3(ey),
    };
    let region = Region2 {
        outer: Loop2::polygon(&[
            v(-20.0, -20.0),
            v(20.0, -20.0),
            v(20.0, 20.0),
            v(-20.0, 20.0),
        ]),
        holes: vec![Loop2::polygon(&[
            v(-5.0, -5.0),
            v(-5.0, 5.0),
            v(5.0, 5.0),
            v(5.0, -5.0),
        ])],
    };
    let plate = extrude_planar_regions(&plane, &[region], 0.0, 8.0).unwrap();
    let (_, order) = plate.to_record().unwrap();
    let top = faces_facing(&plate, &order, n);
    assert_eq!(top.len(), 1, "{top:?}");
    let top = top[0];
    // the toe of the hole's wall at local x = 5, which faces -ex into the hole
    let at = [0, 1, 2].map(|i| [3.0, -2.0, 7.0][i] + 5.0 * ex[i] + 8.0 * n[i]);
    let (wall, edge) = faces_facing(&plate, &order, ex.map(|c| -c))
        .into_iter()
        .find_map(|f| {
            shared_edges(&plate, &order, f, top)
                .into_iter()
                .find(|&e| {
                    let m = plate.edge_middle(&order, e).unwrap();
                    (0..3).all(|i| (m[i] - at[i]).abs() < 1e-9)
                })
                .map(|e| (f, e))
        })
        .unwrap();
    let near = |got: [f64; 3], want: [f64; 3]| {
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{got:?} != {want:?}"
        );
    };
    near(plate.edge_inward(&order, edge, top).unwrap(), ex);
    near(
        plate.edge_inward(&order, edge, wall).unwrap(),
        n.map(|c| -c),
    );
    // a cylinder's seam: its round face lies on both sides
    let c = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
    let (_, co) = c.to_record().unwrap();
    let round = (0..co.faces.len())
        .find(|&f| c.face_plane_normal(&co, f).unwrap().is_none())
        .unwrap();
    let seam = (0..co.edges.len())
        .find(|&e| {
            let m = c.edge_middle(&co, e).unwrap();
            (m[0] - 5.0).abs() < 1e-9 && m[1].abs() < 1e-9 && (m[2] - 10.0).abs() < 1e-9
        })
        .unwrap();
    assert!(c.edge_inward(&co, seam, round).is_err());
}

/// brett19 on #22066: a direction on the edge of a face's band is one the face runs straight
/// along within the zone: a cylinder's side leaned off its axis by exactly its band, and its cap
/// leaned off square to its normal by exactly its band.
#[test]
fn a_direction_on_the_edge_of_a_band_is_within_the_zone() {
    use solidcore_ops::measure::FaceRun;
    all_fixes();
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let c = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
    let (_, co) = c.to_record().unwrap();
    let round = (0..co.faces.len())
        .find(|&f| c.face_plane_normal(&co, f).unwrap().is_none())
        .unwrap();
    let cap = faces_facing(&c, &co, [0.0, 0.0, 1.0])[0];
    for face in [round, cap] {
        let run = c.face_run(&co, face, zone).unwrap();
        // the band's direction a, a unit p square to it, and how far d leans from a or from
        // square to a
        let (a, slope, along) = match run {
            FaceRun::Axis { axis, slope } => ([axis.x, axis.y, axis.z], slope, true),
            FaceRun::Plane { normal, slope, .. } => ([normal.x, normal.y, normal.z], slope, false),
            FaceRun::Other => panic!("{run:?}"),
        };
        assert!(slope > 0.0, "{run:?}");
        let p = unit3(cross(a, [1.0, 0.0, 0.0]));
        let (s, c2) = (slope, (1.0 - slope * slope).sqrt());
        let d: [f64; 3] = if along {
            [0, 1, 2].map(|i| a[i] * c2 + p[i] * s)
        } else {
            [0, 1, 2].map(|i| a[i] * s + p[i] * c2)
        };
        let e = c.face_straying(&co, face, d).unwrap().unwrap();
        assert!(e <= zone, "{run:?}: {e} > {zone}");
    }
}

/// #3384: a prism on a flat segment (an arc of sagitta 1.5e-4 or 5e-4 over a chord of 0.2 or 40,
/// its centre 33.3 or 4e5 below the chord's middle at the world origin) writes its record, its
/// two caps, its flat wall and its arc's wall, and reads back. On main its record was refused:
/// the arc's NURBS was "off its own frame and radii".
#[test]
fn a_prism_on_a_flat_segment_writes_its_record() {
    all_fixes();
    for (h, cy) in [
        (0.1_f64, -33.3_f64),
        (20.0, -(4e5_f64 * 4e5 - 400.0).sqrt()),
    ] {
        let r = det::hypot(h, cy);
        let start = det::atan2(-cy, h);
        let segment = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Arc {
                        center: Vec2::new(0.0, cy),
                        radius: r,
                        start,
                        sweep: det::atan2(-cy, -h) - start,
                    },
                    Seg2::Line {
                        a: Vec2::new(-h, 0.0),
                        b: Vec2::new(h, 0.0),
                    },
                ],
            },
            holes: vec![],
        };
        let body = extrude_planar_regions(&Plane::XY, &[segment], 0.0, 10.0)
            .unwrap_or_else(|e| panic!("h = {h}: {e:?}"));
        let (record, _) = body
            .to_record()
            .unwrap_or_else(|e| panic!("h = {h}: {e:?}"));
        assert_eq!(record.faces.len(), 4, "h = {h}: {:?}", record.faces);
        Body::from_record(&record, true).unwrap_or_else(|e| panic!("h = {h}: {e:?}"));
    }
}

#[test]
fn a_channel_is_filled_in_the_records_types_and_a_refusal_comes_back_with_its_fit() {
    // a 60 degree V, 6 deep with a gap of 1: the walls from the toes (±(0.5 + 6 tan 30), 0)
    let top = 0.5 + 6.0 * det::tan(PI / 6.0);
    let right = [Seg2::Line {
        a: v(top, 0.0),
        b: v(0.5, -6.0),
    }];
    let left = [Seg2::Line {
        a: v(-top, 0.0),
        b: v(-0.5, -6.0),
    }];
    let options = |face| FillOptions {
        face,
        second_face: None,
        depth: None,
        run_out: None,
    };
    let filled = fill_channel(&left, &right, None, &options(Contour::Flat))
        .unwrap()
        .unwrap();
    let want = 6.0 + 36.0 * det::tan(PI / 6.0);
    assert!((area(&filled.region) - want).abs() <= 1e-9 * want);
    assert!(filled.through && (filled.channel_depth - 6.0).abs() <= 1e-12);
    // a concave face past what it touches: refused, as a value, with a depth that builds
    let refusal = fill_channel(
        &left,
        &right,
        None,
        &options(Contour::Concave { depth: 3.0 }),
    )
    .unwrap()
    .unwrap_err();
    assert!(
        matches!(
            refusal.why,
            FillFailure::ConcaveFaceCrossesWall {
                side: FillSide::Face,
                ..
            }
        ),
        "{refusal:?}"
    );
    let fit = refusal.fit.unwrap();
    assert!(fill_channel(
        &left,
        &right,
        None,
        &options(Contour::Concave { depth: fit })
    )
    .unwrap()
    .is_ok());
    // input the kernel refuses stays an error
    assert!(matches!(
        fill_channel(&left, &[], None, &options(Contour::Flat)),
        Err(Error::Refused { .. })
    ));
}

/// Two rods of radius 5 touching, in the record's types: the walls cut back to the line y = 5
/// touching both (their tops), each a quarter circle down to where they touch, filled flat to
/// the 10 × 5 rectangle less two quarter discs; a face as deep as the root is refused as a value
/// with the depth that builds; two lines stay an input error.
#[test]
fn bridged_walls_come_back_in_the_record_types_and_fill() {
    let round = |x: f64| Seg2::Arc {
        center: v(x, 0.0),
        radius: 5.0,
        start: 0.0,
        sweep: TAU,
    };
    let up = v(0.0, 1.0);
    let b = bridge_walls(&round(-5.0), &round(5.0), up, 0.0)
        .unwrap()
        .unwrap();
    assert!(
        dist(b.toes[0], v(-5.0, 5.0)) < 1e-9 && dist(b.toes[1], v(5.0, 5.0)) < 1e-9,
        "{b:?}"
    );
    assert!(
        (b.depth - 5.0).abs() < 1e-9 && dist(b.normal, up) < 1e-12,
        "{b:?}"
    );
    let options = FillOptions {
        face: Contour::Flat,
        second_face: None,
        depth: None,
        run_out: None,
    };
    let filled = fill_channel(&b.left, &b.right, None, &options)
        .unwrap()
        .unwrap();
    let want = 50.0 - 2.0 * 25.0 * PI / 4.0;
    assert!(
        (area(&filled.region) - want).abs() <= 1e-6,
        "{}",
        area(&filled.region)
    );
    let refusal = bridge_walls(&round(-5.0), &round(5.0), up, 5.0)
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(refusal.why, FillFailure::FaceBelowRoot { .. }) && refusal.fit.is_some(),
        "{refusal:?}"
    );
    let line = |x: f64| Seg2::Line {
        a: v(x, 5.0),
        b: v(x, 0.0),
    };
    assert!(matches!(
        bridge_walls(&line(-1.0), &line(1.0), up, 0.0),
        Err(Error::Refused { .. })
    ));
}

/// An extruded rectangle on a sketch plane that is not axis-aligned reads its record back, also
/// as saved before #21509 (tangency-labs/solidcraft#13737: two side walls' planes were written
/// with `u·v` = -3.886e-16, 1.2 times past the reader's old squareness bound, and
/// `from_record` refused them).
#[test]
fn an_extruded_rectangle_on_a_tilted_plane_reads_its_record_back() {
    // x = (584.394, 0, 385.337) made unit, the slot of tangency-labs/solidcraft#12365
    let x = Vec3::new(0.8348477614519991, 0.0, 0.5504808944900683);
    let plane = Plane {
        origin: Vec3::new(3.302884, 0.0, -5.009087),
        x,
        y: Vec3::Y,
    };
    let p =
        [(159.2, -6.5), (168.2, -6.5), (168.2, 6.5), (159.2, 6.5)].map(|(a, b)| Vec2::new(a, b));
    let r = Region2 {
        outer: Loop2::polygon(&p),
        holes: vec![],
    };
    let body = extrude_planar_regions(&plane, &[r], 0.0, 12.0).unwrap();
    let (mut record, _) = body.to_record().unwrap();
    assert_eq!(
        (
            record.faces.len(),
            record.edges.len(),
            record.vertices.len()
        ),
        (6, 12, 8)
    );
    let (back, _) = Body::from_record(&record, false).unwrap();
    assert!(back.check(CheckLevel::All).unwrap().is_valid());
    // the record as written before #21509: every plane's v leaning on its u past the reader's
    // old bound (3e-16), as the -3.886e-16 measured there, by enough to stay past it rounded
    for face in &mut record.faces {
        if let solidcore_record::brep::Surface::Plane { u_axis, v_axis, .. } = &mut face.surface {
            for i in 0..3 {
                v_axis[i] -= 1e-15 * u_axis[i];
            }
        }
    }
    let (old, _) = Body::from_record(&record, false).unwrap();
    assert!(old.check(CheckLevel::All).unwrap().is_valid());
    let (v, w) = (body.volume(1e-9).unwrap(), old.volume(1e-9).unwrap());
    assert!((v - w).abs() <= 1e-9 * v, "volume {w} vs {v}");
}

/// brett19 on #22066 (review of 84964e53): an ops answer of undecided. Sixty 10 mm plates with
/// their tops spread round y, each tilted off square to y by 0.9 of what the zone allows: y
/// proves every one, the cross product of the two furthest from parallel does not, and past the
/// search's budget of constraints the answer is `Undecided`, not `NotStraight`.
#[test]
fn faces_past_the_search_s_budget_are_undecided_not_refused() {
    use solidcore_ops::measure::{straight_direction, Straight};
    all_fixes();
    let zone = solidcore_ops::sweep::zone_tolerance().unwrap();
    let alpha = 0.9 * zone / (2.0 * 10.0 * 2.0_f64.sqrt());
    let plates: Vec<_> = (0..60)
        .map(|k| {
            let (sin, cos) = det::sin_cos(TAU * f64::from(k) / 60.0);
            plate_facing([cos, alpha, sin], [-sin, 0.0, cos])
        })
        .collect();
    let faces: Vec<_> = plates.iter().map(|(b, o, f)| (b, o, *f)).collect();
    for &(body, order, face) in &faces {
        let e = body
            .face_straying(order, face, [0.0, 1.0, 0.0])
            .unwrap()
            .unwrap();
        assert!(e <= zone, "{e}");
    }
    let got = straight_direction(&faces).unwrap();
    assert_eq!(got, Straight::Undecided, "{got:?}");
}

/// A square does not cross itself; a bow tie (the square with two corners swapped) crosses
/// itself at its middle, and a loop moved past a neck (two sides lying along one line) touches
/// itself there. A loop with a free-form side is not decided.
#[test]
fn loop_crosses_itself_at_a_bow_tie_and_along_a_shared_line() {
    let sq = Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
    assert_eq!(loop_crosses_itself(&sq, 1e-7), Some(false));
    let bow = Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0), v(10.0, 10.0)]);
    assert_eq!(loop_crosses_itself(&bow, 1e-7), Some(true));
    let neck = Loop2::polygon(&[
        v(0.0, 0.0),
        v(4.0, 0.0),
        v(4.0, 6.0),
        v(10.0, 6.0),
        v(10.0, 10.0),
        v(4.0, 10.0),
        v(4.0, 4.0),
        v(0.0, 4.0),
    ]);
    assert_eq!(loop_crosses_itself(&neck, 1e-7), Some(true));
    assert_eq!(loop_crosses_itself(&sq, 0.0), None);
    let curvy = Loop2 {
        segs: vec![
            Seg2::Line {
                a: v(0.0, 0.0),
                b: v(10.0, 0.0),
            },
            Seg2::Cubic {
                p0: v(10.0, 0.0),
                p1: v(12.0, 5.0),
                p2: v(5.0, 12.0),
                p3: v(0.0, 10.0),
            },
            Seg2::Line {
                a: v(0.0, 10.0),
                b: v(0.0, 0.0),
            },
        ],
    };
    assert_eq!(loop_crosses_itself(&curvy, 1e-7), None);
}

/// #3383: the wall of a circular segment's arc is a cylinder in the record, however short the
/// arc. Recognition fits the circle of the wall's first row through three of its points, and on
/// a short arc that circle's centre is off the axis by the points' rounding over the square of
/// the arc; the sweep's ends were read about it, so the label's proof found the cylinder off its
/// own form (by 30 times the rounding on a 0.1 degree arc of radius 1000) and the wall went as a
/// rational spline. Its ends are now read off the form's end meridians about the cylinder's own
/// axis. The 90 degree arc was a cylinder before as well.
#[test]
fn a_short_arcs_wall_is_a_cylinder_in_the_record() {
    use solidcore_record::brep::Surface as RS;
    all_fixes();
    for (radius, deg) in [
        (10.0_f64, 90.0_f64),
        (10.0, 2.0),
        (10.0, 1.0),
        (1000.0, 5.0),
        (1000.0, 2.0),
        (1000.0, 1.0),
        (1000.0, 0.1),
        (1e4, 1.0),
        (1e5, 0.01),
    ] {
        let half = deg.to_radians() / 2.0;
        let start = FRAC_PI_2 - half;
        let at = |t: f64| v(radius * det::cos(t), radius * det::sin(t));
        let segment = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Arc {
                        center: v(0.0, 0.0),
                        radius,
                        start,
                        sweep: 2.0 * half,
                    },
                    Seg2::Line {
                        a: at(start + 2.0 * half),
                        b: at(start),
                    },
                ],
            },
            holes: vec![],
        };
        let body = extrude_planar_regions(&Plane::XY, &[segment], 0.0, 10.0)
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
        let (record, _) = body
            .to_record()
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
        let radii: Vec<f64> = record
            .faces
            .iter()
            .filter_map(|f| match f.surface {
                RS::Cylinder { radius, .. } => Some(radius),
                RS::Plane { .. } => None,
                ref other => panic!("r = {radius}, {deg} deg: a face {other:?}"),
            })
            .collect();
        assert_eq!(radii, [radius], "r = {radius}, {deg} deg");
        Body::from_record(&record, true)
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
    }
}

/// #3381: on a plane off the coordinate axes the recogniser fits a short arc's wall to no cone
/// at all (its circles through three points of each row miss its tolerances), and the wall went
/// to the record as a rational spline. A cylinder support has its axis, so the wall's
/// parametrisation is read off the form about it: each arc here is a cylinder of its radius.
/// (Some arcs on this plane still are not: their form's far row is off the cylinder by more than
/// the proof's rounding at its middle point, which #3381 keeps open.)
#[test]
fn a_short_arcs_wall_off_the_coordinate_planes_is_a_cylinder_in_the_record() {
    use solidcore_record::brep::Surface as RS;
    all_fixes();
    // the plane through the origin with normal (1, 2, 2) / 3, x = (2, -1, 0) / sqrt 5
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(0.894_427_190_999_916, -0.447_213_595_499_958, 0.0),
        y: Vec3::new(
            0.298_142_396_999_971_97,
            0.596_284_793_999_943_9,
            -0.745_355_992_499_929_9,
        ),
    };
    for (radius, deg, depth) in [
        (100.0_f64, 0.1_f64, -3.0_f64),
        (1000.0, 0.03, 10.0),
        (1e4, 0.3, -3.0),
        (1e5, 1.0, 10.0),
        (1e5, 0.01, -3.0),
        (10.0, 2.0, 10.0),
    ] {
        let half = deg.to_radians() / 2.0;
        let start = FRAC_PI_2 - half;
        let at = |t: f64| v(radius * det::cos(t), radius * det::sin(t));
        let segment = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Arc {
                        center: v(0.0, 0.0),
                        radius,
                        start,
                        sweep: 2.0 * half,
                    },
                    Seg2::Line {
                        a: at(start + 2.0 * half),
                        b: at(start),
                    },
                ],
            },
            holes: vec![],
        };
        let (lo, hi) = if depth > 0.0 {
            (0.0, depth)
        } else {
            (depth, 0.0)
        };
        let body = extrude_planar_regions(&plane, &[segment], lo, hi)
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
        let (record, _) = body
            .to_record()
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
        let radii: Vec<f64> = record
            .faces
            .iter()
            .filter_map(|f| match f.surface {
                RS::Cylinder { radius, .. } => Some(radius),
                RS::Plane { .. } => None,
                ref other => panic!("r = {radius}, {deg} deg: a face {other:?}"),
            })
            .collect();
        assert_eq!(radii, [radius], "r = {radius}, {deg} deg");
        Body::from_record(&record, true)
            .unwrap_or_else(|e| panic!("r = {radius}, {deg} deg: {e:?}"));
    }
}

#[test]
fn planar_boolean_history_names_the_original_clipped_boundary() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::{BoundaryLoop, InputBoundary};
    all_fixes();
    let a = rectangle(v(0., 0.), v(10., 10.));
    let b = rectangle(v(5., -5.), v(15., 5.));
    let result =
        planar_regions_boolean_with_history(&[a], &[b], BooleanOp::Intersect, 1e-7).unwrap();
    assert_eq!(result.len(), 1);
    let r = &result[0];
    assert!((area(&r.region) - 25.).abs() < 1e-9);
    assert_eq!(r.region.outer.segs.len(), 4);
    assert_eq!(r.outer.len(), 4);
    let origin = |operand, segment| {
        Some(vec![InputBoundary {
            operand,
            region: 0,
            loop_kind: BoundaryLoop::Outer,
            segment,
            whole: false,
        }])
    };
    // Canonical (5,0)->(10,0)->(10,5)->(5,5): A bottom/right, B top/left.
    assert_eq!(
        r.outer,
        vec![origin(0, 0), origin(0, 1), origin(1, 2), origin(1, 3)]
    );
    assert!(r.holes.is_empty());
}

#[test]
fn coincident_planar_boundaries_keep_both_operands_sources() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::{BoundaryLoop, InputBoundary};
    all_fixes();
    let r = rectangle(v(0., 0.), v(10., 10.));
    let result = planar_regions_boolean_with_history(
        std::slice::from_ref(&r),
        std::slice::from_ref(&r),
        BooleanOp::Union,
        1e-7,
    )
    .unwrap();
    assert_eq!(result.len(), 1);
    assert!((area(&result[0].region) - 100.).abs() < 1e-9);
    assert_eq!(result[0].outer.len(), 4);
    for (segment, sources) in result[0].outer.iter().enumerate() {
        let origin = |operand| InputBoundary {
            operand,
            region: 0,
            loop_kind: BoundaryLoop::Outer,
            segment,
            whole: true,
        };
        assert_eq!(sources, &Some(vec![origin(0), origin(1)]));
    }
}

#[test]
fn planar_boundary_history_follows_reversal_holes_and_canonical_order() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::BoundaryLoop;
    all_fixes();
    let outer = rectangle(v(0., 0.), v(10., 10.)).outer;
    let hole = rectangle(v(2., 2.), v(4., 4.)).outer;
    let reversed_loop = |lp: &Loop2| Loop2 {
        segs: lp.segs.iter().rev().map(reversed).collect(),
    };
    // Deliberately backwards; metadata refers to these original slots.
    let a = Region2 {
        outer: reversed_loop(&outer),
        holes: vec![hole],
    };
    let containing = rectangle(v(-1., -1.), v(11., 11.));
    let result = planar_regions_boolean_with_history(
        std::slice::from_ref(&a),
        &[containing],
        BooleanOp::Intersect,
        1e-7,
    )
    .unwrap();
    assert_eq!(result.len(), 1);
    let r = &result[0];
    assert!((area(&r.region) - 96.).abs() < 1e-9);
    assert_eq!(r.holes.len(), 1);
    for (segments, history, loop_kind) in [
        (&r.region.outer.segs, &r.outer, BoundaryLoop::Outer),
        (&r.region.holes[0].segs, &r.holes[0], BoundaryLoop::Hole(0)),
    ] {
        assert_eq!(segments.len(), history.len());
        for (segment, source) in segments.iter().zip(history) {
            let source = source.as_ref().unwrap();
            assert_eq!(source.len(), 1);
            let origin = source[0];
            assert_eq!(origin.operand, 0);
            assert_eq!(origin.region, 0);
            assert_eq!(origin.loop_kind, loop_kind);
            let original = match loop_kind {
                BoundaryLoop::Outer => &a.outer.segs[origin.segment],
                BoundaryLoop::Hole(h) => &a.holes[h].segs[origin.segment],
            };
            assert!(same_seg(segment, original) || same_seg(segment, &reversed(original)));
        }
    }
}

#[test]
fn empty_planar_operand_history_keeps_exact_input_slots_and_geometry() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::{BoundaryLoop, InputBoundary};
    let a = rectangle(v(0., 0.), v(10., 10.));
    let result =
        planar_regions_boolean_with_history(&[], std::slice::from_ref(&a), BooleanOp::Union, 1e-7)
            .unwrap();
    assert_eq!(result[0].region, a);
    for (segment, sources) in result[0].outer.iter().enumerate() {
        assert_eq!(
            sources,
            &Some(vec![InputBoundary {
                operand: 1,
                region: 0,
                loop_kind: BoundaryLoop::Outer,
                segment,
                whole: true,
            }])
        );
    }
    assert!(
        planar_regions_boolean_with_history(&[], &[a], BooleanOp::Intersect, 1e-7)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn clipped_merged_planar_boundaries_never_keep_removed_contributors() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::{BoundaryLoop, InputBoundary};
    all_fixes();
    // The first operand joins two adjacent rectangles. Its bottom and top can
    // merge across x=5 before a later intersection keeps only x=0..2.
    let a = [
        rectangle(v(0., 0.), v(5., 10.)),
        rectangle(v(5., 0.), v(10., 10.)),
    ];
    let b = [rectangle(v(-1., -1.), v(2., 11.))];
    let result = planar_regions_boolean_with_history(&a, &b, BooleanOp::Intersect, 1e-7).unwrap();
    let plain = planar_regions_boolean(&a, &b, BooleanOp::Intersect, 1e-7).unwrap();
    assert_eq!(
        result.iter().map(|r| r.region.clone()).collect::<Vec<_>>(),
        plain
    );
    assert_eq!(result.len(), 1);
    let r = &result[0];
    assert!((area(&r.region) - 20.).abs() < 1e-9);
    assert_eq!(r.outer.len(), 4);
    let origin = |operand, segment| InputBoundary {
        operand,
        region: 0,
        loop_kind: BoundaryLoop::Outer,
        segment,
        whole: operand == 0 && segment == 3,
    };
    let expected = [origin(0, 0), origin(1, 1), origin(0, 2), origin(0, 3)];
    // If an extent-changing event cannot certify the surviving part, None is
    // correct. Some must never retain the removed right rectangle's boundary.
    for (source, expected) in r.outer.iter().zip(expected) {
        if let Some(source) = source {
            assert_eq!(source, &[expected]);
        }
    }
    assert_eq!(r.outer[1], Some(vec![origin(1, 1)]));
    assert_eq!(r.outer[3], Some(vec![origin(0, 3)]));
}

#[test]
fn circular_readback_pieces_never_claim_the_other_authored_half() {
    use solidcore_ops::prism::planar_regions_boolean_with_history;
    use solidcore_record::{BoundaryLoop, InputBoundary};
    all_fixes();
    // Cleanup can join co-circular halves into one edge; planar readback emits
    // separate semicircles again. Each half has one actual authored contributor.
    let circle = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 5.,
                    start: 0.,
                    sweep: PI,
                },
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 5.,
                    start: PI,
                    sweep: PI,
                },
            ],
        },
        holes: Vec::new(),
    };
    let containing = rectangle(v(-10., -10.), v(10., 10.));
    let a = [circle];
    let b = [containing];
    let result = planar_regions_boolean_with_history(&a, &b, BooleanOp::Intersect, 1e-7).unwrap();
    let plain = planar_regions_boolean(&a, &b, BooleanOp::Intersect, 1e-7).unwrap();
    assert_eq!(
        result.iter().map(|r| r.region.clone()).collect::<Vec<_>>(),
        plain
    );
    assert_eq!(result.len(), 1);
    let r = &result[0];
    assert!((area(&r.region) - 25. * PI).abs() < 1e-7);
    assert_eq!(r.outer.len(), r.region.outer.segs.len());
    for (piece, source) in r.region.outer.segs.iter().zip(&r.outer) {
        let Seg2::Arc { start, sweep, .. } = piece else {
            panic!("a circle read as {piece:?}")
        };
        if let Some(source) = source {
            let y = (*start + *sweep * 0.5).sin();
            assert!(y.abs() > 1e-9);
            let segment = usize::from(y < 0.);
            // Keep the original exact input-identity oracle. The new coverage
            // field is graded separately by construction/partition tests.
            assert!(matches!(source.as_slice(), [InputBoundary {
                operand: 0, region: 0, loop_kind: BoundaryLoop::Outer, segment: original, ..
            }] if *original == segment));
        }
    }
}

/// A plate of 16 slots, each 6 by 4, in a 4 by 4 grid, `width` wide and 60 high.
#[cfg(feature = "profile")]
fn slotted_plate(width: f64) -> Region2 {
    let slot = |x: f64, y: f64| {
        Loop2::polygon(&[v(x, y), v(x, y + 4.0), v(x + 6.0, y + 4.0), v(x + 6.0, y)])
    };
    Region2 {
        outer: Loop2::polygon(&[v(0.0, 0.0), v(width, 0.0), v(width, 60.0), v(0.0, 60.0)]),
        holes: (0..4)
            .flat_map(|i| {
                (0..4).map(move |j| slot(10.0 + 20.0 * f64::from(i), 10.0 + 12.0 * f64::from(j)))
            })
            .collect(),
    }
}

/// How many times the kernel ran a scope named `name` in `calls`.
#[cfg(feature = "profile")]
fn scope_runs(calls: &[session::CallProfile], name: &str) -> u64 {
    calls
        .iter()
        .flat_map(|c| &c.profile.scopes)
        .filter(|s| s.name == name)
        .map(|s| s.calls)
        .sum()
}

/// Two slotted plates, one a millimetre wider, meet in the narrower plate with all its slots
/// (the area is the plate's less the slots'). Each plate's slots lie apart from each other and
/// from its outline, so each plate is made as one face with its slots as holes: the planar
/// boolean runs one 2D boolean, of the two plates. Uniting each plate's slots and cutting them
/// out took a 2D boolean a slot, 16 a plate, and the call 33 (a pattern of slots in sheet
/// metal, tangency-labs/solidcraft: hundreds of slots, each read back with booleans as large).
#[cfg(feature = "profile")]
#[test]
fn a_plates_slots_apart_are_one_face_not_a_boolean_each() {
    all_fixes();
    let (narrow, wide) = (slotted_plate(100.0), slotted_plate(101.0));
    let (out, calls) = session::profiled(|| {
        planar_regions_boolean(
            std::slice::from_ref(&narrow),
            std::slice::from_ref(&wide),
            BooleanOp::Intersect,
            1e-7,
        )
        .unwrap()
    });
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].holes.len(), 16);
    assert!((area(&out[0]) - (100.0 * 60.0 - 16.0 * 24.0)).abs() < 1e-6);
    assert_eq!(scope_runs(&calls, "primitive::boolean_2d"), 1);
}

/// The slots of a plate as regions of their own, apart, are made at once (their union, as
/// the panel's holes are read): one 2D boolean against the plate's outline, where uniting
/// them took one a slot.
#[cfg(feature = "profile")]
#[test]
fn regions_apart_are_made_at_once_not_united_one_by_one() {
    all_fixes();
    let plate = slotted_plate(100.0);
    let slots: Vec<Region2> = plate
        .holes
        .iter()
        .map(|h| Region2 {
            outer: h.clone(),
            holes: vec![],
        })
        .collect();
    let outline = Region2 {
        outer: plate.outer.clone(),
        holes: vec![],
    };
    let (out, calls) = session::profiled(|| {
        planar_regions_boolean(
            &slots,
            std::slice::from_ref(&outline),
            BooleanOp::Intersect,
            1e-7,
        )
        .unwrap()
    });
    assert_eq!(out.len(), 16, "{out:?}");
    assert!((out.iter().map(area).sum::<f64>() - 16.0 * 24.0).abs() < 1e-6);
    assert_eq!(scope_runs(&calls, "primitive::boolean_2d"), 1);
}

/// A square with a round hole: a point in the material is inside, one in the hole or past the
/// square outside, one on the square's side or on the hole's rim on the boundary, whichever loop
/// it lies on; a point that is no number is refused.
#[test]
fn region_place_tells_material_hole_outside_and_boundary() {
    let r = Region2 {
        outer: Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]),
        holes: vec![Loop2::circle(v(5.0, 5.0), 2.0)],
    };
    assert_eq!(region_place(&r, v(1.0, 1.0)).unwrap(), RegionPlace::Inside);
    assert_eq!(region_place(&r, v(5.0, 5.0)).unwrap(), RegionPlace::Outside);
    assert_eq!(
        region_place(&r, v(11.0, 5.0)).unwrap(),
        RegionPlace::Outside
    );
    assert_eq!(
        region_place(&r, v(10.0, 5.0)).unwrap(),
        RegionPlace::Boundary
    );
    assert_eq!(
        region_place(&r, v(0.0, 0.0)).unwrap(),
        RegionPlace::Boundary
    );
    assert_eq!(
        region_place(&r, v(7.0, 5.0)).unwrap(),
        RegionPlace::Boundary
    );
    assert!(matches!(
        region_place(&r, v(f64::NAN, 1.0)),
        Err(Error::Argument)
    ));
}

/// #24937: a plane holding a face of the body sections it in that face. The box (0,0,0) to
/// (20,10,5) has one face in each of z = 5, z = 0 and x = 0; the closed set of the box's points
/// on such a plane is the face itself, so the section is one region of 20 x 10 = 200 (top and
/// bottom) and 10 x 5 = 50 (the end), not a refusal as an open section. A plane just outside
/// (z = 5.5) holds no point of the box: no region.
#[test]
fn a_plane_holding_a_face_of_the_body_sections_it_in_that_face() {
    all_fixes();
    let body = make_box([0.0, 0.0, 0.0], [20.0, 10.0, 5.0]).unwrap();
    let at = |z: f64| Plane {
        origin: Vec3::new(0.0, 0.0, z),
        ..Plane::XY
    };
    for (plane, expected) in [(at(5.0), 200.0), (at(0.0), 200.0), (Plane::YZ, 50.0)] {
        let cut = plane_section_regions(&body, &plane, 1e-6).unwrap();
        assert_eq!(cut.len(), 1, "{expected}");
        assert!((cut.iter().map(area).sum::<f64>() - expected).abs() < 1e-9);
    }
    assert!(plane_section_regions(&body, &at(5.5), 1e-6)
        .unwrap()
        .is_empty());
}

/// The plane at height `z` across Z.
fn level(z: f64) -> Plane {
    Plane {
        origin: Vec3::new(0.0, 0.0, z),
        ..Plane::XY
    }
}

/// #43825: `tolerance` says how far apart the section's curves may end and still be joined; it
/// doesn't decide which side of a curve is material. A block's top whose sides are short beside it
/// is still 3 x 2 = 6, a boss's foot on a plate still leaves 24 x 16 = 384, and a ball of radius 5
/// cut `tolerance` below its top still has a circle of 5^2 - 4.999^2 = 0.009999 squared radius.
#[test]
fn a_section_keeps_its_area_at_a_coarse_tolerance_and_on_a_very_thin_strip() {
    all_fixes();
    let bossed = solidcore_ops::boolean::boolean(
        make_box([0.0; 3], [24.0, 16.0, 6.0]).unwrap(),
        make_cylinder([9.0, 7.0, 2.0], 3.0, 9.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let cases = [
        (
            "a block's top",
            make_box([0.0; 3], [3.0, 2.0, 1.0]).unwrap(),
            1.0,
            0.1,
            6.0,
        ),
        ("a boss's foot", bossed, 6.0, 0.1, 384.0),
        // each side of its top is nearer to another, or shorter, than 16 micrometers
        (
            "a very thin strip's top",
            make_box([0.0; 3], [0.01, 2.0, 1.0]).unwrap(),
            1.0,
            1e-6,
            0.02,
        ),
        (
            "a ball near its top",
            make_sphere([0.0; 3], 5.0).unwrap(),
            4.999,
            1e-3,
            PI * 0.009_999,
        ),
    ];
    for (name, body, z, tolerance, expected) in cases {
        let cut = plane_section_regions(&body, &level(z), tolerance)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let found = cut.iter().map(area).sum::<f64>();
        assert!(
            (found - expected).abs() < 1e-6 * expected,
            "{name}: {found}"
        );
    }
}

/// #44111: a face too narrow for a look beside its edges still tells by how the body turns at them
/// where the material ends. A strip 3e-5 wide has 12.6 x 3e-5 = 0.000378 of top; a slot and a
/// pocket that narrow leave 14 x 9 = 126 less their mouth at the top, and all of it at their floor.
#[test]
fn a_plane_on_a_face_of_almost_no_width_sections_the_body_there() {
    all_fixes();
    let narrow = 3e-5;
    let cut = |at: [f64; 3], size: [f64; 3]| {
        solidcore_ops::boolean::boolean(
            make_box([0.0; 3], [14.0, 9.0, 6.0]).unwrap(),
            make_box(at, size).unwrap(),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap()
    };
    let strip = make_box([0.0; 3], [12.6, narrow, 7.0]).unwrap();
    let slot = cut([-1.0, 4.0, 4.0], [16.0, narrow, 3.0]);
    let pocket = cut([5.0, 4.0, 4.0], [3.5, narrow, 3.0]);
    let cases = [
        ("a strip's top", &strip, 7.0, 12.6 * narrow),
        ("a strip's bottom", &strip, 0.0, 12.6 * narrow),
        ("a slot's mouth", &slot, 6.0, 126.0 - 14.0 * narrow),
        ("a slot's floor", &slot, 4.0, 126.0),
        ("a pocket's mouth", &pocket, 6.0, 126.0 - 3.5 * narrow),
        ("a pocket's floor", &pocket, 4.0, 126.0),
    ];
    for (name, body, z, expected) in cases {
        let regions = plane_section_regions(body, &level(z), 1e-6)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let found = regions.iter().map(area).sum::<f64>();
        assert!(
            (found - expected).abs() < 1e-7 * expected,
            "{name}: {found}, not {expected}"
        );
    }
}

/// #44111: only curves near each other are compared, and each hole of a plate still counts once:
/// at its top, at its bottom and half way down, a plate 91 x 91 with 12 x 12 round holes of radius
/// 2 has 91^2 - 144 x 4 pi, in one region with 144 holes.
#[test]
fn a_plane_on_the_top_of_a_plate_leaves_out_each_of_its_many_holes() {
    all_fixes();
    let mut plate = rectangle(v(0.0, 0.0), v(91.0, 91.0));
    plate.holes = (0..144)
        .map(|i| {
            let (column, row) = (f64::from(i % 12 + 1), f64::from(i / 12 + 1));
            Loop2 {
                segs: vec![Seg2::Arc {
                    center: v(7.0 * column, 7.0 * row),
                    radius: 2.0,
                    start: 0.0,
                    sweep: -TAU,
                }],
            }
        })
        .collect();
    let body = extrude_planar_regions(&Plane::XY, &[plate], 0.0, 5.0).unwrap();
    let expected = 91.0 * 91.0 - 144.0 * 4.0 * PI;
    for z in [0.0, 2.5, 5.0] {
        let regions =
            plane_section_regions(&body, &level(z), 1e-6).unwrap_or_else(|e| panic!("{z}: {e:?}"));
        assert_eq!(regions.len(), 1, "{z}");
        assert_eq!(regions[0].holes.len(), 144, "{z}");
        let found = area(&regions[0]);
        assert!((found - expected).abs() < 1e-6, "{z}: {found}");
    }
}

/// #43825: a plane that holds one face of a body crosses the material beside that face too, so
/// the section is all of the body's points on the plane. A plate 24 x 16 x 6 with one more shape
/// joined to it or cut from it, sectioned at the height of the step: the plate's rectangle,
/// 24 x 16 = 384, and what hangs over its edge.
#[test]
fn a_plane_holding_a_step_of_the_body_sections_the_material_beside_it_too() {
    all_fixes();
    let plate = || make_box([0.0; 3], [24.0, 16.0, 6.0]).unwrap();
    let peg = |z: f64, h: f64| make_cylinder([9.0, 7.0, z], 3.0, h).unwrap();
    let block = |at: [f64; 3], size: [f64; 3]| make_box(at, size).unwrap();
    let cases = [
        ("a round boss", peg(2.0, 9.0), BooleanOp::Union, 6.0, 384.0),
        (
            "a round pocket",
            peg(4.0, 5.0),
            BooleanOp::Subtract,
            4.0,
            384.0,
        ),
        (
            "a box boss",
            block([4.0, 4.0, 3.0], [6.0, 5.0, 7.0]),
            BooleanOp::Union,
            6.0,
            384.0,
        ),
        (
            "a box flush with a side of the plate",
            block([8.0, 0.0, 3.0], [5.0, 7.0, 8.0]),
            BooleanOp::Union,
            6.0,
            384.0,
        ),
        // 4 x 5 of it past the plate's end
        (
            "a box through the plate's end",
            block([20.0, 4.0, 3.0], [8.0, 5.0, 7.0]),
            BooleanOp::Union,
            6.0,
            404.0,
        ),
        // the plane holds the plate's top and the underside of the overhang
        (
            "a box standing over the plate's end",
            block([20.0, 4.0, 6.0], [8.0, 5.0, 4.0]),
            BooleanOp::Union,
            6.0,
            404.0,
        ),
    ];
    for (name, tool, op, z, expected) in cases {
        let body = solidcore_ops::boolean::boolean(plate(), tool, op)
            .unwrap()
            .unwrap();
        let cut = plane_section_regions(&body, &level(z), 1e-6)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let found = cut.iter().map(area).sum::<f64>();
        assert!((found - expected).abs() < 1e-6, "{name}: {found}");
    }
}

/// #43825: the same with a plate bounded by an ellipse of semi-axes 9 and 5 (area 45 pi), whose
/// edge is no line or arc.
#[test]
fn a_plane_holding_a_step_of_an_elliptic_plate_sections_all_of_it() {
    all_fixes();
    let outline = Region2 {
        outer: ellipse(Vec2::ZERO, 9.0, 5.0),
        holes: vec![],
    };
    let plate = extrude_planar_regions(&Plane::XY, &[outline], 0.0, 4.0).unwrap();
    let boss = make_cylinder([2.0, 0.5, 1.0], 2.5, 6.0).unwrap();
    let body = solidcore_ops::boolean::boolean(plate, boss, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let cut = plane_section_regions(&body, &level(4.0), 1e-6).unwrap();
    let found = cut.iter().map(area).sum::<f64>();
    assert!((found - 45.0 * PI).abs() < 1e-6, "{found}");
}

/// #43825: a plane that only touches a body, at a point or along a line, holds none of its area;
/// where it touches the bottom of a groove, the material is on both sides and the groove takes
/// nothing away (a block 28 x 28 is 784).
#[test]
fn a_plane_touching_a_body_adds_and_takes_no_area() {
    all_fixes();
    let side = Plane {
        origin: Vec3::new(4.0, 0.0, 0.0),
        ..Plane::YZ
    };
    let roof = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(0.0, 0.0),
                    b: v(10.0, 0.0),
                },
                Seg2::Line {
                    a: v(10.0, 0.0),
                    b: v(5.0, 4.0),
                },
                Seg2::Line {
                    a: v(5.0, 4.0),
                    b: v(0.0, 0.0),
                },
            ],
        },
        holes: vec![],
    };
    let across = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Z,
    };
    let bodies = [
        ("a ball", make_sphere([0.0; 3], 3.0).unwrap(), level(3.0)),
        (
            "a ring",
            make_torus([0.0; 3], 8.0, 2.0).unwrap(),
            level(2.0),
        ),
        (
            "a cylinder's side",
            make_cylinder([0.0; 3], 4.0, 9.0).unwrap(),
            side,
        ),
        (
            "a roof's ridge",
            extrude_planar_regions(&across, &[roof], 0.0, 7.0).unwrap(),
            level(4.0),
        ),
    ];
    for (name, body, plane) in bodies {
        let cut =
            plane_section_regions(&body, &plane, 1e-6).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(cut.is_empty(), "{name}: {cut:?}");
    }
    let block = make_box([-14.0, -14.0, -6.0], [28.0, 28.0, 6.0]).unwrap();
    let ring = make_torus([0.0; 3], 8.0, 2.0).unwrap();
    let grooved = solidcore_ops::boolean::boolean(block, ring, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let cut = plane_section_regions(&grooved, &level(-2.0), 1e-6).unwrap();
    let found = cut.iter().map(area).sum::<f64>();
    assert!((found - 784.0).abs() < 1e-6, "{found}");
}

/// The plane through the Z axis that holds the direction `turn` degrees round from +X.
fn through_z(turn: f64) -> Plane {
    let (sin, cos) = turn.to_radians().sin_cos();
    Plane {
        origin: Vec3::ZERO,
        x: Vec3::new(cos, sin, 0.0),
        y: Vec3::Z,
    }
}

/// #41999: a cone or a cylinder about Z of radii r and s, h tall, cut through its axis is a
/// trapezium of area (r + s) h whichever way the plane is turned. In one direction the plane holds
/// the seam, and with it the only corner of each end disc: the disc crosses the plane all the
/// same, so it is neither its own section nor one of the faces on the plane.
#[test]
fn a_cone_cut_through_its_axis_is_measured_whichever_way_the_plane_is_turned() {
    all_fixes();
    for (r, s, h) in [
        (10.0, 4.0, 20.0),
        (10.0, 0.0, 20.0),
        (4.0, 14.0, 20.0),
        (0.01, 0.004, 0.02),
        (1000.0, 400.0, 2000.0),
        (10.0, 10.0, 20.0),
    ] {
        let body = if r == s {
            make_cylinder([0.0; 3], r, h).unwrap()
        } else {
            make_cone([0.0; 3], r, s, h).unwrap()
        };
        let order = body.own_order();
        let expected = (r + s) * h;
        for step in 0..24 {
            let turn = 15.0 * f64::from(step);
            let plane = through_z(turn);
            let cut = section_measure(&body, &plane, 1e-6)
                .unwrap_or_else(|e| panic!("{r} {s} {h} at {turn}: {e:?}"));
            assert_eq!((cut.len(), cut[0].holes), (1, 0), "{r} {s} {h} at {turn}");
            let area = cut[0].area;
            assert!(
                (area - expected).abs() < 1e-9 * expected.max(1.0),
                "{r} {s} {h} at {turn}: {area}"
            );
            assert!(planar_faces_on(&body, &order, &plane, 1e-6)
                .unwrap()
                .is_empty());
        }
    }
}

/// Half a cylinder, y >= 0 of radius 10 about Z, 20 tall. Its end faces are half discs whose two
/// corners lie on y = 0, and they stand square to that plane: the section there is the flat side
/// alone, 20 x 20 = 400, and it is the one face on the plane.
#[test]
fn a_half_cylinder_is_cut_along_its_flat_side_in_that_side() {
    all_fixes();
    let rod = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    let half = make_box([-20.0, 0.0, -5.0], [40.0, 20.0, 30.0]).unwrap();
    let body = solidcore_ops::boolean::boolean(rod, half, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let plane = through_z(0.0);
    let cut = section_measure(&body, &plane, 1e-6).unwrap();
    assert_eq!((cut.len(), cut[0].holes), (1, 0));
    assert!((cut[0].area - 400.0).abs() < 1e-9, "{cut:?}");
    let order = body.own_order();
    let on = planar_faces_on(&body, &order, &plane, 1e-6).unwrap();
    assert_eq!(on.len(), 1);
    assert!((on[0].regions.iter().map(area).sum::<f64>() - 400.0).abs() < 1e-9);
}

/// #34014: the section of a 60 x 40 x 25 block with a radius 8 hole along Z at (20, 15), by
/// z = 10, is 2400 - 64π in area and 200 + 16π round, with one hole; its centroid is the block's
/// less the hole's moment, ((2400·30 - 64π·20) / A, (2400·20 - 64π·15) / A, 10).
#[test]
fn a_section_of_a_drilled_block_is_measured_exactly() {
    all_fixes();
    let block = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
    let drill = make_cylinder([20.0, 15.0, -5.0], 8.0, 40.0).unwrap();
    let body = solidcore_ops::boolean::boolean(block, drill, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let at = |z: f64| Plane {
        origin: Vec3::new(0.0, 0.0, z),
        ..Plane::XY
    };
    let cut = section_measure(&body, &at(10.0), 1e-6).unwrap();
    assert_eq!((cut.len(), cut[0].holes), (1, 1));
    let hole = 64.0 * PI;
    let area = 2400.0 - hole;
    assert!((cut[0].area - area).abs() < 1e-9 && cut[0].area_bound < 1e-9);
    assert!((cut[0].perimeter - (200.0 + 16.0 * PI)).abs() < 1e-9 && cut[0].perimeter_bound < 1e-9);
    let c = cut[0].centroid;
    let (x, y) = (
        (2400.0 * 30.0 - hole * 20.0) / area,
        (2400.0 * 20.0 - hole * 15.0) / area,
    );
    assert!(cut[0].centroid_bound < 1e-6);
    assert!((c.x - x).hypot(c.y - y) <= cut[0].centroid_bound + 1e-12);
    assert_eq!(c.z, 10.0);
    assert!(section_measure(&body, &at(30.0), 1e-6).unwrap().is_empty());
    assert!(matches!(
        section_measure(&body, &at(10.0), 0.0),
        Err(Error::Argument)
    ));
}

/// #6620: the section of a 60 x 40 x 25 block with a radius 8 hole along Z at (30, 20) by y = 20,
/// through the hole's axis, is two regions of 22 x 25 = 550. Kept to x <= 10 it is one of 10 x 25 =
/// 250, to z <= 12 as well 10 x 12 = 120; kept to z <= 12 alone two of 22 x 12 = 264. A half-space
/// whose plane is the section's keeps it whole, one that hides the plane, y <= 15, nothing.
#[test]
fn a_section_is_kept_to_half_spaces() {
    /// A point of its plane and the plane's normal.
    type HalfSpace = (Vec3, Vec3);
    all_fixes();
    let block = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
    let drill = make_cylinder([30.0, 20.0, -5.0], 8.0, 40.0).unwrap();
    let body = solidcore_ops::boolean::boolean(block, drill, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let plane = Plane {
        origin: Vec3::new(0.0, 20.0, 0.0),
        x: Vec3::X,
        y: Vec3::Z,
    };
    let x10 = (Vec3::new(10.0, 0.0, 0.0), Vec3::X);
    let z12 = (Vec3::new(0.0, 0.0, 12.0), Vec3::Z);
    let y = |y: f64| (Vec3::new(0.0, y, 0.0), Vec3::Y);
    let cases: [(&[HalfSpace], &[f64]); 6] = [
        (&[], &[550.0, 550.0]),
        (&[y(20.0)], &[550.0, 550.0]),
        (&[y(15.0)], &[]),
        (&[x10], &[250.0]),
        (&[x10, z12], &[120.0]),
        (&[z12], &[264.0, 264.0]),
    ];
    for (half_spaces, areas) in cases {
        let cut = plane_section_regions_within(&body, &plane, half_spaces, 1e-6).unwrap();
        assert_eq!(cut.len(), areas.len(), "{half_spaces:?}");
        for (region, expected) in cut.iter().zip(areas) {
            assert!((area(region) - expected).abs() < 1e-9, "{half_spaces:?}");
        }
    }
    assert!(matches!(
        plane_section_regions_within(&body, &plane, &[(Vec3::X, Vec3::ZERO)], 1e-6),
        Err(Error::Argument)
    ));
}

/// The cylinder of radius 5 about Z cut by the plane through (0, 0, 20) at 45 degrees is the
/// ellipse of semi-axes 5√2 and 5: area 25√2 π, perimeter 4 · 5√2 · E(1/2) with the complete
/// elliptic integral E(m = 1/2) = 1.350643881047675 (Abramowitz & Stegun, table 17.1), centroid
/// on the axis.
#[test]
fn a_slanted_section_of_a_cylinder_is_measured_as_its_ellipse() {
    all_fixes();
    let body = make_cylinder([0.0; 3], 5.0, 40.0).unwrap();
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 20.0),
        x: Vec3::new(FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let cut = section_measure(&body, &plane, 1e-6).unwrap();
    assert_eq!((cut.len(), cut[0].holes), (1, 0));
    let root2 = 2.0_f64.sqrt();
    assert!((cut[0].area - 25.0 * root2 * PI).abs() < 1e-6, "{cut:?}");
    let round = 20.0 * root2 * 1.350_643_881_047_675;
    assert!((cut[0].perimeter - round).abs() < 1e-6, "{cut:?}");
    let c = cut[0].centroid;
    assert!(
        c.x.abs() < 1e-6 && c.y.abs() < 1e-6 && (c.z - 20.0).abs() < 1e-6,
        "{c:?}"
    );
}

/// #25109: a section curve given twice is kept once. The 10 mm cube with its vertical edge at
/// x = 0, y = 0 rounded to radius 2 has the round's axis at (2, 2); the round meets the face
/// y = 0 along the line x = 2, y = 0 (its tangent seam). On the plane x = 2 the round's circle
/// (x - 2)^2 + (y - 2)^2 = 4 gives y = 0, so the body's points there are the whole square
/// 0 <= y <= 10, 0 <= z <= 10: one region of 10 x 10 = 100. The seam lies on that plane and is
/// an edge of both the round and the face y = 0, so the section gives it from each.
#[test]
fn a_plane_through_a_rounds_tangent_seam_sections_the_body_once() {
    all_fixes();
    let body = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
    let edge = common::edge_at(&body, [0.0, 0.0, 5.0]);
    blend(&body, Blend::Round, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    let plane = Plane {
        origin: Vec3::new(2.0, 0.0, 0.0),
        ..Plane::YZ
    };
    let cut = plane_section_regions(&body, &plane, 1e-6).unwrap();
    assert_eq!(cut.len(), 1);
    assert!((cut.iter().map(area).sum::<f64>() - 100.0).abs() < 1e-9);
}

/// #25109: a section that stays open is refused as an open section, sited where it stays open.
/// The sheet of the one face [0, 4] x [0, 3] of z = 0 has, on the plane x = 1, the points of
/// the line from (1, 0, 0) to (1, 3, 0) only: a curve that bounds no area and ends at those two
/// points, so the loop stays open at one of them.
#[test]
fn a_section_that_stays_open_is_refused_where_it_stays_open() {
    all_fixes();
    let sheet = solidcore_ops::sweep::planar_faces(&rectangle_curves(0.0, 0.0, 4.0, 3.0)).unwrap();
    let plane = Plane {
        origin: Vec3::new(1.0, 0.0, 0.0),
        ..Plane::YZ
    };
    let refused = plane_section_regions(&sheet, &plane, 1e-6).unwrap_err();
    let Error::SectionOpen {
        at: [x, y, z],
        joint,
    } = refused
    else {
        panic!("{refused:?}");
    };
    assert!((x - 1.0).abs() < 1e-9 && z.abs() < 1e-9, "{x} {y} {z}");
    assert!(y.abs() < 1e-9 || (y - 3.0).abs() < 1e-9, "{y}");
    assert_eq!(joint, None);
    assert_eq!(
        refused.remedy(),
        Some(solidcore_ops::error::Remedy::Unsupported)
    );
}

/// A box's top face is the one planar face on the plane through its top, facing up with the
/// face's area; a mid-height plane sections it in its footprint; overlap tells apart squares that
/// share area from squares that only touch.
#[test]
fn a_box_is_read_by_the_plane_through_its_top_and_a_plane_through_it() {
    all_fixes();
    let body = make_box([0.0, 0.0, 0.0], [20.0, 10.0, 5.0]).unwrap();
    let order = body.own_order();
    let at = |z: f64| Plane {
        origin: Vec3::new(0.0, 0.0, z),
        ..Plane::XY
    };
    let top = planar_faces_on(&body, &order, &at(5.0), 1e-6).unwrap();
    assert_eq!(top.len(), 1);
    assert!((top[0].outward.z - 1.0).abs() < 1e-12 && top[0].outward.x.abs() < 1e-12);
    assert!((top[0].regions.iter().map(area).sum::<f64>() - 200.0).abs() < 1e-9);
    assert!(planar_faces_on(&body, &order, &at(2.0), 1e-6)
        .unwrap()
        .is_empty());
    let cut = plane_section_regions(&body, &at(2.0), 1e-6).unwrap();
    assert!((cut.iter().map(area).sum::<f64>() - 200.0).abs() < 1e-9);
    assert!(matches!(
        planar_faces_on(&body, &order, &at(5.0), 0.0),
        Err(Error::Argument)
    ));
    let (a, b) = (
        rectangle(v(0.0, 0.0), v(4.0, 4.0)),
        rectangle(v(2.0, 2.0), v(6.0, 6.0)),
    );
    assert_eq!(regions_overlap(&a, &b, 1e-9), Some(true));
    assert_eq!(
        regions_overlap(&a, &rectangle(v(4.0, 0.0), v(8.0, 4.0)), 1e-9),
        Some(false)
    );
}

#[test]
fn segment_crossings_are_where_the_lines_or_circles_meet() {
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let x = segment_crossings(
        &line(v(0.0, 0.0), v(2.0, 2.0)),
        &line(v(0.0, 2.0), v(2.0, 0.0)),
    );
    assert_eq!(x.len(), 1);
    assert!(dist(x[0], v(1.0, 1.0)) < 1e-12, "{x:?}");
    assert!(segment_crossings(
        &line(v(0.0, 0.0), v(1.0, 0.0)),
        &line(v(0.0, 1.0), v(1.0, 1.0))
    )
    .is_empty());
    let circle = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 1.0,
        start: 0.0,
        sweep: TAU,
    };
    let mut x = segment_crossings(&circle, &line(v(-2.0, 0.0), v(2.0, 0.0)));
    x.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(x.len(), 2);
    assert!(
        dist(x[0], v(-1.0, 0.0)) < 1e-12 && dist(x[1], v(1.0, 0.0)) < 1e-12,
        "{x:?}"
    );
}

#[test]
fn loop_distance_is_the_gap_between_loops_and_zero_where_they_touch() {
    let square = |x: f64| Loop2::polygon(&[v(x, 0.0), v(x + 1.0, 0.0), v(x + 1.0, 1.0), v(x, 1.0)]);
    let gap = loop_distance(&square(0.0), &square(3.0), 1e-9).unwrap();
    assert!((gap - 2.0).abs() < 1e-9, "{gap}");
    assert_eq!(loop_distance(&square(0.0), &square(1.0), 1e-9), Some(0.0));
    assert_eq!(loop_distance(&square(0.0), &square(3.0), f64::NAN), None);
}

#[test]
fn round_planar_offsets_match_parallel_body_area_and_erosion() {
    use solidcore_ops::prism::offset_planar_regions;
    all_fixes();
    let source = rectangle(v(0.0, 0.0), v(1.0, 2.0));
    let grown = offset_planar_regions(std::slice::from_ref(&source), 0.1).unwrap();
    // Steiner's formula: A + perimeter*r + pi*r^2 = 2 + 6*0.1 + pi*0.01.
    let measured: f64 = grown.iter().map(area).sum();
    assert!(
        (measured - (2.0 + 0.6 + PI * 0.01)).abs() < 1e-8,
        "{measured}"
    );
    let shrunk = offset_planar_regions(std::slice::from_ref(&source), -0.1).unwrap();
    // Inward parallel edges leave the 0.8 by 1.8 rectangle.
    assert!((shrunk.iter().map(area).sum::<f64>() - 1.44).abs() < 1e-8);
    assert!(offset_planar_regions(std::slice::from_ref(&source), -0.6)
        .unwrap()
        .is_empty());
    assert_eq!(
        offset_planar_regions(std::slice::from_ref(&source), 0.0).unwrap(),
        vec![source]
    );
}

#[test]
fn round_planar_path_buffer_keeps_arc_area_and_round_ends() {
    use solidcore_ops::prism::buffer_planar_path;
    all_fixes();
    let line = [Seg2::Line {
        a: v(0.0, 0.0),
        b: v(2.0, 0.0),
    }];
    let capsule = buffer_planar_path(&line, 0.1).unwrap();
    // A 2 by 0.2 strip, with two half-discs of radius 0.1.
    assert!((capsule.iter().map(area).sum::<f64>() - (0.4 + PI * 0.01)).abs() < 1e-8);
    let arc = [Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 2.0,
        start: 0.0,
        sweep: PI,
    }];
    let bent = buffer_planar_path(&arc, 0.1).unwrap();
    // A semicircular band: pi*(2.1^2-1.9^2)/2, plus one complete end disc.
    assert!((bent.iter().map(area).sum::<f64>() - (0.4 * PI + PI * 0.01)).abs() < 1e-8);
    let circle = [Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 2.0,
        start: 0.0,
        sweep: TAU,
    }];
    let ring = buffer_planar_path(&circle, 0.1).unwrap();
    assert!((ring.iter().map(area).sum::<f64>() - 0.8 * PI).abs() < 1e-8);
    assert!(buffer_planar_path(&line, f64::NAN).is_err());
    assert!(buffer_planar_path(&line, -0.1).is_err());
}

#[test]
fn inward_round_offset_normalizes_overlap_and_expands_holes() {
    use solidcore_ops::prism::offset_planar_regions;
    all_fixes();
    let ring = Region2 {
        outer: Loop2::circle(v(0.0, 0.0), 3.0),
        holes: vec![Loop2 {
            segs: vec![Seg2::Arc {
                center: v(0.0, 0.0),
                radius: 1.0,
                start: 0.0,
                sweep: -TAU,
            }],
        }],
    };
    let eroded = offset_planar_regions(&[ring], -0.2).unwrap();
    // The outer radius becomes 2.8, and the hole radius becomes 1.2.
    assert!(
        (eroded.iter().map(area).sum::<f64>() - PI * (2.8_f64.powi(2) - 1.2_f64.powi(2))).abs()
            < 1e-8
    );
    let joined = [
        rectangle(v(0.0, 0.0), v(2.0, 2.0)),
        rectangle(v(1.0, 0.0), v(3.0, 2.0)),
    ];
    let eroded = offset_planar_regions(&joined, -0.1).unwrap();
    // Normalize the union first: it is one 3 by 2 rectangle, so erosion leaves 2.8 by 1.8.
    assert!((eroded.iter().map(area).sum::<f64>() - 2.8 * 1.8).abs() < 1e-8);
}

#[test]
fn display_circle_facets_preserve_the_requested_angular_count() {
    all_fixes();
    let circle = Loop2::circle(v(0.0, 0.0), 2.0);
    let faceted = cad_geom::buffer::faceted_loop(&circle, 64).unwrap();
    assert_eq!(faceted.segs.len(), 64);
    // Area of the regular 64-gon inscribed in a radius-2 circle: n*r^2*sin(tau/n)/2.
    let expected = 128.0 * (TAU / 64.0).sin();
    assert!((loop_area(&faceted) - expected).abs() < 1e-9);
    assert!(cad_geom::buffer::faceted_loop(&circle, 0).is_err());
    assert!(cad_geom::buffer::faceted_loop(&circle, 4097).is_err());
}

#[test]
fn rounded_rectangle_profiles_keep_exact_corner_and_stadium_areas() {
    all_fixes();
    let rounded = cad_geom::buffer::rounded_rectangle(2.0, 3.0, 0.4).unwrap();
    // Remove four r*r corner squares, replace them with one radius-r circle.
    assert!((loop_area(&rounded) - (6.0 - (4.0 - PI) * 0.16)).abs() < 1e-9);
    let oval = cad_geom::buffer::rounded_rectangle(1.0, 2.0, 0.5).unwrap();
    // The central 1 by 1 strip and two half-discs of radius 0.5.
    assert!((loop_area(&oval) - (1.0 + PI * 0.25)).abs() < 1e-9);
    let circle = cad_geom::buffer::rounded_rectangle(1.0, 1.0, 0.5).unwrap();
    assert!((loop_area(&circle) - PI * 0.25).abs() < 1e-9);
    assert_eq!(circle.segs.len(), 1);
    assert!(cad_geom::buffer::rounded_rectangle(1.0, 2.0, 0.6).is_err());
}

#[test]
fn grouped_planar_openings_union_only_the_overlapping_row() {
    all_fixes();
    let base = rectangle(v(0.0, 0.0), v(10.0, 10.0));
    let openings = [
        rectangle(v(1.0, 1.0), v(3.0, 3.0)),
        rectangle(v(2.0, 1.0), v(4.0, 3.0)),
        rectangle(v(3.0, 1.0), v(5.0, 3.0)),
    ];
    let (result, skipped) =
        solidcore_ops::prism::subtract_planar_openings(&[base], &openings).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].holes.len(), 1);
    // Three overlapping 2 by 2 squares make one 4 by 2 opening.
    assert!((area(&result[0]) - 92.0).abs() < 1e-8);
}

/// Running out of fuel stops the grouped openings. It is not a refused group, which would be
/// left closed and counted in `skipped`.
#[test]
fn grouped_planar_openings_stop_when_fuel_runs_out() {
    use solidcore_ops::fuel::{self, Fuel};
    all_fixes();
    let base = rectangle(v(0.0, 0.0), v(10.0, 10.0));
    // The two overlap and reach past the board's left edge, so the group needs a union and a
    // subtraction.
    let openings = [
        rectangle(v(-1.0, 1.0), v(3.0, 3.0)),
        rectangle(v(2.0, 1.0), v(4.0, 3.0)),
    ];
    let cut =
        || solidcore_ops::prism::subtract_planar_openings(std::slice::from_ref(&base), &openings);
    let mut stopped = 0;
    // Double each call's limit until the work fits: every shorter limit must stop.
    for power in 0..40 {
        match fuel::within(Fuel::Limit(1 << power), cut) {
            Err(Error::OutOfFuel { .. }) => stopped += 1,
            Ok((result, skipped)) => {
                assert_eq!(skipped, 0, "a stopped group was counted as refused");
                // The openings remove 4 by 2 from the 10 by 10 board.
                assert!((result.iter().map(area).sum::<f64>() - 92.0).abs() < 1e-8);
                assert!(stopped > 0, "the smallest limit never ran out");
                return;
            }
            Err(other) => panic!("limit 2^{power}: {other:?}"),
        }
    }
    panic!("the cut never fit its fuel");
}

/// tangency-labs/solidcore#3751: a planar union whose second operand contains a gently curving
/// polyline (as a skewed sheet-metal bend zone's side does) runs `boolean_2d` cleanup before
/// copying that face into the primary operand. When `Line::join_with` merges `(-2e-5, 3) -> (0, 2)`
/// and `(0, 2) -> (6e-6, 1.1)` (where `(0, 2)` is `6.32e-6 <= 1e-5` off their chord), the joined
/// edge must end at `(6e-6, 1.1)` rather than extending the first segment's ray `1.2e-5 > 1e-5`
/// past it; otherwise the copied face places the shared vertex off the next edge's curve and
/// `sheet_regions` refuses the union ("an edge not read exactly in the plane").
#[test]
fn a_planar_union_keeps_a_gently_curved_polylines_vertices_exact() {
    all_fixes();
    let a0 = rectangle(v(0.0, -2.0), v(10.0, 0.0));
    let b0 = Region2 {
        outer: Loop2::polygon(&[
            v(0.0, 0.0),
            v(10.0, 0.0),
            v(10.0, 3.0),
            v(-2e-5, 3.0),
            v(0.0, 2.0),
            v(6e-6, 1.1),
        ]),
        holes: vec![],
    };
    let b1 = rectangle(v(20.0, 0.0), v(30.0, 2.0));
    let b2 = rectangle(v(30.0, 0.0), v(40.0, 2.0));
    let out = planar_regions_boolean(&[a0], &[b0, b1, b2], BooleanOp::Union, 1e-7).unwrap();
    assert_eq!(out.len(), 2, "{out:?}");
    for r in &out {
        assert!(r.holes.is_empty(), "{r:?}");
        assert!(closed(&r.outer, 1e-12), "{r:?}");
    }
    let assert_polygon = |loop2: &Loop2, expected: &[Vec2]| {
        assert_eq!(loop2.segs.len(), expected.len(), "{:?}", loop2.segs);
        let pts: Vec<Vec2> = loop2
            .segs
            .iter()
            .map(|s| match *s {
                Seg2::Line { a, .. } => a,
                other => panic!("expected straight segment, got {other:?}"),
            })
            .collect();
        let offset = pts
            .iter()
            .position(|p| {
                (p.x - expected[0].x).abs() < 1e-12 && (p.y - expected[0].y).abs() < 1e-12
            })
            .unwrap_or_else(|| panic!("missing vertex {:?} in {pts:?}", expected[0]));
        for (i, want) in expected.iter().enumerate() {
            let got = pts[(offset + i) % pts.len()];
            assert!(
                (got.x - want.x).abs() < 1e-12 && (got.y - want.y).abs() < 1e-12,
                "vertex {i}: got {got:?}, want {want:?} (all {pts:?})"
            );
        }
    };
    assert_polygon(
        &out[0].outer,
        &[
            v(0.0, -2.0),
            v(10.0, -2.0),
            v(10.0, 3.0),
            v(-2e-5, 3.0),
            v(6e-6, 1.1),
        ],
    );
    assert_polygon(
        &out[1].outer,
        &[v(20.0, 0.0), v(40.0, 0.0), v(40.0, 2.0), v(20.0, 2.0)],
    );
    // Exact area of (0,-2)->(10,-2)->(10,3)->(-2e-5,3)->(6e-6,1.1):
    // 50 + 0.5 * (2e-5 - 6e-6) * 1.9 - 0.5 * 6e-6 * 3.1 = 50.000004.
    assert!(
        (area(&out[0]) - 50.000004).abs() < 1e-9,
        "got {}",
        area(&out[0])
    );
    assert!((area(&out[1]) - 40.0).abs() < 1e-9, "got {}", area(&out[1]));
}

/// #31849: a sheet metal cut's outline is a curve through points of the hole's rim, up to 1e-4 mm
/// off the exact rim between them. The region inside the exact arc less the region inside that
/// curve is a few slivers. The stitch at the end of the planar boolean glues the two sides of the
/// narrowest one, which left a face with no loops, and reading the result failed with
/// "solidcore failed (status 1001)". Nothing is left of that sliver now, and what the cut takes
/// and what it leaves add up to the region.
#[test]
fn a_sliver_narrower_than_the_tolerance_leaves_no_face_behind() {
    // the rim from (60.19, -45.14) to (58.94, -44.5), and the curve through points of it
    let rim = Seg2::Conic {
        a: v(60.18776580827, -45.13689158161),
        apex: v(59.732772694087, -44.5),
        b: v(58.942038115749, -44.5),
        w: 0.887526228418,
    };
    let through = [
        [
            (60.18776580827, -45.13689158161),
            (60.145844388312, -45.078263261067),
            (60.100236906532, -45.023184693883),
            (60.050570307945, -44.971306387697),
        ],
        [
            (60.050570307945, -44.971306387697),
            (60.000903709359, -44.919428081512),
            (59.947177993965, -44.870750036324),
            (59.890512326722, -44.826320729216),
        ],
        [
            (59.890512326722, -44.826320729216),
            (59.833846659479, -44.781891422108),
            (59.774241040388, -44.741710853078),
            (59.712625268954, -44.70612951277),
        ],
        [
            (59.712625268954, -44.70612951277),
            (59.651009497521, -44.670548172461),
            (59.587383573745, -44.639566060874),
            (59.522837785445, -44.613333697237),
        ],
        [
            (59.522837785445, -44.613333697237),
            (59.458291997145, -44.5871013336),
            (59.39282634432, -44.565618717913),
            (59.32735384262, -44.548790623332),
        ],
        [
            (59.32735384262, -44.548790623332),
            (59.261881340919, -44.531962528751),
            (59.196401990344, -44.519788955276),
            (59.132056011367, -44.51171845654),
        ],
        [
            (59.132056011367, -44.51171845654),
            (59.06771003239, -44.503647957803),
            (59.004497425012, -44.499680533804),
            (58.94203811574, -44.5),
        ],
    ];
    let (from, to) = (
        v(60.18776580827, -45.13689158161),
        v(58.942038115749, -44.5),
    );
    let closed = |segs: Vec<Seg2>, inner: Vec2| Region2 {
        outer: Loop2 {
            segs: segs
                .into_iter()
                .chain([
                    Seg2::Line { a: to, b: inner },
                    Seg2::Line { a: inner, b: from },
                ])
                .collect(),
        },
        holes: vec![],
    };
    let exact = closed(vec![rim], v(59.3, -45.5));
    let curve = through.map(|[p0, p1, p2, p3]| Seg2::Cubic {
        p0: v(p0.0, p0.1),
        p1: v(p1.0, p1.1),
        p2: v(p2.0, p2.1),
        p3: v(p3.0, p3.1),
    });
    let outline = closed(curve.to_vec(), v(59.0, -46.5));
    let of = |op| -> f64 {
        planar_regions_boolean(
            std::slice::from_ref(&exact),
            std::slice::from_ref(&outline),
            op,
            1.187e-5,
        )
        .unwrap()
        .iter()
        .map(area)
        .sum()
    };
    let (left, taken) = (of(BooleanOp::Subtract), of(BooleanOp::Intersect));
    // the slivers: the curve is at most 2e-4 mm off the 1.4 mm rim
    assert!((0.0..3e-4).contains(&left), "{left}");
    // what the stitch glues is narrower than the tolerance along at most the rim's length
    assert!(
        (left + taken - area(&exact)).abs() < 1.5 * 1.187e-5,
        "{left} + {taken}"
    );
}

/// Two arcs that meet in a corner and, at the other, a step apart. The step can stay open, and the
/// 2D boolean then loses the whole panel or keeps it whole: such a result is refused, never
/// returned. The step of 5e-5 is cut right and must stay so. Each circle of radius 5 stands 4 off the chord, which is 6 long.
#[test]
fn a_planar_boolean_that_loses_a_face_is_refused() {
    let panel = rectangle(v(0.0, 0.0), v(100.0, 40.0));
    let whole = 4000.0;
    let half = det::atan2(3.0, 4.0);
    let lens = 25.0 * (2.0 * half - 0.96);
    for d in [2e-7, 3e-6, 9e-6, 5e-5, 1e-3] {
        let arc = |x: f64, start: f64| Seg2::Arc {
            center: v(x, 20.0),
            radius: 5.0,
            start,
            sweep: 2.0 * half,
        };
        let hole = Region2 {
            outer: Loop2 {
                segs: vec![
                    arc(46.0, -half),
                    Seg2::Line {
                        a: v(50.0, 23.0),
                        b: v(50.0 + d, 23.0),
                    },
                    arc(54.0 + d, PI - half),
                    Seg2::Line {
                        a: v(50.0 + d, 17.0),
                        b: v(50.0, 17.0),
                    },
                ],
            },
            holes: vec![],
        };
        for (op, exact) in [
            (BooleanOp::Subtract, whole - lens),
            (BooleanOp::Intersect, lens),
            (BooleanOp::Union, whole),
        ] {
            match planar_regions_boolean(
                std::slice::from_ref(&panel),
                std::slice::from_ref(&hole),
                op,
                1e-7,
            ) {
                Ok(made) => {
                    let made = made.iter().map(area).sum::<f64>();
                    assert!(
                        (made - exact).abs() < 10.0 * d,
                        "{op:?} step {d}: {made} vs {exact}"
                    );
                }
                Err(e) => assert!(d != 5e-5, "{op:?} step {d}: {e:?}"),
            }
        }
    }
}

/// #31849: an outline with a step shorter than the tolerance bodies are built to (1e-5 mm) comes
/// out of the region round it, however long the step is and whatever stands on either side of it.
/// The step had no edge in the outline's face, so the outline cut into the region came apart at
/// it: the region was lost whole, or kept whole. The outline is a 3 x 2 rectangle (6 mm^2) whose
/// right side is stepped by `d`, once from line to line and once between two cubics that run
/// along the same lines, so both take 6 mm^2 but for under 3 `d`, and the panel is 100 x 4.7.
#[test]
fn a_step_shorter_than_the_tolerance_does_not_open_an_outline() {
    let panel = rectangle(v(0.0, 0.0), v(100.0, 4.7));
    let whole = 470.0;
    let straight = |a: Vec2, b: Vec2| Seg2::Cubic {
        p0: a,
        p1: v(a.x + (b.x - a.x) / 3.0, a.y + (b.y - a.y) / 3.0),
        p2: v(b.x + (a.x - b.x) / 3.0, b.y + (a.y - b.y) / 3.0),
        p3: b,
    };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    for d in [2e-7, 8.7e-7, 3e-6, 9e-6, 2.1e-5, 5e-5] {
        for curved in [false, true] {
            let side = |a, b| if curved { straight(a, b) } else { line(a, b) };
            let hole = Region2 {
                outer: Loop2 {
                    segs: vec![
                        line(v(50.0, 1.0), v(53.0, 1.0)),
                        side(v(53.0, 1.0), v(53.0, 2.0)),
                        line(v(53.0, 2.0), v(53.0 + d, 2.0)),
                        side(v(53.0 + d, 2.0), v(53.0 + d, 3.0)),
                        line(v(53.0 + d, 3.0), v(50.0, 3.0)),
                        line(v(50.0, 3.0), v(50.0, 1.0)),
                    ],
                },
                holes: vec![],
            };
            for (op, exact) in [
                (BooleanOp::Subtract, whole - 6.0),
                (BooleanOp::Intersect, 6.0),
                (BooleanOp::Union, whole),
            ] {
                let made = planar_regions_boolean(
                    std::slice::from_ref(&panel),
                    std::slice::from_ref(&hole),
                    op,
                    1e-7,
                )
                .unwrap_or_else(|e| panic!("{op:?} step {d}, curved {curved}: {e:?}"))
                .iter()
                .map(area)
                .sum::<f64>();
                assert!(
                    (made - exact).abs() < 3.0 * d,
                    "{op:?} step {d}, curved {curved}: {made} vs {exact}"
                );
            }
        }
    }
}

/// Walls over arcs of a fraction of a degree, as a toothed wheel's root arcs are. The spline of
/// such an arc had its middle control point where the end tangents meet, which their rounding over
/// the sweep slides along the arc: the wall no longer evaluated as its cylinder, so the record held
/// a bare `RationalSpline` that `analytic_label` did not prove.
mod short_arc_walls {
    use solidcore::kernel::Kernel;
    use solidcore::surface::face_surface::analytic_label;
    use solidcore_record::brep::Surface;

    use super::*;

    const ROOT: f64 = 58.3;
    const TIP: f64 = 64.9;

    fn radians(degrees: f64) -> f64 {
        degrees * PI / 180.0
    }

    fn at(r: f64, a: f64) -> Vec2 {
        Vec2::new(r * det::cos(a), r * det::sin(a))
    }

    fn arc(radius: f64, start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius,
            start,
            sweep,
        }
    }

    /// `teeth` teeth: a tip arc over 0.31 of the pitch, a root arc of `root_deg` degrees midway
    /// between two tips, and the straight flanks that join them.
    fn wheel(teeth: u32, root_deg: f64) -> Region2 {
        let (pitch, root) = (2.0 * PI / f64::from(teeth), radians(root_deg));
        let tip = pitch * 0.31;
        let mut segs = Vec::new();
        for k in 0..teeth {
            let a = pitch * f64::from(k);
            let low = a + (tip + pitch - root) / 2.0;
            let next = pitch * f64::from((k + 1) % teeth);
            segs.push(arc(TIP, a, tip));
            segs.push(Seg2::Line {
                a: at(TIP, a + tip),
                b: at(ROOT, low),
            });
            segs.push(arc(ROOT, low, root));
            segs.push(Seg2::Line {
                a: at(ROOT, low + root),
                b: at(TIP, next),
            });
        }
        Region2 {
            outer: Loop2 { segs },
            holes: vec![],
        }
    }

    /// The section by its corners' polygon and the segment each arc adds.
    fn wheel_area(teeth: u32, root_deg: f64) -> f64 {
        let (pitch, root) = (2.0 * PI / f64::from(teeth), radians(root_deg));
        let tip = pitch * 0.31;
        let flank = (pitch - tip - root) / 2.0;
        f64::from(teeth)
            * (TIP * TIP * tip + ROOT * ROOT * root + 2.0 * TIP * ROOT * det::sin(flank))
            / 2.0
    }

    /// One arc of `sweep_deg` degrees from `start_deg` and three lines behind it.
    fn pad(r: f64, start_deg: f64, sweep_deg: f64) -> Region2 {
        let (a, w) = (radians(start_deg), radians(sweep_deg));
        let inner = 0.93 * r;
        let line = |a, b| Seg2::Line { a, b };
        Region2 {
            outer: Loop2 {
                segs: vec![
                    arc(r, a, w),
                    line(at(r, a + w), at(inner, a + w)),
                    line(at(inner, a + w), at(inner, a)),
                    line(at(inner, a), at(r, a)),
                ],
            },
            holes: vec![],
        }
    }

    fn extruded(region: Region2) -> Body {
        let plane = Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let body = extrude_planar_regions(&plane, &[region], 0.0, 11.7).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{report}");
        body
    }

    /// The radii of the body's curved walls, each a cylinder of the record or proved one.
    fn cylinders(body: &Body, what: &str) -> Vec<f64> {
        let k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (record, _) = body.to_record().unwrap();
        let mut radii = Vec::new();
        for face in &record.faces {
            match &face.surface {
                Surface::Plane { .. } => {}
                Surface::Cylinder { radius, .. } => radii.push(*radius),
                spline => {
                    let form = solidcore_convert::surface(spline).unwrap();
                    let label = analytic_label(&k, &form, face.domain).unwrap();
                    let Some(solidcore::eval::Surface::Cylinder { radius, .. }) = label else {
                        panic!("{what}: a wall over an arc is no cylinder");
                    };
                    radii.push(radius);
                }
            }
        }
        radii
    }

    /// The centre of a short arc is only as good as its chord's rounding over the sweep squared: 1e-7
    /// at the 0.19 degrees and 212 mm here.
    fn assert_radius(radii: &[f64], r: f64, n: usize, what: &str) {
        let near = radii.iter().filter(|x| (*x - r).abs() < 1e-6).count();
        assert_eq!(near, n, "{what}: walls of radius {r}");
    }

    #[test]
    fn a_wheel_with_short_root_arcs_extrudes_with_cylinders_for_its_arcs() {
        for all_on in [true, false] {
            if all_on {
                all_fixes();
            } else {
                session::set_thread_fixes([]).unwrap();
            }
            for (teeth, root_deg) in [(23, 0.19), (47, 0.19), (91, 0.31)] {
                let what = format!("{teeth} teeth, fixes {all_on}");
                let body = extruded(wheel(teeth, root_deg));
                let (volume, exact) = (
                    body.volume(1e-10).unwrap(),
                    wheel_area(teeth, root_deg) * 11.7,
                );
                assert!(
                    (volume - exact).abs() < 1e-8 * exact,
                    "{what}: {volume}, exactly {exact}"
                );
                // without the fixes only the check is held: a few walls still prove no cylinder there
                if all_on {
                    let radii = cylinders(&body, &what);
                    assert_eq!(radii.len(), 2 * teeth as usize, "{what}");
                    assert_radius(&radii, ROOT, teeth as usize, &what);
                    assert_radius(&radii, TIP, teeth as usize, &what);
                }
            }
        }
    }

    #[test]
    fn a_pad_with_one_short_arc_has_a_cylinder_for_it() {
        all_fixes();
        for r in [ROOT, 211.7] {
            for sweep_deg in [0.19, 0.43, 0.87, 2.9, 13.0] {
                for k in 0..12 {
                    let start_deg = 3.7 + 30.0 * f64::from(k);
                    let what = format!("r {r}, {sweep_deg} degrees from {start_deg}");
                    let radii = cylinders(&extruded(pad(r, start_deg, sweep_deg)), &what);
                    assert_radius(&radii, r, 1, &what);
                }
            }
        }
    }
}
