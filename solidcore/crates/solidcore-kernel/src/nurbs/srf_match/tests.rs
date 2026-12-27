//! A boundary matched to another surface's: a 2 degree kink taken out at G1, a curvature jump
//! taken out at G2 on a curved neighbour, how far one row and three rows carry a G0 move, and the
//! refusals.

use super::*;
use crate::math::det;

/// A surface of degrees `(p, q)` on clamped Bezier knots through the rows of points `rows` (each
/// along v).
fn bezier(rows: &[&[[f64; 3]]]) -> Surface {
    let p = rows.len() - 1;
    let q = rows[0].len() - 1;
    let net: Vec<Vec<CPoint>> = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|c| CPoint::from_point(Vec3::new(c[0], c[1], c[2])))
                .collect()
        })
        .collect();
    let knots = |d: usize| {
        let mut k = vec![0.0; d + 1];
        k.extend(vec![1.0; d + 1]);
        k
    };
    Surface::new(net, p, q, knots(p), knots(q)).unwrap()
}

/// A flat 10 by 10 sheet in `z = h`, from `x = 0` (its `u = 0` side) to `x = 10`.
fn flat(h: f64) -> Surface {
    bezier(&[
        &[[0.0, 0.0, h], [0.0, 10.0, h]],
        &[[10.0, 0.0, h], [10.0, 10.0, h]],
    ])
}

fn rows(n: usize, blend: f64) -> MatchRows {
    MatchRows { rows: n, blend }
}

/// A neighbour coming up to `x = 0` (its `u = 1` side) from `x < 0`, 2 degrees off the flat
/// sheet's plane: matched at G1, the kink goes and the edge stays.
#[test]
fn a_two_degree_kink_is_taken_out_at_g1() {
    let a = 2.0_f64.to_radians();
    let (c, s) = (10.0 * det::cos(a), 10.0 * det::sin(a));
    let neighbour = bezier(&[
        &[[-c, 0.0, s], [-c, 10.0, s]],
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
    ]);
    let m = match_boundary(
        &flat(0.0),
        Boundary::Left,
        &neighbour,
        Boundary::Right,
        MatchOrder::G1,
        rows(2, 0.5),
    )
    .unwrap();
    assert!((m.before.angle - a).abs() < 1e-9, "{:?}", m.before);
    assert!(m.after.angle < 1e-9, "{:?}", m.after);
    assert!(m.after.gap < 1e-9, "{:?}", m.after);
    assert!(m.moved[0] < 1e-12, "the edge stays: {:?}", m.moved);
    assert!(m.moved[1] > 0.0, "{:?}", m.moved);
}

/// A curved neighbour (a parabolic arch, its end tangent level with the flat sheet, its end
/// curvature 1/25): the flat sheet is G1 to it already; matched at G2 its curvature across the
/// seam is the arch's.
#[test]
fn a_curvature_jump_is_taken_out_at_g2() {
    let arch = bezier(&[
        &[[-10.0, 0.0, -2.0], [-10.0, 10.0, -2.0]],
        &[[-5.0, 0.0, 0.0], [-5.0, 10.0, 0.0]],
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
    ]);
    let m = match_boundary(
        &flat(0.0),
        Boundary::Left,
        &arch,
        Boundary::Right,
        MatchOrder::G2,
        rows(3, 0.5),
    )
    .unwrap();
    assert!(m.before.angle < 1e-9, "{:?}", m.before);
    assert!((m.before.curvature - 0.04).abs() < 1e-9, "{:?}", m.before);
    assert!(m.after.curvature < 1e-9, "{:?}", m.after);
    assert!(m.after.angle < 1e-9, "{:?}", m.after);
    assert!(m.after.gap < 1e-9, "{:?}", m.after);
    // only the third row moves, along the normal (z)
    assert!(m.moved[0] < 1e-12 && m.moved[1] < 1e-12, "{:?}", m.moved);
    assert!(m.moved[2] > 0.0, "{:?}", m.moved);
}

/// Two sheets meeting along a parabolic arc. The shared normal turns through a right angle;
/// both sheets leave the boundary vertically, and `bulge` sets the target's curvature across it.
fn turning_normal_sheets(bulge: f64) -> (Surface, Surface) {
    let arc = [[10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let r = |scale: f64, z: f64| arc.map(|[x, y]| [scale * x, scale * y, z]);
    let sheet = bezier(&[&r(1.0, 0.0), &r(1.0, 5.0), &r(1.2, 10.0)]);
    let target = bezier(&[&r(bulge, -10.0), &r(1.0, -5.0), &r(1.0, 0.0)]);
    (sheet, target)
}

/// The G2 correction is normal at each station, even when those normals turn. Check zero and
/// nonzero target curvature directly from the derivatives, independently of the seam report.
#[test]
fn a_g2_match_holds_curvature_when_the_target_normal_turns() {
    for bulge in [1.0, 1.4] {
        let (sheet, target) = turning_normal_sheets(bulge);
        for blend in [0.0, 0.5, 1.0] {
            let m = match_boundary(
                &sheet,
                Boundary::Left,
                &target,
                Boundary::Right,
                MatchOrder::G2,
                rows(3, blend),
            )
            .unwrap();
            assert!(m.before.curvature > 0.04, "{:?}", m.before);
            assert!(m.after.gap < 1e-9, "{:?}", m.after);
            assert!(m.after.angle < 1e-9, "{:?}", m.after);
            assert!(m.after.curvature < 1e-9, "{:?}", m.after);
            assert!(m.moved[0] < 1e-12 && m.moved[1] < 1e-12, "{:?}", m.moved);
            assert!(m.moved[2] > 0.0, "{:?}", m.moved);
            for v in [0.0, 0.5, 1.0] {
                let side = side_at(v, 1.0);
                let d = m
                    .surface
                    .derivs(0.0, v, Side::Left, side, false, 2, 1)
                    .unwrap();
                let t = target
                    .derivs(1.0, v, Side::Right, side, false, 2, 1)
                    .unwrap();
                let n = t[1][0].cross(t[0][1]).unitize().unwrap();
                // Both across-seam directions are vertical, so their normal curvatures are
                // directly n . S_uu / |S_u|^2, with no change of tangent coordinates.
                let got = n.dot(d[2][0]) / d[1][0].length_squared();
                let want = n.dot(t[2][0]) / t[1][0].length_squared();
                assert!(
                    (got - want).abs() < 1e-9,
                    "v={v}, bulge={bulge}: {got} != {want}"
                );
                // Refinement protects the opposite boundary's position and tangent.
                let far = m
                    .surface
                    .derivs(1.0, v, Side::Right, side, false, 1, 0)
                    .unwrap();
                let old = sheet
                    .derivs(1.0, v, Side::Right, side, false, 1, 0)
                    .unwrap();
                assert!((far[0][0] - old[0][0]).length() < 1e-9);
                assert!((far[1][0] - old[1][0]).length() < 1e-9);
            }
        }
    }
}

/// Boundary turning, reversed target parameterisation and inserted knots keep the same G2
/// constraint. The inserted knots add stations away from the Bezier example's midpoint.
#[test]
fn a_turning_normal_g2_match_holds_on_every_side_and_at_refined_stations() {
    let (sheet, target) = turning_normal_sheets(1.4);
    let sheet = insert_knots(&sheet, &[0.2, 0.7], Direction::V).unwrap();
    let target = reverse_u(&target).unwrap();
    let sides = [
        Boundary::Left,
        Boundary::Right,
        Boundary::Bottom,
        Boundary::Top,
    ];
    for side in sides {
        let sheet = from_left(sheet.clone(), side).unwrap();
        for target_side in sides {
            for reversed in [false, true] {
                let mut target = target.clone();
                if reversed {
                    target.swap_uv();
                    target = reverse_u(&target).unwrap();
                    target.swap_uv();
                }
                let target = from_left(target, target_side).unwrap();
                let m = match_boundary(
                    &sheet,
                    side,
                    &target,
                    target_side,
                    MatchOrder::G2,
                    rows(3, 0.5),
                )
                .unwrap();
                assert!(m.after.gap < 1e-9, "{:?}", m.after);
                assert!(m.after.angle < 1e-9, "{:?}", m.after);
                assert!(m.after.curvature < 1e-9, "{:?}", m.after);
            }
        }
    }
}

/// The flat sheet 1 above its neighbour's edge, matched at G0: with one row only the edge row
/// moves; with three and a blend of a half the next rows follow by a half and a quarter.
#[test]
fn rows_and_blend_set_how_far_a_move_spreads() {
    let below = bezier(&[
        &[[-10.0, 0.0, 0.0], [-10.0, 10.0, 0.0]],
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
    ]);
    let one = match_boundary(
        &flat(1.0),
        Boundary::Left,
        &below,
        Boundary::Right,
        MatchOrder::G0,
        rows(1, 0.5),
    )
    .unwrap();
    assert!((one.moved[0] - 1.0).abs() < 1e-12, "{:?}", one.moved);
    assert_eq!((one.moved[1], one.moved[2]), (0.0, 0.0));
    assert!(one.after.gap < 1e-12, "{:?}", one.after);
    let three = match_boundary(
        &flat(1.0),
        Boundary::Left,
        &below,
        Boundary::Right,
        MatchOrder::G0,
        rows(3, 0.5),
    )
    .unwrap();
    let want = [1.0, 0.5, 0.25];
    for (got, want) in three.moved.iter().zip(want) {
        assert!((got - want).abs() < 1e-12, "{:?}", three.moved);
    }
    assert!(three.after.gap < 1e-12, "{:?}", three.after);
}

/// The sides turn: the same G1 match from the flat sheet's `v = 0` side (`Bottom`) to a
/// neighbour along `y < 0` gives the same seam.
#[test]
fn a_bottom_boundary_matches_as_a_left_one() {
    let a = 2.0_f64.to_radians();
    let (c, s) = (10.0 * det::cos(a), 10.0 * det::sin(a));
    // the flat sheet with u along x and v along y: its v = 0 side is y = 0
    let sheet = bezier(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
    ]);
    let neighbour = bezier(&[
        &[[0.0, -c, s], [0.0, 0.0, 0.0]],
        &[[10.0, -c, s], [10.0, 0.0, 0.0]],
    ]);
    let m = match_boundary(
        &sheet,
        Boundary::Bottom,
        &neighbour,
        Boundary::Top,
        MatchOrder::G1,
        rows(2, 0.0),
    )
    .unwrap();
    assert!((m.before.angle - a).abs() < 1e-9, "{:?}", m.before);
    assert!(m.after.angle < 1e-9, "{:?}", m.after);
    // the result has the sheet's own orientation: its v = 0 side still at y = 0
    let r = m.surface.parameter_bounds();
    let p = point(&m.surface, r.ul, r.vb).unwrap();
    assert!((p - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-12, "{p:?}");
}

/// The refusals: a target whose boundary is one point, rows below the order, a blend out of
/// range.
#[test]
fn degenerate_targets_and_bad_rows_are_refused() {
    let point_side = bezier(&[
        &[[-10.0, 0.0, 0.0], [-10.0, 10.0, 0.0]],
        &[[0.0, 5.0, 0.0], [0.0, 5.0, 0.0]],
    ]);
    let refused = |r| matches!(r, Err(SolidError::InvalidInput { .. }));
    assert!(refused(match_boundary(
        &flat(0.0),
        Boundary::Left,
        &point_side,
        Boundary::Right,
        MatchOrder::G1,
        rows(2, 0.5),
    )));
    assert!(refused(match_boundary(
        &flat(0.0),
        Boundary::Left,
        &flat(0.0),
        Boundary::Right,
        MatchOrder::G2,
        rows(2, 0.5),
    )));
    assert!(refused(match_boundary(
        &flat(0.0),
        Boundary::Left,
        &flat(0.0),
        Boundary::Right,
        MatchOrder::G0,
        rows(1, 1.5),
    )));
}

// ---- a boundary matched to its own mirror ------------------------------------------------------

/// The plane `y = 0`, the side plane of a car: its point and normal.
const SIDE: (Vec3, Vec3) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));

/// A deck coming up to `y = 0` (its `u = 0` side) 20 degrees off square to the plane: its first
/// column of control points on the plane, the next rising 20 degrees from the plane's normal.
fn leaning_deck() -> Surface {
    let a = 20.0_f64.to_radians();
    let (c, s) = (10.0 * det::cos(a), 10.0 * det::sin(a));
    bezier(&[
        &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0]],
        &[[0.0, c, s], [10.0, c, s], [20.0, c, s]],
        &[
            [0.0, 2.0 * c, 2.0 * s + 1.0],
            [10.0, 2.0 * c, 2.0 * s + 2.0],
            [20.0, 2.0 * c, 2.0 * s + 1.0],
        ],
    ])
}

/// The deck leaves the plane 20 degrees off square, so it meets its mirror at a 40 degree
/// crease. Matched at G1 the next row leaves square to the plane: the seam with the mirror has no
/// gap, no crease and no curvature jump (a surface square to its mirror plane is curvature
/// continuous with its mirror), and the edge row stays where it was.
#[test]
fn a_boundary_leaning_off_its_mirror_plane_is_made_square_to_it() {
    let (o, n) = SIDE;
    let m = match_plane(
        &leaning_deck(),
        Boundary::Left,
        o,
        n,
        MatchOrder::G1,
        rows(2, 0.5),
    )
    .unwrap();
    assert!(
        (m.before.angle - 40.0_f64.to_radians()).abs() < 1e-9,
        "{:?}",
        m.before
    );
    assert!(m.after.gap < 1e-12, "{:?}", m.after);
    assert!(m.after.angle < 1e-12, "{:?}", m.after);
    assert!(m.after.curvature < 1e-9, "{:?}", m.after);
    assert!(
        m.moved[0] < 1e-12,
        "the edge stays on the plane: {:?}",
        m.moved
    );
    assert!(m.moved[1] > 0.0, "{:?}", m.moved);
}

/// A curved deck, its edge 1 off the plane and leaning: matched at G2 (the same rows as G1, the
/// curvature following by symmetry) the edge is on the plane and the seam with its mirror holds
/// G2, measured.
#[test]
fn a_curved_boundary_off_its_plane_meets_its_mirror_at_g2() {
    let deck = bezier(&[
        &[[0.0, 1.0, 0.0], [10.0, 1.5, 2.0], [20.0, 1.0, 0.0]],
        &[[2.0, 6.0, 1.0], [10.0, 6.0, 3.0], [18.0, 6.0, 1.0]],
        &[[3.0, 12.0, 0.0], [10.0, 12.0, 2.0], [17.0, 12.0, 0.0]],
    ]);
    let (o, n) = SIDE;
    let m = match_plane(&deck, Boundary::Left, o, n, MatchOrder::G2, rows(3, 0.5)).unwrap();
    assert!(m.before.gap > 0.9, "{:?}", m.before);
    assert!(m.after.gap < 1e-12, "{:?}", m.after);
    assert!(m.after.angle < 1e-12, "{:?}", m.after);
    assert!(m.after.curvature < 1e-9, "{:?}", m.after);
}

/// The refusals: a normal of no length, a boundary that runs along the plane without leaving it
/// (a sheet lying in its mirror plane has no seam with its mirror), a boundary that leaves the
/// plane to both sides, and rows below what the order fixes.
#[test]
fn degenerate_planes_and_boundaries_are_refused() {
    let refused = |r| matches!(r, Err(SolidError::InvalidInput { .. }));
    let (o, n) = SIDE;
    assert!(refused(match_plane(
        &leaning_deck(),
        Boundary::Left,
        o,
        Vec3::new(0.0, 0.0, 0.0),
        MatchOrder::G1,
        rows(2, 0.5),
    )));
    // flat(0) lies in z = 0: its x = 0 side runs along the plane z = 0 without leaving it
    assert!(refused(match_plane(
        &flat(0.0),
        Boundary::Left,
        o,
        Vec3::new(0.0, 0.0, 1.0),
        MatchOrder::G1,
        rows(2, 0.5),
    )));
    let crossing = bezier(&[
        &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &[[0.0, 5.0, 0.0], [10.0, -5.0, 0.0]],
    ]);
    assert!(refused(match_plane(
        &crossing,
        Boundary::Left,
        o,
        n,
        MatchOrder::G1,
        rows(2, 0.5)
    )));
    assert!(refused(match_plane(
        &leaning_deck(),
        Boundary::Left,
        o,
        n,
        MatchOrder::G1,
        rows(1, 0.5)
    )));
}

/// A sheet leaving `x = 0` (its `u = 0` side) level, that side bent by up to `h` to both sides of
/// the line it was meant for: a cubic along v, 9 long and 6 wide.
fn wavering(h: f64) -> Surface {
    let across = |x: f64| [[x, 0.0, 0.0], [x, 3.0, 0.0], [x, 6.0, 0.0], [x, 9.0, 0.0]];
    let mut side = across(0.0);
    side[1][2] = 4.0 * h;
    side[2][2] = -4.0 * h;
    bezier(&[&side, &across(2.0), &across(4.0), &across(6.0)])
}

/// A side a hair off a curve is put on it (solidcraft#41734): on a circle's arc no cubic follows,
/// so its spans are halved until it lies there between its stations too. Nothing else of the
/// sheet moves by more than the side did, and its far side not at all.
#[test]
fn a_side_off_its_curve_by_a_fit_s_error_is_put_on_it() {
    // the arc of radius 5000 through the side's ends, 2e-3 off the line at its middle
    let (r, half) = (5000.0_f64, 4.5_f64);
    let low = (r * r - half * half).sqrt();
    let onto = |p: Vec3| -> Result<Option<Vec3>> {
        let centre = Vec3::new(0.0, half, -low);
        let out = Vec3::new(0.0, p.y - centre.y, p.z - centre.z);
        Ok(Some(centre + out * (r / out.length())))
    };
    let s = wavering(1e-3);
    let made = side_onto(&s, Boundary::Left, 5e-3, 1e-9, onto)
        .unwrap()
        .unwrap();
    for i in 0..=200 {
        let v = f64::from(i) / 200.0;
        let p = point(&made, 0.0, v).unwrap();
        let off = (p - onto(p).unwrap().unwrap()).length();
        assert!(off < 1e-9, "{off:e} off the arc at {v}");
        for u in [0.0, 0.3, 0.7, 1.0] {
            let moved = (point(&made, u, v).unwrap() - point(&s, u, v).unwrap()).length();
            let most = 5e-3 * crate::math::det::powi(1.0 - u, 3) + 1e-12;
            assert!(moved <= most, "{moved:e} at ({u}, {v})");
        }
    }
    // on it already, or farther than asked: left alone
    assert!(side_onto(&made, Boundary::Left, 5e-3, 1e-9, onto)
        .unwrap()
        .is_none());
    assert!(side_onto(&s, Boundary::Left, 1e-3, 1e-9, onto)
        .unwrap()
        .is_none());
    // no curve there
    assert!(side_onto(&s, Boundary::Left, 5e-3, 1e-9, |_| Ok(None))
        .unwrap()
        .is_none());
}

/// A sheet that leaves the plane `z = 0` along its side and passes it by 1e-5 beside it is kept
/// behind it, moving no farther than asked; one that crosses it is not touched, nor is one that
/// lies along it (solidcraft#41734).
#[test]
fn a_sheet_that_passes_a_plane_by_a_hair_is_kept_behind_it() {
    let row = |x: f64, z: f64| [[x, 0.0, z], [x, 5.0, z], [x, 10.0, z]];
    let sheet = |first: f64, last: f64| {
        bezier(&[
            &row(0.0, 0.0),
            &row(2.0, first),
            &row(4.0, last),
            &row(6.0, 4.0 * last),
        ])
    };
    let up = Vec3::new(0.0, 0.0, 1.0);
    for down in [up, -up] {
        let s = sheet(4e-4, -1.0);
        let made = kept_behind(&s, Vec3::new(0.0, 0.0, 0.0), down, 5e-5)
            .unwrap()
            .unwrap();
        let (mut before, mut after, mut moved) = (0.0_f64, 0.0_f64, 0.0_f64);
        for i in 0..=2000 {
            // the hair is beside the side: within 1e-3 of it
            let u = crate::math::det::powi(f64::from(i) / 2000.0, 3);
            let (a, b) = (point(&s, u, 0.4).unwrap(), point(&made, u, 0.4).unwrap());
            before = before.max(a.z);
            after = after.max(b.z);
            moved = moved.max((b - a).length());
        }
        assert!(before > 1e-8, "the sheet passes the plane: {before:e}");
        assert!(after <= 1e-12, "{after:e} past the plane");
        assert!(moved <= 5e-5, "{moved:e}");
    }
    let origin = Vec3::new(0.0, 0.0, 0.0);
    // it crosses: 0.4 past the plane
    assert!(kept_behind(&sheet(1.0, -1.0), origin, up, 5e-5)
        .unwrap()
        .is_none());
    // it lies along it
    assert!(kept_behind(&sheet(1e-5, -1e-5), origin, up, 5e-5)
        .unwrap()
        .is_none());
    // nothing of it is past it
    assert!(kept_behind(&sheet(0.0, -1.0), origin, up, 5e-5)
        .unwrap()
        .is_none());
}
