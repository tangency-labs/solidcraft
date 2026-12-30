//! The corners: compatible corners of one plane hold every order at every corner of the sheet
//! (the four of them, by reflecting the edges) and each side's cross derivative at the corner
//! runs along the other's edge; a crease at the corner point fails (1, 0); a twist the two
//! neighbours do not share fails (1, 1) with G1 at the point and fades within the corner piece;
//! a sphere's and a cylinder's curvature against a plane's, and a G0 edge that curves
//! out of the plane, fail where the module notes say; an edge into the neighbour is a wrap,
//! refused; an
//! edge along the other is the degenerate band, where each side fades by its own values; a corner
//! of two vertices
//! apart, or of a piece scaled to a constant weight, keeps one corner point and both edges
//! unbent; a sampled field at a corner builds, is not exact, and holds G0; and a lean at a corner runs
//! on through the joints of a curve beside it.

use super::*;
use crate::math::Vec3;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_attach::field::{iso, map_pts, plane, sample_sites, sampled, Sense, Station};
use crate::nurbs::srf_attach::targets::{
    euclidean_jet, regrouped, side_plan, side_rows, Piece, SideInput, Vertex,
};
use crate::nurbs::srf_attach::CrossField;
use crate::nurbs::srf_basic::{Direction, Surface};

/// A straight edge from `a` to `b`, cubic, on `[0, 1]`.
fn line(a: Vec3, b: Vec3) -> Curve {
    let pts = (0..4)
        .map(|i| {
            let t = f64::from(i) / 3.0;
            CPoint::from_point(a + (b - a) * t)
        })
        .collect();
    Curve::new(pts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap()
}

/// A one-piece side on `[0, 1]` along `field`'s curve, its corner at its end or start.
fn plan_of(field: &CrossField, order: usize, free: Vec3, at_end: bool) -> SidePlan {
    let pieces = [Piece {
        field,
        range: [0.0, 1.0],
        reversed: false,
        side_range: [0.0, 1.0],
        joints: &[],
    }];
    let v = Vertex {
        d_free: free,
        fade: 0.25,
        bisect: None,
    };
    let side = SideInput {
        pieces: &pieces,
        order,
        vertices: &[v, v],
        corners: [!at_end, at_end],
        lines: &[],
    };
    side_plan(&side, None).unwrap()
}

/// The Euclidean cross derivative of a side's rows at its corner end.
fn cross_at_corner(plan: &SidePlan, end: &CornerEnd, at_end: bool) -> Vec3 {
    let corners = if at_end {
        [None, Some(end)]
    } else {
        [Some(end), None]
    };
    let made = side_rows(plan, corners, None).unwrap();
    let rows = &made.pieces[0].rows;
    euclidean_jet(rows, if at_end { 1.0 } else { 0.0 }).unwrap()[1]
}

/// Both sides in the plane z = 0, the sheet in one quadrant of the corner: `a` along x, `b`
/// along y, each neighbour on the far side of its edge. Every corner of the sheet (the corner
/// at either end of either side) and every order pair: the corner holds fully, and at G1 and
/// up each side's cross derivative at the corner runs along the other side's edge, into the
/// sheet. With thin bands on both sides each side's corner face is the
/// tenth of it at the corner, the band's: its targets, regrouped onto that face and the rest
/// (`targets::regrouped`), are the side's own rows cut there, their jets at stations the same to
/// 10⁻¹² (the cut's rounding at these sizes), their jet at the corner among them, and the two
/// faces share their column at the cut, one point in every row.
#[test]
fn a_corner_of_one_plane_holds_at_every_corner_and_order() {
    for (a_end, b_end) in [(false, false), (true, false), (false, true), (true, true)] {
        // a runs along +x and ends (or starts) at the origin; the sheet lies at y > 0 when b
        // starts there (b along +y), at y < 0 when b ends there
        let (ya, yb) = (
            if b_end { -1.0 } else { 1.0 },
            if a_end { -1.0 } else { 1.0 },
        );
        let ea = if a_end {
            line(Vec3::new(-2.0, 0.0, 0.0), Vec3::ZERO)
        } else {
            line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0))
        };
        let eb = if b_end {
            line(Vec3::new(0.0, -2.0, 0.0), Vec3::ZERO)
        } else {
            line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0))
        };
        // Natural is n x E': +y for a, -x for b
        let sa = if ya > 0.0 {
            Sense::Reversed
        } else {
            Sense::Natural
        };
        let sb = if yb > 0.0 {
            Sense::Natural
        } else {
            Sense::Reversed
        };
        for (ka, kb) in [(1, 1), (2, 2), (2, 0), (0, 2), (1, 2), (2, 1)] {
            let fa = plane(&ea, Vec3::Z, sa, ka).unwrap();
            let fb = plane(&eb, Vec3::Z, sb, kb).unwrap();
            let pa = plan_of(&fa, ka, Vec3::new(0.3, ya, 0.0), a_end);
            let pb = plan_of(&fb, kb, Vec3::new(yb, 0.4, 0.0), b_end);
            let [ca, cb] = corner_solve(
                CornerSide {
                    plan: &pa,
                    at_end: a_end,
                },
                CornerSide {
                    plan: &pb,
                    at_end: b_end,
                },
                None,
            )
            .unwrap();
            let case = format!("corner ({a_end}, {b_end}), G{ka}/G{kb}");
            assert!(ca.hold.full(), "{case}: {:?}", ca.hold);
            assert_eq!(ca.hold.at_point, ka.max(kb), "{case}");
            assert_eq!(ca.hold, cb.hold);
            if ka >= 1 {
                let c = cross_at_corner(&pa, &ca, a_end);
                assert!(
                    c.x.abs() <= 1e-12 * c.length() && c.z.abs() <= 1e-12 * c.length(),
                    "{case}: {c:?}"
                );
                assert!(c.y * ya > 0.0, "{case}: {c:?}");
            }
            if kb >= 1 {
                let c = cross_at_corner(&pb, &cb, b_end);
                assert!(
                    c.y.abs() <= 1e-12 * c.length() && c.z.abs() <= 1e-12 * c.length(),
                    "{case}: {c:?}"
                );
                assert!(c.x * yb > 0.0, "{case}: {c:?}");
            }
            for (plan, end, at_end) in [(&pa, &ca, a_end), (&pb, &cb, b_end)] {
                let corners = if at_end {
                    [None, Some(end)]
                } else {
                    [Some(end), None]
                };
                let made = side_rows(plan, corners, None).unwrap();
                let cut = if at_end { 0.9 } else { 0.1 };
                let faces = regrouped(&made.pieces, &[0.0, cut, 1.0]).unwrap();
                let ranges: Vec<[f64; 2]> = faces.iter().map(|f| f.range).collect();
                assert_eq!(ranges, [[0.0, cut], [cut, 1.0]], "{case}");
                for k in 0..=10 {
                    let u = f64::from(k) / 10.0;
                    let face = if u < cut { &faces[0] } else { &faces[1] };
                    let want = euclidean_jet(&made.pieces[0].rows, u).unwrap();
                    let got = euclidean_jet(&face.rows, u).unwrap();
                    for (j, (w, g)) in want.iter().zip(&got).enumerate() {
                        let off = (*w - *g).length();
                        assert!(
                            off <= 1e-12 * (1.0 + w.length()),
                            "{case}: T_{j} at {u}: {off}"
                        );
                    }
                }
                for (l, r) in faces[0].rows.iter().zip(&faces[1].rows) {
                    assert_eq!(
                        l.cpts().last(),
                        r.cpts().first(),
                        "{case}: the cut's column"
                    );
                }
            }
        }
    }
}

/// Side `a` on the plane z = 0, side `b` on the plane x + z = 0 through the y axis: the two
/// tangent planes differ at the corner point, so (1, 0) fails (a's edge is not in b's plane):
/// G0 at the point. The rows still build.
#[test]
fn a_crease_at_the_corner_point_fails_its_first_order_condition() {
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let eb = line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0));
    let fa = plane(&ea, Vec3::Z, Sense::Reversed, 1).unwrap();
    let fb = plane(&eb, Vec3::new(1.0, 0.0, 1.0), Sense::Natural, 1).unwrap();
    let pa = plan_of(&fa, 1, Vec3::new(0.3, 1.0, 0.0), false);
    let pb = plan_of(&fb, 1, Vec3::new(1.0, 0.4, 0.0), false);
    let side = |plan| CornerSide {
        plan,
        at_end: false,
    };
    let [ca, cb] = corner_solve(side(&pa), side(&pb), None).unwrap();
    assert_eq!(ca.hold.first_failure, Some((1, 0)), "{:?}", ca.hold);
    assert_eq!(ca.hold.at_point, 0);
    assert!(!ca.hold.degenerate);
    cross_at_corner(&pa, &ca, false);
    cross_at_corner(&pb, &cb, false);
}

/// Side `a` on the plane z = 0, side `b` on the saddle z = x y (a bilinear face, its iso line
/// x = 0 along y): one tangent plane at the corner, so G1 holds at the point, but the twists
/// differ (Gregory: `II_a(x, y) = 0`, `II_b(x, y) = 1`), so (1, 1) fails.
#[test]
fn a_twist_the_neighbours_do_not_share_fails_at_one_one() {
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let fa = plane(&ea, Vec3::Z, Sense::Reversed, 1).unwrap();
    let net = [-1.0, 0.0]
        .iter()
        .map(|&u| {
            [0.0, 1.0]
                .iter()
                .map(|&v| CPoint::from_point(Vec3::new(u, v, u * v)))
                .collect()
        })
        .collect();
    let saddle = Surface::new(
        net,
        1,
        1,
        vec![-1.0, -1.0, 0.0, 0.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let fb = iso(
        &saddle,
        Direction::U,
        0.0,
        [0.0, 1.0],
        1e-9,
        Sense::Reversed,
        1,
        None,
    )
    .unwrap();
    let pa = plan_of(&fa, 1, Vec3::new(0.3, 1.0, 0.0), false);
    let pb = plan_of(&fb, 1, Vec3::new(1.0, 0.4, 0.0), false);
    let side = |plan| CornerSide {
        plan,
        at_end: false,
    };
    let [ca, _] = corner_solve(side(&pa), side(&pb), None).unwrap();
    assert_eq!(ca.hold.first_failure, Some((1, 1)), "{:?}", ca.hold);
    assert_eq!(ca.hold.at_point, 1);
    // the cross derivative at the corner still runs along b's edge: G1 at the point
    let c = cross_at_corner(&pa, &ca, false);
    assert!(
        c.x.abs() <= 1e-12 * c.length() && c.z.abs() <= 1e-12 * c.length(),
        "{c:?}"
    );
    // C12: the twist fades near the corner (a's cross derivative leaves a's plane inside the
    // corner piece) and G1 to a's plane holds again at the piece's far end
    let made = side_rows(&pa, [Some(&ca), None], None).unwrap();
    let rows = &made.pieces[0].rows;
    let inside = euclidean_jet(rows, 1.0 / 3.0).unwrap()[1];
    assert!(inside.z.abs() > 1e-6 * inside.length(), "{inside:?}");
    let far = euclidean_jet(rows, 1.0).unwrap()[1];
    assert!(far.z.abs() <= 1e-12 * far.length(), "{far:?}");
}

/// `a` along x on z = 0 with its neighbour at y < 0; `b`
/// a G0 side leaving the corner. Into `a`'s neighbour: the sheet would wrap around the corner,
/// refused with the corner at `a`'s start. Back along `a`'s edge: the degenerate band, G0 at the
/// point.
#[test]
fn an_edge_into_the_neighbour_is_refused_and_one_along_the_other_is_degenerate() {
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let fa = plane(&ea, Vec3::Z, Sense::Reversed, 1).unwrap();
    let pa = plan_of(&fa, 1, Vec3::Y, false);
    let side = |plan| CornerSide {
        plan,
        at_end: false,
    };
    let into = line(Vec3::ZERO, Vec3::new(0.2, -1.0, 0.0));
    let fb = plane(&into, Vec3::Z, Sense::Natural, 0).unwrap();
    let pb = plan_of(&fb, 0, Vec3::X, false);
    let r = corner_solve(side(&pa), side(&pb), None);
    assert!(
        matches!(r, Err(SolidError::InvalidInput { reason, .. }) if reason == WRAP_START),
        "{r:?}"
    );
    let along = line(Vec3::ZERO, Vec3::new(-1.0, 0.0, 0.0));
    let fb = plane(&along, Vec3::Z, Sense::Natural, 0).unwrap();
    let pb = plan_of(&fb, 0, Vec3::Y, false);
    let [ca, _] = corner_solve(side(&pa), side(&pb), None).unwrap();
    assert!(ca.hold.degenerate, "{:?}", ca.hold);
    assert_eq!(ca.hold.at_point, 0);
    assert!(!ca.hold.full());
    cross_at_corner(&pa, &ca, false);
    // a's value at the corner faded to b's edge there
    let made = side_rows(&pa, [Some(&ca), None], None).unwrap();
    let rows = &made.pieces[0].rows;
    let c = euclidean_jet(rows, 0.0).unwrap()[1];
    assert!(c.y.abs() <= 1e-12 * c.length() && c.x < 0.0, "{c:?}");
}

/// One corner point at G0. (a) Two vertices apart: `b`'s edge starts 2e-7 off `a`'s; the winner's
/// point
/// (`a`, on a tie) is both sides' corner point, `a`'s edge is unchanged and `b`'s keeps every
/// other control point. (b) A constant weight: `a`'s chain is a rational line (end weight 2)
/// then a line, so the corner piece is scaled to weight 2; its curve stays on its line and its
/// weights stay 2, and the corner point is one point for both sides.
#[test]
fn a_two_vertex_or_constant_weight_corner_keeps_one_point_and_both_edges() {
    let euclid = |c: CPoint| Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w);
    // (a)
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let eb = line(Vec3::new(1e-7, 2e-7, 0.0), Vec3::new(1e-7, 2.0, 0.0));
    let fa = plane(&ea, Vec3::Z, Sense::Reversed, 1).unwrap();
    let fb = plane(&eb, Vec3::Z, Sense::Natural, 1).unwrap();
    let pa = plan_of(&fa, 1, Vec3::new(0.3, 1.0, 0.0), false);
    let pb = plan_of(&fb, 1, Vec3::new(1.0, 0.4, 0.0), false);
    let side = |plan| CornerSide {
        plan,
        at_end: false,
    };
    let [ca, cb] = corner_solve(side(&pa), side(&pb), None).unwrap();
    let ta = side_rows(&pa, [Some(&ca), None], None).unwrap().pieces[0].rows[0].clone();
    let tb = side_rows(&pb, [Some(&cb), None], None).unwrap().pieces[0].rows[0].clone();
    assert_eq!(euclid(ta.cpts()[0]), euclid(tb.cpts()[0]));
    assert_eq!(euclid(ta.cpts()[0]), Vec3::ZERO);
    // every other control point is the curve's own, to rounding
    for (t, f) in [(&ta, &fa), (&tb, &fb)] {
        for (x, y) in t.cpts().iter().zip(f.e.cpts()).skip(1) {
            assert!((euclid(*x) - euclid(*y)).length() <= 1e-15, "{x:?} {y:?}");
        }
    }
    // (b)
    let rational = Curve::new(
        vec![
            CPoint::new(-2.0, 0.0, 0.0, 1.0),
            CPoint::new(-1.5 * 1.5, 0.0, 0.0, 1.5),
            CPoint::new(-2.0, 0.0, 0.0, 2.0),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let last = line(Vec3::new(-1.0, 0.0, 0.0), Vec3::ZERO);
    let (f1, f2) = (
        plane(&rational, Vec3::Z, Sense::Reversed, 1).unwrap(),
        plane(&last, Vec3::Z, Sense::Reversed, 1).unwrap(),
    );
    let pieces = [(&f1, [0.0, 1.0]), (&f2, [1.0, 2.0])].map(|(field, u)| Piece {
        field,
        range: [0.0, 1.0],
        reversed: false,
        side_range: u,
        joints: &[],
    });
    let v = Vertex {
        d_free: Vec3::new(0.3, 1.0, 0.0),
        fade: 0.25,
        bisect: None,
    };
    let input = SideInput {
        pieces: &pieces,
        order: 1,
        vertices: &[v, v, v],
        corners: [false, true],
        lines: &[],
    };
    let pa = side_plan(&input, None).unwrap();
    let up = line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0));
    let fb = plane(&up, Vec3::Z, Sense::Reversed, 1).unwrap();
    let pb = plan_of(&fb, 1, Vec3::new(-1.0, 0.4, 0.0), false);
    let [ca, cb] = corner_solve(
        CornerSide {
            plan: &pa,
            at_end: true,
        },
        CornerSide {
            plan: &pb,
            at_end: false,
        },
        None,
    )
    .unwrap();
    assert!(ca.hold.full(), "{:?}", ca.hold);
    let ta = side_rows(&pa, [None, Some(&ca)], None).unwrap().pieces[1].rows[0].clone();
    let tb = side_rows(&pb, [Some(&cb), None], None).unwrap().pieces[0].rows[0].clone();
    for c in ta.cpts() {
        assert_eq!(c.w, 2.0, "{c:?}");
        assert!(c.y == 0.0 && c.z == 0.0, "{c:?}");
    }
    let (end, start) = (euclid(*ta.cpts().last().unwrap()), euclid(tb.cpts()[0]));
    assert!(
        (end - start).length() <= 1e-15 && end.length() <= 1e-15,
        "{end:?} {start:?}"
    );
}

/// A sampled field (F) at a corner: `b`'s neighbour read at stations (the plane x < 0's `N_u`,
/// interpolated). The corner builds, `b`'s piece is not exact, and the corner point is one.
#[test]
fn a_sampled_field_at_a_corner_builds_and_holds_g0() {
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let eb = line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0));
    let fa = plane(&ea, Vec3::Z, Sense::Reversed, 1).unwrap();
    let mut knots = vec![0.0; 4];
    knots.extend((1..13).map(|j| f64::from(j) / 13.0));
    knots.extend([1.0; 4]);
    let stations: Vec<Station> = sample_sites(&knots, 3)
        .unwrap()
        .into_iter()
        .map(|param| Station {
            param,
            n_u: Vec3::new(-1.0, 0.0, 0.0),
            n_uu: Vec3::ZERO,
            n_us: Vec3::ZERO,
        })
        .collect();
    let fb = sampled(&eb, &stations, &knots, 3, 1).unwrap();
    let pa = plan_of(&fa, 1, Vec3::new(0.3, 1.0, 0.0), false);
    let pb = plan_of(&fb, 1, Vec3::new(1.0, 0.4, 0.0), false);
    let side = |plan| CornerSide {
        plan,
        at_end: false,
    };
    let [ca, cb] = corner_solve(side(&pa), side(&pb), None).unwrap();
    assert_eq!(ca.hold, cb.hold);
    let ma = side_rows(&pa, [Some(&ca), None], None).unwrap();
    let mb = side_rows(&pb, [Some(&cb), None], None).unwrap();
    assert!(!mb.pieces[0].kind.is_exact());
    assert_eq!(
        ma.pieces[0].rows[0].cpts()[0],
        mb.pieces[0].rows[0].cpts()[0]
    );
}

/// Curvatures that differ at the corner. A plane against a sphere tangent to it (`b` on a great
/// circle leaving at 60 degrees, rational): G1/G1 fails at (1, 1), G2/G2 at (0, 2), G1 at the
/// point either way. A cylinder (a along a ruling, its rotation field) against the sphere,
/// G2/G2: (0, 2). A plane at G2 against a G0 edge curving up out of it (a circle in x = 0):
/// (0, 2), G1 at the point.
#[test]
fn curvatures_that_differ_at_a_corner_fail_where_they_differ() {
    use crate::nurbs::srf_attach::chain::conic_nurbs;
    use crate::nurbs::srf_attach::field::{revolution, sphere};
    let ea = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let r = 5.0;
    let d = Vec3::new(0.5, 0.75f64.sqrt(), 0.0);
    let centre = Vec3::new(0.0, 0.0, r);
    let great = conic_nurbs(centre, -Vec3::Z, d, [r, r], [0.0, 0.5]).unwrap();
    let circle = conic_nurbs(
        Vec3::new(0.0, 0.0, 4.0),
        -Vec3::Z,
        Vec3::Y,
        [4.0, 4.0],
        [0.0, 0.5],
    )
    .unwrap();
    let axis = Vec3::new(0.0, 0.0, 3.0);
    for (case, k, cylinder, want) in [
        ("plane/sphere G1", 1, false, (1, 1)),
        ("plane/sphere G2", 2, false, (0, 2)),
        ("cylinder/sphere G2", 2, true, (0, 2)),
        ("plane/circle G2/G0", 2, false, (0, 2)),
    ] {
        let g0 = case.ends_with("G0");
        let fa = if cylinder {
            revolution(&ea, axis, Vec3::X, Sense::Reversed, k).unwrap()
        } else {
            plane(&ea, Vec3::Z, Sense::Reversed, k).unwrap()
        };
        let (kb, fb) = if g0 {
            (0, plane(&circle, Vec3::X, Sense::Natural, 0).unwrap())
        } else {
            (k, sphere(&great, centre, Sense::Natural, k).unwrap())
        };
        let free_b = Vec3::new(0.9, -0.4, 0.0);
        let pieces = |f: &CrossField, range: [f64; 2], order: usize, free: Vec3| {
            let p = [Piece {
                field: f,
                range,
                reversed: false,
                side_range: [0.0, 1.0],
                joints: &[],
            }];
            let v = Vertex {
                d_free: free,
                fade: 0.25,
                bisect: None,
            };
            side_plan(
                &SideInput {
                    pieces: &p,
                    order,
                    vertices: &[v, v],
                    corners: [true, false],
                    lines: &[],
                },
                None,
            )
            .unwrap()
        };
        let pa = pieces(&fa, [0.0, 1.0], k, Vec3::new(0.3, 1.0, 0.0));
        let pb = pieces(&fb, [0.0, 0.5], kb, free_b);
        let side = |plan| CornerSide {
            plan,
            at_end: false,
        };
        let [ca, cb] = corner_solve(side(&pa), side(&pb), None).unwrap();
        assert_eq!(ca.hold.first_failure, Some(want), "{case}: {:?}", ca.hold);
        assert_eq!(ca.hold.at_point, 1, "{case}");
        side_rows(&pa, [Some(&ca), None], None).unwrap();
        side_rows(&pb, [Some(&cb), None], None).unwrap();
    }
}

/// A chain vertex a hair before the corner face's far end (a few thousandths of a span, as where
/// one neighbour's end stops short of another's), on the corner of one plane of
/// [`a_corner_of_one_plane_holds_at_every_corner_and_order`]
/// with side `a` ending at the corner: `a`'s chain turns at `q = (-1, 0, 0)` onto the x axis, and
/// that last edge is cut `h` past `q`, where the corner face ends. The cut is not a vertex, so the
/// piece between `q` and the cut takes the run's functions from `q` to the corner: its rows are the
/// same for every `h`, not a transition squeezed into the sliver, and the corner still holds
/// fully. The bound, `1e-10` of the jet's size: the rows are a few hundred operations from
/// coefficients of order 1 (`T_2` is 0 here in exact arithmetic, its computed value rounding of
/// order `1e-11`, which the Euclidean jet's quotient by the weight carries), while the squeezed
/// transition moved `T_1` by the difference of its leave factors at `q` and at the cut, of order 1.
#[test]
fn a_vertex_a_hair_before_the_corner_face_keeps_the_run() {
    let q = Vec3::new(-1.0, 0.0, 0.0);
    let e0 = line(Vec3::new(-1.5, -0.6, 0.0), q);
    let e1 = line(q, Vec3::ZERO);
    let eb = line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0));
    for order in [1, 2] {
        let f0 = plane(&e0, Vec3::Z, Sense::Reversed, order).unwrap();
        let f1 = plane(&e1, Vec3::Z, Sense::Reversed, order).unwrap();
        let fb = plane(&eb, Vec3::Z, Sense::Reversed, order).unwrap();
        let built = |h: f64| {
            let pieces = [
                Piece {
                    field: &f0,
                    range: [0.0, 1.0],
                    reversed: false,
                    side_range: [0.0, 1.0],
                    joints: &[],
                },
                Piece {
                    field: &f1,
                    range: [0.0, h],
                    reversed: false,
                    side_range: [1.0, 1.0 + h],
                    joints: &[],
                },
                Piece {
                    field: &f1,
                    range: [h, 1.0],
                    reversed: false,
                    side_range: [1.0 + h, 2.0],
                    joints: &[],
                },
            ];
            let v = Vertex {
                d_free: Vec3::new(0.3, 1.0, 0.0),
                fade: 0.25,
                bisect: None,
            };
            let side = SideInput {
                pieces: &pieces,
                order,
                vertices: &[v, v, v, v],
                corners: [false, true],
                lines: &[],
            };
            let pa = side_plan(&side, None).unwrap();
            assert_eq!(pa.through, [false, false, true, false], "G{order}, h = {h}");
            let pb = plan_of(&fb, order, Vec3::new(-1.0, 0.4, 0.0), false);
            let [ca, _] = corner_solve(
                CornerSide {
                    plan: &pa,
                    at_end: true,
                },
                CornerSide {
                    plan: &pb,
                    at_end: false,
                },
                None,
            )
            .unwrap();
            assert!(ca.hold.full(), "G{order}, h = {h}: {:?}", ca.hold);
            side_rows(&pa, [None, Some(&ca)], None).unwrap().pieces
        };
        let far = built(0.5);
        for h in [1.0 / 512.0, 1.0 / 64.0] {
            let near = built(h);
            for i in 0..=20 {
                let u = 1.0 + h * f64::from(i) / 20.0;
                let got = euclidean_jet(&near[1].rows, u).unwrap();
                let want = euclidean_jet(&far[1].rows, u).unwrap();
                for j in 1..=order {
                    let gap = (got[j] - want[j]).length();
                    assert!(
                        gap <= 1e-10 * (1.0 + want[j].length()),
                        "G{order}, h = {h}, u = {u}: row {j} is {:?} on the sliver, {:?} with the cut far off",
                        got[j],
                        want[j]
                    );
                }
            }
        }
    }
}

/// A corner's lean runs on through the joints of the curve beside it (`targets`' module notes, A
/// corner's lean runs on through the cuts). The plane z = 0, side `b` leaving the corner at the slant `(1, 2)`, so
/// `a`, along x there, leans; `a` follows its free row, its corner at its start or its end.
/// - A line with a joint (a knot held three times, which changes no point) a length `h` from the
///   corner has the rows of the line without one. The bound is rounding's: a stretch's `T_2` holds
///   second differences over `h`, so `1e-12 / h²`. Brought to 0 at the joint, the lean was 0 there.
/// - Two cubics with one derivative at their joint and other second derivatives (by `(0, -3)`): the
///   lean at the joint is not 0, `T_1` has one slope on both sides and `T_2` one value, to `1e-10` of
///   sizes of order 1 to 10. The jump
///   of `-α N_us + β E''` alone would make the slopes differ by 3 or more.
#[test]
fn a_corners_lean_runs_on_through_a_joint() {
    let slant = line(Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0));
    // a side along `e`, whose parameter runs away from the corner, on `[0, 1]`
    let rows = |e: &Curve, order: usize, at_end: bool| {
        let (lo, hi) = e.param_bounds();
        let fa = plane(e, Vec3::Z, Sense::Reversed, 2).unwrap();
        let fb = plane(&slant, Vec3::Z, Sense::Natural, 2).unwrap();
        let pieces = [Piece {
            field: &fa,
            range: [lo, hi],
            reversed: at_end,
            side_range: [0.0, 1.0],
            joints: &[],
        }];
        let free = Vec3::new(0.2, 1.0, 0.0);
        let v = |d_free: Vec3| Vertex {
            d_free,
            fade: 0.25,
            bisect: None,
        };
        // no lean at the free end: only the corner's is read here
        let mut vertices = [v(free), v(Vec3::Y)];
        if at_end {
            vertices.reverse();
        }
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [!at_end, at_end],
            lines: &[],
        };
        let mut pa = side_plan(&side, None).unwrap();
        pa.follow(&[], &mut |_, _| Ok(Vec3::Y)).unwrap();
        let pb = plan_of(&fb, order, Vec3::X, false);
        let [ca, _] = corner_solve(
            CornerSide { plan: &pa, at_end },
            CornerSide {
                plan: &pb,
                at_end: false,
            },
            None,
        )
        .unwrap();
        assert!(ca.hold.full(), "G{order}, end {at_end}: {:?}", ca.hold);
        let ends = if at_end {
            [None, Some(&ca)]
        } else {
            [Some(&ca), None]
        };
        let made = side_rows(&pa, ends, None).unwrap();
        assert!(!made.faded, "G{order}, end {at_end}");
        made.pieces[0].rows.clone()
    };
    let from = |x: f64, at_end: bool| if at_end { 1.0 - x } else { x };
    let jointed = |h: f64| {
        let at = [0.0, h / 3.0, 2.0 * h / 3.0, h];
        let rest = [1.0, 2.0, 3.0].map(|i| h + (1.0 - h) * i / 3.0);
        let pts = at
            .iter()
            .chain(&rest)
            .map(|&x| CPoint::from_point(Vec3::X * x))
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, h, h, h, 1.0, 1.0, 1.0, 1.0];
        Curve::new(pts, 3, knots).unwrap()
    };
    let bent = {
        let pts = [
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.2],
            [3.0, 0.6],
            [4.0, 1.0],
            [5.0, 1.1],
            [6.0, 1.0],
        ]
        .iter()
        .map(|&[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)))
        .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        Curve::new(pts, 3, knots).unwrap()
    };
    for (order, at_end) in [(1, false), (1, true), (2, false), (2, true)] {
        let plain = rows(&line(Vec3::ZERO, Vec3::X), order, at_end);
        for h in [0.3, 0.05] {
            let made = rows(&jointed(h), order, at_end);
            for i in 0..=40 {
                for x in [f64::from(i) / 40.0, h * f64::from(i) / 20.0] {
                    let u = from(x, at_end);
                    let (got, want) = (
                        euclidean_jet(&made, u).unwrap(),
                        euclidean_jet(&plain, u).unwrap(),
                    );
                    for j in 0..=order {
                        assert!(
                            (got[j] - want[j]).length() <= 1e-12 / (h * h),
                            "G{order}, end {at_end}, h = {h}, x = {x}: row {j} {:?}, not {:?}",
                            got[j],
                            want[j]
                        );
                    }
                }
            }
        }
        let made = rows(&bent, order, at_end);
        // each row a vector spline: read as a polynomial curve
        let jet = |row: &Curve, side: Side| {
            let poly = map_pts(row, |p| CPoint::new(p.x, p.y, p.z, NOW)).unwrap();
            let d = poly.derivs(0.5, side, 1).unwrap();
            [d[0], d[1]]
        };
        let [l, r] = [Side::Left, Side::Right].map(|s| jet(&made[1], s));
        let along = jet(&made[0], Side::Left)[1];
        let lean = l[0].dot(along) / along.length();
        assert!(lean.abs() > 0.1, "G{order}, end {at_end}: leans by {lean}");
        for j in 0..2 {
            assert!(
                (l[j] - r[j]).length() < 1e-10,
                "G{order}, end {at_end}: derivative {j} of T_1 is {:?} and {:?}",
                l[j],
                r[j]
            );
        }
        if order == 2 {
            let [l, r] = [Side::Left, Side::Right].map(|s| jet(&made[2], s)[0]);
            assert!(
                (l - r).length() < 1e-10,
                "end {at_end}: T_2 {l:?} and {r:?}"
            );
        }
    }
}
