//! The targets of a side: one value at a vertex where the neighbours agree (no residual, no fade
//! reported), a crease faded (G1 outside the fade, G0 at the vertex, the fade reported), `α > 0`
//! whatever the free row, the pieces' curves made one point at a vertex, the jet across a high
//! side, and no lean along the curve at a joint inside a piece. The corners are
//! [`super::super::corner`]'s tests.

use super::*;
use crate::nurbs::srf_attach::field::{plane, sphere, Sense};
use crate::nurbs::srf_attach::loops::closed_side_plan_orders;

/// A straight edge from `a` to `b`, cubic.
fn line(a: Vec3, b: Vec3) -> Curve {
    let pts = (0..4)
        .map(|i| {
            let t = f64::from(i) / 3.0;
            CPoint::from_point(a + (b - a) * t)
        })
        .collect();
    Curve::new(pts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap()
}

fn piece(field: &CrossField, u: [f64; 2]) -> Piece<'_> {
    Piece {
        field,
        range: [0.0, 1.0],
        reversed: false,
        side_range: u,
        joints: &[],
    }
}

fn vertex(d: Vec3) -> Vertex {
    Vertex {
        d_free: d,
        fade: 0.25,
        bisect: None,
    }
}

/// The Euclidean cross derivative of a piece at `u`.
fn cross(t: &PieceTargets, u: f64) -> Vec3 {
    euclidean_jet(&t.rows, u).unwrap()[1]
}

/// The two pieces' rows at their shared vertex, and the vertex's end values.
fn at_vertex(side: &SideInput<'_>) -> [EndValues; 2] {
    let rows: Vec<Rows> = side
        .pieces
        .iter()
        .map(|p| Rows::of(p, side.order).unwrap())
        .collect();
    let l = rows[0].end(true).unwrap();
    let r = rows[1].end(false).unwrap();
    let [a, b] = solve_vertex([Some(&l), Some(&r)], &side.vertices[1], side.order, false).unwrap();
    [a.unwrap(), b.unwrap()]
}

fn len4(c: CPoint) -> f64 {
    (c.x * c.x + c.y * c.y + c.z * c.z + c.w * c.w).sqrt()
}

/// Two edges on the plane z = 0 meeting at 120 degrees, the face beside them on their right:
/// both pieces' `T_1` end on one value at the vertex, the residual is rounding, and `T_1` is in
/// the plane and leaves it everywhere.
#[test]
fn a_vertex_inside_one_plane_has_one_value_and_no_residual() {
    let v = Vec3::ZERO;
    let a = line(Vec3::new(-1.0, 0.0, 0.0), v);
    let d = Vec3::new(0.5, 0.75f64.sqrt(), 0.0);
    let b = line(v, d);
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 2).unwrap();
    let fb = plane(&b, Vec3::Z, Sense::Reversed, 2).unwrap();
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let free = Vec3::new(-0.2, 1.0, 0.1);
    let vertices = [vertex(free), vertex(free), vertex(free)];
    for order in [1, 2] {
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let [l, r] = at_vertex(&side);
        let scale = len4(l.c1);
        assert!(len4(l.r1) <= 1e-14 * scale, "{:?}", l.r1);
        assert!(len4(r.r1) <= 1e-14 * scale, "{:?}", r.r1);
        if order == 2 {
            let scale = 1.0 + len4(l.c2);
            assert!(len4(l.r2) <= 1e-13 * scale, "{:?}", l.r2);
            assert!(len4(r.r2) <= 1e-13 * scale, "{:?}", r.r2);
        }
        let made = side_targets(&side, None).unwrap();
        assert!(!made.faded, "G{order}: one plane, no fade");
        let t = made.pieces;
        assert_eq!(t.len(), 2);
        let last = *t[0].rows[1].cpts().last().unwrap();
        let first = *t[1].rows[1].cpts().first().unwrap();
        assert_eq!(last, first);
        for (p, leave) in [(&t[0], Vec3::Y), (&t[1], Vec3::new(-d.y, d.x, 0.0))] {
            for i in 0..=20 {
                let u = p.range[0] + f64::from(i) / 20.0;
                let c = cross(p, u.min(p.range[1]));
                assert!(c.z.abs() <= 1e-14 * c.length(), "u = {u}: {c:?}");
                assert!(c.dot(leave) > 0.0, "u = {u}: {c:?}");
            }
        }
    }
}

/// A chain over a box's corner: the first edge has the top (z = 0) beside it, the second the
/// front (y = 0). `T_1` has one value at the corner, holds G1 exactly outside the fade on each
/// piece, and at the corner only G0: it leaves the front's plane there.
#[test]
fn a_crease_fades_to_g0_at_the_vertex_and_holds_g1_beyond() {
    let v = Vec3::ZERO;
    let a = line(Vec3::new(-1.0, 0.0, 0.0), v);
    let b = line(v, Vec3::new(0.0, 0.0, -1.0));
    // the top lies at y < 0 (on the edge's right), the front at x < 0
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 1).unwrap();
    let fb = plane(&b, Vec3::Y, Sense::Natural, 1).unwrap();
    let probe = |f: &CrossField| {
        let nu = f.n_u.as_ref().unwrap().cpts()[0];
        Vec3::new(nu.x, nu.y, nu.z)
    };
    assert!(probe(&fa).y < 0.0, "{:?}", probe(&fa));
    assert!(probe(&fb).x < 0.0, "{:?}", probe(&fb));
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let free = Vec3::new(1.0, 1.0, -0.5);
    let vertices = [vertex(free), vertex(free), vertex(free)];
    let side = SideInput {
        pieces: &pieces,
        order: 1,
        vertices: &vertices,
        corners: [false, false],
        lines: &[],
    };
    let made = side_targets(&side, None).unwrap();
    assert!(made.faded, "a crease fades");
    let t = made.pieces;
    let last = *t[0].rows[1].cpts().last().unwrap();
    let first = *t[1].rows[1].cpts().first().unwrap();
    assert_eq!(last, first);
    // G1 outside the fade: in the neighbour's plane, leaving it
    for i in 0..=15 {
        let u = 0.75 * f64::from(i) / 15.0;
        let c = cross(&t[0], u);
        assert!(c.z.abs() <= 1e-14 * c.length(), "u = {u}: {c:?}");
        assert!(c.y > 0.0, "u = {u}: {c:?}");
        let u = 1.25 + 0.75 * f64::from(i) / 15.0;
        let c = cross(&t[1], u);
        assert!(c.y.abs() <= 1e-14 * c.length(), "u = {u}: {c:?}");
        assert!(c.x > 0.0, "u = {u}: {c:?}");
    }
    // at the vertex only G0: the common value leaves the front's plane
    let c = cross(&t[1], 1.0);
    assert!(c.y.abs() > 0.1 * c.length(), "{c:?}");
}

/// A free row pointing into the neighbour is reflected, and one along the edge gives the leave
/// direction: either way `α > 0`, and `T_1` leaves everywhere.
#[test]
fn alpha_is_positive_whatever_the_free_row() {
    let a = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 1).unwrap();
    let pieces = [piece(&fa, [0.0, 1.0])];
    for (d0, d1) in [
        (Vec3::new(0.3, -1.0, 0.2), Vec3::new(-0.4, -2.0, 0.0)),
        (Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.5)),
    ] {
        let vertices = [vertex(d0), vertex(d1)];
        let side = SideInput {
            pieces: &pieces,
            order: 1,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let rows = Rows::of(&pieces[0], 1).unwrap();
        for (k, at_end) in [(0, false), (1, true)] {
            let e = rows.end(at_end).unwrap();
            let ends = if at_end {
                [Some(&e), None]
            } else {
                [None, Some(&e)]
            };
            let vals = solve_vertex(ends, &vertices[k], 1, false).unwrap();
            let x = vals.iter().flatten().next().unwrap();
            assert!(x.alpha > 0.0, "{x:?}");
        }
        let t = side_targets(&side, None).unwrap().pieces;
        for i in 0..=20 {
            let u = f64::from(i) / 20.0;
            let c = cross(&t[0], u);
            assert!(c.y > 0.0, "u = {u}: {c:?}");
        }
    }
    // a piece of a two-hundred-and-fiftieth of the side whose parameter starts slowly: the edge's
    // second derivative jumps along it, and the piece is too short for the jump to be made up in it
    let cubic = |x: [f64; 4]| {
        let pts = x.map(|x| CPoint::from_point(Vec3::new(x, 0.0, 0.0)));
        Curve::new(
            pts.to_vec(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap()
    };
    let tiny = 0.0039;
    for order in [1, 2] {
        let fields = [
            cubic([0.0, 1.0, 2.0, 3.0]),
            cubic([3.0, 3.001, 3.007, 3.01]),
        ]
        .map(|c| plane(&c, Vec3::Z, Sense::Reversed, order).unwrap());
        let pieces = [
            piece(&fields[0], [0.0, 1.0 - tiny]),
            piece(&fields[1], [1.0 - tiny, 1.0]),
        ];
        let vertices = vec![vertex(Vec3::new(0.0, 1.0, 0.3)); 3];
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        for t in side_targets(&side, None).unwrap().pieces {
            let [a, b] = t.range;
            for i in 0..=20 {
                let c = cross(&t, a + (b - a) * f64::from(i) / 20.0);
                assert!(c.y > 0.0, "G{order}: {c:?}");
            }
        }
    }
}

/// Two pieces whose curves end a little apart: their `T_0` ends become one point, the
/// homogeneous mean, and every other control point stays.
#[test]
fn the_pieces_curves_meet_at_their_mean() {
    let v = Vec3::ZERO;
    let a = line(Vec3::new(-1.0, 0.0, 0.0), v);
    let b = line(Vec3::new(1e-7, 2e-7, 0.0), Vec3::new(1.0, 0.0, 0.0));
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 1).unwrap();
    let fb = plane(&b, Vec3::Z, Sense::Reversed, 1).unwrap();
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let vertices = [vertex(Vec3::Y), vertex(Vec3::Y), vertex(Vec3::Y)];
    let side = SideInput {
        pieces: &pieces,
        order: 1,
        vertices: &vertices,
        corners: [false, false],
        lines: &[],
    };
    let mut t = side_targets(&side, None).unwrap().pieces;
    let before: Vec<Vec<CPoint>> = t.iter().map(|p| p.rows[0].cpts().to_vec()).collect();
    meet_at_vertices(&mut t).unwrap();
    let last = *t[0].rows[0].cpts().last().unwrap();
    let first = *t[1].rows[0].cpts().first().unwrap();
    assert_eq!(last, first);
    assert_eq!(last, CPoint::new(0.5e-7, 1e-7, 0.0, 1.0));
    let n0 = before[0].len();
    assert_eq!(t[0].rows[0].cpts()[..n0 - 1], before[0][..n0 - 1]);
    assert_eq!(t[1].rows[0].cpts()[1..], before[1][1..]);
}

/// The jet across a high side turns its first derivative round and keeps the rest.
#[test]
fn the_jet_across_a_high_side_turns_the_first_derivative() {
    let a = line(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));
    let fa = plane(&a, Vec3::Z, Sense::Reversed, 2).unwrap();
    let pieces = [piece(&fa, [0.0, 1.0])];
    let vertices = [vertex(Vec3::Y), vertex(Vec3::Y)];
    let side = SideInput {
        pieces: &pieces,
        order: 2,
        vertices: &vertices,
        corners: [false, false],
        lines: &[],
    };
    let t = side_targets(&side, None).unwrap().pieces;
    let [s, sv, svv] = euclidean_jet(&t[0].rows, 0.5).unwrap();
    let low = jet_across(&t[0].rows, 0.5, false).unwrap();
    let high = jet_across(&t[0].rows, 0.5, true).unwrap();
    assert_eq!(low, [s.to_array(), sv.to_array(), svv.to_array()]);
    assert_eq!(high, [s.to_array(), (-sv).to_array(), svv.to_array()]);
}

/// A C1 chain of two cubic Béziers (a joint of multiplicity 3 at s = 1) on the plane z = 0, the
/// free row leaning along it: at the joint, a stretch cut, `T_1` has no component along the
/// curve (`β = 0`) and nothing is faded; at the free start the lean stays. Likewise at a smooth
/// vertex of the chain (module notes, No lean at a smooth vertex): a line running on into a quarter
/// circle, tangent there, its curvature jumping from 0 to 1. With the lean kept, `β E'` changed
/// `T_1`'s slope there by `β ΔE''`; both pieces' `T_1` have no component along the curve at the
/// vertex, nothing is faded, and the lean stays at the free ends.
#[test]
fn a_joint_inside_a_piece_has_no_lean() {
    let pts = [
        [0.0, 0.0],
        [1.0, 0.0],
        [2.0, 0.5],
        [3.0, 1.0],
        [4.0, 1.5],
        [5.0, 1.5],
        [6.0, 1.0],
    ]
    .iter()
    .map(|&[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)))
    .collect();
    let e = Curve::new(
        pts,
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
    )
    .unwrap();
    let f = plane(&e, Vec3::Z, Sense::Natural, 2).unwrap();
    let pieces = [Piece {
        field: &f,
        range: [0.0, 2.0],
        reversed: false,
        side_range: [0.0, 1.0],
        joints: &[],
    }];
    let lean = Vec3::new(1.0, 1.0, 0.0);
    let vertices = [vertex(lean), vertex(lean)];
    for order in [1, 2] {
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let made = side_targets(&side, None).unwrap();
        assert!(!made.faded, "G{order}: one plane along a smooth curve");
        let t = &made.pieces[0];
        // the curve's tangent at the joint, (1, 0.5), and at the start, (1, 0)
        let along = Vec3::new(1.0, 0.5, 0.0) / 1.25f64.sqrt();
        let c = cross(t, 0.5);
        assert!(c.dot(along).abs() <= 1e-12 * c.length(), "G{order}: {c:?}");
        let c0 = cross(t, 0.0);
        assert!(
            c0.x.abs() > 0.1 * c0.length(),
            "G{order}: the lean at the start {c0:?}"
        );
    }

    // a line along x into a quarter circle of radius 1 turning towards -y, tangent at the origin
    let a = line(Vec3::new(-1.0, 0.0, 0.0), Vec3::ZERO);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let arc = Curve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(h, 0.0, 0.0, h),
            CPoint::new(1.0, -1.0, 0.0, 1.0),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let fa = plane(&a, Vec3::Z, Sense::Natural, 2).unwrap();
    let fb = plane(&arc, Vec3::Z, Sense::Natural, 2).unwrap();
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let vertices = [vertex(lean), vertex(lean), vertex(lean)];
    for order in [1, 2] {
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &[],
        };
        let made = side_targets(&side, None).unwrap();
        assert!(!made.faded, "G{order}: one plane along a smooth chain");
        for t in &made.pieces {
            let c = cross(t, 1.0);
            assert!(
                c.x.abs() <= 1e-12 * c.length(),
                "G{order} at the vertex: {c:?}"
            );
        }
        let c0 = cross(&made.pieces[0], 0.0);
        assert!(
            c0.x.abs() > 0.1 * c0.length(),
            "G{order}: the lean at the start {c0:?}"
        );
    }
}

/// The pull at a smooth vertex (module notes): a line along x cut in two on the plane z = 0, the
/// neighbour on its `-y` side, the free row `D` leaning along the line and standing at any angle to
/// the plane. `T_1` there is `(0, |x × D|, 0)`: the part of `D` square to the line, turned about it
/// into the plane on the leaving side, its component along the line dropped. A row along the line
/// has no such part and is refused by its own reason.
#[test]
fn a_free_row_turns_about_the_edge_at_a_smooth_vertex() {
    let v = Vec3::ZERO;
    let (a, b) = (
        line(Vec3::new(-1.0, 0.0, 0.0), v),
        line(v, Vec3::new(2.0, 0.0, 0.0)),
    );
    let (fa, fb) = (
        plane(&a, Vec3::Z, Sense::Natural, 2).unwrap(),
        plane(&b, Vec3::Z, Sense::Natural, 2).unwrap(),
    );
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let made = |d: Vec3, order: usize| {
        let vertices = [vertex(Vec3::Y), vertex(d), vertex(Vec3::Y)];
        side_targets(
            &SideInput {
                pieces: &pieces,
                order,
                vertices: &vertices,
                corners: [false, false],
                lines: &[],
            },
            None,
        )
    };
    let leaves = cross(&made(Vec3::Y, 1).unwrap().pieces[0], 0.0).y.signum();
    for order in [1, 2] {
        for d in [
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.7, 1.0, 0.0),
            Vec3::new(0.7, 0.1, 3.0),
            Vec3::new(0.7, 0.0, 3.0),
            Vec3::new(-0.7, -0.1, 3.0),
            Vec3::new(0.0, -1.0, 0.0),
        ] {
            let t = made(d, order).unwrap();
            assert!(!t.faded, "G{order}, {d:?}: one plane");
            let want = Vec3::new(0.0, leaves * det::hypot(d.y, d.z), 0.0);
            for p in &t.pieces {
                let c = cross(p, 1.0);
                assert!(
                    (c - want).length() <= 1e-12 * want.length(),
                    "G{order}, {d:?}: {c:?}, not {want:?}"
                );
            }
        }
        for d in [Vec3::X, Vec3::new(-3.0, 0.0, 0.0)] {
            match made(d, order) {
                Err(SolidError::InvalidInput { reason, .. }) => assert_eq!(reason, ROW_ALONG),
                other => panic!("G{order}, {d:?}: {other:?}"),
            }
        }
    }
}

/// The pull between vertices ([`SidePlan::follow`], module notes): a line along x cut in two at
/// `u = 1` on the plane z = 0, the free row standing square to the plane, `1 + u` long. Following
/// it, the pull (`|T_1|`) at the vertex is 2 on both sides with one slope, 1, the row's own (the
/// two sides' secants are equal, so their harmonic mean is theirs), and it never leaves the row's
/// lengths, 1 to 3. A row that is twice as long at the line `u = 0.5` alone is felt there and not at
/// the vertices, where the plan that reads only them keeps its cubic. A row along the line at a
/// line of the grid says nothing of the pull there: the pulls are those with no such line. (Read between
/// two corners, where nothing leans: a free end's rows would lean with it, [`super::super::lean`].)
#[test]
fn a_followed_pull_takes_the_free_row_all_along_the_side() {
    let v = Vec3::ZERO;
    let (a, b) = (
        line(Vec3::new(-1.0, 0.0, 0.0), v),
        line(v, Vec3::new(1.0, 0.0, 0.0)),
    );
    let (fa, fb) = (
        plane(&a, Vec3::Z, Sense::Natural, 2).unwrap(),
        plane(&b, Vec3::Z, Sense::Natural, 2).unwrap(),
    );
    let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
    let vertices = [
        vertex(Vec3::Z),
        vertex(Vec3::Z * 2.0),
        vertex(Vec3::Z * 3.0),
    ];
    let lines = [0.5, 1.0, 1.5];
    for order in [1, 2] {
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &lines,
        };
        let plain = side_plan(&side, None).unwrap();
        let made = |row: &dyn Fn(f64) -> Vec3| {
            let mut plan = plain.clone();
            plan.follow(&lines, &mut |u, _| Ok(row(u)))?;
            side_rows(&plan, [None, None], None)
        };
        let even = made(&|u| Vec3::Z * (1.0 + u)).unwrap();
        for (p, at) in even.pieces.iter().zip([Side::Left, Side::Right]) {
            let [value, slope, _] = row_jet(&p.rows[1], 1.0, at);
            assert!((value.length() - 2.0).abs() < 1e-12, "G{order}: {value:?}");
            assert!((slope.length() - 1.0).abs() < 1e-12, "G{order}: {slope:?}");
            for i in 0..=40 {
                let u = p.range[0] + f64::from(i) / 40.0;
                let pull = cross(p, u).length();
                assert!((1.0 - 1e-12..=3.0 + 1e-12).contains(&pull), "{pull} at {u}");
            }
        }
        let bumped = made(&|u| Vec3::Z * if u == 0.5 { 3.0 } else { 1.0 + u }).unwrap();
        let read = side_rows(&plain, [None, None], None).unwrap();
        let pull = |t: &SideTargets, u: f64| cross(&t.pieces[0], u).length();
        assert!(pull(&bumped, 0.5) > pull(&even, 0.5) + 0.1, "G{order}");
        assert!(
            (pull(&read, 0.5) - 1.5).abs() < 1e-12,
            "G{order}: the cubic"
        );
        for u in [0.0, 1.0] {
            assert!(
                (pull(&bumped, u) - pull(&read, u)).abs() < 1e-12,
                "G{order}"
            );
        }
        let between = side_plan(
            &SideInput {
                corners: [true, true],
                ..side
            },
            None,
        )
        .unwrap();
        let pulls = |lines: &[f64], row: &dyn Fn(f64) -> Vec3| {
            let mut plan = between.clone();
            plan.follow(lines, &mut |u, _| Ok(row(u))).unwrap();
            plan.pulls
        };
        let even = |u: f64| Vec3::Z * (1.0 + u);
        let along = pulls(&lines, &|u| if u == 1.5 { Vec3::X } else { even(u) });
        let unread = pulls(&lines[..2], &even);
        assert_eq!(along.len(), unread.len());
        for ((_, _, x), (_, _, y)) in along.iter().zip(&unread) {
            assert_eq!(x.cpts(), y.cpts(), "G{order}: as with no line there");
        }
    }
}

/// The row keeps its length where the edge's speed changes inside a cell (module notes, The length
/// between the lines): a straight edge on the plane z = 0 whose handles, the ways from its ends to its
/// next control points, are 0.02 and 0.5 of it, so its speed grows 25 times, on a side of two cells. The
/// free row is square to it and of one length, so the pull is that length all along, to [`OFF`] of it
/// (a tenth more between the places read), and its own at the ends. The rows of a part and of its scaled
/// copy have the same knots. A handle of a millionth, where `α` changes more in a least cell than its
/// spline can follow, still gives rows that leave the neighbour.
#[test]
fn a_followed_pull_keeps_its_length_where_the_edge_changes_speed() {
    let rows = |k: f64, [a, b]: [f64; 2], order: usize| {
        let pts = [0.0, a, 1.0 - b, 1.0]
            .map(|x| CPoint::from_point(Vec3::X * (k * x)))
            .to_vec();
        let e = Curve::new(pts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let f = plane(&e, Vec3::Z, Sense::Natural, 2).unwrap();
        let row = Vec3::Z * (0.2 * k);
        let side = SideInput {
            pieces: &[piece(&f, [0.0, 2.0])],
            order,
            vertices: &[vertex(row), vertex(row)],
            corners: [false, false],
            lines: &[1.0],
        };
        let mut plan = side_plan(&side, None).unwrap();
        plan.follow(&[1.0], &mut |_, _| Ok(row)).unwrap();
        side_rows(&plan, [None, None], None).unwrap().pieces[0].clone()
    };
    for order in [1, 2] {
        for handles in [[0.02, 0.5], [0.5, 0.02]] {
            let mut knots: Option<Vec<f64>> = None;
            for k in [0.1, 1.0, 1000.0] {
                let made = rows(k, handles, order);
                for i in 0..=1000 {
                    let u = f64::from(i) / 500.0;
                    let part = cross(&made, u).length() / (0.2 * k);
                    let most = if i % 1000 == 0 { 1e-12 } else { 1.1 * OFF };
                    assert!(
                        (part - 1.0).abs() <= most,
                        "G{order}, {handles:?}, size {k}: {part} of the row at {u}"
                    );
                }
                let mine = made.rows[1].knots().to_vec();
                assert_eq!(*knots.get_or_insert_with(|| mine.clone()), mine, "size {k}");
            }
        }
        let made = rows(1.0, [1e-6, 0.5], order);
        for i in 0..=1000 {
            let u = f64::from(i) / 500.0;
            assert!(cross(&made, u).length() > 0.0, "G{order} at {u}");
        }
    }
}

/// [`across_slope`] is the derivative of `|n| / |E'|` along the side, from inside at both ends, of a
/// rational edge on a plane and a sphere: against the difference quotient over `1e-6` of
/// the edge, whose own error is that times the second derivative, a few times the length.
#[test]
fn the_slope_of_the_length_is_its_derivative() {
    let e = Curve::new(
        vec![
            CPoint::new(1.0, 0.0, 0.0, 1.0),
            CPoint::new(0.7, 0.7, 0.0, 0.7),
            CPoint::new(0.0, 2.0, 0.0, 2.0),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    for order in [1, 2] {
        for f in [
            plane(&e, Vec3::Z, Sense::Natural, order).unwrap(),
            sphere(&e, Vec3::ZERO, Sense::Natural, order).unwrap(),
        ] {
            let rows = Rows::of(&piece(&f, [0.0, 1.0]), order).unwrap();
            let across = |u: f64| {
                let f = Frame::of(&rows.at(u, false).unwrap()).unwrap();
                PullAt::new(u, 0.0, &f).across
            };
            for (at_end, a, b) in [(false, 0.0, 1e-6), (true, 1.0 - 1e-6, 1.0)] {
                let slope = across_slope(&rows, at_end).unwrap();
                let want = (across(b) - across(a)) / (b - a);
                assert!(
                    (slope - want).abs() < 1e-4 * across(a),
                    "G{order}, {at_end}: {slope}, not {want}"
                );
            }
        }
    }
}

/// The pull through the joints of a side's curve ([`SidePlan::follow`], module notes, Cuts): two
/// cubic Béziers of one tangent at `s = 1` on the plane z = 0, the free row `D = (1, 1, 1)` all along.
/// - One field at the joint: the pull runs on through it, also where the joint meets the side away
///   from its affine place (0.51, not 0.5: put on a line of the grid), so that the curve's speed
///   along the side jumps there.
/// - The second Bézier leaving at twice the speed: the plane's field `n × E'` is twice as long there,
///   so the row is read at the joint too.
///
/// The rows lean with the free row all along (the ends are free and the plane does not bend): each is the
/// row's whole length `√3` long, and leans by `D·t` for each `|D·s|` square to the edge (`t` along it, `s`
/// across): 1 at the start, `1/3` at the end, and at the joint 3, held to the most a row leans, 2. At G2
/// the rows stand twice as far out and are shortened where the edge turns towards the sheet, which
/// changes no lean.
#[test]
fn a_followed_pull_does_not_see_the_curves_speed_at_a_joint() {
    let row = Vec3::new(1.0, 1.0, 1.0);
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    let first = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.5], [3.0, 1.0]];
    let even = [[4.0, 1.5], [5.0, 1.5], [6.0, 1.0]];
    let fast = [[5.0, 2.0], [6.0, 2.0], [7.0, 1.5]];
    let off = [[1.0, 0.51]];
    for (second, joints, reaches) in [(even, &[][..], 1), (even, &off[..], 1), (fast, &[][..], 2)] {
        let pts = first
            .iter()
            .chain(&second)
            .map(|&[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)))
            .collect();
        let e = Curve::new(pts, 3, knots.clone()).unwrap();
        let f = plane(&e, Vec3::Z, Sense::Natural, 2).unwrap();
        let pieces = [Piece {
            field: &f,
            range: [0.0, 2.0],
            reversed: false,
            side_range: [0.0, 1.0],
            joints,
        }];
        let at = joints.first().map_or(0.5, |j| j[1]);
        let lines = [0.25, at, 0.75];
        for order in [1, 2] {
            let side = SideInput {
                pieces: &pieces,
                order,
                vertices: &[vertex(row), vertex(row)],
                corners: [false, false],
                lines: &lines,
            };
            let mut plan = side_plan(&side, None).unwrap();
            plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
            assert_eq!(
                plan.pulls.len(),
                reaches,
                "G{order}, {second:?}, {joints:?}"
            );
            let made = side_rows(&plan, [None, None], None).unwrap();
            let last = [second[1], second[2]].map(|[x, y]| Vec3::new(x, y, 0.0));
            for (u, along, tan) in [
                (0.0, Vec3::X, 1.0),
                (at, Vec3::new(2.0, 1.0, 0.0), 2.0),
                (1.0, last[1] - last[0], 1.0 / 3.0),
            ] {
                let t = along / along.length();
                let pull = cross(&made.pieces[0], u);
                let (lean, size) = (pull.dot(t), pull.length());
                assert!(
                    order == 2 || (size - row.length()).abs() < 1e-9,
                    "G{order} at {u}: {size}"
                );
                let out = (size * size - lean * lean).sqrt();
                assert!((lean / out - tan).abs() < 1e-9, "G{order} at {u}: {pull:?}");
            }
        }
    }
}

/// A side's free ends leave with the free row, whether or not the edge has a joint a run is cut at
/// (module notes, A free end leans with the free row): two cubics that meet tangent, the second leaving
/// the joint as fast as the first reaches it, or a millionth part faster, which cuts the side there. `T_1`
/// at both ends is the row `D` turned down into the plane in the upright plane it stands in, `|D|` long:
/// `|D| (cos ψ s + sin ψ t)` with `s` the way out square to the edge, `t` along it and
/// `tan ψ = D·t / |D·s|`, with no limit there (it is 3 at the second end, where the rows inside the side are
/// held to 2). Between them each row is that long to [`OFF`] of it (a tenth more between the places read), so
/// the two sides' rows differ by twice that at most.
#[test]
fn a_free_end_leaves_with_its_row_with_a_joint_or_without() {
    let row = Vec3::new(0.5, 1.0, 1.0);
    let lines = [0.25, 0.5, 0.75];
    let rows = |fast: f64, order: usize| {
        let pts = [
            [0.0, 1.0],
            [1.0, 0.0],
            [2.0, 0.0],
            [3.0, 0.0],
            [3.0 + fast, 0.0],
            [5.0, 0.0],
            [6.0, 1.0],
        ]
        .map(|[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)))
        .to_vec();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let e = Curve::new(pts, 3, knots).unwrap();
        let f = plane(&e, Vec3::Z, Sense::Natural, 2).unwrap();
        let side = SideInput {
            pieces: &[Piece {
                range: [0.0, 2.0],
                ..piece(&f, [0.0, 1.0])
            }],
            order,
            vertices: &[vertex(row), vertex(row)],
            corners: [false, false],
            lines: &lines,
        };
        let mut plan = side_plan(&side, None).unwrap();
        plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
        side_rows(&plan, [None, None], None).unwrap().pieces[0].clone()
    };
    for order in [1, 2] {
        let [even, fast] = [1.0, 1.0 + 1e-6].map(|x| rows(x, order));
        for made in [&even, &fast] {
            for (u, along) in [
                (0.0, Vec3::new(1.0, -1.0, 0.0)),
                (1.0, Vec3::new(1.0, 1.0, 0.0)),
            ] {
                let t = along / along.length();
                let pull = cross(made, u);
                let out = pull - t * pull.dot(t);
                let s = out / out.length();
                let tan = row.dot(t) / row.dot(s).abs();
                let want = (s + t * tan) * (row.length() / (1.0 + tan * tan).sqrt());
                assert!(
                    (pull - want).length() < 1e-12,
                    "G{order} at {u}: {pull:?}, not {want:?}"
                );
            }
        }
        for i in 0..=100 {
            let u = f64::from(i) / 100.0;
            let apart = (cross(&even, u) - cross(&fast, u)).length();
            assert!(
                apart < 2.2 * OFF * row.length(),
                "G{order} at {u}: {apart} apart"
            );
        }
    }
}

/// Where the edge turns towards the sheet its rows are kept short of the turn's centre (module notes, A
/// turn towards the sheet): a line running on into an arc of radius 1/4 on the plane z = 0, the free row
/// 3 long. On the inside of the arc the row stands `order / 3` of its length out, on a first span of 1,
/// and keeps a third of the edge's spacing where that is 1/6: at the arc's end exactly, along it to
/// [`OFF`] (a tenth more between the places read), and a sixteenth of the row's length or less further
/// out beside the line. On the outside of the arc, and beside an arc of a hundredth of a radian, it is 3
/// long everywhere. A scaled copy has the same rows, scaled.
#[test]
fn a_row_stops_short_of_the_centre_the_edge_turns_about() {
    let radius = 0.25;
    let rows = |k: f64, turn: f64, sense: Sense, order: usize| {
        let (sin, cos) = det::sin_cos(turn);
        let half = det::cos(0.5 * turn);
        let way = radius * det::sin_cos(0.5 * turn).0 / half;
        let at = |x: f64, y: f64, w: f64| CPoint::new(k * x * w, k * y * w, 0.0, w);
        let arc = Curve::new(
            vec![
                at(0.0, 0.0, 1.0),
                at(way, 0.0, half),
                at(radius * sin, radius * (1.0 - cos), 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let straight = line(Vec3::new(-k, 0.0, 0.0), Vec3::ZERO);
        let fields = [&straight, &arc].map(|e| plane(e, Vec3::Z, sense, 2).unwrap());
        let row = Vec3::Z * (3.0 * k);
        let lines = [0.5, 1.0, 1.5];
        let side = SideInput {
            pieces: &[piece(&fields[0], [0.0, 1.0]), piece(&fields[1], [1.0, 2.0])],
            order,
            vertices: &[vertex(row); 3],
            corners: [false, false],
            lines: &lines,
        };
        let mut plan = side_plan(&side, None).unwrap();
        plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
        side_rows(&plan, [None, None], None).unwrap().pieces
    };
    let near = |x: f64, want: f64| (x - want).abs() <= 1e-9 * want;
    for order in [1, 2] {
        let out = order as f64 / 3.0;
        let mut inside = 0;
        for sense in [Sense::Natural, Sense::Reversed] {
            let made = rows(1.0, 1.0, sense, order);
            let towards = cross(&made[0], 0.5).y > 0.0;
            inside += usize::from(towards);
            let end = cross(&made[1], 2.0).length();
            let want = if towards { radius / 1.5 / out } else { 3.0 };
            assert!(near(end, want), "G{order}: {end} at the end, not {want}");
            for i in 0..=100 {
                let t = f64::from(i) / 100.0;
                let [before, after] = [0, 1].map(|j| cross(&made[j], j as f64 + t).length());
                if towards {
                    let room = radius / 1.5 + 3.0 * out / 16.0;
                    assert!(out * after <= 1.06 * room, "G{order}: {after} at {t}");
                    assert!(
                        out * before <= 1.06 * (room + 1.0 - t),
                        "G{order}: {before} at {t}"
                    );
                } else {
                    assert!(near(before, 3.0) && near(after, 3.0), "G{order} at {t}");
                }
                let slight = cross(&rows(1.0, 0.01, sense, order)[1], 1.0 + t).length();
                assert!(near(slight, 3.0), "G{order}: {slight} beside a slight turn");
            }
            for k in [0.1, 1000.0] {
                for (p, q) in made.iter().zip(&rows(k, 1.0, sense, order)) {
                    for i in 0..=20 {
                        let u = p.range[0] + f64::from(i) / 20.0;
                        let (a, b) = (cross(p, u) * k, cross(q, u));
                        assert!((a - b).length() <= 1e-9 * k, "G{order}, size {k} at {u}");
                    }
                }
            }
        }
        assert_eq!(inside, 1, "G{order}: one side of the arc is its inside");
    }
}

/// Beside the edge `y = 0` that runs on from `u = 1` as `y = (u - 1)²`, one curve whose bend jumps from 0
/// to 2 at an inner knot, each side of the knot is read from its own span: the turn towards the sheet
/// leaves the rows the room they have where the edge is two curves that meet there, and the bend of a
/// wall standing on the edge is `2 / (1 + 4 (u - 1)²)^(3/2)` after the knot, level at it, and 0 before.
#[test]
fn a_bend_that_jumps_at_a_knot_is_read_on_its_own_side() {
    use crate::nurbs::srf_attach::field::{ruled, Ruling};
    let points = [[0.0, 0.0], [0.5, 0.0], [1.5, 0.0], [2.0, 1.0]]
        .map(|[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)));
    let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0];
    let edge = Curve::new(points.to_vec(), 2, knots).unwrap();
    let plan = |ends: &[f64], beside: &dyn Fn(&Curve) -> CrossField| {
        let fields: Vec<CrossField> = ends
            .windows(2)
            .map(|w| beside(&edge.extract_seg(w[0], w[1]).unwrap()))
            .collect();
        let pieces: Vec<Piece> = fields
            .iter()
            .zip(ends.windows(2))
            .map(|(field, w)| Piece {
                range: [w[0], w[1]],
                ..piece(field, [w[0], w[1]])
            })
            .collect();
        let side = SideInput {
            pieces: &pieces,
            order: 1,
            vertices: &vec![vertex(Vec3::Z); ends.len()],
            corners: [false, false],
            lines: &[],
        };
        side_plan(&side, None).unwrap()
    };
    let mut least = f64::INFINITY;
    for sense in [Sense::Natural, Sense::Reversed] {
        let rooms = |ends: &[f64]| {
            let plan = plan(ends, &|e| plane(e, Vec3::Z, sense, 1).unwrap());
            let reaches: Vec<_> = (0..ends.len() - 1).map(|i| (i, i + 1)).collect();
            assert_eq!(plan.rows.len(), reaches.len(), "no joint for the targets");
            let long = |w: &[f64]| {
                let three = CPoint::new(3.0, 0.0, 0.0, NOW);
                Curve::new(vec![three; 2], 1, vec![w[0], w[0], w[1], w[1]]).unwrap()
            };
            let lengths: Vec<Curve> = ends.windows(2).map(long).collect();
            plan.rooms(&reaches, &lengths, &|_, _, _| Ok(0.0)).unwrap()
        };
        let (one, two) = (rooms(&[0.0, 2.0]), rooms(&[0.0, 1.0, 2.0]));
        for i in 0..=32 {
            let u = f64::from(i) / 16.0;
            let [got, _] = one[0].read(u, true);
            let [want, _] = two[usize::from(u > 1.0)].read(u, true);
            assert!(
                got == want || (got - want).abs() <= 1e-9 * want,
                "{got} at {u}, not {want}"
            );
            least = least.min(got);
        }
    }
    assert!(least < 0.5, "the edge turns towards the sheet: {least}");
    let up = Ruling::Axis(Vec3::Z);
    let wall = plan(&[0.0, 2.0], &|e| ruled(e, up, Sense::Natural, 1).unwrap());
    for (to, want) in [(0.0, 0.0), (2.0, 2.0)] {
        let [bend, change] = lean::bend_at(&wall.rows[0], [1.0, to]).unwrap().unwrap();
        assert!((bend.length() - want).abs() <= 1e-12, "{bend:?} to {to}");
        assert!(change.length() <= 1e-4, "{change:?} to {to}");
    }
}

/// Where rows of two orders meet on the inside of a turn, those of G2 stand out twice as far and leave
/// the rows of G1 half their room, all along a short edge between two meetings: every meeting still
/// keeps one row for both its sides, wherever the side starts. A unit circle round the sheet, its rows 3
/// long, in two short edges at G1 and three long ones at G2: as an open side, with the short edges first,
/// last and in the middle, and as a closed run from each of its vertices. The longest rows are at the
/// meeting of the two short edges, 0.2 from the next: half the room of 2/3 and that way.
#[test]
fn meetings_in_a_row_are_shortened_alike() {
    let full = 2.0 * std::f64::consts::PI;
    let ends = [0.0, 0.2, 0.4, 2.4, 4.4, full];
    let arc = |a: f64, b: f64| {
        let ((s0, c0), (s1, c1)) = (det::sin_cos(a), det::sin_cos(b));
        let (m, w) = (0.5 * (a + b), det::cos(0.5 * (b - a)));
        let (s, c) = det::sin_cos(m);
        let points = vec![
            CPoint::new(c0, s0, 0.0, 1.0),
            CPoint::new(c, s, 0.0, w),
            CPoint::new(c1, s1, 0.0, 1.0),
        ];
        Curve::new(points, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap()
    };
    let row = Vec3::Z * 3.0;
    for closed in [false, true] {
        for start in 0..5 {
            let at: Vec<usize> = (0..5).map(|i| (start + i) % 5).collect();
            let orders: Vec<usize> = at.iter().map(|&i| if i < 2 { 1 } else { 2 }).collect();
            let fields: Vec<CrossField> = at
                .iter()
                .zip(&orders)
                .map(|(&i, &k)| {
                    plane(&arc(ends[i], ends[i + 1]), Vec3::Z, Sense::Reversed, k).unwrap()
                })
                .collect();
            let pieces: Vec<Piece> = fields
                .iter()
                .enumerate()
                .map(|(i, f)| piece(f, [i as f64, i as f64 + 1.0]))
                .collect();
            let lines = [1.0, 2.0, 3.0, 4.0];
            let side = SideInput {
                pieces: &pieces,
                order: 2,
                vertices: &[vertex(row); 6],
                corners: [false, false],
                lines: &lines,
            };
            let mut plan = if closed {
                closed_side_plan_orders(&side, &orders, None).unwrap()
            } else {
                side_plan_orders(&side, &orders, None).unwrap()
            };
            plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
            let made = side_rows(&plan, [None, None], None).unwrap().pieces;
            let mut longest = 0.0_f64;
            for i in 0..if closed { 5 } else { 4 } {
                let before = cross(&made[i], i as f64 + 1.0);
                let next = (i + 1) % 5;
                let after = cross(&made[next], next as f64);
                assert!(
                    (before - after).length() <= 1e-9,
                    "closed {closed}, from {start}: {before:?} and {after:?} after edge {i}"
                );
                longest = longest.max(before.length());
            }
            if closed {
                let want = 3.0 * (1.0 / 3.0 + 0.2);
                assert!((longest - want).abs() <= 1e-3, "{longest}, not {want}");
            }
        }
    }
}

/// What a vertex brings does not see the joints of the curve beside it (module notes, Cuts): two
/// lines along x meeting at the origin, their neighbours' planes a tenth of a radian apart, so the
/// vertex has a residual in `T_1`, and at G2 a `δ` and a residual in `T_2`, all to be brought to 0.
/// The second line is one cubic, or the same cubic with a joint (a knot held three times, which
/// changes no point) a length `h` past the vertex. The side following its free row, `T_1` and `T_2`
/// are the line's without the joint at every place. The bound is rounding's: a stretch's rows are
/// differences over `h`, so `1e-12 / h`. Brought to 0 at the joint, they were 0 there already.
#[test]
fn what_a_vertex_brings_runs_on_through_a_joint() {
    let v = Vec3::ZERO;
    let a = line(Vec3::new(-1.0, 0.0, 0.0), v);
    let whole = line(v, Vec3::X);
    let jointed = |h: f64| {
        let at = [0.0, h / 3.0, 2.0 * h / 3.0, h];
        let rest = [1.0, 2.0, 3.0].map(|i| h + (1.0 - h) * i / 3.0);
        let pts = at
            .iter()
            .chain(&rest)
            .map(|&x| CPoint::from_point(Vec3::X * x))
            .collect();
        Curve::new(
            pts,
            3,
            vec![0.0, 0.0, 0.0, 0.0, h, h, h, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap()
    };
    let lines = [0.5, 1.0, 1.5];
    let rows = |b: &Curve, order: usize| {
        let tilted = Vec3::new(0.0, det::sin(0.1), det::cos(0.1));
        let fa = plane(&a, tilted, Sense::Natural, 2).unwrap();
        let fb = plane(b, Vec3::Z, Sense::Natural, 2).unwrap();
        let pieces = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
        let free = Vec3::new(0.3, 1.0, 0.5);
        // no lean at the free ends, which a cut would stop
        let square = Vec3::new(0.0, 1.0, 0.5);
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &[vertex(square), vertex(free), vertex(square)],
            corners: [false, false],
            lines: &lines,
        };
        let mut plan = side_plan(&side, None).unwrap();
        plan.follow(&lines, &mut |_, _| Ok(free)).unwrap();
        side_rows(&plan, [None, None], None).unwrap().pieces[1].clone()
    };
    for order in [1, 2] {
        let plain = rows(&whole, order);
        let at = |t: &PieceTargets, u: f64| euclidean_jet(&t.rows, u).unwrap();
        let near = (at(&plain, 1.0)[1] - at(&plain, 1.05)[1]).length();
        assert!(near > 1e-3, "G{order}: the vertex brings something, {near}");
        for h in [0.1, 1e-3] {
            let made = rows(&jointed(h), order);
            for i in 0..=80 {
                for u in [1.0 + f64::from(i) / 80.0, 1.0 + h * f64::from(i) / 20.0] {
                    let (x, y) = (at(&made, u.min(2.0)), at(&plain, u.min(2.0)));
                    for j in 0..=order {
                        assert!(
                            (x[j] - y[j]).length() <= 1e-12 / h,
                            "G{order}, h = {h}, u = {u}: row {j} {:?}, not {:?}",
                            x[j],
                            y[j]
                        );
                    }
                }
            }
        }
    }
}

/// The value and first two derivatives along `u` of a target row's coordinates (a row of a
/// non-rational side is a vector spline: its fourth coordinate is 1 for `T_0`, 0 above), read as a
/// polynomial curve, from the side the point lies on.
fn row_jet(row: &Curve, u: f64, side: Side) -> [Vec3; 3] {
    let poly = map_pts(row, |p| CPoint::new(p.x, p.y, p.z, NOW)).unwrap();
    let d = poly.derivs(u, side, 2).unwrap();
    [d[0], d[1], d[2]]
}

/// The least principal radius, over `us` and the depths `ts`, of the second-order Taylor surface
/// across the side, `S(u, t) = T_0 + t T_1 + t²/2 T_2`, of a non-rational side's rows: the strip
/// holds this jet exactly at `t = 0` (`super::super::strip`), so a bend of the rows along the
/// side is a bend of the strip.
fn least_radius(rows: &[Curve], us: &[f64], ts: &[f64], side: Side) -> f64 {
    let mut least = f64::INFINITY;
    for &u in us {
        let [t0, t1, t2] = [0, 1, 2].map(|j| row_jet(&rows[j], u, side));
        for &t in ts {
            let su = t0[1] + t1[1] * t + t2[1] * (0.5 * t * t);
            let suu = t0[2] + t1[2] * t + t2[2] * (0.5 * t * t);
            let st = t1[0] + t2[0] * t;
            let stt = t2[0];
            let sut = t1[1] + t2[1] * t;
            let n = su.cross(st);
            let n = n / n.length();
            let (e, f, g) = (su.dot(su), su.dot(st), st.dot(st));
            let (l, m, nn) = (suu.dot(n), sut.dot(n), stt.dot(n));
            let area = e * g - f * f;
            let h = (e * nn - 2.0 * f * m + g * l) / (2.0 * area);
            let k = (l * nn - m * m) / area;
            let kappa = h.abs() + (h * h - k).max(0.0).sqrt();
            least = least.min(1.0 / kappa);
        }
    }
    least
}

/// A break that is not a vertex changes no target. The box-corner crease of
/// [`a_crease_fades_to_g0_at_the_vertex_and_holds_g1_beyond`] at G1 and G2, its second edge cut in
/// two pieces of one field `h` past the crease (a sheet breaks a side there at a corner face's far
/// end or a chart join, which can lie a few thousandths of a span past a chain vertex, and the
/// crease's values, squeezed into that sliver, bent the strip to a radius of 0.003 mm).
/// - Every piece keeps its range bit for bit, and its curve `T_0` with it.
/// - The two pieces' rows are the uncut edge's: one value at the cut, bit for bit, and the
///   uncut rows everywhere to rounding. The bound: the rows' coefficients are a few units and each
///   value a few dozen operations from them, so `1e-12` is far above their rounding and far
///   below the crease's residual (of order 1) and the values it moved.
/// - At G2 the Taylor surface across the side curves over the sliver as the uncut one does: its
///   least radius within 1% of the uncut one's. The rows agree to `1e-12` relative and the radius
///   is a smooth function of their jets with `|S_u|`, `|S_t|` and the angle between them bounded
///   away from 0 here (a plane's strip leaving a line), so the radii agree far inside 1%; squeezed,
///   the fade's second derivative grew as `1 / h²` and the radius shrank by orders of magnitude.
#[test]
fn a_break_that_is_not_a_vertex_keeps_the_fade() {
    let v = Vec3::ZERO;
    let a = line(Vec3::new(-1.0, 0.0, 0.0), v);
    let b = line(v, Vec3::new(0.0, 0.0, -1.0));
    let free = Vec3::new(1.0, 1.0, -0.5);
    for order in [1, 2] {
        let fa = plane(&a, Vec3::Z, Sense::Reversed, order).unwrap();
        let fb = plane(&b, Vec3::Y, Sense::Natural, order).unwrap();
        let whole = [piece(&fa, [0.0, 1.0]), piece(&fb, [1.0, 2.0])];
        let three = [vertex(free), vertex(free), vertex(free)];
        let side = SideInput {
            pieces: &whole,
            order,
            vertices: &three,
            corners: [false, false],
            lines: &[],
        };
        let reference = side_targets(&side, None).unwrap();
        assert!(reference.faded, "G{order}: a crease fades");
        for h in [1.0 / 512.0, 0.1, 0.5] {
            let cut = [
                piece(&fa, [0.0, 1.0]),
                Piece {
                    field: &fb,
                    range: [0.0, h],
                    reversed: false,
                    side_range: [1.0, 1.0 + h],
                    joints: &[],
                },
                Piece {
                    field: &fb,
                    range: [h, 1.0],
                    reversed: false,
                    side_range: [1.0 + h, 2.0],
                    joints: &[],
                },
            ];
            let four = [vertex(free), vertex(free), vertex(free), vertex(free)];
            let side = SideInput {
                pieces: &cut,
                order,
                vertices: &four,
                corners: [false, false],
                lines: &[],
            };
            let plan = side_plan(&side, None).unwrap();
            assert_eq!(
                plan.through,
                [false, false, true, false],
                "G{order}, h = {h}"
            );
            let made = side_targets(&side, None).unwrap();
            assert!(made.faded, "G{order}, h = {h}: the crease still fades");
            let t = &made.pieces;
            for (p, c) in t.iter().zip(&cut) {
                assert_eq!(p.range.map(f64::to_bits), c.side_range.map(f64::to_bits));
                let (lo, hi) = p.rows[0].param_bounds();
                assert_eq!([lo, hi].map(f64::to_bits), c.side_range.map(f64::to_bits));
            }
            for j in 1..=order {
                let last = *t[1].rows[j].cpts().last().unwrap();
                let first = *t[2].rows[j].cpts().first().unwrap();
                assert_eq!(
                    last, first,
                    "G{order}, h = {h}: row {j} is one value at the cut"
                );
            }
            for i in 0..=200 {
                let u = 1.0 + f64::from(i) / 200.0;
                let p = if u <= 1.0 + h { &t[1] } else { &t[2] };
                let want = euclidean_jet(&reference.pieces[1].rows, u).unwrap();
                let got = euclidean_jet(&p.rows, u).unwrap();
                for j in 1..=order {
                    let gap = (got[j] - want[j]).length();
                    assert!(
                        gap <= 1e-12 * (1.0 + want[j].length()),
                        "G{order}, h = {h}, u = {u}: row {j} is {:?}, the uncut edge's {:?}",
                        got[j],
                        want[j]
                    );
                }
            }
            if order == 2 {
                let us: Vec<f64> = (0..=20).map(|i| 1.0 + h * f64::from(i) / 20.0).collect();
                let ts = [0.05, 0.1, 0.2];
                let sliver = least_radius(&t[1].rows, &us, &ts, Side::Left);
                let uncut = least_radius(&reference.pieces[1].rows, &us, &ts, Side::Left);
                assert!(
                    (sliver - uncut).abs() <= 0.01 * uncut,
                    "h = {h}: the sliver curves at radius {sliver}, the uncut edge at {uncut}"
                );
            }
        }
    }
}

/// A break on a joint of the field's curve is a vertex, and every piece end stays where the
/// side put it, bit for bit. A half circle of two rational quarter arcs (a joint of multiplicity
/// 2 at `s = 1`, where ops snaps a piece end onto the knot) cut in three pieces of one field: at
/// `s = 0.6`, inside an arc, the break is not a vertex; at the joint it is (the targets jump there
/// in homogeneous form), as a cut inside a piece is.
#[test]
fn a_break_on_a_circle_joint_stays_a_vertex() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let arc = [
        ([2.0, 0.0], 1.0),
        ([2.0, 2.0], w),
        ([0.0, 2.0], 1.0),
        ([-2.0, 2.0], w),
        ([-2.0, 0.0], 1.0),
    ];
    let pts = arc
        .iter()
        .map(|(c, wt)| CPoint::new(c[0] * wt, c[1] * wt, 0.0, *wt))
        .collect();
    let half = Curve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]).unwrap();
    for order in [1, 2] {
        let f = plane(&half, Vec3::Z, Sense::Natural, order).unwrap();
        let at = |s0: f64, s1: f64| Piece {
            field: &f,
            range: [s0, s1],
            reversed: false,
            side_range: [s0 / 2.0, s1 / 2.0],
            joints: &[],
        };
        let pieces = [at(0.0, 0.6), at(0.6, 1.0), at(1.0, 2.0)];
        let free = Vec3::new(0.0, 0.0, 1.0);
        let four = [vertex(free), vertex(free), vertex(free), vertex(free)];
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &four,
            corners: [false, false],
            lines: &[],
        };
        let plan = side_plan(&side, None).unwrap();
        assert_eq!(plan.through, [false, true, false, false], "G{order}");
        let made = side_targets(&side, None).unwrap();
        assert_eq!(made.pieces.len(), 3);
        for (p, c) in made.pieces.iter().zip(&pieces) {
            assert_eq!(
                p.range.map(f64::to_bits),
                c.side_range.map(f64::to_bits),
                "G{order}"
            );
            let (lo, hi) = p.rows[0].param_bounds();
            assert_eq!(
                [lo, hi].map(f64::to_bits),
                c.side_range.map(f64::to_bits),
                "G{order}"
            );
        }
    }
}

/// The field of a face beside a curve lying on it, to an order.
type Beside<'a> = &'a dyn Fn(&Curve, usize) -> Result<CrossField>;

/// Two arcs that meet at `s = 1` in one direction, as one rational quadratic on `[0, 2]`: each the
/// unit circle's from angle `-t` to 0 or from 0 to `t`, mapped by its linear map of `(1, cos, sin)`,
/// homogeneous. The point at angle 0 must be the same, up to a factor.
fn two_arcs(maps: [&dyn Fn(f64, f64, f64) -> CPoint; 2], t: [f64; 2]) -> Curve {
    let arc = |map: &dyn Fn(f64, f64, f64) -> CPoint, a: f64, b: f64| {
        let (m, w) = (0.5 * (a + b), det::cos(0.5 * (b - a)));
        [
            map(1.0, det::cos(a), det::sin(a)),
            map(w, det::cos(m), det::sin(m)),
            map(1.0, det::cos(b), det::sin(b)),
        ]
    };
    let (l, r) = (arc(maps[0], -t[0], 0.0), arc(maps[1], 0.0, t[1]));
    let k = l[2].w / r[0].w;
    let rest = r[1..].iter().map(|&p| lin4(k, p, 0.0, p));
    let pts = l.into_iter().chain(rest).collect();
    Curve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]).unwrap()
}

/// The strip has no crease at a joint of the edge where its curvature jumps ([`super::super::slopes`]),
/// whatever analytic face lies beside it. One edge of one speed with a joint in its middle:
/// - on a plane, two cubics whose second derivatives differ both across the edge and along it;
/// - on a plane, two arcs of radii 1 and 2, whose weight changes its slope at the joint as well;
/// - on a sphere, arcs of two circles; on a cylinder and on a cone, a circle and an oblique section
///   touching it;
/// - on a plane, a cubic of continuous curvature whose curvature changes its slope at two knots, the
///   row leaning along it: at G2 `T_2` holds `β² E''`.
///
/// Beside a wall whose own bend jumps, a leaning row may leave a crease of 1e-4 rad ([`super::super::lean`]),
/// also where two edges of different orders meet.
///
/// A smooth face over the side, turning up out of the neighbour's tangent plane, is made to hold the
/// side's targets at G1 and G2, on the part and on its copy a thousand times as large, the edge whole
/// and as two edges that meet at the joint. Its normals on the two sides of each joint are compared
/// over the whole depth ([`crease`]). The bound is rounding's: a normal's
/// jump is that of `S_u` over its length, and `S_u` is a difference of coefficients over a knot span,
/// so their rounding, some hundreds of operations on numbers of the part's size (`1e-13` of it), is
/// lifted by at most the degree along (14) over the least span (1/16 of the side) to a few `1e-11`.
/// Without one slope the jumps were 0.03° to 2°.
#[test]
fn a_jump_in_the_edges_curvature_leaves_no_crease_in_the_strip() {
    use crate::nurbs::srf_attach::field::{ruled, sphere, Ruling};
    let flat = |pts: &[[f64; 2]], knots: &[f64]| {
        let pts = pts
            .iter()
            .map(|&[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0)))
            .collect();
        Curve::new(pts, 3, knots.to_vec()).unwrap()
    };
    let cubics = flat(
        &[
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.5],
            [3.0, 1.0],
            [4.0, 1.5],
            [5.2, 1.5],
            [6.0, 1.0],
        ],
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
    );
    let smooth = flat(
        &[
            [0.0, 0.0],
            [0.7, 0.0],
            [2.0, 0.6],
            [4.0, 1.4],
            [5.2, 1.1],
            [6.0, 0.4],
        ],
        &[0.0, 0.0, 0.0, 0.0, 0.8, 1.0, 2.0, 2.0, 2.0, 2.0],
    );
    let circle = |w: f64, c: f64, s: f64| CPoint::new(c, s, 0.0, w);
    // the circle twice as large that touches it at angle 0
    let larger = |w: f64, c: f64, s: f64| CPoint::new(2.0 * c - w, 2.0 * s, 0.0, w);
    // the unit sphere's circle through (1, 0, 0) along y, in the plane turned by `a` about y
    let on_sphere = |a: f64| {
        move |w: f64, c: f64, s: f64| {
            let (sin, cos) = det::sin_cos(a);
            let (foot, out) = (
                Vec3::new(sin * sin, 0.0, sin * cos),
                Vec3::new(cos * cos, 0.0, -sin * cos),
            );
            let p = foot * w + out * c + Vec3::Y * (cos * s);
            CPoint::new(p.x, p.y, p.z, w)
        }
    };
    let oblique = |w: f64, c: f64, s: f64| CPoint::new(c, s, 0.8 * (w - c), w);
    let level = |w: f64, c: f64, s: f64| CPoint::new(c, s, w, w);
    // the section of the cone x² + y² = z² by the plane z - 1 = 0.8 (1 - x)
    let across = |w: f64, c: f64, s: f64| CPoint::new(1.8 * c, 1.8 * s, 1.8 * w, w + 0.8 * c);
    // arcs of radii `a` and `b` have one speed at the joint where their chords are equal
    let same = |t: f64, a: f64, b: f64| [t, 2.0 * det::asin(a / b * det::sin(0.5 * t))];
    let (small, large) = (on_sphere(1.0), on_sphere(0.2));
    let arcs = two_arcs([&circle, &larger], same(0.6, 1.0, 2.0));
    let ball = two_arcs([&large, &small], same(0.5, det::cos(0.2), det::cos(1.0)));
    let tube = two_arcs([&circle, &oblique], [0.6; 2]);
    let cone = two_arcs([&level, &across], [0.6; 2]);
    let up = Sense::Natural;
    let on_plane: Beside = &|c, order| plane(c, Vec3::Z, up, order);
    let on_ball: Beside = &|c, order| sphere(c, Vec3::ZERO, up, order);
    let on_tube: Beside = &|c, order| ruled(c, Ruling::Axis(Vec3::Z), up, order);
    let on_cone: Beside = &|c, order| ruled(c, Ruling::Apex(Vec3::ZERO), up, order);
    let cases = [
        ("two cubics on a plane", &cubics, on_plane, 0.0),
        ("two arcs on a plane", &arcs, on_plane, 0.0),
        ("a sphere", &ball, on_ball, 0.0),
        ("a cylinder", &tube, on_tube, 0.0),
        ("a cone", &cone, on_cone, 0.0),
        ("a lean", &smooth, on_plane, 0.5),
    ];
    for (name, edge, beside, lean) in cases {
        for (size, order, cut) in [
            (1.0, 1, false),
            (1.0, 2, false),
            (1.0, 1, true),
            (1.0, 2, true),
            (1000.0, 1, false),
            (1000.0, 2, true),
        ] {
            let edge = map_pts(edge, |p| {
                CPoint::new(size * p.x, size * p.y, size * p.z, p.w)
            })
            .unwrap();
            let orders = vec![order; if cut { 2 } else { 1 }];
            let e = crease(&edge, beside, &orders, lean);
            assert!(
                e < 1e-9,
                "{name}, G{order}, {size} times, cut {cut}: a crease of {}°",
                e.to_degrees()
            );
        }
    }
    // a wall swept along a spline whose bend jumps where two edges of different orders meet, and changes
    // its rate at a knot of each: the leaning rows leave no more than a lean may, whichever comes first
    let wall = [
        [0.0, 0.0],
        [0.5, 0.0],
        [1.4, 0.2],
        [2.4, 0.7],
        [3.4, 1.2],
        [4.6, 1.3],
        [5.4, 1.0],
        [6.0, 0.4],
    ]
    .map(|[x, z]| CPoint::from_point(Vec3::new(x, 0.0, z)));
    let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
    let on_wall: Beside = &|c, order| {
        Ok(CrossField {
            analytic: false,
            ..ruled(c, Ruling::Axis(Vec3::Y), up, order)?
        })
    };
    for size in [1.0, 1000.0] {
        let points = wall.map(|p| CPoint::new(size * p.x, size * p.y, size * p.z, p.w));
        let edge = Curve::new(points.to_vec(), 3, knots.to_vec()).unwrap();
        for lean in [0.3, 1.0] {
            for orders in [[1, 2], [2, 1]] {
                let e = crease(&edge, on_wall, &orders, lean);
                assert!(
                    e < 1e-4,
                    "a wall, G{} then G{}, {size} times, a lean of {lean}: a crease of {e}",
                    orders[0],
                    orders[1]
                );
            }
        }
    }
    // two lines joined by a quarter turn of a thirtieth of a cage span, the sheet outside it: the
    // strip's first rows of control points run forward everywhere, by a third of the edge's step or
    // more (they are 1 along the lines and more round the arc before the slopes change)
    let (r, w) = (1.25 / 30.0, 0.5_f64.sqrt());
    let turn = Curve::new(
        vec![
            CPoint::from_point(Vec3::new(5.0, 0.0, 0.0)),
            CPoint::new((5.0 + r) * w, 0.0, 0.0, w),
            CPoint::from_point(Vec3::new(5.0 + r, -r, 0.0)),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let short = std::f64::consts::FRAC_PI_2 * r / 1.25;
    let ends = [0.0, 4.0, 4.0 + short, 8.0 + short];
    for order in [1, 2] {
        let fields = [
            line(Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0)),
            turn.clone(),
            line(
                Vec3::new(5.0 + r, -r, 0.0),
                Vec3::new(5.0 + r, -5.0 - r, 0.0),
            ),
        ]
        .map(|c| plane(&c, Vec3::Z, Sense::Reversed, order).unwrap());
        let outward = -xyz(fields[0].n_u.as_ref().unwrap().cpts()[0]).y.signum();
        assert!(outward > 0.0, "the sheet lies outside the turn");
        let pieces: Vec<Piece> = fields
            .iter()
            .zip(ends.windows(2))
            .map(|(f, w)| piece(f, [w[0], w[1]]))
            .collect();
        let row = Vec3::new(1.0, 1.0, 0.3);
        let vertices = vec![
            Vertex {
                d_free: row,
                fade: 1.0,
                bisect: None,
            };
            4
        ];
        let lines: Vec<f64> = (1..8).map(f64::from).collect();
        let side = SideInput {
            pieces: &pieces,
            order,
            vertices: &vertices,
            corners: [false, false],
            lines: &lines,
        };
        let mut plan = side_plan(&side, None).unwrap();
        plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
        for t in side_rows(&plan, [None, None], None).unwrap().pieces {
            let [a, b] = t.range;
            let step = if order == 1 { 0.25 } else { 0.2 };
            let at = |i: u32| {
                let j = euclidean_jet(&t.rows, a + (b - a) * f64::from(i) / 2000.0).unwrap();
                (j[0], j[0] + j[1] * step)
            };
            for i in 0..2000 {
                let ((e0, p0), (e1, p1)) = (at(i), at(i + 1));
                let edge = e1 - e0;
                let forward = (p1 - p0).dot(edge) / edge.length_squared();
                assert!(forward > 0.33, "G{order}, step {i} of {a}..{b}: {forward}");
            }
        }
    }
}

/// The largest angle between the normals on the two sides of a joint of `edge` (on `[0, 2]`, a
/// joint at 1), over the whole depth of a bicubic face made to hold the side's targets to `orders`.
/// `edge` is one edge, or two that meet at 1, with an order each. The face leaves the neighbour at 0.35
/// of the edge's length, turning up by 0.6 and leaning along the edge by `lean` of that.
fn crease(edge: &Curve, beside: Beside, orders: &[usize], lean: f64) -> f64 {
    use crate::nurbs::srf_attach::strip::{exact_side_orders, OrderDrop};
    use crate::nurbs::srf_basic::Surface;
    let cut = orders.len() > 1;
    let ends: &[f64] = if cut { &[0.0, 1.0, 2.0] } else { &[0.0, 2.0] };
    let fields: Vec<CrossField> = ends
        .windows(2)
        .zip(orders)
        .map(|(w, &order)| beside(&edge.extract_seg(w[0], w[1]).unwrap(), order).unwrap())
        .collect();
    let at = |s: f64| {
        let side = if s < 2.0 { Side::Right } else { Side::Left };
        edge.derivs(s, side, 1).unwrap()
    };
    let point = |s: f64| at(s)[0];
    let long = (point(2.0) - point(0.0)).length();
    // `N_u` at the joint: the last field's start, or the one field's middle
    let across = fields.last().unwrap().n_u.as_ref().unwrap();
    let away = -xyz(across.extract_seg(1.0, 2.0).unwrap().cpts()[0]);
    let along = at(1.0)[1];
    let normal = unit(along.cross(away)).unwrap();
    let row = (unit(away).unwrap() + normal * 0.6 + unit(along).unwrap() * lean) * (0.35 * long);
    let pieces: Vec<Piece> = fields
        .iter()
        .zip(ends.windows(2))
        .map(|(field, w)| Piece {
            field,
            range: [w[0], w[1]],
            reversed: false,
            side_range: [0.5 * w[0], 0.5 * w[1]],
            joints: &[],
        })
        .collect();
    let lines = [0.25, 0.5, 0.75];
    let vertices = vec![vertex(row); ends.len()];
    let side = SideInput {
        pieces: &pieces,
        order: *orders.iter().max().unwrap(),
        vertices: &vertices,
        corners: [false, false],
        lines: &lines,
    };
    let mut plan = side_plan_orders(&side, orders, None).unwrap();
    plan.follow(&lines, &mut |_, _| Ok(row)).unwrap();
    let made = side_rows(&plan, [None, None], None).unwrap();
    assert!(!made.faded, "one face lies beside the edge");
    // the face behind, bicubic, cut where the side is
    let clamped = |a: f64, b: f64| vec![a, a, a, a, b, b, b, b];
    let columns: Vec<Curve> = (0..4)
        .map(|j| {
            let j = f64::from(j);
            let pts = (0..4)
                .map(|i| {
                    let p = point(2.0 * f64::from(i) / 3.0);
                    CPoint::from_point(p + row * j + normal * (0.1 * long * j * j))
                })
                .collect();
            Curve::new(pts, 3, clamped(0.0, 1.0)).unwrap()
        })
        .collect();
    let cages: Vec<Surface> = pieces
        .iter()
        .map(|p| {
            let [a, b] = p.side_range;
            let part: Vec<Curve> = columns
                .iter()
                .map(|c| c.extract_seg(a, b).unwrap())
                .collect();
            let net = (0..4)
                .map(|i| part.iter().map(|c| c.cpts()[i]).collect())
                .collect();
            Surface::new(net, 3, 3, clamped(a, b), clamped(0.0, 1.0)).unwrap()
        })
        .collect();
    // where the orders differ the higher eases to the lower over its own face
    let drops: Vec<OrderDrop> = orders
        .windows(2)
        .filter(|o| o[0] != o[1])
        .map(|o| OrderDrop {
            before: 0,
            after: 1,
            scale: 1.0,
            ease_end: if o[0] > o[1] { (0, 0.0) } else { (1, 1.0) },
        })
        .collect();
    let faces = exact_side_orders(&cages, &made.pieces, orders, &drops, None)
        .unwrap()
        .faces;
    let mut worst = 0.0_f64;
    for joint in curve_knots(edge) {
        for i in 0..=100 {
            let v = f64::from(i) / 100.0;
            let deep = if i == 100 { Side::Left } else { Side::Right };
            let normal = |face: &Surface, s: Side| {
                let d = face.derivs(0.5 * joint, v, s, deep, false, 1, 1).unwrap();
                d[1][0].cross(d[0][1])
            };
            let second = if cut && joint >= 1.0 {
                &faces[1]
            } else {
                &faces[0]
            };
            let first = if cut && joint > 1.0 {
                &faces[1]
            } else {
                &faces[0]
            };
            let (a, b) = (normal(first, Side::Left), normal(second, Side::Right));
            for n in [a, b] {
                let size = n.length();
                assert!(size > 0.0 && size.is_finite(), "no normal at {joint}, {v}");
            }
            worst = worst.max(det::atan2(a.cross(b).length(), a.dot(b)));
        }
    }
    worst
}
