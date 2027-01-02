//! A curve on a sheet offset along it: a circle round a cylinder offset 30 along it stays on the
//! cylinder, 30 above or below; a line on a flat sheet gives the parallel line; an offset that
//! would leave the sheet and malformed asks are refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic,
    clippy::disallowed_methods // the test's own sampling and radii, not ops computing geometry
)]

use solidcore::math::det;
use solidcore_ops::curve::{
    circle, offset_ends_on_surface_over, offset_on_surface, offset_on_surface_over, OffsetSide,
};
use solidcore_ops::sweep::{loft, Curve as Sweep};
use solidcore_ops::Error;
use solidcore_record::brep::{Brep, Curve, Frame, Natural};

/// `n + 1` points at even steps of `piece`'s own range, by the kernel's evaluation.
fn points_of(piece: &Curve, n: u32) -> Vec<[f64; 3]> {
    let k = solidcore::Kernel::default();
    let range = match (piece, piece.natural()) {
        (Curve::Line { .. }, _) => [0.0, 1.0],
        (_, Natural::Periodic) => [0.0, std::f64::consts::TAU],
        (_, Natural::Range(lo, hi)) => [lo, hi],
    };
    let record = solidcore_convert::curve(piece).unwrap();
    let made = solidcore::curve::from_parameters::from_parameters(&k, &record, range).unwrap();
    (0..=n)
        .map(|i| {
            let at = made
                .curve
                .evaluate_point(&k, made.interval.evaluate(f64::from(i) / f64::from(n)))
                .unwrap();
            [at.x, at.y, at.z]
        })
        .collect()
}

/// The ruled one-face sheet between two sweep curves, as a record.
fn sheet(a: Sweep, b: Sweep) -> Brep {
    let body = loft(&[vec![a], vec![b]], 1, false).unwrap();
    body.to_record().unwrap().0
}

/// A whole turn of radius 50 about z at height `z`, as a sweep curve.
fn turn(z: f64) -> Sweep {
    Sweep::Arc {
        center: [0.0, 0.0, z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 50.0,
        start: 0.0,
        end: std::f64::consts::TAU,
    }
}

fn round(z: f64) -> Curve {
    circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 50.0).unwrap()
}

fn flat() -> Brep {
    sheet(
        Sweep::Line {
            start: [0.0, 0.0, 0.0],
            end: [20.0, 0.0, 0.0],
        },
        Sweep::Line {
            start: [0.0, 10.0, 0.0],
            end: [20.0, 10.0, 0.0],
        },
    )
}

/// A cylinder of radius 50 from z = 0 to 100, and its circle at z = 50 offset 30 each way along
/// it: every point of each offset lies on the cylinder, 30 above or below.
#[test]
fn a_circle_round_a_cylinder_offsets_along_it() {
    let wall = sheet(turn(0.0), turn(100.0));
    let mut zs = Vec::new();
    for side in [OffsetSide::Left, OffsetSide::Right] {
        let o = offset_on_surface(&round(50.0), &wall, 30.0, side, 1e-3).unwrap();
        assert!(o.deviation <= 1e-3, "{side:?}: {}", o.deviation);
        let pts = points_of(&o.curve, 80);
        for p in &pts {
            assert!((det::hypot(p[0], p[1]) - 50.0).abs() <= 1e-3, "{p:?}");
            assert!(((p[2] - 50.0).abs() - 30.0).abs() <= 1e-3, "{p:?}");
        }
        zs.push(pts[0][2]);
    }
    zs.sort_by(f64::total_cmp);
    assert!(
        (zs[0] - 20.0).abs() <= 1e-3 && (zs[1] - 80.0).abs() <= 1e-3,
        "{zs:?}"
    );
}

/// A line across a flat sheet offset 3: the parallel line, 3 from it in the sheet.
#[test]
fn a_line_on_a_flat_sheet_offsets_to_the_parallel_line() {
    let flat = flat();
    let line = Curve::Line {
        start: [2.0, 5.0, 0.0],
        end: [18.0, 5.0, 0.0],
    };
    for side in [OffsetSide::Left, OffsetSide::Right] {
        let o = offset_on_surface(&line, &flat, 3.0, side, 1e-6).unwrap();
        for p in points_of(&o.curve, 40) {
            assert!(
                ((p[1] - 5.0).abs() - 3.0).abs() <= 1e-6 && p[2].abs() <= 1e-9,
                "{p:?}"
            );
        }
    }
}

/// A part of a bounded curve: inside its parameter domain it is offset; past the domain's end
/// it is refused rather than evaluated at the clamped end.
#[test]
fn a_part_past_a_bounded_curves_domain_is_refused() {
    let flat = flat();
    // A straight polyline along y = 5, its parameter 0 to 2 (x = 2, 10, 18).
    let poly = Curve::Polyline {
        points: vec![[2.0, 5.0, 0.0], [10.0, 5.0, 0.0], [18.0, 5.0, 0.0]],
    };
    let o =
        offset_on_surface_over(&poly, [0.25, 1.75], &flat, 3.0, OffsetSide::Left, 1e-6).unwrap();
    let pts = points_of(&o.curve, 8);
    // Parameter 0.25 is x = 4, 1.75 is x = 16; the offset is 3 across the sheet.
    for p in &pts {
        assert!(
            ((p[1] - 5.0).abs() - 3.0).abs() <= 1e-6 && p[2].abs() <= 1e-9,
            "{p:?}"
        );
    }
    let xs = [pts[0][0], pts[8][0]];
    assert!(
        (xs[0].min(xs[1]) - 4.0).abs() <= 1e-6 && (xs[0].max(xs[1]) - 16.0).abs() <= 1e-6,
        "{xs:?}"
    );
    for range in [[1.0, 2.5], [-0.5, 1.0], [1.0, 1.0], [f64::NAN, 1.0]] {
        assert_eq!(
            offset_on_surface_over(&poly, range, &flat, 3.0, OffsetSide::Left, 1e-6).err(),
            Some(Error::Argument),
            "{range:?}"
        );
    }
}

/// An offset that would run off the sheet, and malformed asks, are refused.
#[test]
fn malformed_and_off_sheet_offsets_are_refused() {
    let flat = flat();
    let near_edge = Curve::Line {
        start: [2.0, 9.0, 0.0],
        end: [18.0, 9.0, 0.0],
    };
    let left = offset_on_surface(&near_edge, &flat, 3.0, OffsetSide::Left, 1e-6);
    let right = offset_on_surface(&near_edge, &flat, 3.0, OffsetSide::Right, 1e-6);
    assert!(left.is_ok() != right.is_ok(), "{left:?} {right:?}");
    for (d, tol) in [(0.0, 1e-6), (-1.0, 1e-6), (f64::NAN, 1e-6), (1.0, 0.0)] {
        assert_eq!(
            offset_on_surface(&near_edge, &flat, d, OffsetSide::Left, tol).err(),
            Some(Error::Argument),
            "{d} {tol}"
        );
    }
}

/// On the gently curved loft of #36460, bisecting the staying boundary along any of the four
/// edges at 0.4 mm or 2.0 mm must never hit a false `folds over itself` error in the
/// box-tolerance rim, and the resulting offset over the staying run must stay within tolerance.
#[test]
fn loft_edge_bisection_in_box_tolerance_rim_does_not_fold() {
    let sec = |y: f64, dz: f64| Sweep::Nurbs {
        degree: 3,
        points: vec![
            [0.0, y, dz, 1.0],
            [20.0 / 3.0, y, 2.0 + dz, 1.0],
            [20.0, y, 6.0 + dz, 1.0],
            [100.0 / 3.0, y, 2.0 + dz, 1.0],
            [40.0, y, dz, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
    };
    let body = loft(
        &[
            vec![sec(0.0, 0.0)],
            vec![sec(20.0, 1.0)],
            vec![sec(40.0, 0.0)],
        ],
        2,
        false,
    )
    .unwrap();
    let rec = body.to_record().unwrap().0;
    assert_eq!(rec.edges.len(), 4);

    for (edge_idx, edge) in rec.edges.iter().enumerate() {
        let [a, b] = edge.interval;
        let sliver = (b - a) * 1e-6;
        for d in [0.4, 2.0] {
            // Find the side that goes into the face (stays at the midpoint).
            let mid_r = [0.5 * (a + b), 0.5 * (a + b) + sliver];
            let side = [OffsetSide::Left, OffsetSide::Right]
                .into_iter()
                .find(|&s| {
                    offset_ends_on_surface_over(edge.parameters(), mid_r, &rec, d, s, d).is_ok()
                })
                .unwrap_or_else(|| panic!("edge {edge_idx} d={d}: neither side stays at mid"));

            // Bisect between the leaving start (`a`) and an interior staying probe (`a + (b-a)/32`):
            // every refusal must be `leaves the surface`, never `folds over itself`.
            let stays = |t: f64| {
                let r = if t + sliver <= b {
                    [t, t + sliver]
                } else {
                    [t - sliver, t]
                };
                match offset_ends_on_surface_over(edge.parameters(), r, &rec, d, side, d) {
                    Ok(_) => true,
                    Err(e) if e.to_string().contains("leaves the surface") => false,
                    Err(e) => panic!("edge {edge_idx} d={d} t={t}: unexpected refusal: {e}"),
                }
            };
            let (mut out, mut inn) = (a, a + (b - a) / 32.0);
            assert!(stays(inn), "edge {edge_idx} d={d}: inner probe left");
            if !stays(out) {
                for _ in 0..24 {
                    let mid = 0.5 * (out + inn);
                    if stays(mid) {
                        inn = mid;
                    } else {
                        out = mid;
                    }
                }
            }
            let lo = inn + sliver;
            let hi = b - (lo - a);
            let off = offset_on_surface_over(edge.parameters(), [lo, hi], &rec, d, side, 1e-2)
                .unwrap_or_else(|e| panic!("edge {edge_idx} d={d} [{lo}, {hi}]: {e}"));
            assert!(
                off.deviation <= 1e-2,
                "edge {edge_idx} d={d}: {}",
                off.deviation
            );
        }
    }
}

/// The L (0,0)-(20,0)-(20,10)-(10,10)-(10,20)-(0,20) on XY, its loop counter-clockwise (the face
/// to its left about +Z): at its re-entrant corner (10, 10) the loop comes in along -X and leaves
/// along +Y, turning right about +Z. The
/// inset of the incoming edge (y = 10) ends below it, at (10, 8): the normal is +Z, from (0, -1)
/// to (-1, 0), a quarter turn. The convex corner (20, 0), in along +X and out along +Y, and a
/// corner run straight through are not re-entrant.
#[test]
fn a_corner_turns_in_only_where_the_loop_turns_right() {
    use solidcore_ops::curve::{reentrant_corner_turn, runs_straight_on};
    let t = reentrant_corner_turn(
        [10.0, 10.0, 0.0],
        [10.0, 8.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        1e-4,
    )
    .unwrap();
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12);
    assert!(near(t.normal, [0.0, 0.0, 1.0]), "{t:?}");
    assert!(
        near(t.from, [0.0, -1.0, 0.0]) && near(t.to, [-1.0, 0.0, 0.0]),
        "{t:?}"
    );
    assert!((t.sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    // a quarter turn on from `from` is `to`
    assert!(near(t.toward, t.to), "{t:?}");
    assert!(reentrant_corner_turn(
        [20.0, 0.0, 0.0],
        [18.0, 2.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        1e-4
    )
    .is_none());
    assert!(reentrant_corner_turn(
        [5.0, 0.0, 0.0],
        [5.0, 2.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        1e-4
    )
    .is_none());
    assert!(reentrant_corner_turn(
        [5.0, 0.0, 0.0],
        [5.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        1e-4
    )
    .is_none());
    assert!(runs_straight_on([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1e-4));
    assert!(!runs_straight_on(
        [1.0, 0.0, 0.0],
        [det::cos(0.01), det::sin(0.01), 0.0],
        1e-4
    ));
}

/// Part or all of a circle round a cylinder offset along it, to a millionth of a millimetre: the
/// same arc higher up, wherever in its quarters the arc starts and ends (#41333). The circle is
/// four rational quadratics, whose parameter's second derivative jumps between them: one cubic
/// across the joints was still 2e-6 off at its most stations and was refused. Across each joint
/// the offset runs on in one direction.
#[test]
fn a_circles_offset_is_as_near_as_asked_across_its_quarters() {
    let wall = sheet(turn(0.0), turn(100.0));
    let rim = Curve::Circle {
        frame: Frame {
            origin: [0.0, 0.0, 50.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 50.0,
    };
    let tau = std::f64::consts::TAU;
    for range in [
        [0.0, tau],
        [0.3, 5.9],
        [1.0, 2.0],
        [0.0, 0.5 * tau],
        // a quarter within rounding of an end of the arc, and one a hundredth of it from an end
        [0.25 * tau - 1e-9, 0.6 * tau],
        [0.2, 0.25 * tau + 0.014],
    ] {
        for tolerance in [1e-3, 1e-6] {
            let o = offset_on_surface_over(&rim, range, &wall, 30.0, OffsetSide::Left, tolerance)
                .unwrap_or_else(|e| panic!("{range:?} to {tolerance}: {e}"));
            assert!(o.deviation <= tolerance, "{range:?}: {}", o.deviation);
            let pts = points_of(&o.curve, 4000);
            for p in &pts {
                let off = det::hypot(det::hypot(p[0], p[1]) - 50.0, (p[2] - 50.0).abs() - 30.0);
                assert!(off <= tolerance, "{range:?} to {tolerance}: {off} at {p:?}");
            }
        }
    }
}
