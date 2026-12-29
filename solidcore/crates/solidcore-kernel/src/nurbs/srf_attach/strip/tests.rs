//! The exact strip faces: a rational G2 side holds its targets and keeps its far rows (in the
//! edge's homogeneous scale), two faces
//! of a side keep their shared column through a halving, weights force a halving and past the
//! bound a refusal, an order change eases to the lower face's jet and meets it C2, three order
//! classes round a scaled anchor halve together, the corner block keeps both edges and their
//! owners, and the copies to and from `solidcore-nurbs` are exact.

use super::*;
use crate::error::SolidError;
use crate::math::Vec3;
use crate::nurbs::knots::Side;
use crate::nurbs::srf_attach::FieldKind;
use std::f64::consts::FRAC_1_SQRT_2;

/// Bézier knots of degree 2 on `[0, 1]`.
const BEZ2: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
/// Bézier knots of degree 1 on `[0, 1]`.
const BEZ1: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// A non-rational bicubic Bézier face on `[u0, u1] x [0, 1]`, control point `(i, j)` at
/// `(x, j / 2, 0.1 x j)` with `x = u0 + (u1 - u0) i / 3` (so faces side by side share a column).
fn bicubic(u0: f64, u1: f64) -> Surface {
    let net: Vec<Vec<CPoint>> = (0..4)
        .map(|i| {
            let x = u0 + (u1 - u0) * (f64::from(i) / 3.0);
            (0..4)
                .map(|j| {
                    let y = f64::from(j);
                    CPoint::from_point(Vec3::new(x, y * 0.5, 0.1 * x * y))
                })
                .collect()
        })
        .collect();
    let knots = |a: f64, b: f64| vec![a, a, a, a, b, b, b, b];
    Surface::new(net, 3, 3, knots(u0, u1), knots(0.0, 1.0)).unwrap()
}

/// A curve from homogeneous control points `(wx, wy, wz, w)`.
fn curve(cps: &[[f64; 4]], p: usize, knots: &[f64]) -> Curve {
    let pw = cps
        .iter()
        .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
        .collect();
    Curve::new(pw, p, knots.to_vec()).unwrap()
}

fn piece(range: [f64; 2], rows: Vec<Curve>) -> PieceTargets {
    PieceTargets {
        range,
        rows,
        kind: FieldKind::Iso,
    }
}

fn bits(c: CPoint) -> [u64; 4] {
    c.to_array().map(f64::to_bits)
}

fn side(t: f64, hi: f64) -> Side {
    if t >= hi {
        Side::Right
    } else {
        Side::Left
    }
}

/// The numerator `(wx, wy, wz)` and the denominator `(w, 0, 0)` of a rational surface, each a
/// non-rational surface: their derivatives are the homogeneous ones.
fn split_surface(s: &Surface) -> (Surface, Surface) {
    let (p, q) = s.degrees();
    let part = |f: &dyn Fn(CPoint) -> Vec3| {
        let net = s
            .cpts()
            .into_iter()
            .map(|r| r.into_iter().map(|c| CPoint::from_point(f(c))).collect())
            .collect();
        Surface::new(net, p, q, s.u_knots().to_vec(), s.v_knots().to_vec()).unwrap()
    };
    let num = part(&|c| Vec3::new(c.x, c.y, c.z));
    let den = part(&|c| Vec3::new(c.w, 0.0, 0.0));
    (num, den)
}

/// `∂^l S^h / ∂v^l` at `(u, v)`, `l = 0..=2`.
fn across(s: &Surface, u: f64, v: f64) -> Vec<[f64; 4]> {
    let (num, den) = split_surface(s);
    let r = s.parameter_bounds();
    let (su, sv) = (side(u, r.ur), side(v, r.vt));
    let a = num.derivs(u, v, su, sv, false, 0, 2).unwrap();
    let b = den.derivs(u, v, su, sv, false, 0, 2).unwrap();
    (0..=2)
        .map(|l| [a[0][l].x, a[0][l].y, a[0][l].z, b[0][l].x])
        .collect()
}

/// `T^h(u)` of a rational curve.
fn at(c: &Curve, u: f64) -> [f64; 4] {
    let (p, k) = (c.degree(), c.knots().to_vec());
    let part = |f: &dyn Fn(&CPoint) -> Vec3| {
        let pw = c.cpts().iter().map(|x| CPoint::from_point(f(x))).collect();
        Curve::new(pw, p, k.clone()).unwrap()
    };
    let num = part(&|x| Vec3::new(x.x, x.y, x.z));
    let den = part(&|x| Vec3::new(x.w, 0.0, 0.0));
    let hi = c.param_bounds().1;
    let ev = |c: &Curve| c.derivs(u, side(u, hi), 0).unwrap()[0];
    let (n, d) = (ev(&num), ev(&den));
    [n.x, n.y, n.z, d.x]
}

fn close(a: [f64; 4], b: [f64; 4], tol: f64) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tol)
}

/// A rational quadratic target (a quarter circle of radius 3) with hand-made homogeneous `T_1`
/// and `T_2`, on a bicubic strip at G2: the side's homogeneous derivatives across are `T_0`,
/// `T_1`, `T_2`; rows 3 to 5 are the face's times the edge's weight `w(u)` (its homogeneous
/// factor, module notes), raised across, bit for bit; the far side is the same surface, its
/// homogeneous derivatives `w(u)` times the face's.
#[test]
fn a_rational_g2_side_holds_its_targets_and_keeps_its_far_rows() {
    let face = bicubic(0.0, 1.0);
    let s = FRAC_1_SQRT_2;
    let t0 = [
        [3.0, 0.0, 0.0, 1.0],
        [3.0 * s, 3.0 * s, 0.0, s],
        [0.0, 3.0, 0.0, 1.0],
    ];
    let t1 = [
        [0.0, 0.0, 1.0, 0.2],
        [0.1, 0.0, 1.0, -0.1],
        [0.0, 0.1, 1.0, 0.3],
    ];
    let t2 = [
        [0.5, 0.0, 0.3, 0.1],
        [0.0, 0.2, -0.1, 0.0],
        [0.1, 0.1, 0.2, -0.2],
    ];
    let targets = [t0, t1, t2].map(|cps| curve(&cps, 2, &BEZ2));
    let pieces = [piece([0.0, 1.0], targets.to_vec())];
    let out = exact_side(std::slice::from_ref(&face), &pieces, 2, None).unwrap();
    assert_eq!(out.halvings, 0);
    let got = &out.faces[0];
    // the face times the quadratic weight along u: degree 3 + 2
    assert_eq!(got.degrees(), (5, 5));

    let mut lifted = face;
    lifted.non_rat_to_rat();
    let w = edge_scale(&targets[0]).unwrap().unwrap();
    let scaled = times_along_u(&lifted, &w, OP).unwrap();
    let raised = elevate_degree(&scaled, 2, Direction::V).unwrap();
    for k in 0..30 {
        let u = f64::from(k) / 29.0;
        let edge = across(got, u, 0.0);
        for (l, t) in targets.iter().enumerate() {
            assert!(
                close(edge[l], at(t, u), 1e-12),
                "T_{l} at {u}: {:?}",
                edge[l]
            );
        }
        // w(u), the edge's weight there
        let wu = at(&targets[0], u)[3];
        let (far, before) = (across(got, u, 1.0), across(&lifted, u, 1.0));
        for (l, (x, y)) in far.iter().zip(&before).enumerate() {
            assert!(
                close(*x, (*y).map(|c| c * wu), 1e-11),
                "far side, order {l} at {u}"
            );
        }
    }
    for j in 0..=got.n() {
        for i in 3..=5 {
            let (a, b) = (got.cpt(j, i).unwrap(), raised.cpt(j, i).unwrap());
            assert_eq!(bits(a), bits(b), "row {i}, column {j}");
        }
    }
}

/// Two faces of one side meeting at `u = 1`, their targets agreeing there: the first's quadratic
/// (raised), the second's cubic with a knot at 1.5 (inserted into its face). Their shared column is
/// the same bit for bit after the side is made exact at G1, with and without a halving that the
/// first face's weights force.
#[test]
fn two_faces_of_a_side_share_their_column_through_a_halving() {
    let knots_b: [f64; 9] = [1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
    let edge_a = [
        [0.0, 0.0, 0.0, 1.0],
        [0.5, -0.2, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    let edge_b = [
        [1.0, 0.0, 0.0, 1.0],
        [1.2, -0.1, 0.0, 1.0],
        [1.5, 0.0, 0.1, 1.0],
        [1.8, 0.1, 0.0, 1.0],
        [2.0, 0.0, 0.0, 1.0],
    ];
    let lean_b = [
        [0.1, 0.5, 0.0, 0.0],
        [0.0, 0.5, 0.0, 0.0],
        [0.0, 0.6, 0.0, 0.0],
        [0.0, 0.5, 0.1, 0.0],
        [0.0, 0.5, 0.0, 0.0],
    ];
    for (w, halvings) in [(0.0, 0), (-10.0, 1)] {
        let lean_a = [
            [0.0, 0.5, 0.1, 0.0],
            [0.0, 0.5, 0.2, w],
            [0.1, 0.5, 0.0, 0.0],
        ];
        let a = vec![curve(&edge_a, 2, &BEZ2), curve(&lean_a, 2, &BEZ2)];
        let b = vec![curve(&edge_b, 3, &knots_b), curve(&lean_b, 3, &knots_b)];
        let faces = [bicubic(0.0, 1.0), bicubic(1.0, 2.0)];
        let pieces = [piece([0.0, 1.0], a), piece([1.0, 2.0], b)];
        let out = exact_side(&faces, &pieces, 1, None).unwrap();
        assert_eq!(out.halvings, halvings, "weight {w}");
        let (fa, fb) = (&out.faces[0], &out.faces[1]);
        assert_eq!(fa.m(), fb.m());
        for i in 0..=fa.m() {
            let (x, y) = (fa.cpt(fa.n(), i).unwrap(), fb.cpt(0, i).unwrap());
            assert_eq!(bits(x), bits(y), "row {i}, weight {w}");
        }
    }
}

/// `T_1` with weight `-a` all along: at G1 (`m = 4`) row 1's weight is `1 - a t / 4` on a first
/// span `t`. For `a = 10` two halvings make every weight positive; `a = 1e30` would need about a
/// hundred, past the bound, and is refused.
#[test]
fn weights_force_a_halving_and_past_the_bound_a_refusal() {
    let line = |a: f64| {
        let edge = curve(&[[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]], 1, &BEZ1);
        let lean = curve(&[[0.0, 0.0, 1.0, -a], [0.0, 0.0, 1.0, -a]], 1, &BEZ1);
        [piece([0.0, 1.0], vec![edge, lean])]
    };
    let out = exact_side(&[bicubic(0.0, 1.0)], &line(10.0), 1, None).unwrap();
    assert_eq!(out.halvings, 2);
    for row in out.faces[0].cpts() {
        for c in row {
            assert!(c.w > 0.0, "{c:?}");
        }
    }
    let refused = exact_side(&[bicubic(0.0, 1.0)], &line(1e30), 1, None);
    assert!(
        matches!(refused, Err(SolidError::InvalidInput { reason, .. }) if reason == WEIGHT_BOUND),
        "{refused:?}"
    );
}

/// `a x + b y`, coordinate by coordinate.
fn lin(a: f64, x: [f64; 4], b: f64, y: [f64; 4]) -> [f64; 4] {
    [0, 1, 2, 3].map(|i| a * x[i] + b * y[i])
}

/// The Euclidean derivatives `∂_u^a ∂_v^b S`, `a, b <= 2`, at `(u, v)` from the side `su` along
/// `u`.
fn partials(s: &Surface, u: f64, v: f64, su: Side) -> Vec<Vec<Vec3>> {
    let r = s.parameter_bounds();
    s.derivs(u, v, su, side(v, r.vt), false, 2, 2).unwrap()
}

/// Per-edge orders: a G2 face on `[0, 2]` (a cage knot at 1) and a
/// G0 face on `[2, 3]` along one straight edge, the order dropping at `u = 2`, the ease ending on
/// the knot at 1. The G0 face holds `T_0`; the G2 face holds `T_0` all along and `T_1`, `T_2`
/// exactly on `[0, 1]`; over `[1, 2]` its rows are its targets plus the quintic Hermite ease of
/// the residuals `r_k` of the lower face's jet extended to second order (checked at the ease's
/// middle against the Bernstein form), C2 at the ease's end; and across the vertex's column the
/// two faces meet C2 (every partial up to second order, so the normal and the curvature, the
/// same both sides), the column one, bit for bit. With a band (an adjacent
/// side's thin band ends its corner face at `u = 1/4` on the higher face), the targets are
/// regrouped onto the band's faces (`targets::regrouped`) and made exact with the same ease, ending
/// on the saved cage's line at 1: the two faces are the higher face above, cut (every partial to
/// second order at stations, to the bound above), and share their column at 1/4 bit for bit.
#[test]
fn an_order_change_eases_to_the_lower_jet_and_meets_it_c2() {
    let high = insert_knot(&bicubic(0.0, 2.0), 1.0, 1, Direction::U).unwrap();
    let low = bicubic(2.0, 3.0);
    let k2 = [0.0, 0.0, 0.0, 2.0, 2.0, 2.0];
    let th = [
        curve(
            &[
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
            ],
            2,
            &k2,
        ),
        curve(
            &[
                [0.0, 0.5, 0.2, 0.0],
                [0.0, 0.6, 0.1, 0.0],
                [0.1, 0.5, 0.0, 0.0],
            ],
            2,
            &k2,
        ),
        curve(
            &[
                [0.0, 0.0, 0.3, 0.0],
                [0.1, 0.0, 0.0, 0.0],
                [0.0, 0.2, 0.0, 0.0],
            ],
            2,
            &k2,
        ),
    ];
    let tl = curve(
        &[[2.0, 0.0, 0.0, 1.0], [3.0, 0.0, 0.0, 1.0]],
        1,
        &[2.0, 2.0, 3.0, 3.0],
    );
    let pieces = [
        piece([0.0, 2.0], th.to_vec()),
        piece([2.0, 3.0], vec![tl.clone()]),
    ];
    let drop = OrderDrop {
        before: 0,
        after: 1,
        scale: 1.0,
        ease_end: (0, 1.0),
    };
    let out = exact_side_orders(
        &[high.clone(), low.clone()],
        &pieces,
        &[2, 0],
        &[drop],
        None,
    )
    .unwrap();
    assert_eq!(out.halvings, 0);
    let (fh, fl) = (&out.faces[0], &out.faces[1]);
    assert_eq!((fh.q(), fl.q()), (5, 5), "one degree across, the highest");
    assert_eq!(fh.v_knots(), fl.v_knots(), "one knot vector across");
    for k in 0..=20 {
        let x = f64::from(k) / 20.0;
        let u = 2.0 + x;
        assert!(close(across(fl, u, 0.0)[0], at(&tl, u), 1e-11), "G0 at {u}");
        let u = 2.0 * x;
        let got = across(fh, u, 0.0);
        assert!(close(got[0], at(&th[0], u), 1e-11), "T_0 at {u}");
        if u <= 1.0 {
            for l in 1..=2 {
                assert!(close(got[l], at(&th[l], u), 1e-11), "T_{l} at {u}");
            }
        }
    }
    // the ease at its middle (x = 1/2 from the vertex, u = 1.5): the lower face is the polynomial
    // (u, 1.5 v, 0.3 u v), so in x = 2 - u its J_1 = (0, 1.5, 0.6 - 0.3 x, 0) and J_2 = 0; the
    // targets' jets in x at the vertex from their Bézier points
    let lower_jet = [
        [[0.0, 1.5, 0.6, 0.0], [0.0, 0.0, -0.3, 0.0], [0.0; 4]],
        [[0.0; 4]; 3],
    ];
    for (l, jet) in (1..=2).zip(lower_jet) {
        let p = th[l].cpts();
        let [p0, p1, p2] = [p[0], p[1], p[2]].map(|c| [c.x, c.y, c.z, c.w]);
        let t_jet = [
            p2,
            lin(1.0, p1, -1.0, p2),
            lin(0.5, lin(1.0, p0, 1.0, p2), -1.0, p1),
        ];
        let [r0, r1, r2] = [0, 1, 2].map(|k| lin(1.0, jet[k], -1.0, t_jet[k]));
        let b1 = lin(1.0, r0, 0.2, r1);
        let b2 = lin(1.0, lin(1.0, r0, 0.4, r1), 0.05, r2);
        let ease = lin(1.0, lin(1.0 / 32.0, r0, 5.0 / 32.0, b1), 10.0 / 32.0, b2);
        let want = lin(1.0, at(&th[l], 1.5), 1.0, ease);
        assert!(
            close(across(fh, 1.5, 0.0)[l], want, 1e-11),
            "the ease of T_{l} at its middle: {:?} {want:?}",
            across(fh, 1.5, 0.0)[l]
        );
        assert!(r0.iter().any(|x| x.abs() > 0.05), "a real ease of T_{l}");
    }
    // C2 at the ease's end and across the vertex's column, every partial to second order
    for t in [0.0, 0.25, 0.5, 1.0] {
        for (u, a, b) in [(1.0, fh, fh), (2.0, fh, fl)] {
            let (l, r) = (
                partials(a, u, t, Side::Right),
                partials(b, u, t, Side::Left),
            );
            for i in 0..=2 {
                for j in 0..=2 - i {
                    let d = (l[i][j] - r[i][j]).length();
                    assert!(d < 1e-9, "∂u^{i} ∂v^{j} at ({u}, {t}): {d}");
                }
            }
            let (nl, nr) = (l[1][0].cross(l[0][1]), r[1][0].cross(r[0][1]));
            let sin = nl.cross(nr).length() / (nl.length() * nr.length());
            assert!(sin < 1e-9, "the normals at ({u}, {t}) part by {sin}");
        }
    }
    for i in 0..=fh.m() {
        let (x, y) = (fh.cpt(fh.n(), i).unwrap(), fl.cpt(0, i).unwrap());
        assert_eq!(bits(x), bits(y), "row {i} of the shared column");
    }
    assert!(out.drop_mismatch < 1e-12, "{}", out.drop_mismatch);

    // a band's corner face on [0, 1/4] of the higher face
    let cut = 0.25;
    let patch = |a: f64, b: f64| {
        crate::nurbs::srf_tool::p1::extract_patch(
            &high,
            crate::nurbs::geom::Rectangle::new(a, b, 0.0, 1.0),
        )
        .unwrap()
    };
    let banded =
        crate::nurbs::srf_attach::targets::regrouped(&pieces, &[0.0, cut, 2.0, 3.0]).unwrap();
    let drop = OrderDrop {
        before: 1,
        after: 2,
        scale: 1.0,
        ease_end: (1, 1.0),
    };
    let faces = [patch(0.0, cut), patch(cut, 2.0), low];
    let band = exact_side_orders(&faces, &banded, &[2, 2, 0], &[drop], None).unwrap();
    let [b0, b1, _] = &band.faces[..] else {
        panic!("three faces")
    };
    for t in [0.0, 0.25, 0.5, 1.0] {
        // inside the higher face, each station read from inside the face that holds it
        for k in 1..16 {
            let u = 2.0 * f64::from(k) / 16.0;
            let (face, su) = if u < cut {
                (b0, Side::Right)
            } else {
                (b1, Side::Left)
            };
            let (got, want) = (partials(face, u, t, su), partials(fh, u, t, su));
            for i in 0..=2 {
                for j in 0..=2 - i {
                    let d = (got[i][j] - want[i][j]).length();
                    assert!(d < 1e-9, "band: ∂u^{i} ∂v^{j} at ({u}, {t}): {d}");
                }
            }
        }
    }
    for i in 0..=b0.m() {
        let (x, y) = (b0.cpt(b0.n(), i).unwrap(), b1.cpt(0, i).unwrap());
        assert_eq!(bits(x), bits(y), "band: row {i} of the column at {cut}");
    }
}

/// Three order classes round a closed run (G1, G0, G2 faces on `[0, 1]`, `[1, 2]`, `[2, 3]`, the
/// last's homogeneous columns `K` times the first's at the anchor: its edge's weight runs from 1 to
/// `K`), with a weight of the G1 face's `T_1` that forces a halving: every drop's column is the
/// lower face's, bit for bit (times `K` at the anchor), the copies' differences rounding, and
/// every weight positive.
#[test]
fn three_orders_round_a_scaled_anchor_halve_together() {
    let k = 1.5;
    let ring: [[f64; 2]; 9] = [
        [2.0, 0.0],
        [2.0, 1.0],
        [1.0, 2.0],
        [0.0, 2.0],
        [-1.0, 2.0],
        [-2.0, 1.0],
        [-2.0, 0.0],
        [-1.0, -1.0],
        [1.0, -1.0],
    ];
    let col = |c: usize, j: usize| {
        let [x, y] = ring[c % 9];
        let f = 1.0 + 0.25 * j as f64;
        [x * f, y * f, 0.3 * j as f64]
    };
    let face = |f: usize| {
        let net: Vec<Vec<CPoint>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let [x, y, z] = col(3 * f + i, j);
                        CPoint::from_point(Vec3::new(x, y, z))
                    })
                    .collect()
            })
            .collect();
        let (a, b) = (f as f64, f as f64 + 1.0);
        let knots = vec![a, a, a, a, b, b, b, b];
        Surface::new(
            net,
            3,
            3,
            knots,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap()
    };
    let edge = |f: usize| {
        let pts: Vec<[f64; 4]> = (0..4)
            .map(|i| {
                let [x, y, z] = col(3 * f + i, 0);
                [x, y, z, 1.0]
            })
            .collect();
        let (a, b) = (f as f64, f as f64 + 1.0);
        curve(&pts, 3, &[a, a, a, a, b, b, b, b])
    };
    let bez2 = |a: f64| [a, a, a, a + 1.0, a + 1.0, a + 1.0];
    let a0 = [0.1, 0.2, 1.0, 0.0];
    let t0 = vec![
        edge(0),
        curve(
            &[a0, [0.0, 0.0, 1.0, -10.0], [0.0, 0.1, 1.0, 0.0]],
            2,
            &bez2(0.0),
        ),
    ];
    let t1 = vec![edge(1)];
    let [x6, y6, z6] = col(6, 0);
    let [x0, y0, z0] = col(0, 0);
    let t2 = vec![
        curve(
            &[[x6, y6, z6, 1.0], [k * x0, k * y0, k * z0, k]],
            1,
            &[2.0, 2.0, 3.0, 3.0],
        ),
        curve(
            &[
                [0.0, 0.3, 1.0, 0.0],
                [0.0, 0.2, 1.0, 0.0],
                a0.map(|x| k * x),
            ],
            2,
            &bez2(2.0),
        ),
        curve(
            &[
                [0.0, 0.0, 0.5, 0.0],
                [0.1, 0.0, 0.0, 0.0],
                [0.0, 0.2, 0.1, 0.0],
            ],
            2,
            &bez2(2.0),
        ),
    ];
    let pieces = [
        piece([0.0, 1.0], t0),
        piece([1.0, 2.0], t1),
        piece([2.0, 3.0], t2),
    ];
    let drops = [
        OrderDrop {
            before: 0,
            after: 1,
            scale: 1.0,
            ease_end: (0, 0.0),
        },
        OrderDrop {
            before: 1,
            after: 2,
            scale: 1.0,
            ease_end: (2, 3.0),
        },
        OrderDrop {
            before: 2,
            after: 0,
            scale: 1.0 / k,
            ease_end: (2, 2.0),
        },
    ];
    let faces = [face(0), face(1), face(2)];
    let out = exact_side_orders(&faces, &pieces, &[1, 0, 2], &drops, None).unwrap();
    assert!(out.halvings >= 1, "the G1 face's weight halves every face");
    let [f0, f1, f2] = [&out.faces[0], &out.faces[1], &out.faces[2]];
    assert!(f0.q() == 5 && f1.q() == 5 && f2.q() == 5);
    assert!(f0.v_knots() == f1.v_knots() && f1.v_knots() == f2.v_knots());
    for f in &out.faces {
        for row in f.cpts() {
            for c in row {
                assert!(c.w > 0.0, "{c:?}");
            }
        }
    }
    for i in 0..=f0.m() {
        let (a, b) = (f0.cpt(f0.n(), i).unwrap(), f1.cpt(0, i).unwrap());
        assert_eq!(bits(a), bits(b), "G1 to G0, row {i}");
        let (a, b) = (f1.cpt(f1.n(), i).unwrap(), f2.cpt(0, i).unwrap());
        assert_eq!(bits(a), bits(b), "G0 to G2, row {i}");
        // the copy's factor, the anchor's scale taken the other way, as the drop gives it
        let to = 1.0 / (1.0 / k);
        let c = f0.cpt(0, i).unwrap();
        let scaled = CPoint::new(c.x * to, c.y * to, c.z * to, c.w * to);
        assert_eq!(
            bits(f2.cpt(f2.n(), i).unwrap()),
            bits(scaled),
            "the anchor, row {i}"
        );
    }
    assert!(out.drop_mismatch < 1e-9, "{}", out.drop_mismatch);
}

/// A bicubic Bézier face on the unit square, control point `(i, j)` at `f(i, j)`.
fn square(f: &dyn Fn(f64, f64) -> [f64; 3]) -> Surface {
    let net = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| {
                    let [x, y, z] = f(f64::from(i), f64::from(j));
                    CPoint::from_point(Vec3::new(x, y, z))
                })
                .collect()
        })
        .collect();
    let k = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    Surface::new(net, 3, 3, k.clone(), k).unwrap()
}

/// A corner face as side `a` (rows) and side `b` (columns, with a knot more along `u`) left it:
/// the block keeps `a`'s edge and `b`'s edge (G0 on both sides), takes `Q_00` and the overlap's
/// inner entries from the winner (the lower order, `a` on a tie) and reports the versions'
/// largest difference there. The inner block is not the translational patch `Q_i0 + Q_0j - Q_00`.
#[test]
fn a_corner_block_keeps_both_edges_and_the_winners_overlap() {
    let a = square(&|i, j| [i, j, 0.1 * i * j]);
    let b_with = |corner: f64| {
        let b = square(&|i, j| {
            let z = if i == 0.0 && j == 0.0 {
                corner
            } else {
                0.3 * i - 0.05 * j * j
            };
            [i, j, z]
        });
        insert_knot(&b, 0.4, 1, Direction::U).unwrap()
    };
    let point = |s: &Surface, u: f64, v: f64| {
        let d = s.derivs(u, v, side(u, 1.0), side(v, 1.0), false, 0, 0);
        d.unwrap()[0][0]
    };

    let b = b_with(0.0);
    let (ka, kb) = (1, 2);
    let made = corner_block(&a, &b, &a, ka, kb, [None, None]).unwrap();
    let r = &made.surface;
    for k in 0..30 {
        let t = f64::from(k) / 29.0;
        let gap_a = (point(r, t, 0.0) - point(&a, t, 0.0)).length();
        let gap_b = (point(r, 0.0, t) - point(&b, 0.0, t)).length();
        assert!(gap_a < 1e-12 && gap_b < 1e-12, "at {t}: {gap_a}, {gap_b}");
    }
    // the versions on the common refinement: a with b's knot along u
    let a_ref = insert_knots(&a, &[0.4], Direction::U).unwrap();
    let mut want = 0.0f64;
    for i in 0..=ka {
        for j in 0..=kb {
            let (x, y) = (a_ref.cpt(j, i).unwrap(), b.cpt(j, i).unwrap());
            want = want
                .max((x.x - y.x).abs() + (x.y - y.y).abs() + (x.z - y.z).abs() + (x.w - y.w).abs());
            if i >= 1 && j >= 1 {
                // a has the lower order: its entries
                assert_eq!(bits(r.cpt(j, i).unwrap()), bits(x), "({i}, {j})");
            }
        }
    }
    assert_eq!(made.mismatch.to_bits(), want.to_bits());

    let b = b_with(0.5);
    let lower_a = corner_block(&a, &b, &a, 1, 2, [None, None])
        .unwrap()
        .surface;
    let lower_b = corner_block(&a, &b, &a, 2, 1, [None, None])
        .unwrap()
        .surface;
    let tie = corner_block(&a, &b, &a, 2, 2, [None, None])
        .unwrap()
        .surface;
    assert_eq!(bits(lower_a.cpt(0, 0).unwrap()), bits(a.cpt(0, 0).unwrap()));
    assert_eq!(bits(lower_b.cpt(0, 0).unwrap()), bits(b.cpt(0, 0).unwrap()));
    assert_eq!(bits(tie.cpt(0, 0).unwrap()), bits(a.cpt(0, 0).unwrap()));
    for i in 1..=b.m() {
        assert_eq!(bits(lower_a.cpt(0, i).unwrap()), bits(b.cpt(0, i).unwrap()));
    }
    // b the winner: its inner overlap entries
    for i in 1..=2 {
        assert_eq!(bits(lower_b.cpt(1, i).unwrap()), bits(b.cpt(1, i).unwrap()));
    }
}

/// A rational tensor copied to the kernel's surface, to a NURBS surface and back: every
/// homogeneous coordinate and knot unchanged.
#[test]
fn tensor_and_nurbs_copies_are_exact() {
    let ctrl: Vec<HPoint> = (0..6)
        .map(|k| {
            let k = f64::from(k);
            HPoint {
                x: k,
                y: 0.5 * k * k,
                z: 1.0 - k,
                w: 1.0 + 0.25 * k,
            }
        })
        .collect();
    let t = Tensor {
        degree: [2, 1],
        knots: [BEZ2.to_vec(), BEZ1.to_vec()],
        ctrl: ctrl.clone(),
    };
    let s = surface_from_tensor(&t).unwrap();
    assert_eq!(s.degrees(), (2, 1));
    for j in 0..2 {
        for i in 0..3 {
            let h = ctrl[j * 3 + i];
            assert_eq!(s.cpt(i, j).unwrap().to_array(), [h.x, h.y, h.z, h.w]);
        }
    }
    let n = nurbs_from_surface(&s).unwrap();
    assert_eq!(n.homogeneous(), &ctrl[..]);
    assert_eq!(surface_from_nurbs(&n).unwrap(), s);
}

/// A target of degree 2 with a knot a rounding below and one a rounding above its knot at 0.5, a
/// knot of the face: one of them moves onto it, and the other stays, as three copies would let the
/// target jump there. Two copies a rounding above move together or not at all, and where they stay,
/// so does a knot farther out, which would pass them. Then every set of one to five knots within 4ε
/// of 0.5 the degree allows, for degrees 1 to 3: in order after, and no knot held more than its degree.
#[test]
fn knots_moved_onto_a_face_knot_never_pass_the_degree() {
    let e = f64::EPSILON;
    let moved = |p: usize, inner: &[f64]| {
        let knots = [&vec![0.0; p + 1][..], inner, &vec![1.0; p + 1][..]].concat();
        let cps: Vec<[f64; 4]> = (0..=inner.len() + p)
            .map(|i| [i as f64, 0.0, 0.0, 1.0])
            .collect();
        let mut c = curve(&cps, p, &knots);
        onto_knots(&mut c, &[0.0, 0.5, 1.0], KNOT_REACH);
        c.knots()[p + 1..p + 1 + inner.len()].to_vec()
    };
    assert_eq!(moved(2, &[0.5 - e, 0.5, 0.5 + e]), [0.5, 0.5, 0.5 + e]);
    assert_eq!(moved(2, &[0.5 + e, 0.5 + e]), [0.5, 0.5]);
    assert_eq!(moved(2, &[0.5, 0.5 + e, 0.5 + e]), [0.5, 0.5 + e, 0.5 + e]);
    let out = 0.5 - 2.0 * e;
    assert_eq!(moved(2, &[out, 0.5 - e, 0.5 - e]), [out, 0.5, 0.5]);
    assert_eq!(moved(1, &[out, 0.5 - e]), [out, 0.5]);
    let held = |k: &[f64]| {
        let count = |v: f64| k.iter().filter(|&&x| x == v).count();
        k.iter().map(|&v| count(v)).max().unwrap_or(0)
    };
    for p in 1..=3 {
        let mut sets: Vec<Vec<f64>> = vec![Vec::new()];
        for _ in 0..5 {
            let longer = |set: &Vec<f64>| {
                let from = set.last().copied().unwrap_or(0.0);
                (-4..=4)
                    .map(|k| 0.5 + f64::from(k) * e)
                    .filter(|&x| x >= from)
                    .map(|x| [&set[..], &[x]].concat())
                    .filter(|set| held(set) <= p)
                    .collect::<Vec<_>>()
            };
            sets = sets.iter().flat_map(longer).collect();
            for set in &sets {
                let after = moved(p, set);
                assert!(
                    after.windows(2).all(|w| w[0] <= w[1]) && held(&after) <= p,
                    "degree {p}: {set:?} gives {after:?}"
                );
            }
        }
    }
}
