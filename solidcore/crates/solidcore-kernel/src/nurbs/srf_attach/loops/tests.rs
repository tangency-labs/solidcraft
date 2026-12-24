//! A closed run whose end weights do not close (`K ≠ 1`): the anchor is one inner vertex
//! whose values each piece holds in its own scale, the curve one point there, the rows' degree that
//! of the same pieces in an open run, and the wrap pair's column shared after its scaling. The
//! kink's bisector: the G0 bisector's design checks, and the G1 cross direction at a kink.

use super::*;
use crate::math::det;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::srf_attach::field::{plane, Sense};
use crate::nurbs::srf_attach::strip::share_column_scaled;
use crate::nurbs::srf_attach::targets::{
    euclidean_jet, meet_at_vertices, side_rows, side_targets, Piece,
};
use crate::nurbs::srf_attach::CrossField;
use crate::nurbs::srf_basic::Surface;

/// The arc of the unit circle about the origin in `z = 0` from angle `a0` to `a1` (at most 120°)
/// as one rational quadratic Bézier piece on `[0, 1]`, its weights `(1, cos(Δ/2) c, c²)`: the same
/// arc for every `c > 0` (a Möbius reparametrisation), its end weights 1 and `c²`.
fn arc(a0: f64, a1: f64, c: f64) -> Curve {
    let at = |a: f64, w: f64, r: f64| {
        let (s, co) = det::sin_cos(a);
        CPoint::new(w * r * co, w * r * s, 0.0, w)
    };
    let half = (a1 - a0) / 2.0;
    let w1 = det::cos(half);
    let pts = vec![
        at(a0, 1.0, 1.0),
        at(a0 + half, w1 * c, 1.0 / w1),
        at(a1, c * c, 1.0),
    ];
    Curve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap()
}

fn vertex(d: Vec3, bisect: Option<Vec3>) -> Vertex {
    Vertex {
        d_free: d,
        fade: 0.25,
        bisect,
    }
}

/// The unit circle in three arcs of 120°, the last reweighted so its end weight is 4: walked
/// round from the anchor at angle 0, the last piece's rows there are `K = 4` times the first's. The
/// plate outside the circle is the neighbour (a plane, on the side's right), the free row inward.
/// At G1 and G2: `K` is 4; the anchor's common `T_1` (and `T_2`) is the first piece's start value
/// and `K` times it the last piece's end value, bit for bit; the two pieces' Euclidean point and
/// cross derivatives there agree; one plane all round, so nothing is faded; and every row has the
/// degree the same pieces have in an open run. The curve is one point at the anchor after `meet_at_wrap`. Then two faces
/// whose columns are one rational curve in scales `K` apart share it after the scaling, the
/// difference measured as rounding, not as `|K − 1|` times the column.
#[test]
fn a_closed_run_whose_weights_do_not_close_takes_k_at_its_anchor() {
    let third = 2.0 * std::f64::consts::PI / 3.0;
    let curves = [
        arc(0.0, third, 1.0),
        arc(third, 2.0 * third, 1.0),
        arc(2.0 * third, 3.0 * third, 2.0),
    ];
    for order in [1, 2] {
        let fields: Vec<CrossField> = curves
            .iter()
            .map(|c| plane(c, Vec3::Z, Sense::Reversed, order).unwrap())
            .collect();
        let pieces: Vec<Piece<'_>> = fields
            .iter()
            .enumerate()
            .map(|(i, field)| Piece {
                field,
                range: [0.0, 1.0],
                reversed: false,
                side_range: [i as f64, i as f64 + 1.0],
                joints: &[],
            })
            .collect();
        let inward = |a: f64| {
            let (s, c) = det::sin_cos(a);
            Vec3::new(-c, -s, 0.0) * 0.3
        };
        let vertices = [
            vertex(inward(0.0), None),
            vertex(inward(third), None),
            vertex(inward(2.0 * third), None),
            vertex(inward(0.0), None),
        ];
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let plan = closed_side_plan(&side, None).unwrap();
        let k = plan.wrap().unwrap();
        assert!((k - 4.0).abs() <= 1e-15, "K = {k}");
        let mut made = side_rows(&plan, [None, None], None).unwrap();
        assert!(!made.faded, "one plane round the loop: nothing fades");
        meet_at_vertices(&mut made.pieces).unwrap();
        meet_at_wrap(&mut made.pieces, k).unwrap();
        let t = &made.pieces;
        for j in 1..=order {
            let first = *t[0].rows[j].cpts().first().unwrap();
            let last = *t[2].rows[j].cpts().last().unwrap();
            assert_eq!(
                last,
                times(first, k),
                "G{order}: T_{j} at the anchor, each in its own scale"
            );
        }
        let p_first = *t[0].rows[0].cpts().first().unwrap();
        let p_last = *t[2].rows[0].cpts().last().unwrap();
        assert_eq!(
            p_first,
            times(p_last, 1.0 / k),
            "the curve one point at the anchor"
        );
        let [s0, d0, e0] = euclidean_jet(&t[0].rows, 0.0).unwrap();
        let [s1, d1, e1] = euclidean_jet(&t[2].rows, 3.0).unwrap();
        assert!((s0 - s1).length() <= 1e-14, "{s0:?} against {s1:?}");
        assert!((d0 - d1).length() <= 1e-14, "{d0:?} against {d1:?}");
        assert!((e0 - e1).length() <= 1e-12, "{e0:?} against {e1:?}");
        assert!(
            d0.x < 0.0,
            "the cross derivative leaves the plate inward: {d0:?}"
        );
        // the same pieces as an open side: the same degrees, the closed run adds none
        let open = side_targets(&side, None).unwrap();
        for (a, b) in open.pieces.iter().zip(t) {
            for (ra, rb) in a.rows.iter().zip(&b.rows) {
                assert_eq!(ra.degree(), rb.degree());
            }
        }
    }
    let k = 4.0;
    // the wrap pair: `before`'s last column is `k` times `after`'s first, which is off by rounding
    let col = [
        CPoint::new(1.0, 0.0, 0.0, 1.0),
        CPoint::new(0.5, 0.0, 0.25, 0.5),
    ];
    let far = [
        CPoint::new(2.0, 1.0, 0.0, 1.0),
        CPoint::new(2.0, 1.0, 1.0, 1.0),
    ];
    let net_before = vec![far.to_vec(), col.iter().map(|c| times(*c, k)).collect()];
    let nudged: Vec<CPoint> = col
        .iter()
        .map(|c| CPoint::new(c.x * (1.0 + 1e-15), c.y, c.z, c.w))
        .collect();
    let net_after = vec![nudged, far.to_vec()];
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    let before = Surface::new(net_before, 1, 1, knots.clone(), knots.clone()).unwrap();
    let mut after = Surface::new(net_after, 1, 1, knots.clone(), knots).unwrap();
    let mismatch = share_column_scaled(&before, &mut after, k).unwrap();
    assert!(mismatch <= 1e-14, "measured after the scaling: {mismatch}");
    for (j, c) in col.iter().enumerate() {
        assert_eq!(after.cpt(0, j).unwrap(), times(times(*c, k), 1.0 / k));
    }
}

/// The kink's bisector. G0: the square corner `t_- = x`, `t_+ = y` with the area
/// along `z` gives `(−1, 1)/√2`; the L's inner corner `t_- = x`, `t_+ = −y` gives `(1, 1)/√2`; a
/// smooth point along `x` gives `y`, the loop's inside. G1: two edges of the plane `z = 0` meeting
/// at a square corner, the plate on their right, the free row leaving both but not along the
/// bisector: at a kink both pieces' cross derivative at the vertex is the bisector `(−1, 1)/√2`
/// times the free row's length; at an ordinary vertex it is not.
#[test]
fn a_kink_takes_the_bisector_at_g0_and_g1() {
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let near = |a: Vec3, b: Vec3| (a - b).length() <= 1e-15;
    assert!(near(
        kink_bisector(Vec3::X, Vec3::Y, Vec3::Z).unwrap(),
        Vec3::new(-r, r, 0.0)
    ));
    assert!(near(
        kink_bisector(Vec3::X, -Vec3::Y, Vec3::Z).unwrap(),
        Vec3::new(r, r, 0.0)
    ));
    assert!(near(
        kink_bisector(Vec3::X, Vec3::X, Vec3::Z).unwrap(),
        Vec3::Y
    ));
    // a straight edge from `a` to `b`, cubic
    let line = |a: Vec3, b: Vec3| {
        let pts = (0..4)
            .map(|i| CPoint::from_point(a + (b - a) * (f64::from(i) / 3.0)))
            .collect();
        Curve::new(pts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap()
    };
    let a = line(Vec3::new(-1.0, 0.0, 0.0), Vec3::ZERO);
    let b = line(Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0));
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 1).unwrap();
    let fb = plane(&b, Vec3::Z, Sense::Reversed, 1).unwrap();
    let pieces = [
        Piece {
            field: &fa,
            range: [0.0, 1.0],
            reversed: false,
            side_range: [0.0, 1.0],
            joints: &[],
        },
        Piece {
            field: &fb,
            range: [0.0, 1.0],
            reversed: false,
            side_range: [1.0, 2.0],
            joints: &[],
        },
    ];
    let free = Vec3::new(-0.2, 1.0, 0.0);
    let cross_at_vertex = |bisect: Option<Vec3>| {
        let vertices = [vertex(free, None), vertex(free, bisect), vertex(free, None)];
        let side = SideInput {
            pieces: &pieces,
            order: 1,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let t = side_targets(&side, None).unwrap().pieces;
        [
            euclidean_jet(&t[0].rows, 1.0).unwrap()[1],
            euclidean_jet(&t[1].rows, 1.0).unwrap()[1],
        ]
    };
    let want = Vec3::new(-r, r, 0.0) * free.length();
    for d in cross_at_vertex(Some(Vec3::new(-r, r, 0.0))) {
        assert!((d - want).length() <= 1e-14, "{d:?} against {want:?}");
    }
    for d in cross_at_vertex(None) {
        assert!(
            (d - want).length() > 0.1,
            "an ordinary vertex keeps the free row: {d:?}"
        );
    }
}
