//! Tests of the planar prism primitives: closed forms, the bounds, moved inputs refused, and the
//! definition (a planar piece) round-tripped through the kernel's curve.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::float_cmp
)]

use crate::math::det;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use super::extrude::{
    extrude_region, level_on_plane, plane_gap, plane_rise, symmetric_offset_intervals,
    symmetric_offset_probe_points,
};
use super::extrude::{half_planes_about, HOLDS_AXIS};
use super::extrude::{plane_raised, slab_sides};
use super::measure::{equivalent, section};
use super::placement::{nesting, LoopPlacement, Nesting};
use super::profile::rational_curve;
use super::profile::{
    arc_contacts_match, biarc, biarc_with_straight_piece, check_regions, chord, chord_point,
    circle_curvature, curve_on_frame, fit_biarc, largest_arc_sweep, left_unit_normal,
    lengthen_direction, points_agree, ray_chord_parameter, smallest_arc_sweep, stored_arc,
    tangent_guide_tip, translate_point, Loop2, ProfileRefusal, Region2, Seg2,
};
use super::read::{
    arc_before_line, circular_boundary, planar_curves, planar_curves_within, planar_pieces,
    PlanarPiece, Run, NET_WORK,
};
use super::sheet::{parallel_faces, region_loops, sheet_regions, weld_lines};
use crate::boolean::api_brep::{boolean_2d, Boolean2dOutcome};
use crate::curve::curve::{Curve, CurveKind};
use crate::eval::Frame;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec2};
use crate::primitive::api_trim_ops::create_planar_faces;
use crate::primitive::primitive_creation::Boolean2d;
use crate::topology::Brep;

/// The default kernel's zone tolerance, which the profile checks here build at.
const ZONE: f64 = 1e-5;

fn xy() -> Frame {
    Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

fn p(x: f64, y: f64) -> Point2 {
    Vec2::new(x, y)
}

#[test]
fn chord_coordinates_preserve_aspect_ratio_and_refuse_unrepresentable_inputs() {
    use super::transform::chord_coordinates;

    // c = 1.5 - 0.25 = 1.25; 0.625/c = 0.5, 0.15625/c = 0.125.
    assert_eq!(
        chord_coordinates(p(0.875, 0.15625), 0.25, 1.5).unwrap(),
        p(0.5, 0.125)
    );
    assert_eq!(
        chord_coordinates(p(0.25, 0.0), 0.25, 1.5).unwrap(),
        Vec2::ZERO
    );
    assert_eq!(
        chord_coordinates(p(1.5, 0.0), 0.25, 1.5).unwrap(),
        p(1.0, 0.0)
    );
    assert_eq!(
        chord_coordinates(p(0.5, -0.125), 0.0, 1.0).unwrap(),
        p(0.5, -0.125)
    );
    for (point, leading, trailing) in [
        (p(0.0, 0.0), 0.0, 0.0),
        (p(0.0, 0.0), 1.0, 0.0),
        (p(f64::NAN, 0.0), 0.0, 1.0),
        (p(0.0, f64::INFINITY), 0.0, 1.0),
        (p(0.0, 0.0), f64::NEG_INFINITY, 1.0),
        (p(0.0, 0.0), 0.0, f64::INFINITY),
        (p(0.0, 0.0), -f64::MAX, f64::MAX),
        (p(f64::MAX, 0.0), -f64::MAX, 0.0),
        (p(0.0, 1.0), 0.0, f64::from_bits(1)),
    ] {
        assert!(
            chord_coordinates(point, leading, trailing).is_err(),
            "{point:?}, {leading}, {trailing}"
        );
    }
}

#[test]
fn planar_chord_operations_keep_the_directed_length_and_rounding() {
    let a = p(5.0, 2.0);
    let b = p(8.0, 6.0);
    assert_eq!(chord(a, b), (p(3.0, 4.0), 5.0));
    assert_eq!(chord_point(a, b, 0.5), p(6.5, 4.0));
    assert_eq!(left_unit_normal(a, b, 1e-9), Some(p(-0.8, 0.6)));
    assert_eq!(left_unit_normal(b, a, 1e-9), Some(p(0.8, -0.6)));
    assert_eq!(left_unit_normal(a, b, 5.0), None);
    assert_eq!(left_unit_normal(a, a, 0.0), None);
    assert_eq!(left_unit_normal(a, p(f64::INFINITY, 0.0), 0.0), None);
    assert_eq!(translate_point(a, b, 0.0), a);

    let displacement = 1.0 + f64::EPSILON;
    let fraction = 1.0 - f64::EPSILON;
    assert_ne!(displacement.mul_add(fraction, -1.0), 0.0);
    assert_eq!(
        translate_point(p(-1.0, 0.0), p(displacement, 0.0), fraction),
        Vec2::ZERO,
    );
}

#[test]
fn a_tangent_guide_keeps_an_admitted_length_and_tries_fallbacks_in_order() {
    let fallbacks = [1.0, 0.1, 0.01];
    let at = p(0.0, 1.0);
    assert_eq!(
        tangent_guide_tip(at, p(3.0, 4.0), 1e-6, 1e-6, &fallbacks, 10.0),
        Some(p(3.0, 5.0)),
    );
    assert_eq!(
        tangent_guide_tip(p(9.5, 0.0), p(7.0, 0.0), 1e-6, 1e-6, &fallbacks, 10.0),
        Some(p(9.6, 0.0)),
    );
    assert_eq!(
        tangent_guide_tip(at, p(0.0, -1e-300), 1e-6, 1e-6, &fallbacks, 10.0),
        Some(Vec2::ZERO),
    );
    assert_eq!(
        tangent_guide_tip(at, Vec2::ZERO, 1e-6, 1e-6, &fallbacks, 10.0),
        None
    );
    assert_eq!(
        tangent_guide_tip(at, p(f64::NAN, 1.0), 1e-6, 1e-6, &fallbacks, 10.0),
        None
    );
    assert_eq!(
        tangent_guide_tip(p(9.99, 0.0), p(7.0, 0.0), 1e-6, 1e-6, &fallbacks, 10.0),
        None,
    );

    let lengthened = lengthen_direction(p(3.0, 4.0), 10.0);
    assert_eq!(lengthened, p(6.0, 8.0));
    assert_eq!(lengthen_direction(p(3.0, 4.0), 2.0), p(3.0, 4.0));
    assert_eq!(lengthen_direction(Vec2::ZERO, 2.0), Vec2::ZERO);
}

#[test]
fn a_tangent_guide_preserves_direction_after_coordinate_rounding() {
    // At 2^29, an x displacement of 1e-8 is smaller than half an ulp and disappears.
    // The original vector's direction is atan(1e-6 / 1e-8), about 0.01 rad from vertical.
    let at = p(536_870_912.0, 0.0);
    let tangent = p(1e-8, 1e-6);
    let tolerance = 1e-6;
    let tip = tangent_guide_tip(at, tangent, 1e-6, tolerance, &[1.0, 0.1, 0.01], 1e9)
        .expect("the first fallback is representable within the contact tolerance");
    assert!(tip.y > 0.5, "the short supplied tip lost its direction");
    let placed = (tip - at).unitize().unwrap();
    let wanted = tangent.unitize().unwrap();
    assert!(placed.distance(wanted) <= 0.5 * tolerance);
    assert_eq!(
        tangent_guide_tip(at, tangent, 1e-6, tolerance, &[], 1e9),
        None
    );
    assert_eq!(
        tangent_guide_tip(at, tangent, 1e-6, tolerance, &[1e-6, 1e-7], 1e9),
        None
    );
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            tangent_guide_tip(at, tangent, 1e-6, invalid, &[1.0], 1e9),
            None
        );
    }
}

#[test]
fn stored_arcs_keep_their_direction_and_refuse_wrapped_readback() {
    let center = p(10.0, 20.0);
    let a = p(13.0, 20.0);
    let ccw = stored_arc(center, a, p(10.0, 24.0), false);
    assert_eq!(
        ccw,
        Seg2::Arc {
            center,
            radius: 3.0,
            start: 0.0,
            sweep: FRAC_PI_2
        }
    );
    let cw = stored_arc(center, a, p(10.0, 16.0), true);
    assert_eq!(
        cw,
        Seg2::Arc {
            center,
            radius: 4.0,
            start: 0.0,
            sweep: -FRAC_PI_2
        }
    );

    let angle_tolerance = 1e-6;
    assert!(arc_contacts_match(&cw, &cw, angle_tolerance));
    assert!(!arc_contacts_match(&cw, &ccw, angle_tolerance));
    let displaced = Seg2::Arc {
        center,
        radius: 4.0,
        start: 0.75 * angle_tolerance,
        sweep: -FRAC_PI_2,
    };
    assert!(!arc_contacts_match(&cw, &displaced, angle_tolerance));

    let tiny = stored_arc(Vec2::ZERO, p(1.0, 0.0), p(1.0, 0.5e-12), false);
    assert!(matches!(tiny, Seg2::Arc { sweep, .. } if sweep > TAU));
    let branch_cut = stored_arc(Vec2::ZERO, p(-1.0, 0.0), p(-1.0, -0.0), false);
    assert!(matches!(branch_cut, Seg2::Arc { sweep, .. } if sweep == TAU));
    assert!(!arc_contacts_match(&tiny, &tiny, angle_tolerance));
}

#[test]
fn stored_point_agreement_uses_coordinate_rounding_and_curvature_points_inward() {
    let expected = p(-1e8, 0.0);
    assert!(points_agree(p(expected.x + 1e-7, 0.0), expected, 1e-12));
    assert!(!points_agree(p(expected.x + 1e-6, 0.0), expected, 1e-12));
    assert!(!points_agree(Vec2::ZERO, p(f64::INFINITY, 0.0), 1e-12));
    assert_eq!(circle_curvature(p(0.0, 4.0), Vec2::ZERO, 4.0), p(0.0, 0.25));
    assert_eq!(circle_curvature(expected, expected, 0.0), Vec2::ZERO);
    assert_eq!(
        circle_curvature(p(1.0, 0.0), Vec2::ZERO, 0.0),
        p(1.0 / 1e-24, 0.0)
    );
}

#[test]
fn ray_chord_fraction_uses_the_sketch_plane_and_can_extrapolate() {
    let plane = Frame {
        origin: [3.0, 2.0, 10.0],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let ray_origin = crate::math::Vec3::new(0.0, 4.0, 17.0);
    let x = crate::math::Vec3::new(2.0, 0.0, 0.0);
    let ends = [Vec2::ZERO, p(8.0, 0.0)];
    assert_eq!(ray_chord_parameter(&plane, ray_origin, x, ends), Some(0.25));
    assert_eq!(
        ray_chord_parameter(&plane, ray_origin, -x, ends),
        Some(0.25)
    );
    let outside = crate::math::Vec3::new(0.0, 14.0, 17.0);
    assert_eq!(ray_chord_parameter(&plane, outside, x, ends), Some(1.5));
    let near_parallel = crate::math::Vec3::new(0.5e-12, 1.0, 0.0);
    assert_eq!(
        ray_chord_parameter(&plane, ray_origin, near_parallel, ends),
        None
    );
    assert_eq!(
        ray_chord_parameter(&plane, ray_origin, x, [Vec2::ZERO; 2]),
        None
    );
}

fn forward_tangent(piece: Seg2, at_end: bool) -> Vec2 {
    match piece {
        Seg2::Line { a, b } => (b - a).unitize().unwrap(),
        Seg2::Arc { start, sweep, .. } => {
            let angle = if at_end { start + sweep } else { start };
            p(-det::sin(angle), det::cos(angle)) * sweep.signum()
        }
        _ => panic!("biarcs only contain arcs and lines"),
    }
}

#[test]
fn biarc_interpolates_two_contacts_at_each_ratio() {
    let start = p(-5.0, 1.0);
    let end = p(15.0, 6.0);
    let from = p(1.0, 1.0);
    let to = p(1.0, -0.25);
    for ratio in [0.01, 0.3, 0.5, 0.7, 0.99] {
        let (joint, [first, second]) = biarc(start, from, end, to, ratio).unwrap();
        assert!(matches!(first, Seg2::Arc { .. }));
        assert!(matches!(second, Seg2::Arc { .. }));
        assert!(first.start().distance(start) < 1e-10);
        assert!(second.end().distance(end) < 1e-10);
        assert!(first.end().distance(second.start()) < 1e-10);
        assert!(joint.distance(first.end()) < 1e-10);
        let at_join = forward_tangent(first, true);
        assert!(at_join.distance(forward_tangent(second, false)) < 1e-12);
        assert!(forward_tangent(first, false).distance(from.unitize().unwrap()) < 1e-12);
        assert!(forward_tangent(second, true).distance(to.unitize().unwrap()) < 1e-12);
        // Intersect each endpoint tangent with the join tangent. Its signed distance
        // along the endpoint tangent is the defining parameter checked independently.
        let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
        let v = from.unitize().unwrap();
        let w = -to.unitize().unwrap();
        let d0 = cross(first.end() - start, at_join) / cross(v, at_join);
        let d1 = cross(second.start() - end, at_join) / cross(w, at_join);
        assert!((d0 / (d0 + d1) - ratio).abs() < 1e-11);
    }
}

#[test]
fn biarc_keeps_straight_pieces_and_semicircles_analytic() {
    let (_, [first, second]) =
        biarc(p(0.0, 0.0), p(4.0, 3.0), p(8.0, 6.0), p(8.0, 6.0), 0.25).unwrap();
    assert_eq!(
        first,
        Seg2::Line {
            a: p(0.0, 0.0),
            b: p(2.0, 1.5)
        }
    );
    assert_eq!(
        second,
        Seg2::Line {
            a: p(2.0, 1.5),
            b: p(8.0, 6.0)
        }
    );

    let (_, [first, second]) =
        biarc(p(0.0, 0.0), p(1.0, 0.0), p(3.0, 1.0), p(0.0, 1.0), 0.5).unwrap();
    assert_eq!(
        first,
        Seg2::Line {
            a: p(0.0, 0.0),
            b: p(2.0, 0.0)
        }
    );
    assert!(matches!(second, Seg2::Arc { center, radius, sweep, .. }
        if center.distance(p(2.0, 1.0)) < 1e-12 && (radius - 1.0).abs() < 1e-12 && (sweep - FRAC_PI_2).abs() < 1e-12));

    for ratio in [0.15, 0.5, 0.85] {
        let (_, [first, second]) =
            biarc(p(0.0, 0.0), p(0.0, 1.0), p(4.0, 0.0), p(0.0, -1.0), ratio).unwrap();
        for piece in [first, second] {
            assert!(matches!(piece, Seg2::Arc { center, radius, .. }
                if center.distance(p(2.0, 0.0)) < 1e-12 && (radius - 2.0).abs() < 1e-12));
        }
        assert!(first.end().distance(second.start()) < 1e-12);
        assert!(forward_tangent(first, true).distance(forward_tangent(second, false)) < 1e-12);
    }

    // Placing a straight two-piece curve far from the origin does not introduce curvature.
    let origin = p(100_000.0, -100_000.0);
    let direction = p(4.0, 3.0);
    let (_, [first, second]) = biarc(
        origin,
        direction,
        origin + direction * 10.0,
        direction,
        0.37,
    )
    .unwrap();
    assert!(matches!(first, Seg2::Line { .. }));
    assert!(matches!(second, Seg2::Line { .. }));
}

#[test]
fn biarc_with_straight_piece_keeps_directed_contacts_in_both_orders() {
    let start = p(0.0, 0.0);
    let from = p(1.0, 0.0);
    let cases = [
        (
            p(12.0, 4.0),
            p(0.0, 1.0),
            p(8.0, 0.0),
            p(8.0, 4.0),
            4.0,
            FRAC_PI_2,
        ),
        // Opposite tangents fix the arc chord perpendicular to the line.
        (p(5.0, 4.0), -from, p(5.0, 0.0), p(5.0, 2.0), 2.0, PI),
        // The oriented circle travels clockwise through three quadrants.
        (
            p(3.0, -1.0),
            p(0.0, 1.0),
            p(4.0, 0.0),
            p(4.0, -1.0),
            1.0,
            -3.0 * FRAC_PI_2,
        ),
        // A short arc follows a line a million times its radius.
        (
            p(1000.001, 0.001),
            p(0.0, 1.0),
            p(1000.0, 0.0),
            p(1000.0, 0.001),
            0.001,
            FRAC_PI_2,
        ),
    ];
    for (end, to, want_joint, want_center, want_radius, want_sweep) in cases {
        for ratio in [0.17, 0.5, 0.83] {
            let (joint, [first, second]) =
                biarc_with_straight_piece(start, from, end, to, ratio, true).unwrap();
            assert!(joint.distance(want_joint) < 1e-12);
            assert_eq!(first, Seg2::Line { a: start, b: joint });
            assert!(matches!(second, Seg2::Arc { center, radius, sweep, .. }
                if center.distance(want_center) < 1e-12
                    && (radius - want_radius).abs() < 1e-12 && (sweep - want_sweep).abs() < 1e-12));
            assert!(second.start().distance(joint) < 1e-12);
            assert!(second.end().distance(end) < 1e-12);
            assert!(forward_tangent(second, false).distance(from) < 1e-12);
            assert!(forward_tangent(second, true).distance(to) < 1e-12);

            let (reverse_joint, [reverse_first, reverse_second]) =
                biarc_with_straight_piece(end, -to, start, -from, ratio, false).unwrap();
            assert!(reverse_joint.distance(want_joint) < 1e-12);
            assert_eq!(
                reverse_second,
                Seg2::Line {
                    a: reverse_joint,
                    b: start
                }
            );
            assert!(
                matches!(reverse_first, Seg2::Arc { center, radius, sweep, .. }
                if center.distance(want_center) < 1e-12
                    && (radius - want_radius).abs() < 1e-12 && (sweep + want_sweep).abs() < 1e-12)
            );
            assert!(reverse_first.start().distance(end) < 1e-12);
            assert!(reverse_first.end().distance(reverse_joint) < 1e-12);
            assert!(forward_tangent(reverse_first, false).distance(-to) < 1e-12);
            assert!(forward_tangent(reverse_first, true).distance(-from) < 1e-12);
        }
    }
}

#[test]
fn biarc_with_straight_piece_uses_ratio_for_two_forward_lines() {
    let start = p(0.0, 0.0);
    let end = p(8.0, 6.0);
    for straight_start in [false, true] {
        for ratio in [0.25, 0.75] {
            let (joint, [first, second]) =
                biarc_with_straight_piece(start, p(4.0, 3.0), end, end, ratio, straight_start)
                    .unwrap();
            assert_eq!(joint, end * ratio);
            assert_eq!(first, Seg2::Line { a: start, b: joint });
            assert_eq!(second, Seg2::Line { a: joint, b: end });
        }
    }
}

#[test]
fn biarc_with_straight_piece_refuses_infeasible_directed_contacts() {
    let start = p(0.0, 0.0);
    let east = p(1.0, 0.0);
    let north = p(0.0, 1.0);
    // The other mode would need a negative line length.
    assert!(biarc_with_straight_piece(start, east, p(12.0, 4.0), north, 0.5, false).is_err());
    for straight_start in [false, true] {
        // Zero straight length, offset parallel tangents, and backwards collinear tangents.
        for (from, end, to) in [
            (east, p(3.0, 3.0), north),
            (east, p(3.0, 1.0), east),
            (-east, p(3.0, 0.0), -east),
        ] {
            assert!(biarc_with_straight_piece(start, from, end, to, 0.5, straight_start).is_err());
        }
    }
    // The opposite tangent is valid for a semicircle, but this chord leaves no arc length.
    assert!(biarc_with_straight_piece(start, east, p(4.0, 0.0), -east, 0.5, true).is_err());
    for ratio in [0.0, 1.0, f64::NAN, f64::MIN_POSITIVE] {
        assert!(biarc_with_straight_piece(start, east, p(4.0, 0.0), east, ratio, true).is_err());
    }
}

#[test]
fn a_fitted_biarc_keeps_its_chord_approximation_and_piece_cardinality() {
    let start = Vec2::ZERO;
    let east = p(1.0, 0.0);
    let end = p(4.0, 4e-8);
    // Equal horizontal endpoint tangents give the midpoint joint. Each circular piece has
    // radius (2² + (2e-8)²) / (2 * 2e-8), above the fitter's 1e7 radius bound.
    let joint = p(2.0, 2e-8);
    assert_eq!(
        fit_biarc(start, east, end, east).unwrap(),
        vec![
            Seg2::Line { a: start, b: joint },
            Seg2::Line { a: joint, b: end },
        ]
    );
    let (_, exact) = biarc(start, east, end, east, 0.5).unwrap();
    assert!(exact
        .into_iter()
        .all(|piece| matches!(piece, Seg2::Arc { .. })));

    let end = p(4.0, 0.0);
    assert_eq!(
        fit_biarc(start, east, end, east).unwrap(),
        vec![Seg2::Line { a: start, b: end }]
    );
    assert!(fit_biarc(start, east * 2.0, end, east).is_err());
    assert!(fit_biarc(start, east, start, east).is_err());
}

#[test]
fn a_fitted_biarc_keeps_the_inclusive_chord_and_strict_piece_cutoffs() {
    let start = Vec2::ZERO;
    let east = p(1.0, 0.0);
    let minimum = 1e-12_f64;
    let end = p(minimum, 0.0);
    assert_eq!(minimum * minimum, 1e-24);
    assert_eq!(
        fit_biarc(start, east, end, east).unwrap(),
        vec![Seg2::Line { a: start, b: end }]
    );
    let below = p(f64::from_bits(minimum.to_bits() - 1), 0.0);
    assert!(fit_biarc(start, east, below, east).is_err());
    // An exactly threshold-length piece is omitted. The tiny off-axis component
    // makes each chord's angle reach 1e-12, so this span is not the single-line case.
    assert!(fit_biarc(start, east, p(2e-12, 2e-24), east).is_err());
    assert!(biarc(start, east, end, east, 0.5).is_err());
}

#[test]
fn biarc_fitting_and_interpolation_condition_the_same_nearly_parallel_contacts() {
    let radius = 1e6;
    for angle in [1e-5_f64, 6e-5, 1e-4] {
        let start = Vec2::ZERO;
        let from = p(1.0, 0.0);
        // Stable half-angle form of a circle about (0, radius), avoiding 1 - cos(angle).
        let end = p(
            radius * det::sin(angle),
            2.0 * radius * det::powi(det::sin(angle * 0.5), 2),
        );
        let to = p(det::cos(angle), det::sin(angle));
        let (_, exact) = biarc(start, from, end, to, 0.5).unwrap();
        let fitted = fit_biarc(start, from, end, to).unwrap();
        // Recovering R = |chord|² / (2 * normal·chord) divides by sin(angle/4).
        // Here sin(angle/4) > angle/8. Gamma_128 encloses fewer than 128 rounded input,
        // normalization, conditioned-root, chord and quotient operations, amplified by 8/angle.
        let roundings = 128.0 * f64::EPSILON;
        let gamma = roundings / (1.0 - roundings);
        let tolerance = 8.0 * gamma * radius / angle;
        for pieces in [exact.to_vec(), fitted] {
            assert_eq!(pieces.len(), 2);
            for piece in pieces {
                let Seg2::Arc {
                    center,
                    radius: actual_radius,
                    ..
                } = piece
                else {
                    panic!("the circle's radius lies within the approximation bound");
                };
                assert!(center.distance(p(0.0, radius)) < tolerance, "{center:?}");
                assert!(
                    (actual_radius - radius).abs() < tolerance,
                    "{actual_radius}"
                );
            }
        }
    }
}

#[test]
fn biarc_keeps_a_finite_joint_when_an_auxiliary_tangent_point_overflows() {
    let start = p(1.6e308, 0.0);
    let end = p(1.6e308 - 1e293, 0.0);
    let slope = (2e-15_f64).sqrt();
    // An auxiliary tangent point is beyond f64's range. The circle pair's joint
    // lies between the finite endpoint x coordinates and has a finite positive y coordinate.
    let (joint, pieces) = biarc(start, p(1.0, slope), end, p(1.0, -slope), 0.5).unwrap();
    assert!(joint.x >= end.x && joint.x <= start.x);
    assert!(joint.y.is_finite() && joint.y > 0.0);
    assert!(pieces.into_iter().all(|piece| matches!(
        piece,
        Seg2::Arc { center, radius, .. }
            if center.x.is_finite() && center.y.is_finite() && radius.is_finite() && radius > 0.0
    )));
}

#[test]
fn biarc_keeps_the_joint_when_finite_auxiliary_points_lose_endpoint_separation() {
    let slope = 1e-8;
    // Symmetric contacts put the joint halfway between endpoint x coordinates. The
    // auxiliary x coordinates have magnitude 1e16, where their average can lose that half.
    let (joint, pieces) = biarc(
        Vec2::ZERO,
        p(-1.0, slope),
        p(1.0, 0.0),
        p(-1.0, -slope),
        0.5,
    )
    .unwrap();
    assert_eq!(joint.x, 0.5);
    assert!(joint.y.is_finite() && joint.y > 0.0);
    assert!(pieces
        .into_iter()
        .all(|piece| matches!(piece, Seg2::Arc { .. })));
}

#[test]
fn biarc_keeps_a_translated_straight_contact_when_averaging_rounds_off_the_line() {
    let start = p(1e7, 0.0);
    let end = p(1e7 + 40.0, 30.0);
    let tangent = p(0.8, 0.6);
    // 0.15 of the (40, 30) chord is exactly (6, 4.5). Averaging the auxiliary
    // world coordinates can instead move x by an ulp, losing the straight tangent.
    let (joint, pieces) = biarc(start, tangent, end, tangent, 0.15).unwrap();
    assert_eq!(joint, p(1e7 + 6.0, 4.5));
    assert_eq!(
        pieces,
        [
            Seg2::Line { a: start, b: joint },
            Seg2::Line { a: joint, b: end }
        ]
    );
}

#[test]
fn biarc_keeps_a_small_translated_curve_when_the_joint_rounds_at_coordinate_scale() {
    let start = p(1e7, -1e7);
    let end = p(1e7 + 8e-9, -1e7 + 6e-9);
    let vertical_x = det::cos(FRAC_PI_2);
    // These are distinct representable endpoints. A coordinate-sized change in the
    // weighted joint can erase one of its pieces; local placement retains the curve.
    let (joint, pieces) = biarc(start, p(vertical_x, 1.0), end, p(vertical_x, -1.0), 0.37).unwrap();
    assert!(joint.x.is_finite() && joint.y.is_finite());
    assert!(pieces
        .into_iter()
        .all(|piece| matches!(piece, Seg2::Arc { .. })));
}

#[test]
fn biarc_keeps_shallow_bends_as_arcs() {
    let start = p(0.0, 15.0);
    let end = p(4.0, 15.000014);
    let from = p(2.0, 0.0);
    let to = p(2.0, 0.000021);
    let (joint, [first, second]) = biarc(start, from, end, to, 0.5).unwrap();
    for piece in [first, second] {
        assert!(matches!(piece, Seg2::Arc { radius, sweep, .. }
            if radius > 100_000.0 && (1e-6..1e-5).contains(&sweep)));
    }
    assert!(start.distance(first.start()) < 1e-8);
    assert!(first.end().distance(joint) < 1e-8);
    assert!(second.start().distance(joint) < 1e-8);
    assert!(second.end().distance(end) < 1e-8);
    assert!(forward_tangent(first, false).distance(from.unitize().unwrap()) < 1e-12);
    assert!(forward_tangent(first, true).distance(forward_tangent(second, false)) < 1e-12);
    assert!(forward_tangent(second, true).distance(to.unitize().unwrap()) < 1e-12);
}

#[test]
fn biarc_arc_parameters_are_independent_of_a_representable_translation() {
    let start = p(-0.03125, 0.125);
    let end = p(0.0625, 0.15625);
    let from = p(1.0, 0.25);
    let to = p(0.5, 1.0);
    let shift = p(1_000_000.0, -1_000_000.0);
    let (_, local) = biarc(start, from, end, to, 0.37).unwrap();
    let (joint, translated) = biarc(start + shift, from, end + shift, to, 0.37).unwrap();
    for (local, translated) in local.into_iter().zip(translated) {
        let Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } = local
        else {
            panic!("expected an arc");
        };
        assert_eq!(
            translated,
            Seg2::Arc {
                center: center + shift,
                radius,
                start,
                sweep,
            }
        );
    }
    let [first, second] = translated;
    assert!(first.start().distance(start + shift) < 3e-10);
    assert!(first.end().distance(joint) < 3e-10);
    assert!(second.start().distance(joint) < 3e-10);
    assert!(second.end().distance(end + shift) < 3e-10);
    assert!(forward_tangent(first, true).distance(forward_tangent(second, false)) < 1e-12);
}

#[test]
fn biarc_refuses_degenerate_and_non_finite_contacts() {
    let start = p(0.0, 0.0);
    let end = p(10.0, 0.0);
    let east = p(1.0, 0.0);
    let north = p(0.0, 1.0);
    assert!(biarc(start, north, end, north, 0.5).is_err());
    assert!(biarc(start, -east, end, -east, 0.5).is_err());
    assert!(biarc(start, east, start, east, 0.5).is_err());
    assert!(biarc(start, east, end, Vec2::ZERO, 0.5).is_err());
    assert!(biarc(start, p(f64::INFINITY, 1.0), end, east, 0.5).is_err());
    assert!(biarc(start, east, p(f64::NAN, 1.0), east, 0.5).is_err());
    assert!(biarc(start, east, p(4.0, 4e-13), east, 0.5).is_err());
    for ratio in [0.0, 1.0, -1.0, f64::NAN, f64::MIN_POSITIVE] {
        assert!(biarc(start, east, end, east, ratio).is_err());
    }
}

fn polygon(pts: &[Point2]) -> Loop2 {
    Loop2 {
        segs: pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(a, b)| Seg2::Line { a: *a, b: *b })
            .collect(),
    }
}

fn rectangle(a: Point2, b: Point2) -> Region2 {
    Region2 {
        outer: polygon(&[a, p(b.x, a.y), b, p(a.x, b.y)]),
        holes: vec![],
    }
}

fn circle(c: Point2, r: f64) -> Loop2 {
    Loop2 {
        segs: vec![Seg2::Arc {
            center: c,
            radius: r,
            start: 0.0,
            sweep: TAU,
        }],
    }
}

/// An ellipse about `c` with semi-axes `a` (along x) and `b`, as four exact conics.
fn ellipse(c: Point2, a: f64, b: f64) -> Loop2 {
    let corners = [c + p(a, 0.0), c + p(0.0, b), c - p(a, 0.0), c - p(0.0, b)];
    Loop2 {
        segs: corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(s, e)| Seg2::Conic {
                a: *s,
                apex: *s + *e - c,
                b: *e,
                w: FRAC_1_SQRT_2,
            })
            .collect(),
    }
}

/// Encloses `exact` within the area's bound, the bound no wider than `width`.
fn encloses(lp: &Loop2, exact: f64, width: f64) {
    let a = lp.signed_area().unwrap();
    assert!(
        (a.value - exact).abs() <= a.bound,
        "{} vs {exact} (bound {})",
        a.value,
        a.bound
    );
    assert!(a.bound <= width, "bound {}", a.bound);
}

#[test]
fn areas_in_closed_form_are_enclosed_by_their_bounds() {
    encloses(
        &polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]),
        100.0,
        1e-12,
    );
    encloses(&circle(p(3.0, -2.0), 6.0), 36.0 * PI, 1e-11);
    encloses(&circle(p(3.0, -2.0), 6.0).reversed(), -36.0 * PI, 1e-11);
    encloses(&ellipse(p(40.0, 30.0), 15.0, 8.0), PI * 120.0, 1e-9);
    // a parabolic arc (a conic of weight 1) and its chord: two thirds of the control triangle
    let parabola = Loop2 {
        segs: vec![
            Seg2::Conic {
                a: p(0.0, 0.0),
                apex: p(1.0, 2.0),
                b: p(2.0, 0.0),
                w: 1.0,
            },
            Seg2::Line {
                a: p(2.0, 0.0),
                b: p(0.0, 0.0),
            },
        ],
    };
    encloses(&parabola.reversed(), 4.0 / 3.0, 1e-13);
    // the same parabola as a quadratic Bézier, and degree-elevated to a cubic
    let mut q = [p(0.0, 0.0); 10];
    q[1] = p(1.0, 2.0);
    q[2] = p(2.0, 0.0);
    let quad = Seg2::Bezier { n: 2, p: q };
    let cubic = Seg2::Cubic {
        p0: p(0.0, 0.0),
        p1: p(2.0 / 3.0, 4.0 / 3.0),
        p2: p(4.0 / 3.0, 4.0 / 3.0),
        p3: p(2.0, 0.0),
    };
    for s in [quad, cubic] {
        encloses(
            &Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: p(0.0, 0.0),
                        b: p(2.0, 0.0),
                    },
                    s.reversed(),
                ],
            },
            4.0 / 3.0,
            1e-13,
        );
    }
    // a circular arc as a conic (w the cosine of its half angle): its sector less the triangle,
    // past the series' range (75 degrees) and inside it (30 degrees)
    for half in [75.0_f64.to_radians(), 30.0_f64.to_radians()] {
        let (s, c) = det::sin_cos(half);
        let arc = Seg2::Conic {
            a: p(c, -s),
            apex: p(1.0 / c, 0.0),
            b: p(c, s),
            w: c,
        };
        encloses(
            &Loop2 {
                segs: vec![
                    arc,
                    Seg2::Line {
                        a: p(c, s),
                        b: p(c, -s),
                    },
                ],
            },
            half - s * c,
            1e-13,
        );
    }
    // x^2 - y^2 = 1 from (cosh 1, -sinh 1) to (cosh 1, sinh 1), w = cosh 1: the segment between
    // the hyperbola and its chord is sinh 1 cosh 1 - 1
    let (sh, ch) = (det::sinh(1.0_f64), det::cosh(1.0_f64));
    let hyper = Seg2::Conic {
        a: p(ch, -sh),
        apex: p(1.0 / ch, 0.0),
        b: p(ch, sh),
        w: ch,
    };
    encloses(
        &Loop2 {
            segs: vec![
                hyper,
                Seg2::Line {
                    a: p(ch, sh),
                    b: p(ch, -sh),
                },
            ],
        }
        .reversed(),
        sh * ch - 1.0,
        1e-12,
    );
}

#[test]
fn holds_decides_exactly_or_refuses_on_the_boundary() {
    let c = circle(p(0.0, 0.0), 10.0);
    // inside the arc where a 1e-3 chord would have cut it off
    assert_eq!(c.holds(p(9.99999, 0.001)), Some(true));
    assert_eq!(c.holds(p(10.00001, 0.0)), Some(false));
    assert_eq!(c.holds(p(10.0, 0.0)), None);
    let e = ellipse(p(40.0, 30.0), 15.0, 8.0);
    assert_eq!(e.holds(p(40.0, 37.999)), Some(true));
    assert_eq!(e.holds(p(54.0, 33.0)), Some(false));
    let sq = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]);
    assert_eq!(sq.holds(p(5.0, 0.0)), None);
    assert_eq!(sq.holds(p(5.0, 5.0)), Some(true));
    assert_eq!(sq.holds(p(-1.0, 5.0)), Some(false));
}

#[test]
fn holds_decides_a_point_off_the_loop_on_an_edge_line_by_the_half_open_rule() {
    let sq = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]);
    // on the line of a horizontal edge, either side of the square
    assert_eq!(sq.holds(p(-1.0, 0.0)), Some(false));
    assert_eq!(sq.holds(p(11.0, 0.0)), Some(false));
    assert_eq!(sq.holds(p(-1.0, 10.0)), Some(false));
    // on the line of a vertical edge, the ray through both of its corners
    assert_eq!(sq.holds(p(5.0, -1.0)), Some(false));
    assert_eq!(sq.holds(p(-1e-3, 10.0)), Some(false));
    // level with a vertex the ray passes through, inside and outside
    let diamond = polygon(&[p(0.0, -5.0), p(5.0, 0.0), p(0.0, 5.0), p(-5.0, 0.0)]);
    assert_eq!(diamond.holds(p(0.0, 0.0)), Some(true));
    assert_eq!(diamond.holds(p(-6.0, 0.0)), Some(false));
    // on the loop: refused
    assert_eq!(sq.holds(p(0.0, 0.0)), None);
    assert_eq!(sq.holds(p(10.0, 5.0)), None);
    // a hole's level edges seen from inside the plate
    let hole = polygon(&[p(2.0, 2.0), p(2.0, 8.0), p(8.0, 8.0), p(8.0, 2.0)]);
    assert_eq!(hole.holds(p(1.0, 2.0)), Some(false));
    assert_eq!(hole.holds(p(5.0, 2.0 + 1e-9)), Some(true));
}

/// A clockwise circle about `c` as four quarter arcs (a hole's loop).
fn clockwise_quarters(c: Point2, r: f64) -> Loop2 {
    Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Arc {
                center: c,
                radius: r,
                start: -FRAC_PI_2 * f64::from(i),
                sweep: -FRAC_PI_2,
            })
            .collect(),
    }
}

/// The distance from a point to a line or an arc is closed form: the foot clamped to the line's
/// ends, the radial distance on an arc where the point is within its angles (and from its centre
/// any point of the circle), else the nearer end; a free-form segment and a point that is no number
/// have none.
#[test]
fn distance_to_a_line_or_an_arc_is_exact_and_a_curve_has_none() {
    let line = Seg2::Line {
        a: p(0.0, 0.0),
        b: p(10.0, 0.0),
    };
    assert_eq!(line.distance_to(p(5.0, 3.0)), Some(3.0));
    assert_eq!(line.distance_to(p(5.0, 0.0)), Some(0.0));
    // Past an end: the distance to the end, 3-4-5.
    assert_eq!(line.distance_to(p(-3.0, 4.0)), Some(5.0));
    assert_eq!(line.distance_to(p(13.0, -4.0)), Some(5.0));
    // A quarter arc of radius 5 about the origin, from the +x axis to the +y axis.
    let arc = Seg2::Arc {
        center: p(0.0, 0.0),
        radius: 5.0,
        start: 0.0,
        sweep: FRAC_PI_2,
    };
    assert_eq!(
        arc.distance_to(p(10.0, 0.0)),
        Some(5.0),
        "within its angles, radially"
    );
    assert_eq!(arc.distance_to(p(1.0, 0.0)), Some(4.0), "inside the circle");
    assert_eq!(
        arc.distance_to(p(0.0, 0.0)),
        Some(5.0),
        "from its centre, any point of it"
    );
    // Outside its angles: the nearer end, (5, 0): sqrt(5^2 + 5^2) from (0, -5).
    let d = arc.distance_to(p(0.0, -5.0)).unwrap();
    assert!((d - 50.0_f64.sqrt()).abs() < 1e-12, "{d}");
    // A clockwise arc measures the same way.
    let back = Seg2::Arc {
        center: p(0.0, 0.0),
        radius: 5.0,
        start: FRAC_PI_2,
        sweep: -FRAC_PI_2,
    };
    assert_eq!(back.distance_to(p(10.0, 0.0)), Some(5.0));
    // Free-form: none.
    let curve = Seg2::Cubic {
        p0: p(0.0, 0.0),
        p1: p(1.0, 2.0),
        p2: p(3.0, 2.0),
        p3: p(4.0, 0.0),
    };
    assert_eq!(curve.distance_to(p(2.0, 5.0)), None);
    // Not a number: none, never a NaN.
    assert_eq!(line.distance_to(p(f64::NAN, 1.0)), None);
    assert_eq!(arc.distance_to(p(f64::INFINITY, 0.0)), None);
}

/// Loops nested one in the next are told from loops that cross, touch, lie beside each other or
/// turn from growing to shrinking, with lines, arcs and free-form curves. The ellipse of
/// half-axes 3 and 2 holds the circle of radius 1.9 and touches that of radius 2; the circle of
/// radius 2.5 crosses it, and that of radius 3.1 holds it.
#[test]
fn nesting_names_the_first_loops_that_are_not_one_inside_the_next() {
    let tol = 1e-5;
    let square = |x: f64, h: f64| polygon(&[p(x - h, -h), p(x + h, -h), p(x + h, h), p(x - h, h)]);
    let round = |r: f64| circle(p(0.0, 0.0), r);
    let oval = || ellipse(p(0.0, 0.0), 3.0, 2.0);
    let (a, b, c) = (square(0.0, 10.0), square(0.0, 20.0), square(0.0, 30.0));
    for (loops, want) in [
        (vec![a.clone(), b.clone(), c.clone()], Nesting::Nested),
        (vec![c.clone(), b.reversed(), a.clone()], Nesting::Nested),
        (
            vec![a.clone(), b.clone(), square(0.0, 15.0)],
            Nesting::HoldsBoth(1),
        ),
        (
            vec![b.clone(), a.clone(), square(0.0, 15.0)],
            Nesting::InsideBoth(1),
        ),
        (vec![a.clone(), square(15.0, 10.0)], Nesting::Meets(0)),
        (vec![a.clone(), square(50.0, 10.0)], Nesting::Meets(0)),
        // touching along a side, from inside
        (
            vec![a.clone(), c.clone(), square(5.0, 25.0)],
            Nesting::Meets(1),
        ),
        // free-form
        (vec![round(1.9), oval(), round(3.1)], Nesting::Nested),
        (vec![oval(), round(1.9)], Nesting::Nested),
        (vec![round(2.0), oval()], Nesting::Meets(0)),
        (vec![oval(), round(2.5)], Nesting::Meets(0)),
        (
            vec![ellipse(p(9.0, 0.0), 3.0, 2.0), round(1.0)],
            Nesting::Meets(0),
        ),
        (vec![round(1.0), oval(), round(1.5)], Nesting::HoldsBoth(1)),
    ] {
        assert_eq!(nesting(&loops, tol), Some(want), "{loops:?}");
    }
    assert_eq!(nesting(&[a.clone(), Loop2 { segs: Vec::new() }], tol), None);
    assert_eq!(nesting(&[a, b], f64::NAN), None);
}

#[test]
fn placement_decides_inside_outside_along_and_crossing_with_arcs_exact() {
    let tol = 1e-7;
    let hole = clockwise_quarters(p(0.0, 0.0), 1.0);
    // Starting at (0.5, -0.5): on the chord of the quarter arc from (1, 0) to (0, -1), inside the
    // arc. A winding count that takes the chord for the arc there finds it outside.
    let sq = polygon(&[p(0.5, -0.5), p(0.6, -0.5), p(0.6, -0.4), p(0.5, -0.4)]);
    assert_eq!(sq.placement(&hole, tol), Some(LoopPlacement::Inside));
    assert_eq!(
        sq.reversed().placement(&hole, tol),
        Some(LoopPlacement::Inside)
    );
    let beyond = polygon(&[p(0.8, -0.8), p(0.9, -0.8), p(0.9, -0.7), p(0.8, -0.7)]);
    assert_eq!(beyond.placement(&hole, tol), Some(LoopPlacement::Outside));
    // The same circle as one whole arc run the other way: along it, both ways round; within the
    // distance still along it, past it clear outside.
    let whole = circle(p(0.0, 0.0), 1.0);
    assert_eq!(whole.placement(&hole, tol), Some(LoopPlacement::Coincident));
    assert_eq!(hole.placement(&whole, tol), Some(LoopPlacement::Coincident));
    let near = circle(p(0.0, 0.0), 1.0 + tol / 2.0);
    assert_eq!(near.placement(&hole, tol), Some(LoopPlacement::Coincident));
    let clear = circle(p(0.0, 0.0), 1.0 + 2.0 * tol);
    assert_eq!(clear.placement(&hole, tol), Some(LoopPlacement::Outside));
    // Crossing the circle at two points, and touching it from inside at one.
    let across = circle(p(0.8, 0.0), 0.5);
    assert_eq!(across.placement(&hole, tol), Some(LoopPlacement::Crossing));
    let touching = circle(p(0.5, 0.0), 0.5);
    assert_eq!(
        touching.placement(&hole, tol),
        Some(LoopPlacement::Crossing)
    );
    // Lines: a square along the same square split at another vertex, one along part of it only,
    // and one clear inside it.
    let square = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]);
    let split = polygon(&[
        p(0.0, 0.0),
        p(4.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 10.0),
        p(0.0, 10.0),
    ]);
    assert_eq!(
        square.placement(&split, tol),
        Some(LoopPlacement::Coincident)
    );
    assert_eq!(
        split.reversed().placement(&square, tol),
        Some(LoopPlacement::Coincident)
    );
    let half = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0), p(0.0, 5.0)]);
    assert_eq!(half.placement(&square, tol), Some(LoopPlacement::Crossing));
    let small = polygon(&[p(2.0, 2.0), p(8.0, 2.0), p(8.0, 8.0), p(2.0, 8.0)]);
    assert_eq!(small.placement(&square, tol), Some(LoopPlacement::Inside));
    assert_eq!(square.placement(&small, tol), Some(LoopPlacement::Outside));
    // Refused: a free-form loop, no positive distance.
    assert_eq!(ellipse(p(0.0, 0.0), 3.0, 2.0).placement(&hole, tol), None);
    assert_eq!(sq.placement(&hole, 0.0), None);
    assert_eq!(sq.placement(&hole, f64::NAN), None);
}

#[test]
fn hostile_profiles_are_refused_by_kind() {
    let plate = rectangle(p(0.0, 0.0), p(10.0, 10.0));
    let mut bad = plate.clone();
    bad.outer.segs[0] = Seg2::Line {
        a: p(f64::NAN, 0.0),
        b: p(1.0, 0.0),
    };
    assert_eq!(
        check_regions([&bad].into_iter(), 1e-7, ZONE),
        Err(ProfileRefusal::LineOrArc)
    );
    let mut conic = Region2 {
        outer: ellipse(p(40.0, 30.0), 15.0, 8.0),
        holes: vec![],
    };
    if let Seg2::Conic { apex, .. } = &mut conic.outer.segs[1] {
        apex.x = f64::NAN;
    }
    assert_eq!(
        check_regions([&conic].into_iter(), 1e-7, ZONE),
        Err(ProfileRefusal::FreeForm)
    );
    let open = Region2 {
        outer: Loop2 {
            segs: plate.outer.segs[..3].to_vec(),
        },
        holes: vec![],
    };
    let Err(ProfileRefusal::OpenLoop(gap)) = check_regions([&open].into_iter(), 1e-7, ZONE) else {
        panic!("the profile is open at the closing join");
    };
    assert_eq!(gap.number(), 1);
    assert_eq!(gap.after_segment(), 3);
    assert_eq!(check_regions([&plate].into_iter(), 1e-7, ZONE), Ok(()));
}

#[test]
fn profile_checks_refuse_an_invalid_closure_tolerance() {
    let plate = rectangle(p(0.0, 0.0), p(10.0, 10.0));
    for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, f64::MAX] {
        assert_eq!(
            check_regions([&plate].into_iter(), tol, ZONE),
            Err(ProfileRefusal::ClosureTolerance),
        );
    }
    assert_eq!(check_regions([&plate].into_iter(), 0.0, ZONE), Ok(()));
}

fn run<'a>(k: &Kernel, c: &'a Curve, interval: Extent1d, forward: bool) -> Run<'a> {
    let ends = [
        c.evaluate_point(k, interval.min()).unwrap(),
        c.evaluate_point(k, interval.max()).unwrap(),
    ];
    Run {
        curve: c,
        interval,
        forward,
        ends: if forward { ends } else { [ends[1], ends[0]] },
    }
}

fn read(
    k: &Kernel,
    c: &Curve,
    interval: Extent1d,
    forward: bool,
    frame: &Frame,
    tol: f64,
) -> Option<Vec<Seg2>> {
    planar_pieces(
        k,
        &run(k, c, interval, forward),
        frame,
        tol,
        &mut 2_000_000,
        false,
    )
}

#[allow(clippy::needless_pass_by_value)] // the fixtures build their vectors in the call
fn spline(_k: &Kernel, knots: Vec<f64>, homogeneous: Vec<[f64; 4]>) -> (Curve, Extent1d) {
    let c = rational_curve(&knots, &homogeneous).unwrap();
    let iv = c.natural_interval();
    (c, iv)
}

/// A segment made the kernel's curve on a frame reads back as itself: the definition a record
/// stores is the one the kernel keeps (a planar piece's round trip).
#[test]
fn a_piece_made_a_curve_reads_back_as_itself() {
    let k = Kernel::default();
    let tilted = Frame {
        origin: [5.0, -3.0, 2.0],
        x_axis: [0.6, 0.8, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let pieces = [
        Seg2::Line {
            a: p(1.0, 2.0),
            b: p(-4.0, 7.5),
        },
        Seg2::Arc {
            center: p(1.0, 1.0),
            radius: 3.0,
            start: 0.3,
            sweep: 2.0,
        },
        Seg2::Arc {
            center: p(1.0, 1.0),
            radius: 3.0,
            start: 0.3,
            sweep: -2.0,
        },
        Seg2::Conic {
            a: p(0.0, 0.0),
            apex: p(1.0, 2.0),
            b: p(3.0, 0.5),
            w: 0.4,
        },
        Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(1.0, 3.0),
            p2: p(2.0, -3.0),
            p3: p(3.0, 0.0),
        },
    ];
    for frame in [xy(), tilted] {
        for s in pieces {
            let c = curve_on_frame(&k, &frame, 1.5, &s).unwrap();
            let iv = match c.kind() {
                CurveKind::Line(_) => Extent1d::from_raw(0.0, 1.0),
                _ => c.natural_interval(),
            };
            let back = read(&k, &c, iv, true, &frame, 1e-7).unwrap_or_else(|| panic!("{s:?}"));
            assert_eq!(back.len(), 1, "{s:?}: {back:?}");
            let b = back[0];
            assert!(
                b.start().distance(s.start()) < 1e-9 && b.end().distance(s.end()) < 1e-9,
                "{s:?} vs {b:?}"
            );
            assert_eq!(
                std::mem::discriminant(&b),
                std::mem::discriminant(&s),
                "{s:?} vs {b:?}"
            );
            if let (
                Seg2::Arc {
                    center,
                    radius,
                    sweep,
                    ..
                },
                Seg2::Arc {
                    center: c0,
                    radius: r0,
                    sweep: s0,
                    ..
                },
            ) = (b, s)
            {
                assert!(
                    center.distance(c0) < 1e-9
                        && (radius - r0).abs() < 1e-9
                        && (sweep - s0).abs() < 1e-9,
                    "{b:?}"
                );
            }
            if let (
                Seg2::Conic { apex, w, .. },
                Seg2::Conic {
                    apex: a0, w: w0, ..
                },
            ) = (b, s)
            {
                assert!(apex.distance(a0) < 1e-9 && (w - w0).abs() < 1e-12, "{b:?}");
            }
        }
    }
}

/// The absolute tolerance of the arc closed-form checks below. Chosen, not derived: the
/// coordinates they compare stay within |x| <= 5, where an ulp is at most 8.9e-16, so this is
/// about 1000 ulps.
const ARC_CLOSED_FORM_TOL: f64 = 1e-12;

/// `center + radius (cos t, sin t)` on the plain frame.
fn on_circle(center: Point2, radius: f64, t: f64) -> [f64; 3] {
    [
        center.x + radius * det::cos(t),
        center.y + radius * det::sin(t),
        0.0,
    ]
}

/// The largest coordinate difference between `q` and `want`.
fn off(q: crate::geom::vector3d::Point3, want: [f64; 3]) -> f64 {
    [q.x, q.y, q.z]
        .into_iter()
        .zip(want)
        .map(|(g, w)| (g - w).abs())
        .fold(0.0, f64::max)
}

/// The arc `curve_on_frame` builds on the plain frame against its closed form: it starts at
/// `center + radius (cos start, sin start)` and ends at the same with `start + sweep`, every point
/// between lies on the circle, and its angle from the start, turned the way `sweep` runs, rises
/// strictly from 0 to `|sweep|` (the curve's own parameter need not be linear in the angle).
fn assert_arc_closed_form(k: &Kernel, center: Point2, radius: f64, start: f64, sweep: f64) {
    let s = Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    };
    let c = curve_on_frame(k, &xy(), 0.0, &s).unwrap();
    let iv = c.natural_interval();
    let a = c.evaluate_point(k, iv.min()).unwrap();
    let b = c.evaluate_point(k, iv.max()).unwrap();
    for (q, t) in [(a, start), (b, start + sweep)] {
        let want = on_circle(center, radius, t);
        assert!(
            off(q, want) < ARC_CLOSED_FORM_TOL,
            "{s:?}: {q:?} vs {want:?}"
        );
    }
    let mut last = 0.0;
    for i in 1..64 {
        let f = f64::from(i) / 64.0;
        let q = c
            .evaluate_point(k, iv.min() + f * (iv.max() - iv.min()))
            .unwrap();
        let (dx, dy) = (q.x - center.x, q.y - center.y);
        assert!(
            (det::hypot(dx, dy) - radius).abs() < ARC_CLOSED_FORM_TOL
                && q.z.abs() < ARC_CLOSED_FORM_TOL,
            "{s:?} at f = {f}: {q:?} off the circle"
        );
        let turned = (sweep.signum() * (det::atan2(dy, dx) - start)).rem_euclid(TAU);
        assert!(
            turned > last && turned < sweep.abs(),
            "{s:?} at f = {f}: angle {turned} after {last}"
        );
        last = turned;
    }
}

/// A single arc that is a whole turn, starting away from the frame's `x`: its own circle, angle
/// 0 at the start, so it closes at the start and runs through the closed form all the way round.
#[test]
fn a_full_circle_arc_at_a_nonzero_start_is_the_closed_form() {
    let k = Kernel::default();
    assert_arc_closed_form(&k, p(1.0, -2.0), 3.0, 1.0, TAU);
    assert_arc_closed_form(&k, p(1.0, -2.0), 3.0, 1.0, -TAU);
}

/// A counter-clockwise arc whose start is past a whole turn is the same arc as at `start - 2π`:
/// its trim never crosses a seam, whatever the start.
#[test]
fn a_ccw_arc_starting_past_a_whole_turn_is_the_closed_form() {
    let k = Kernel::default();
    assert_arc_closed_form(&k, p(0.5, 0.25), 2.0, TAU + 1.25, 1.5);
    assert_arc_closed_form(&k, p(0.5, 0.25), 2.0, 3.0 * TAU - 0.5, 2.0);
}

/// The sweep limits come from the radius and the kernel's circle builder (`tol` the default zone
/// tolerance; `floor` the builder's 1e-6 degree smallest angle and `win` its 0.01 degree
/// full-turn window, each plus the margin): at r = 1 and r = 1e8, on both sides of `tol / r`,
/// `floor` and `win`. Refused: at most [`smallest_arc_sweep`], past [`largest_arc_sweep`], or
/// inside the window short of a turn with the end farther than `tol`. Built: the arc's ends in
/// closed form (to the rounding of coordinates of size r), or the closed circle with its end
/// within `tol` of `start + sweep`. `check_regions` accepts exactly the arcs `curve_on_frame`
/// builds.
#[test]
fn an_arc_builds_exactly_within_the_limits_its_radius_sets() {
    let k = Kernel::default();
    let tol = k.tolerances.zone_tol_3d;
    let floor = (1e-6_f64 + 1e-11).to_radians();
    let win = (0.01_f64 + 1e-11).to_radians();
    for r in [1.0, 1e8] {
        let arc = |sweep: f64| Seg2::Arc {
            center: p(0.0, 0.0),
            radius: r,
            start: 0.5,
            sweep,
        };
        let exact = r * 1e-14 + ARC_CLOSED_FORM_TOL;
        assert_eq!(largest_arc_sweep(r, tol), TAU + tol / r);
        assert_eq!(smallest_arc_sweep(r, tol), (tol / r).max(floor));
        // tol / r is inside the window at both radii (1e-5 and 1e-13 against 1.7e-4)
        let refused = [
            0.0,
            0.5 * tol / r,
            0.99 * floor,
            smallest_arc_sweep(r, tol),
            TAU + 2.0 * tol / r,
            TAU - 2.0 * tol / r,
            TAU - 0.99 * win,
            7.0,
        ];
        // the closed circle, its end within tol of the arc's
        let closed = [TAU, TAU + 0.5 * tol / r, TAU - 0.5 * tol / r];
        // an arc, its ends the closed form
        let open = [1.01 * smallest_arc_sweep(r, tol), TAU - 1.01 * win, 2.0];
        let ends = |sweep: f64| {
            let c = curve_on_frame(&k, &xy(), 0.0, &arc(sweep)).unwrap();
            let iv = c.natural_interval();
            let a = c.evaluate_point(&k, iv.min()).unwrap();
            let b = c.evaluate_point(&k, iv.max()).unwrap();
            (a, b)
        };
        let start = on_circle(p(0.0, 0.0), r, 0.5);
        for &s in &refused {
            for sweep in [s, -s] {
                let c = curve_on_frame(&k, &xy(), 0.0, &arc(sweep));
                assert!(
                    matches!(
                        c,
                        Err(crate::error::SolidError::InvalidInput {
                            operation: "prism::profile::curve_on_frame",
                            ..
                        })
                    ),
                    "r {r}, sweep {sweep}: {c:?}"
                );
            }
        }
        for &s in &open {
            for sweep in [s, -s] {
                let (a, b) = ends(sweep);
                let end = on_circle(p(0.0, 0.0), r, 0.5 + sweep);
                assert!(
                    off(a, start) <= exact && off(b, end) <= exact,
                    "r {r}, sweep {sweep}: {a:?} {b:?} vs {start:?} {end:?}"
                );
            }
        }
        for &s in &closed {
            for sweep in [s, -s] {
                let (a, b) = ends(sweep);
                let end = on_circle(p(0.0, 0.0), r, 0.5 + sweep);
                assert!(
                    off(a, start) <= exact && off(b, start) <= exact,
                    "r {r}, sweep {sweep}: {a:?} {b:?} not closed at {start:?}"
                );
                assert!(off(b, end) <= tol, "r {r}, sweep {sweep}: {b:?} vs {end:?}");
            }
        }
        // the profile check accepts exactly what builds (a loop of the arc, closed by a line
        // where its ends are apart; checked at a closure tolerance any of them meets)
        for &s in refused.iter().chain(&open).chain(&closed) {
            for sweep in [s, -s] {
                let seg = arc(sweep);
                let mut segs = vec![seg];
                if seg.start().distance(seg.end()) > 1e-6 {
                    segs.push(Seg2::Line {
                        a: seg.end(),
                        b: seg.start(),
                    });
                }
                let region = Region2 {
                    outer: Loop2 { segs },
                    holes: vec![],
                };
                let builds = curve_on_frame(&k, &xy(), 0.0, &seg).is_ok();
                let checked = check_regions([&region].into_iter(), 1.0, tol);
                assert_eq!(
                    checked,
                    if builds {
                        Ok(())
                    } else {
                        Err(ProfileRefusal::LineOrArc)
                    },
                    "r {r}, sweep {sweep}"
                );
            }
        }
    }
}

/// A circle whose whole length is within the zone tolerance builds no arc, whatever the sweep:
/// at r = 1e-7 (length 6.3e-7 against 1e-5) a sweep of 101 rad clears `smallest_arc_sweep`
/// (100) and its end lies within the tolerance of a whole turn, but it is more than a turn,
/// which `Seg2::spans` and the conversion do not take. Refused by `curve_on_frame` and
/// `check_regions` alike, as is every sweep on that circle.
#[test]
fn an_arc_on_a_circle_within_the_zone_tolerance_is_refused() {
    let k = Kernel::default();
    let tol = k.tolerances.zone_tol_3d;
    assert_eq!(tol, ZONE);
    let r = 1e-7;
    for sweep in [101.0, -101.0, TAU, 1.0, 105.0] {
        let seg = Seg2::Arc {
            center: p(0.0, 0.0),
            radius: r,
            start: 0.5,
            sweep,
        };
        if sweep.abs() > 2.0 * TAU {
            assert!(seg.spans().is_none(), "{sweep}");
        }
        let c = curve_on_frame(&k, &xy(), 0.0, &seg);
        assert!(
            matches!(c, Err(crate::error::SolidError::InvalidInput { .. })),
            "{sweep}: {c:?}"
        );
        let region = Region2 {
            outer: Loop2 { segs: vec![seg] },
            holes: vec![],
        };
        assert_eq!(
            check_regions([&region].into_iter(), 1.0, tol),
            Err(ProfileRefusal::LineOrArc),
            "{sweep}"
        );
    }
}

/// The profile check takes the zone tolerance of the kernel that builds: at r = 1 a sweep of
/// 5e-6 (length 5e-6) is within the default 1e-5, refused by both, and over a zone tolerance of
/// 1e-7, built as an arc with its ends in closed form and accepted by the check, in a loop a line
/// closes exactly.
#[test]
fn the_profile_check_holds_the_building_kernels_zone_tolerance() {
    let seg = Seg2::Arc {
        center: p(0.0, 0.0),
        radius: 1.0,
        start: 0.5,
        sweep: 5e-6,
    };
    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                seg,
                Seg2::Line {
                    a: seg.end(),
                    b: seg.start(),
                },
            ],
        },
        holes: vec![],
    };
    let k = Kernel::default();
    assert!(curve_on_frame(&k, &xy(), 0.0, &seg).is_err());
    assert_eq!(
        check_regions([&region].into_iter(), 1e-7, k.tolerances.zone_tol_3d),
        Err(ProfileRefusal::LineOrArc)
    );
    let mut k = Kernel::default();
    k.tolerances.zone_tol_3d = 1e-7;
    let c = curve_on_frame(&k, &xy(), 0.0, &seg).unwrap();
    let iv = c.natural_interval();
    let a = c.evaluate_point(&k, iv.min()).unwrap();
    let b = c.evaluate_point(&k, iv.max()).unwrap();
    let (s0, e0) = (
        on_circle(p(0.0, 0.0), 1.0, 0.5),
        on_circle(p(0.0, 0.0), 1.0, 0.5 + 5e-6),
    );
    assert!(
        off(a, s0) < ARC_CLOSED_FORM_TOL && off(b, e0) < ARC_CLOSED_FORM_TOL,
        "{a:?} {b:?}"
    );
    assert_eq!(
        check_regions([&region].into_iter(), 1e-7, k.tolerances.zone_tol_3d),
        Ok(())
    );
    // a zone tolerance that is not finite and positive refuses every arc
    for zone in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            check_regions([&region].into_iter(), 1e-7, zone),
            Err(ProfileRefusal::LineOrArc),
            "{zone}"
        );
    }
}

/// A polynomial quadratic (a font's quadratic curve: a conic of weight 1) reads back as that
/// conic, as a profile writes it, not as a degree-2 Bézier.
#[test]
fn a_polynomial_quadratic_reads_back_as_the_conic_of_weight_one() {
    let k = Kernel::default();
    let s = Seg2::Conic {
        a: p(0.0, 0.0),
        apex: p(1.0, 2.0),
        b: p(3.0, 0.5),
        w: 1.0,
    };
    let c = curve_on_frame(&k, &xy(), 0.0, &s).unwrap();
    let iv = c.natural_interval();
    for forward in [true, false] {
        let back = read(&k, &c, iv, forward, &xy(), 1e-7).unwrap();
        let [Seg2::Conic { a, apex, b, w }] = back[..] else {
            panic!("{back:?}")
        };
        let (a0, b0) = if forward {
            (s.start(), s.end())
        } else {
            (s.end(), s.start())
        };
        assert!(a.distance(a0) < 1e-12 && b.distance(b0) < 1e-12, "{back:?}");
        assert!(apex.distance(p(1.0, 2.0)) < 1e-12 && w == 1.0, "{back:?}");
    }
    // the same parabola as a quadratic Bézier made a curve: the same conic back
    let mut q = [p(0.0, 0.0); 10];
    q[1] = p(1.0, 2.0);
    q[2] = p(3.0, 0.5);
    let c = curve_on_frame(&k, &xy(), 0.0, &Seg2::Bezier { n: 2, p: q }).unwrap();
    let back = read(&k, &c, c.natural_interval(), true, &xy(), 1e-7).unwrap();
    assert!(
        matches!(back[..], [Seg2::Conic { w, .. }] if w == 1.0),
        "{back:?}"
    );
}

/// A curve moved off its definition is refused: a circle's net moved off the circle, a curve
/// lifted off the frame's plane at one end, a run's end moved off the curve's.
#[test]
fn a_moved_input_is_refused() {
    let k = Kernel::default();
    let w = FRAC_1_SQRT_2;
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let (quarter, iv) = spline(
        &k,
        knots.clone(),
        vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * w, 10.0 * w, 0.0, w],
            [0.0, 10.0, 0.0, 1.0],
        ],
    );
    for forward in [true, false] {
        let r = read(&k, &quarter, iv, forward, &xy(), 1e-5).unwrap();
        let Seg2::Arc {
            center,
            radius,
            sweep,
            ..
        } = r[0]
        else {
            panic!("{r:?}")
        };
        assert!(
            center.length() < 1e-8
                && (radius - 10.0).abs() < 1e-8
                && (sweep.abs() - FRAC_PI_2).abs() < 1e-8
        );
        assert_eq!(sweep > 0.0, forward);
    }
    // its middle control point moved 1e-4 off the circle: no arc, the conic it is
    let (moved, iv2) = spline(
        &k,
        knots.clone(),
        vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * w + 1e-4, 10.0 * w, 0.0, w],
            [0.0, 10.0, 0.0, 1.0],
        ],
    );
    let r = read(&k, &moved, iv2, true, &xy(), 1e-7).unwrap();
    assert!(matches!(r[..], [Seg2::Conic { .. }]), "{r:?}");
    // lifted 1e-3 at its end: off the plane, refused
    let (lifted, iv3) = spline(
        &k,
        knots,
        vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * w, 10.0 * w, 0.0, w],
            [0.0, 10.0, 1e-3, 1.0],
        ],
    );
    assert!(read(&k, &lifted, iv3, true, &xy(), 1e-5).is_none());
    // the run's end 1e-3 off the curve's: refused
    let mut r0 = run(&k, &quarter, iv, true);
    r0.ends[1].x += 1e-3;
    assert!(planar_pieces(&k, &r0, &xy(), 1e-5, &mut 2_000_000, false).is_none());
    // no work left: refused
    assert!(planar_pieces(&k, &run(&k, &quarter, iv, true), &xy(), 1e-5, &mut 0, false).is_none());
}

/// #17707: a few hundredths of a millimetre of a circle or an ellipse bends off its chord by
/// about 1e-5. That is under the tolerance a part's edges are read with (1e-6 of its size,
/// 7.7e-5 for the report's part) but over the 1e-5 an edge may lie off its face; read as a line,
/// it gave an Extrude To Object prism a flat side off the cylinder it lies on. It is read as an
/// arc (within the reading tolerance, the ellipse's as its circle of curvature); a rational piece
/// within the zone tolerance of its chord, or on it, stays a line.
#[test]
fn a_short_piece_of_a_circle_or_an_ellipse_is_not_a_line() {
    let k = Kernel::default();
    let tol = 7.7e-5;
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    // a rational quadratic piece of the ellipse (a cos t, b sin t) from t0 to t0 + 2h
    let piece = |a: f64, b: f64, t0: f64, h: f64| {
        let (mid, t1) = (t0 + h, t0 + 2.0 * h);
        spline(
            &k,
            knots.clone(),
            vec![
                [a * det::cos(t0), b * det::sin(t0), 0.0, 1.0],
                [a * det::cos(mid), b * det::sin(mid), 0.0, det::cos(h)],
                [a * det::cos(t1), b * det::sin(t1), 0.0, 1.0],
            ],
        )
    };
    // 0.036 of a circle of radius 15 (its sagitta 1.08e-5), and 0.08 of an ellipse of
    // semi-axes 30 and 15 about the end of its minor axis, where its radius of curvature is 60
    // (its sagitta 1.33e-5)
    let (h, g) = (0.0012, 0.04 / 30.0);
    let cases = [
        (
            piece(15.0, 15.0, 0.0, h),
            p(15.0 * det::cos(h), 15.0 * det::sin(h)),
        ),
        (piece(30.0, 15.0, FRAC_PI_2 - g, g), p(0.0, 15.0)),
    ];
    for ((c, iv), mid) in cases {
        for forward in [true, false] {
            let r = read(&k, &c, iv, forward, &xy(), tol).unwrap();
            let [seg] = r.as_slice() else {
                panic!("one segment: {r:?}")
            };
            assert!(!matches!(seg, Seg2::Line { .. }), "read as a line: {seg:?}");
            assert!(
                seg.point_at(0.5).distance(mid) < 1e-9,
                "{seg:?} misses the curve's middle {mid:?}"
            );
        }
    }
    // a rational quadratic whose middle control point lies on its chord, or 2e-7 off it (well
    // within the 1e-5 zone tolerance; as an arc, its radius would be some 190 km), is that line
    for off in [0.0, 2e-7] {
        let (line, iv) = spline(
            &k,
            knots.clone(),
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [2.5, 0.5 * off, 0.0, 0.5],
                [10.0, 0.0, 0.0, 1.0],
            ],
        );
        let r = read(&k, &line, iv, true, &xy(), tol).unwrap();
        assert!(matches!(r[..], [Seg2::Line { .. }]), "{off}: {r:?}");
    }
    // 80 of a circle of radius 4e7 is rational though its middle weight is 1 - 5e-13: its middle
    // control point lies 4e-5 off the chord, the arc 2e-5 (over the zone tolerance); the same
    // control points with equal weights (a polynomial) are not
    let (radius, h) = (4e7, 1e-6_f64);
    let (w, y) = (det::cos(h), radius * det::cos(h) - radius);
    let (x, top) = (radius * det::sin(h), radius / w - radius);
    let piece = |w: f64, v: f64| {
        vec![vec![
            [-x * v, y * v, v],
            [0.0, top * w, w],
            [x * v, y * v, v],
        ]]
    };
    assert!(arc_before_line(&piece(w, 1.0), 1e-5));
    assert!(!arc_before_line(&piece(w, 1.0), 5e-5));
    assert!(!arc_before_line(&piece(1.0, 1.0), 1e-5));
    assert!(!arc_before_line(&piece(0.5, 0.5), 1e-5));
    // a piece of a circle of radius 1e8 (half-angle 6.3e-7, middle weight 1 - 2e-13, bending
    // 2e-5 off its chord) raised to degree 32: neighbouring weights differ by at most 1.3e-14,
    // under their rounding, the span's by 1e-13; it is rational
    let (radius, h) = (1e8, 4e-13_f64.sqrt());
    let (w, y) = (det::cos(h), radius * det::cos(h) - radius);
    let x = radius * det::sin(h);
    let mut span = vec![
        [-x, y, 1.0],
        [0.0, (radius / w - radius) * w, w],
        [x, y, 1.0],
    ];
    for n in 2..32 {
        let mut up = vec![span[0]];
        for i in 1..=n {
            let a = i as f64 / (n + 1) as f64;
            up.push(std::array::from_fn(|k| {
                a * span[i - 1][k] + (1.0 - a) * span[i][k]
            }));
        }
        up.push(span[n]);
        span = up;
    }
    assert_eq!(span.len(), 33);
    assert!(arc_before_line(&[span], 1e-5));
}

/// #22818: a 2.9 mm trimmed piece at the flattest spot `(0, 720)` of a 2400 mm polynomial cubic
/// spline bends ~1e-4 to ~4e-4 mm off its chord — well above the 1e-5 zone tolerance, yet under
/// the body-scaled tolerances used by `planar_edges` (~2.88e-3) and `sheet_regions` (~2.88e-4).
/// It must stay the exact cubic spline it is (never flattened to a line or refitted to an arc),
/// so a crescent between the spline and its chord reads back with its exact curve and nonzero
/// signed area instead of collapsing to `[Line(a, b), Line(b, a)]`.
#[test]
fn a_short_piece_of_a_large_polynomial_spline_stays_free_form() {
    let mut k = Kernel::default();
    let r = 3553.0_f64;
    let half = 1.45_f64;
    let sag = half * half / (2.0 * r);
    // Symmetric cubic matching y(±1.45) = 720 - sag and y(0) = 720 (off_chord = 4/3 sag ≈ 3.95e-4).
    let p0 = p(-half, 720.0 - sag);
    let p1 = p(-half / 3.0, 720.0 + sag / 3.0);
    let p2 = p(half / 3.0, 720.0 + sag / 3.0);
    let p3 = p(half, 720.0 - sag);
    let h = |q: Point2| [q.x, q.y, 0.0, 1.0];
    let (single, single_iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![h(p0), h(p1), h(p2), h(p3)],
    );
    // Exact de Casteljau split at t = 0.5: two 1.45 mm spans meeting at (0, 720), each with
    // off_chord = sag / 3 ≈ 9.86e-5 (below 2.88e-4, above zone_tol_3d = 1e-5).
    let q0 = p(-2.0 * half / 3.0, 720.0 - sag / 3.0);
    let r0 = p(-half / 3.0, 720.0);
    let mid = p(0.0, 720.0);
    let r1 = p(half / 3.0, 720.0);
    let q2 = p(2.0 * half / 3.0, 720.0 - sag / 3.0);
    let (two_span, two_iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
        vec![h(p0), h(q0), h(r0), h(mid), h(r1), h(q2), h(p3)],
    );
    for tol in [2.88e-3, 2.88e-4] {
        for forward in [true, false] {
            let one = planar_pieces(
                &k,
                &run(&k, &single, single_iv, forward),
                &xy(),
                tol,
                &mut 2_000_000,
                true,
            )
            .unwrap();
            assert!(
                matches!(one.as_slice(), [Seg2::Cubic { .. }]),
                "single span tol={tol} forward={forward}: {one:?}"
            );
            let projected_one = planar_curves(
                &k,
                &run(&k, &single, single_iv, forward),
                &xy(),
                tol,
                &mut 2_000_000,
            )
            .unwrap();
            assert!(
                matches!(projected_one.as_slice(), [PlanarPiece::Spline(_)]),
                "single projected tol={tol} forward={forward}: {projected_one:?}"
            );
            let two = planar_pieces(
                &k,
                &run(&k, &two_span, two_iv, forward),
                &xy(),
                tol,
                &mut 2_000_000,
                true,
            )
            .unwrap();
            assert_eq!(
                two.len(),
                2,
                "two spans tol={tol} forward={forward}: {two:?}"
            );
            assert!(
                two.iter().all(|s| matches!(s, Seg2::Cubic { .. })),
                "two spans tol={tol} forward={forward}: {two:?}"
            );
            let projected_two = planar_curves(
                &k,
                &run(&k, &two_span, two_iv, forward),
                &xy(),
                tol,
                &mut 2_000_000,
            )
            .unwrap();
            assert!(
                matches!(projected_two.as_slice(), [PlanarPiece::Spline(_)]),
                "two projected tol={tol} forward={forward}: {projected_two:?}"
            );
        }
    }
    // A collinear polynomial cubic still reads as a straight line.
    let (flat, flat_iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            [0.0, 720.0, 0.0, 1.0],
            [1.0, 720.0, 0.0, 1.0],
            [2.0, 720.0, 0.0, 1.0],
            [3.0, 720.0, 0.0, 1.0],
        ],
    );
    let flat_segs = read(&k, &flat, flat_iv, true, &xy(), 2.88e-3).unwrap();
    assert!(
        matches!(flat_segs.as_slice(), [Seg2::Line { .. }]),
        "{flat_segs:?}"
    );
    // A 1.45 mm half-span crescent (off_chord ≈ 9.86e-5 < tol = 2.88e-4) survives a 2D boolean
    // difference and `sheet_regions` readback with its exact cubic and positive signed area.
    let tol = 2.88e-4;
    let half_cubic = Seg2::Cubic {
        p0,
        p1: q0,
        p2: r0,
        p3: mid,
    };
    let floor_y = 718.55;
    let curved_notch = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(-half, floor_y),
                    b: p(0.0, floor_y),
                },
                Seg2::Line {
                    a: p(0.0, floor_y),
                    b: mid,
                },
                half_cubic.reversed(),
                Seg2::Line {
                    a: p0,
                    b: p(-half, floor_y),
                },
            ],
        },
        holes: vec![],
    };
    let chord_notch = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(-half, floor_y),
                    b: p(0.0, floor_y),
                },
                Seg2::Line {
                    a: p(0.0, floor_y),
                    b: mid,
                },
                Seg2::Line { a: mid, b: p0 },
                Seg2::Line {
                    a: p0,
                    b: p(-half, floor_y),
                },
            ],
        },
        holes: vec![],
    };
    let want_crescent = curved_notch.outer.signed_area().unwrap().value
        - chord_notch.outer.signed_area().unwrap().value;
    let sa = sheet(&mut k, &curved_notch, tol);
    let sb = sheet(&mut k, &chord_notch, tol);
    let diff = combine(&mut k, sa, sb, Boolean2d::Difference).unwrap();
    let got = sheet_regions(&k, &diff, &xy(), tol).unwrap();
    assert_eq!(got.regions.len(), 1, "{got:?}");
    assert!(
        got.regions[0]
            .outer
            .segs
            .iter()
            .any(|s| matches!(s, Seg2::Cubic { .. })),
        "crescent must keep its cubic: {:?}",
        got.regions[0]
    );
    let got_area = got.regions[0].outer.signed_area().unwrap();
    assert_eq!(got_area.sign(), Some(true), "{got_area:?}");
    assert!(
        (got_area.value - want_crescent).abs() < 1e-8,
        "{} vs {want_crescent}",
        got_area.value
    );
}

/// Samples do not certify: a C0 quadratic spline on the x axis at every knot k/16 and bowing 1
/// off it in its first span is no line; a cubic retracing its line is none; a curve twice round
/// a circle is no arc.
#[test]
fn sampling_and_retracing_do_not_certify() {
    let k = Kernel::default();
    let mut knots = vec![0.0; 3];
    let mut pts: Vec<[f64; 4]> = vec![[0.0, 0.0, 0.0, 1.0]];
    for i in 0..16 {
        let (a, b) = (f64::from(i) / 16.0, f64::from(i + 1) / 16.0);
        let bump = if i == 0 { 2.0 } else { 0.0 };
        pts.push([10.0 * (a + b) * 0.5, bump, 0.0, 1.0]);
        pts.push([10.0 * b, 0.0, 0.0, 1.0]);
        knots.extend([b, b]);
    }
    knots.push(1.0);
    let (bowed, iv) = spline(&k, knots, pts);
    let r = read(&k, &bowed, iv, true, &xy(), 1e-3);
    assert!(!matches!(r.as_deref(), Some([Seg2::Line { .. }])), "{r:?}");
    let back: Vec<[f64; 4]> = [0.0, 10.0, -35.0, 35.0]
        .iter()
        .map(|x| [*x, 0.0, 0.0, 1.0])
        .collect();
    let (back, iv) = spline(&k, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], back);
    assert!(read(&k, &back, iv, true, &xy(), 1e-5).is_none());
    let w = FRAC_1_SQRT_2;
    let mut knots = vec![0.0; 3];
    let mut pts = vec![[10.0, 0.0, 0.0, 1.0]];
    for i in 0..8 {
        let a = f64::from(i) * FRAC_PI_2;
        let (m, b) = (a + FRAC_PI_2 * 0.5, a + FRAC_PI_2);
        pts.push([
            10.0 * det::cos(m) / w * w,
            10.0 * det::sin(m) / w * w,
            0.0,
            w,
        ]);
        pts.push([10.0 * det::cos(b), 10.0 * det::sin(b), 0.0, 1.0]);
        knots.extend([f64::from(i + 1) / 8.0; 2]);
    }
    knots.push(1.0);
    let (twice, iv) = spline(&k, knots, pts);
    assert!(read(&k, &twice, iv, true, &xy(), 1e-5).is_none());
}

/// A curve near a circle (a parabola) is kept as the curve it is, its ends exact, at either
/// tolerance: an arc ending a micron off would open a profile loop.
#[test]
fn a_curve_near_a_circle_is_not_an_arc_ending_off_it() {
    let k = Kernel::default();
    let (e, iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            [0.0, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [2.0, 0.2, 0.0, 1.0],
        ],
    );
    for tol in [1e-5, 2e-3] {
        let segs = read(&k, &e, iv, true, &xy(), tol).unwrap();
        let (f, l) = (segs.first().unwrap(), segs.last().unwrap());
        assert!(
            f.start().distance(p(0.0, 0.0)) < 1e-9 && l.end().distance(p(2.0, 0.2)) < 1e-9,
            "{tol}: {segs:?}"
        );
    }
}

/// A circular reading keeps the arc only when each end it returns lies within the tolerance of its
/// vertex: a vertex just inside is read, one just outside is refused (the edge stays a spline),
/// and one exactly on the circle is read.
#[test]
fn a_circular_reading_ends_within_tolerance_of_its_vertices() {
    let k = Kernel::default();
    let w = FRAC_1_SQRT_2;
    // the quarter of the unit circle from (1, 0) to (0, 1)
    let (c, iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![[1.0, 0.0, 0.0, 1.0], [w, w, 0.0, w], [0.0, 1.0, 0.0, 1.0]],
    );
    let tol = 1e-6;
    let read_at = |first_x: f64, last_y: f64| {
        let run = Run {
            curve: &c,
            interval: iv,
            forward: true,
            ends: [
                crate::geom::vector3d::Vec3::new(first_x, 0.0, 0.0),
                crate::geom::vector3d::Vec3::new(0.0, last_y, 0.0),
            ],
        };
        circular_boundary(&k, &run, &xy(), p(0.0, 0.0), 1.0, tol, &mut 2_000_000)
    };
    assert!(read_at(1.0, 1.0).is_some());
    assert!(read_at(1.0 + 0.9 * tol, 1.0).is_some());
    assert!(read_at(1.0, 1.0 - 0.9 * tol).is_some());
    assert!(read_at(1.0 + 1.1 * tol, 1.0).is_none());
    assert!(read_at(1.0, 1.0 + 1.1 * tol).is_none());
}

/// A spline of several spans reads as the one B-spline it is for a sketch, run back, its ends
/// exact.
#[test]
fn a_spline_of_several_spans_is_one_planar_spline() {
    let k = Kernel::default();
    let pts = [[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 2.0], [4.0, 0.0]]
        .map(|q| [q[0], q[1], 0.0, 1.0]);
    let (c, iv) = spline(
        &k,
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        pts.to_vec(),
    );
    let r = planar_curves(&k, &run(&k, &c, iv, false), &xy(), 1e-7, &mut 2_000_000).unwrap();
    let [PlanarPiece::Spline(s)] = &r[..] else {
        panic!("{r:?}")
    };
    assert_eq!(s.degree, 3);
    assert!(s.weights.is_empty());
    assert!(
        s.points[0].distance(p(4.0, 0.0)) < 1e-12
            && s.points.last().unwrap().distance(p(0.0, 0.0)) < 1e-12
    );
}

fn combine(k: &mut Kernel, a: Brep, b: Brep, op: Boolean2d) -> Option<Brep> {
    match boolean_2d(k, a, b, op).unwrap() {
        Boolean2dOutcome::Result(r) => Some(r),
        Boolean2dOutcome::Unassigned { .. } => None,
    }
}

fn sheet(k: &mut Kernel, region: &Region2, tol: f64) -> Brep {
    let lp = region_loops(region, tol).unwrap();
    assert!(lp.holes.is_empty(), "test sheets have no holes");
    let mut faces = Vec::new();
    for l in &lp.material {
        let curves: Vec<Curve> = l
            .segs
            .iter()
            .map(|s| curve_on_frame(k, &xy(), 0.0, s).unwrap())
            .collect();
        faces.push(create_planar_faces(k, &curves).unwrap());
    }
    let mut it = faces.into_iter();
    let mut acc = it.next().unwrap();
    for f in it {
        acc = combine(k, acc, f, Boolean2d::Union).unwrap();
    }
    acc
}

/// The outline of a 20 x 10 plate at (1, 1) with a half-disc notch of radius 2 in its bottom
/// edge, and a cubic `d` long (bulging `d / 10` into the plate) between the notch's end and a
/// vertex of the bottom edge: the shape of a notch whose wall passes `d` from the seam of a
/// spline outline (SolidCraft #19690). Its area is 200 - 2 pi, less the bulge's `d^2 / 20`.
fn notch_beside_a_vertex(d: f64) -> Region2 {
    let line = |a: Point2, b: Point2| Seg2::Line { a, b };
    let (x, y) = (12.0, 1.0);
    Region2 {
        outer: Loop2 {
            segs: vec![
                line(p(1.0, 1.0), p(8.0, 1.0)),
                Seg2::Arc {
                    center: p(10.0, 1.0),
                    radius: 2.0,
                    start: PI,
                    sweep: -PI,
                },
                Seg2::Cubic {
                    p0: p(x, y),
                    p1: p(x + d / 3.0, y + d / 10.0),
                    p2: p(x + d * 2.0 / 3.0, y + d / 10.0),
                    p3: p(x + d, y),
                },
                line(p(x + d, y), p(21.0, 1.0)),
                line(p(21.0, 1.0), p(21.0, 11.0)),
                line(p(21.0, 11.0), p(1.0, 11.0)),
                line(p(1.0, 11.0), p(1.0, 1.0)),
            ],
        },
        holes: vec![],
    }
}

/// #19690: a cubic shorter than ten times the tolerance, between a notch's end and a vertex of
/// the outline, is a short segment the loop runs along: at the body's tolerance in #19690 the
/// outline reads as one loop that keeps the cubic, of the outline's area, where it was split into
/// the cubic alone (no area to turn by) and the rest. At a tolerance under a tenth of the cubic's
/// length it is no short segment and the loop reads the same.
#[test]
fn a_cubic_shorter_than_the_loop_tolerance_beside_a_notch_keeps_its_loop_whole() {
    let d = 1.762_07e-5;
    let region = notch_beside_a_vertex(d);
    let exact = 200.0 - 2.0 * PI - d * d / 20.0;
    // the body's tolerance in #19690, 7.888224e-5: ten times it is 45 times `d`
    for tol in [7.888_224e-5, 1e-7] {
        let lp = region_loops(&region, tol).unwrap();
        assert_eq!((lp.material.len(), lp.holes.len()), (1, 0), "{tol}: {lp:?}");
        let segs = &lp.material[0].segs;
        assert!(
            segs.len() == 7 && segs.iter().any(|s| matches!(s, Seg2::Cubic { .. })),
            "{tol}: {lp:?}"
        );
        let area = lp.material[0].signed_area().unwrap();
        assert!(
            (area.value - exact).abs() <= 1e-9,
            "{tol}: {area:?} vs {exact}"
        );
    }
}

/// A step in an edge shorter than ten times the tolerance is a short segment the loop runs along,
/// not a point it passes twice: the loop stays whole, one piece of material with the step's
/// area, where it was split into the step alone (no area to turn by) and the rest. A loop that
/// does pass a point twice, two squares meeting at a corner, is still split there.
#[test]
fn a_step_shorter_than_the_loop_tolerance_keeps_its_loop_whole() {
    let h = 2e-4;
    let stepped = Region2 {
        outer: polygon(&[
            p(0.0, 0.0),
            p(30.0, 0.0),
            p(30.0, h),
            p(60.0, h),
            p(60.0, 20.0),
            p(0.0, 20.0),
        ]),
        holes: vec![],
    };
    let lp = region_loops(&stepped, 6.3e-5).unwrap();
    assert_eq!((lp.material.len(), lp.holes.len()), (1, 0), "{lp:?}");
    let area = lp.material[0].signed_area().unwrap();
    assert!((area.value - (1200.0 - 30.0 * h)).abs() <= 1e-9, "{area:?}");
    let pinched = Region2 {
        outer: polygon(&[
            p(0.0, 0.0),
            p(10.0, 0.0),
            p(10.0, 10.0),
            p(20.0, 10.0),
            p(20.0, 20.0),
            p(10.0, 20.0),
            p(10.0, 10.0),
            p(0.0, 10.0),
        ]),
        holes: vec![],
    };
    let lp = region_loops(&pinched, 6.3e-5).unwrap();
    assert_eq!((lp.material.len(), lp.holes.len()), (2, 0), "{lp:?}");
    let e = 4e-4;
    let repeated = Region2 {
        outer: polygon(&[
            p(0.0, 0.0),
            p(e, 0.0),
            p(e, e),
            p(0.0, e),
            p(0.0, 0.0),
            p(-20.0, 0.0),
            p(-20.0, -20.0),
            p(0.0, -20.0),
        ]),
        holes: vec![],
    };
    let lp = region_loops(&repeated, 6.3e-5).unwrap();
    assert_eq!((lp.material.len(), lp.holes.len()), (2, 0), "{lp:?}");
}

/// A curve is a short segment only where all of it lies near its start: a corner rounded by an
/// arc shorter than ten times the tolerance keeps its loop whole, as a short step does, and a
/// cubic that ends where it starts but runs far out between is no short segment, so the loop it
/// leaves and comes back to is split there.
#[test]
fn a_curve_is_a_short_segment_only_where_all_of_it_lies_near_its_start() {
    let r = 2e-5;
    let mut segs = polygon(&[
        p(r, 0.0),
        p(10.0, 0.0),
        p(10.0, 10.0),
        p(0.0, 10.0),
        p(0.0, r),
    ])
    .segs;
    segs.pop();
    segs.push(Seg2::Arc {
        center: p(r, r),
        radius: r,
        start: PI,
        sweep: FRAC_PI_2,
    });
    let rounded = Region2 {
        outer: Loop2 { segs },
        holes: vec![],
    };
    let lp = region_loops(&rounded, 6.3e-5).unwrap();
    assert_eq!((lp.material.len(), lp.holes.len()), (1, 0), "{lp:?}");
    let o = p(0.0, 0.0);
    let mut segs = vec![Seg2::Cubic {
        p0: o,
        p1: p(10.0, 0.0),
        p2: p(-10.0, 0.001),
        p3: o,
    }];
    segs.extend(polygon(&[o, p(-20.0, 0.0), p(-20.0, -20.0), p(0.0, -20.0)]).segs);
    let teardrop = Region2 {
        outer: Loop2 { segs },
        holes: vec![],
    };
    let lp = region_loops(&teardrop, 6.3e-5);
    assert!(
        lp.as_ref()
            .map_or(true, |lp| lp.material.len() + lp.holes.len() == 2),
        "{lp:?}"
    );
}

/// A line ending a hair from an arc's start is welded onto the arc only when the move fits the
/// line's own tolerance: a looser arc does not pull a tighter line off its curve. Two lines
/// meet at their shared vertex.
#[test]
fn a_line_is_welded_no_further_than_its_own_tolerance() {
    let gap = 5e-6;
    let line = Seg2::Line {
        a: p(0.0, 0.0),
        b: p(10.0, 0.0),
    };
    // a half circle from (10, gap) back to (0, gap), over the line
    let arc = Seg2::Arc {
        center: p(5.0, gap),
        radius: 5.0,
        start: 0.0,
        sweep: PI,
    };
    let corners = [None, Some(p(10.0, 0.0))];
    // the line read at 1e-7, the arc at 1e-5: the 5e-6 move is fifty times the line's
    let segs = [(None, line), (None, arc)];
    let mut segs = segs.map(|(v, s)| (v, s, ()));
    weld_lines(&mut segs, &corners, &[1e-7, 1e-5]);
    assert_eq!(segs[0].1, line, "{segs:?}");
    assert_eq!(segs[1].1, arc);
    // the line read at 1e-5 too: it ends on the arc's start, moved by the gap
    let segs = [(None, line), (None, arc)];
    let mut segs = segs.map(|(v, s)| (v, s, ()));
    weld_lines(&mut segs, &corners, &[1e-5, 1e-5]);
    assert_eq!(segs[0].1.end(), arc.start(), "{segs:?}");
    assert!(segs[0].1.end().distance(p(10.0, 0.0)) <= 1e-5);
    assert_eq!(segs[1].1, arc);
    // two lines a hair apart meet at their vertex, each moved within its tolerance
    let up = Seg2::Line {
        a: p(10.0, gap),
        b: p(10.0, 10.0),
    };
    let vertex = p(10.0, gap / 2.0);
    let segs = [(None, line), (None, up)];
    let mut segs = segs.map(|(v, s)| (v, s, ()));
    weld_lines(&mut segs, &[None, Some(vertex)], &[1e-5, 1e-5]);
    assert_eq!((segs[0].1.end(), segs[1].1.start()), (vertex, vertex));
    let segs = [(None, line), (None, up)];
    let mut segs = segs.map(|(v, s)| (v, s, ()));
    weld_lines(&mut segs, &[None, Some(vertex)], &[1e-5, 1e-7]);
    assert_eq!((segs[0].1, segs[1].1), (line, up), "{segs:?}");
}

/// A join left open because the weld would move a line further than its tolerance does not
/// decide the loop's turning: its area is the same wherever the loop lies. A thin strip whose
/// line meets its arc 5e-6 apart, placed at the origin and 1000 mm along x.
#[test]
fn a_loop_left_open_by_the_weld_has_the_same_area_wherever_it_lies() {
    let gap = 5e-6;
    let top = gap + 1e-4;
    let mut areas = Vec::new();
    for x in [0.0, 1000.0] {
        let segs = [
            (
                None,
                Seg2::Line {
                    a: p(x, 0.0),
                    b: p(x + 10.0, 0.0),
                },
            ),
            (
                None,
                Seg2::Arc {
                    center: p(x + 9.9999, gap),
                    radius: 1e-4,
                    start: 0.0,
                    sweep: FRAC_PI_2,
                },
            ),
            (
                None,
                Seg2::Line {
                    a: p(x + 9.9999, top),
                    b: p(x, top),
                },
            ),
            (
                None,
                Seg2::Line {
                    a: p(x, top),
                    b: p(x, 0.0),
                },
            ),
        ];
        let corners = [Some(p(x, 0.0)), Some(p(x + 10.0, 0.0)), None, None];
        let mut segs = segs.map(|(v, s)| (v, s, ()));
        weld_lines(&mut segs, &corners, &[1e-7, 1e-5, 1e-7, 1e-7]);
        // the line is not moved onto the arc: the loop stays open there
        assert_eq!(segs[0].1.end(), p(x + 10.0, 0.0));
        let lp = Loop2 {
            segs: segs.iter().map(|(_, s, ())| *s).collect(),
        };
        assert!(!lp.is_closed(1e-9));
        let area = lp.signed_area().unwrap();
        assert_eq!(area.sign(), Some(true), "at x = {x}: {area:?}");
        areas.push(area.value);
    }
    // the strip less the corner the quarter circle cuts off
    let want = 10.0 * top - 1e-4 * 1e-4 * (1.0 - PI / 4.0);
    for a in areas {
        assert!((a - want).abs() < 1e-9, "{a} against {want}");
    }
}

#[test]
fn sheets_combined_read_back_as_their_regions() {
    let mut k = Kernel::default();
    let a = sheet(&mut k, &rectangle(p(0.0, 0.0), p(10.0, 10.0)), 1e-7);
    let b = sheet(&mut k, &rectangle(p(5.0, 0.0), p(15.0, 10.0)), 1e-7);
    let u = combine(&mut k, a, b, Boolean2d::Union).unwrap();
    let r = sheet_regions(&k, &u, &xy(), 1e-7).unwrap();
    assert_eq!(r.regions.len(), 1, "{r:?}");
    assert!(!r.touching);
    let area = r.regions[0].outer.signed_area().unwrap();
    assert!((area.value - 150.0).abs() <= 1e-9, "{area:?}");
    // a disc cut out of a plate: a hole of exact arcs, clockwise
    let plate = sheet(&mut k, &rectangle(p(0.0, 0.0), p(20.0, 20.0)), 1e-7);
    let disc = sheet(
        &mut k,
        &Region2 {
            outer: circle(p(10.0, 10.0), 6.0),
            holes: vec![],
        },
        1e-7,
    );
    let cut = combine(&mut k, plate, disc, Boolean2d::Difference).unwrap();
    let r = sheet_regions(&k, &cut, &xy(), 1e-7).unwrap();
    assert_eq!(r.regions.len(), 1, "{r:?}");
    assert_eq!(r.regions[0].holes.len(), 1, "{r:?}");
    let hole = r.regions[0].holes[0].signed_area().unwrap();
    assert!((hole.value + 36.0 * PI).abs() <= 1e-9, "{hole:?}");
    assert!(r.regions[0].holes[0]
        .segs
        .iter()
        .all(|s| matches!(s, Seg2::Arc { .. })));
}

/// A disc's sheet read in a frame and in the same frame turned over (its y axis reversed, so
/// the face is seen from below in one of them): a face seen from below has its loops reversed,
/// each arc then starting at its old end, `start + sweep`, past π or under -π for one of the
/// disc's two half-turns. Read either way, every arc starts at an angle in (-π, π], at the
/// point the angle names on the circle, and the disc's area is its closed form.
#[test]
fn a_sheet_seen_from_below_starts_its_arcs_in_range() {
    let mut k = Kernel::default();
    let (c, r) = (p(3.0, -2.0), 4.0);
    let disc = sheet(
        &mut k,
        &Region2 {
            outer: circle(c, r),
            holes: vec![],
        },
        1e-7,
    );
    let below = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, -1.0, 0.0],
    };
    for (frame, centre) in [(xy(), c), (below, p(c.x, -c.y))] {
        let got = sheet_regions(&k, &disc, &frame, 1e-7).unwrap();
        assert_eq!(got.regions.len(), 1, "{got:?}");
        let outer = &got.regions[0].outer;
        let area = outer.signed_area().unwrap();
        assert!((area.value - PI * r * r).abs() <= area.bound, "{area:?}");
        assert_eq!(outer.segs.len(), 2, "{outer:?}");
        for s in &outer.segs {
            let Seg2::Arc {
                center,
                radius,
                start,
                ..
            } = *s
            else {
                panic!("not an arc: {s:?}");
            };
            assert!(start > -PI && start <= PI, "{start}");
            assert!(center.distance(centre) < 1e-12 && (radius - r).abs() < 1e-12);
        }
        // the loop still closes: each arc starts where the one before ends
        for (a, b) in outer.segs.iter().zip(outer.segs.iter().cycle().skip(1)) {
            assert!(a.end().distance(b.start()) < 1e-12, "{outer:?}");
        }
    }
}

fn drilled(k: &mut Kernel, radius: f64, shift: f64) -> Brep {
    let region = Region2 {
        outer: polygon(&[p(0.0, 0.0), p(20.0, 0.0), p(20.0, 20.0), p(0.0, 20.0)]),
        holes: vec![circle(p(10.0 + shift, 10.0), radius).reversed()],
    };
    extrude_region(k, &xy(), &region, 0.0, 10.0).unwrap()
}

#[test]
fn a_drilled_prism_has_its_section_and_its_volume_enclosed() {
    let mut k = Kernel::default();
    let source = drilled(&mut k, 6.0, 0.0);
    let s = section(&k, &source, &xy()).expect("a drilled prism");
    let exact = 4000.0 - 360.0 * PI;
    assert!(
        s.volume.lo <= exact && s.volume.hi >= exact && s.volume.hi - s.volume.lo <= 1e-3,
        "{:?}",
        s.volume
    );
    assert!(
        s.lo.abs() <= s.tolerance && (s.hi - 10.0).abs() <= s.tolerance,
        "{s:?}"
    );
    assert_eq!(s.region.holes.len(), 1);
    let area = s.region.outer.signed_area().unwrap().value
        + s.region.holes[0].signed_area().unwrap().value;
    assert!((area - (400.0 - 36.0 * PI)).abs() < 1e-8, "{area}");
    // along another direction it is not proved a prism
    let side = Frame {
        origin: [0.0; 3],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    assert!(section(&k, &source, &side).is_none());
    let same = drilled(&mut k, 6.0, 0.0);
    assert_eq!(equivalent(&k, &source, &same), Some(true));
    let wider = drilled(&mut k, 6.0001, 0.0);
    assert_eq!(equivalent(&k, &source, &wider), Some(false));
    let shifted = drilled(&mut k, 6.0, 0.0001);
    assert_eq!(equivalent(&k, &source, &shifted), Some(false));
}

/// A body extruded from `outline` in the xz plane (frame normal -y) over y in [-10, 0].
fn side_extrusion(k: &mut Kernel, outline: &[Point2]) -> Brep {
    let xz = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let region = Region2 {
        outer: polygon(outline),
        holes: vec![],
    };
    extrude_region(k, &xz, &region, 0.0, 10.0).unwrap()
}

#[test]
fn a_plain_plate_has_two_parallel_faces_and_four_walls() {
    let mut k = Kernel::default();
    let b = extrude_region(
        &mut k,
        &xy(),
        &rectangle(p(0.0, 0.0), p(40.0, 30.0)),
        0.0,
        3.0,
    )
    .unwrap();
    let got = parallel_faces(&k, &b, &xy(), 1e-7).unwrap();
    assert_eq!(
        (got.walls, got.other, got.faces.len()),
        (4, 0, 2),
        "{got:?}"
    );
    let top: Vec<_> = got.faces.iter().filter(|f| f.up).collect();
    let bottom: Vec<_> = got.faces.iter().filter(|f| !f.up).collect();
    assert_eq!((top.len(), bottom.len()), (1, 1));
    assert!((top[0].level - 3.0).abs() < 1e-12 && bottom[0].level.abs() < 1e-12);
    // both read as the same outline, counter-clockwise in the frame
    assert_eq!(top[0].regions, bottom[0].regions);
    assert_eq!(top[0].regions.len(), 1);
    let area = top[0].regions[0].outer.signed_area().unwrap().value;
    assert!((area - 1200.0).abs() < 1e-9, "{area}");
    // sheet_regions reads the same face the same way
    let sheet = sheet_regions(&k, &b, &xy(), 1e-7);
    assert!(sheet.is_err(), "the walls are not in the plane");
}

#[test]
fn a_drilled_plate_has_the_hole_in_its_outline_and_the_bore_as_a_wall() {
    let mut k = Kernel::default();
    let b = drilled(&mut k, 6.0, 0.0);
    let got = parallel_faces(&k, &b, &xy(), 1e-7).unwrap();
    assert_eq!(got.other, 0, "{got:?}");
    assert!(got.walls >= 5, "{got:?}");
    let top = got.faces.iter().find(|f| f.up).unwrap();
    assert!((top.level - 10.0).abs() < 1e-12);
    assert_eq!(top.regions.len(), 1);
    assert_eq!(top.regions[0].holes.len(), 1);
    let area = top.regions[0].outer.signed_area().unwrap().value
        + top.regions[0].holes[0].signed_area().unwrap().value;
    assert!((area - (400.0 - 36.0 * PI)).abs() < 1e-8, "{area}");
}

#[test]
fn an_l_bracket_seen_along_its_plate_has_two_up_faces_and_only_walls() {
    let mut k = Kernel::default();
    // the plate x in [0, 40], z in [0, 3]; the upright x in [0, 3], z up to 20
    let b = side_extrusion(
        &mut k,
        &[
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 3.0),
            p(3.0, 3.0),
            p(3.0, 20.0),
            p(0.0, 20.0),
        ],
    );
    let got = parallel_faces(&k, &b, &xy(), 1e-7).unwrap();
    assert_eq!(got.other, 0, "{got:?}");
    assert_eq!(got.walls, 5, "{got:?}");
    let mut up: Vec<_> = got.faces.iter().filter(|f| f.up).collect();
    up.sort_by(|a, c| a.level.total_cmp(&c.level));
    assert_eq!(up.len(), 2);
    assert!((up[0].level - 3.0).abs() < 1e-12 && (up[1].level - 20.0).abs() < 1e-12);
    let areas: Vec<f64> = up
        .iter()
        .map(|f| f.regions[0].outer.signed_area().unwrap().value)
        .collect();
    assert!(
        (areas[0] - 370.0).abs() < 1e-9 && (areas[1] - 30.0).abs() < 1e-9,
        "{areas:?}"
    );
    assert_eq!(got.faces.iter().filter(|f| !f.up).count(), 1);
}

#[test]
fn a_recess_floor_reads_as_up() {
    let mut k = Kernel::default();
    let plate = extrude_region(
        &mut k,
        &xy(),
        &rectangle(p(0.0, 0.0), p(40.0, 20.0)),
        0.0,
        4.0,
    )
    .unwrap();
    // the pocket's bottom plane faces -z; the floor it leaves faces +z, out of the body
    let pocket = extrude_region(
        &mut k,
        &xy(),
        &rectangle(p(10.0, 5.0), p(20.0, 10.0)),
        2.0,
        5.0,
    )
    .unwrap();
    let b = crate::boolean::api_brep::boolean_difference(&mut k, plate, pocket).unwrap();
    let got = parallel_faces(&k, &b, &xy(), 1e-7).unwrap();
    assert_eq!((got.walls, got.other), (8, 0), "{got:?}");
    let mut up: Vec<_> = got.faces.iter().filter(|f| f.up).collect();
    up.sort_by(|a, c| a.level.total_cmp(&c.level));
    assert_eq!(up.len(), 2, "the floor and the top: {got:?}");
    assert!((up[0].level - 2.0).abs() < 1e-12 && (up[1].level - 4.0).abs() < 1e-12);
    let floor = up[0].regions[0].outer.signed_area().unwrap().value;
    assert!((floor - 50.0).abs() < 1e-9, "{floor}");
    assert_eq!(up[1].regions[0].holes.len(), 1);
    let down: Vec<_> = got.faces.iter().filter(|f| !f.up).collect();
    assert_eq!(down.len(), 1);
    assert!(down[0].level.abs() < 1e-12);
}

#[test]
fn a_plate_with_a_slanted_side_counts_it_as_other() {
    let mut k = Kernel::default();
    // a chamfer of 2 on the plate's top right edge
    let b = side_extrusion(
        &mut k,
        &[
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 1.0),
            p(38.0, 3.0),
            p(0.0, 3.0),
        ],
    );
    let got = parallel_faces(&k, &b, &xy(), 1e-7).unwrap();
    assert_eq!(got.other, 1, "{got:?}");
    assert_eq!((got.walls, got.faces.len()), (4, 2), "{got:?}");
}

#[test]
fn a_box_is_a_prism_along_each_of_its_axes() {
    let mut k = Kernel::default();
    let b = extrude_region(
        &mut k,
        &xy(),
        &rectangle(p(0.0, 0.0), p(4.0, 3.0)),
        -1.0,
        2.0,
    )
    .unwrap();
    let s = section(&k, &b, &xy()).unwrap();
    assert!(
        (s.lo + 1.0).abs() <= s.tolerance && (s.hi - 2.0).abs() <= s.tolerance,
        "{s:?}"
    );
    let side = Frame {
        origin: [0.0; 3],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let s = section(&k, &b, &side).unwrap();
    assert!(
        s.lo.abs() <= s.tolerance && (s.hi - 4.0).abs() <= s.tolerance,
        "{s:?}"
    );
}

/// A spline that jumps (a knot past its degree) is refused where it is made ([`rational_curve`]
/// never lets the constructor repair it into another curve), or not read.
#[test]
fn discontinuous_splines_are_not_read() {
    let k = Kernel::default();
    let w = FRAC_1_SQRT_2;
    let cases: [(Vec<f64>, Vec<[f64; 4]>); 2] = [
        (
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            vec![
                [10.0, 0.0, 0.0, 1.0],
                [10.0 * w, 10.0 * w, 0.0, w],
                [0.0, 10.0, 0.0, 1.0],
                [-10.0, 0.0, 0.0, 1.0],
                [-10.0 * w, -10.0 * w, 0.0, w],
                [0.0, -10.0, 0.0, 1.0],
            ],
        ),
        (
            vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0],
            [0.0, 2.0, 5.0, 10.0]
                .iter()
                .map(|x| [*x, 0.0, 0.0, 1.0])
                .collect(),
        ),
    ];
    let mut refused = 0;
    for (knots, homogeneous) in cases {
        let Ok(c) = rational_curve(&knots, &homogeneous) else {
            refused += 1;
            continue;
        };
        assert!(read(&k, &c, c.natural_interval(), true, &xy(), 1e-5).is_none());
    }
    assert_eq!(refused, 2, "both jumps refused where they are made");
}

#[test]
fn a_region_reaches_along_a_direction_as_far_as_its_outer_loop() {
    let x = p(1.0, 0.0);
    let y = p(0.0, 1.0);
    let diag = p(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    // A rectangle: its sides; a hole changes nothing.
    let mut r = rectangle(p(-2.0, 1.0), p(4.0, 7.0));
    assert_eq!(r.extent_along(x, 1e-9), Some((-2.0, 4.0)));
    assert_eq!(r.extent_along(y, 1e-9), Some((1.0, 7.0)));
    r.holes
        .push(polygon(&[p(0.0, 2.0), p(0.0, 3.0), p(1.0, 3.0)]));
    assert_eq!(r.extent_along(x, 1e-9), Some((-2.0, 4.0)));
    let (lo, hi) = r.extent_along(diag, 1e-9).unwrap();
    assert!((lo + FRAC_1_SQRT_2).abs() < 1e-12 && (hi - 11.0 * FRAC_1_SQRT_2).abs() < 1e-12);
    // A half disc of radius 2 about the origin, the arc on top: up to 2, across to +-2; the arc
    // runs past +-x only at its ends, so along x it is exact too.
    let half = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(-2.0, 0.0),
                    b: p(2.0, 0.0),
                },
                Seg2::Arc {
                    center: p(0.0, 0.0),
                    radius: 2.0,
                    start: 0.0,
                    sweep: PI,
                },
            ],
        },
        holes: vec![],
    };
    assert_eq!(half.extent_along(y, 1e-9), Some((0.0, 2.0)));
    let (lo, hi) = half.extent_along(x, 1e-9).unwrap();
    assert!(
        (lo + 2.0).abs() < 1e-12 && (hi - 2.0).abs() < 1e-12,
        "{lo} {hi}"
    );
    // The same arc run clockwise from pi back to 0 holds the same top.
    let cw = Seg2::Arc {
        center: p(0.0, 0.0),
        radius: 2.0,
        start: PI,
        sweep: -PI,
    };
    let back = Region2 {
        outer: Loop2 {
            segs: vec![
                cw,
                Seg2::Line {
                    a: p(2.0, 0.0),
                    b: p(-2.0, 0.0),
                },
            ],
        },
        holes: vec![],
    };
    assert_eq!(back.extent_along(y, 1e-9), Some((0.0, 2.0)));
    // A cubic bulge from (0,0) to (3,0) with inner points at height 4: its top is 3 (at t = 1/2),
    // under its hull's 4, found within eps.
    let bulge = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Cubic {
                    p0: p(0.0, 0.0),
                    p1: p(1.0, 4.0),
                    p2: p(2.0, 4.0),
                    p3: p(3.0, 0.0),
                },
                Seg2::Line {
                    a: p(3.0, 0.0),
                    b: p(0.0, 0.0),
                },
            ],
        },
        holes: vec![],
    };
    let (lo, hi) = bulge.extent_along(y, 1e-9).unwrap();
    assert!(lo == 0.0 && (hi - 3.0).abs() <= 1e-9, "{lo} {hi}");
    // A conic quarter circle (apex weight cos 45) reaches its radius along the diagonal.
    let quarter = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Conic {
                    a: p(1.0, 0.0),
                    apex: p(1.0, 1.0),
                    b: p(0.0, 1.0),
                    w: FRAC_1_SQRT_2,
                },
                Seg2::Line {
                    a: p(0.0, 1.0),
                    b: p(0.0, 0.0),
                },
                Seg2::Line {
                    a: p(0.0, 0.0),
                    b: p(1.0, 0.0),
                },
            ],
        },
        holes: vec![],
    };
    let (_, hi) = quarter.extent_along(diag, 1e-9).unwrap();
    assert!((hi - 1.0).abs() <= 1e-9, "{hi}");
    // Refusals: a direction that is not a unit vector, a bad eps, no outer loop.
    assert_eq!(r.extent_along(p(2.0, 0.0), 1e-9), None);
    assert_eq!(r.extent_along(p(f64::NAN, 0.0), 1e-9), None);
    assert_eq!(r.extent_along(x, 0.0), None);
    assert_eq!(Region2::default().extent_along(x, 1e-9), None);
}

#[test]
fn a_region_reaches_behind_a_point_from_its_least_extent() {
    // The rectangle from (-2, 1) to (4, 7): along +y its least coordinate is 1, so from a point
    // on its top edge (y = 7) it reaches 6 behind; from a point below it, less than nothing.
    let y = p(0.0, 1.0);
    let r = rectangle(p(-2.0, 1.0), p(4.0, 7.0));
    assert_eq!(r.reach_behind(p(0.0, 7.0), y, 1e-9), Some(6.0));
    assert_eq!(r.reach_behind(p(3.0, -1.0), y, 1e-9), Some(-2.0));
    // Along -x the least coordinate is -4 (its right side): from x = -2 it reaches 6 behind.
    assert_eq!(r.reach_behind(p(-2.0, 5.0), p(-1.0, 0.0), 1e-9), Some(6.0));
    // The same as `d · p` less the least of `extent_along`.
    let diag = p(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    let at = p(4.0, 7.0);
    let (lo, _) = r.extent_along(diag, 1e-9).unwrap();
    assert_eq!(r.reach_behind(at, diag, 1e-9), Some(at.dot(diag) - lo));
    // Refusals: those of `extent_along`, and a point that is not finite.
    assert_eq!(r.reach_behind(p(0.0, 7.0), p(2.0, 0.0), 1e-9), None);
    assert_eq!(r.reach_behind(p(0.0, 7.0), y, 0.0), None);
    assert_eq!(r.reach_behind(p(f64::NAN, 7.0), y, 1e-9), None);
    assert_eq!(Region2::default().reach_behind(p(0.0, 7.0), y, 1e-9), None);
}

#[test]
fn directed_planar_sweep_keeps_quadrants_and_tiny_seam_angles() {
    let sweep = super::profile::counterclockwise_sweep;
    let center = Point2::new(0.0, 0.0);
    let x = Point2::new(1.0, 0.0);
    let y = Point2::new(0.0, 1.0);
    assert_eq!(sweep(center, x, y), Some(FRAC_PI_2));
    assert_eq!(sweep(center, y, x), Some(3.0 * FRAC_PI_2));
    assert_eq!(sweep(center, x, x), Some(0.0));
    for delta in [0.5e-12_f64, 1e-12, 2e-12] {
        let end = Point2::new(det::cos(delta), det::sin(delta));
        assert_eq!(sweep(center, x, end), Some(delta));
        let start = Point2::new(-1.0, delta / 2.0);
        let end = Point2::new(-1.0, -delta / 2.0);
        let expected = (det::atan2(end.y, end.x) - det::atan2(start.y, start.x)).rem_euclid(TAU);
        assert_eq!(sweep(center, start, end), Some(expected));
        assert!(expected > 0.0 && expected < 3e-12);
    }
    assert_eq!(sweep(center, center, x), None);
    assert_eq!(sweep(center, x, Point2::new(f64::NAN, 0.0)), None);
}

mod recognition {
    use super::*;
    use crate::geom::certified::{next_down, next_up};
    use crate::prism::recognition::{
        conic_ellipse, loop_circle, loop_ellipse, EllipseArc, RecognitionVector,
    };
    trait RecognizedLoop {
        fn as_circle(&self) -> Option<(Vec2, f64)>;
        fn as_ellipse(&self) -> Option<(Vec2, Vec2, f64)>;
        fn circle(center: Vec2, radius: f64) -> Self;
        fn circle_from(center: Vec2, radius: f64, start: f64) -> Self;
    }
    impl RecognizedLoop for Loop2 {
        fn as_circle(&self) -> Option<(Vec2, f64)> {
            loop_circle(self)
        }
        fn as_ellipse(&self) -> Option<(Vec2, Vec2, f64)> {
            loop_ellipse(self)
        }
        fn circle(center: Vec2, radius: f64) -> Self {
            Self::circle_from(center, radius, 0.0)
        }
        fn circle_from(center: Vec2, radius: f64, start: f64) -> Self {
            Self {
                segs: vec![Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: TAU,
                }],
            }
        }
    }
    #[test]
    fn profile_circle_recognition_tracks_direction_and_one_turn() {
        use std::f64::consts::TAU;
        for (center, radius) in [
            (Vec2::ZERO, 2.0),
            (Vec2::ZERO, 1e12),
            (Vec2::new(1e12, -1e12), 1e9),
        ] {
            for count in [1, 2, 3, 4] {
                for start in [0.0, 0.1, 0.3, 2.7, 100.0, -100.0] {
                    let sweep = TAU / f64::from(count);
                    let circle = Loop2 {
                        segs: (0..count)
                            .map(|i| Seg2::Arc {
                                center,
                                radius,
                                start: start + f64::from(i) * sweep,
                                sweep,
                            })
                            .collect(),
                    };
                    for mut path in [circle.clone(), circle.reversed()] {
                        for _ in 0..count {
                            assert_eq!(
                                path.as_circle(),
                                Some((center, radius)),
                                "count={count}, start={start}, {path:?}"
                            );
                            path.segs.rotate_left(1);
                        }
                    }
                }
            }
        }
        let circle = Loop2::circle_from(Vec2::new(1e12, -1e12), 1e9, 0.3);
        assert_eq!(circle.as_circle(), Some((Vec2::new(1e12, -1e12), 1e9)));
        assert_eq!(circle.reversed().as_circle(), circle.as_circle());
        // Each piece may store an equivalent phase from a different turn.
        let mut circle = Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 2.0,
                    start: 0.0,
                    sweep: TAU * 0.5,
                },
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 2.0,
                    start: TAU * 0.5,
                    sweep: TAU * 0.5,
                },
            ],
        };
        if let Seg2::Arc { start, .. } = &mut circle.segs[1] {
            *start = 3.0 * PI;
        }
        for mut path in [circle.clone(), circle.reversed()] {
            for _ in 0..2 {
                assert_eq!(path.as_circle(), Some((Vec2::ZERO, 2.0)));
                path.segs.rotate_left(1);
            }
        }
    }

    #[test]
    fn profile_circle_recognition_rejects_gaps_retracing_and_invalid_arcs() {
        use std::f64::consts::{PI, TAU};
        let arc = |start, sweep| Seg2::Arc {
            center: Vec2::ZERO,
            radius: 2.0,
            start,
            sweep,
        };
        for segs in [
            vec![],
            vec![arc(0.0, PI)],
            vec![arc(0.0, PI), arc(0.0, PI)],
            vec![arc(0.0, PI), arc(PI + 0.01, PI)],
            vec![arc(0.0, PI), arc(PI + 1e-8, PI)],
            vec![arc(0.0, PI), arc(PI, -PI)],
            vec![arc(0.0, PI), arc(PI, PI), arc(TAU, PI), arc(TAU + PI, PI)],
            vec![arc(0.0, TAU), arc(0.0, TAU)],
            vec![
                arc(0.0, PI),
                Seg2::Line {
                    a: Vec2::new(-2.0, 0.0),
                    b: Vec2::new(2.0, 0.0),
                },
            ],
        ] {
            let path = Loop2 { segs };
            assert_eq!(path.as_circle(), None, "{path:?}");
            assert_eq!(path.reversed().as_circle(), None, "{path:?}");
        }
        for sweep in [
            0.0,
            TAU + 1e-13,
            -TAU - 1e-13,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(
                Loop2 {
                    segs: vec![arc(0.0, sweep)]
                }
                .as_circle(),
                None
            );
        }
        for start in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e20, f64::MAX] {
            assert_eq!(Loop2::circle_from(Vec2::ZERO, 2.0, start).as_circle(), None);
        }
        for radius in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Loop2::circle(Vec2::ZERO, radius).as_circle(), None);
        }
        assert_eq!(
            Loop2::circle(Vec2::new(f64::NAN, 0.0), 2.0).as_circle(),
            None
        );
        let mut path = Loop2 {
            segs: vec![arc(0.0, PI), arc(PI, PI)],
        };
        path.segs[1] = Seg2::Arc {
            center: Vec2::ZERO,
            radius: next_up(2.0_f64),
            start: PI,
            sweep: PI,
        };
        assert_eq!(path.as_circle(), None, "support equality is exact");
        path.segs[1] = Seg2::Arc {
            center: Vec2::new(1e-15, 0.0),
            radius: 2.0,
            start: PI,
            sweep: PI,
        };
        assert_eq!(path.as_circle(), None);
        // The stored phase resolves an extra 0.125 radians; its rounding cell must not
        // close the resulting gap/overlap by independently widening both arc endpoints.
        let start = det::powi(2.0_f64, 49);
        let circle = Loop2 {
            segs: vec![arc(start, PI), arc((start + PI) + 0.125, PI)],
        };
        for mut path in [circle.clone(), circle.reversed()] {
            for _ in 0..2 {
                assert_eq!(path.as_circle(), None, "{path:?}");
                path.segs.rotate_left(1);
            }
        }
    }

    fn ellipse_quarters(center: Vec2, u: Vec2, v: Vec2) -> Loop2 {
        let axes = [u, v, -u, -v];
        Loop2 {
            segs: (0..4)
                .map(|i| Seg2::Conic {
                    a: center + axes[i],
                    apex: (center + axes[i]) + axes[(i + 1) % 4],
                    b: center + axes[(i + 1) % 4],
                    w: FRAC_1_SQRT_2,
                })
                .collect(),
        }
    }

    #[test]
    fn profile_ellipse_recognition_preserves_quarters_and_orientation() {
        for (center, u, v) in [
            (
                Vec2::new(3.0, -2.0),
                Vec2::new(5.0, 0.0),
                Vec2::new(0.0, 2.0),
            ),
            (
                Vec2::new(17.0, -11.0),
                Vec2::new(12.0, 9.0),
                Vec2::new(-4.8, 6.4),
            ),
        ] {
            let ellipse = ellipse_quarters(center, u, v);
            for mut path in [ellipse.clone(), ellipse.reversed()] {
                for _ in 0..4 {
                    let (c, major, ratio) =
                        path.as_ellipse().expect("four original ellipse quarters");
                    assert_eq!(c, center);
                    assert!(
                        (major.length_hypot() - u.length_hypot()).abs() < 1e-12,
                        "{major:?}"
                    );
                    assert!(
                        (ratio - v.length_hypot() / u.length_hypot()).abs() < 1e-12,
                        "{ratio}"
                    );
                    for seg in &path.segs {
                        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                            let d = seg.point_at(t) - c;
                            let x = d.dot(major) / major.length_squared();
                            let y = d.dot(major.perp()) / (major.length_squared() * ratio);
                            assert!((x * x + y * y - 1.0).abs() < 1e-12);
                        }
                    }
                    path.segs.rotate_left(1);
                }
            }
        }
    }

    /// The four quarters a sketch ellipse with centre `c`, major end `m` and minor radius
    /// `r` exports, in the sketch's own arithmetic: `v = perp(u) / hypot(u) * r` and each
    /// apex `a + b - c`.
    fn sketch_ellipse_quarters(c: Vec2, m: Vec2, r: f64) -> Loop2 {
        let u = m - c;
        let v = Vec2::new(-u.y, u.x) / det::hypot(u.x, u.y) * r;
        let corners = [c + u, c + v, c - u, c - v];
        Loop2 {
            segs: (0..4)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % 4]);
                    Seg2::Conic {
                        a,
                        apex: a + b - c,
                        b,
                        w: FRAC_1_SQRT_2,
                    }
                })
                .collect(),
        }
    }

    // #18399: a turned ellipse's quarters carry rounded cos/sin products, so exact
    // parallelogram equalities fail; the loop is still one ellipse.
    #[test]
    fn profile_ellipse_recognition_accepts_turned_sketch_quarters() {
        // The issue's ellipse at (40, 20), and the same shapes at (1000, 1000), where each
        // corner's world rounding is 64 times the local cell.
        for center in [Vec2::new(40.0, 20.0), Vec2::new(1000.0, 1000.0)] {
            let mut ends = vec![
                center + Vec2::new(-25.0, -20.0),
                center + Vec2::new(10.0, 10.0),
            ];
            ends.extend((0..48).map(|i| {
                let angle = f64::from(i) * TAU / 48.0 + 0.1;
                center + Vec2::new(det::cos(angle), det::sin(angle)) * 32.0
            }));
            for end in ends {
                assert_turned_sketch_quarters_are_one_ellipse(center, end, 8.0);
            }
            // An axis-aligned sketch ellipse keeps its exact answer.
            let aligned = sketch_ellipse_quarters(center, center + Vec2::new(15.0, 0.0), 8.0);
            assert_eq!(
                aligned.as_ellipse(),
                Some((center, Vec2::new(15.0, 0.0), 8.0 / 15.0))
            );
        }
        assert_turned_sketch_quarters_are_one_ellipse(
            Vec2::new(-4.0, -17.0),
            Vec2::new(0.0, -14.0),
            1.4,
        );
        // The control a + b - c also rounds the sum a + b. Here the corners are exact and
        // the first control is 3 * 2^-43 off, more than the corners' and its own rounding.
        let c = Vec2::new(1020.0 + 3.0 * det::powi(2.0_f64, -43), 0.0);
        let u = Vec2::new(12.0 + 3.0 * det::powi(2.0_f64, -43), 0.0);
        let v = Vec2::new(12.0 + det::powi(2.0_f64, -43), 8.0);
        let corners = [c + u, c + v, c - u, c - v];
        let rounded = Loop2 {
            segs: (0..4)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % 4]);
                    Seg2::Conic {
                        a,
                        apex: a + b - c,
                        b,
                        w: FRAC_1_SQRT_2,
                    }
                })
                .collect(),
        };
        let (center, _, _) = rounded.as_ellipse().expect("controls rounded as a + b - c");
        assert_eq!(center, c);
    }

    fn assert_turned_sketch_quarters_are_one_ellipse(center: Vec2, end: Vec2, minor: f64) {
        let u = end - center;
        let ellipse = sketch_ellipse_quarters(center, end, minor);
        for mut path in [ellipse.clone(), ellipse.reversed()] {
            for _ in 0..4 {
                let (c, major, ratio) = path
                    .as_ellipse()
                    .unwrap_or_else(|| panic!("major end {end:?}: {path:?}"));
                assert!(c.dist(center) < 1e-12, "{c:?}");
                assert!(
                    (major.length_hypot() - u.length_hypot()).abs() < 1e-12,
                    "{major:?}"
                );
                assert!(major.cross(u).abs() < 1e-9, "{major:?} {u:?}");
                assert!((ratio - minor / u.length_hypot()).abs() < 1e-12, "{ratio}");
                for seg in &path.segs {
                    for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                        let d = seg.point_at(t) - c;
                        let x = d.dot(major) / major.length_squared();
                        let y = d.dot(major.perp()) / (major.length_squared() * ratio);
                        assert!((x * x + y * y - 1.0).abs() < 1e-12);
                    }
                }
                path.segs.rotate_left(1);
            }
        }
        // A control or a corner moved by 16 EPSILON of the largest coordinate (8 to 16
        // ULPs, several times its cell) is not one ellipse; neither is a gap.
        let size = ellipse.segs.iter().fold(0.0_f64, |size, seg| match *seg {
            Seg2::Conic { a, apex, .. } => {
                size.max(a.x.abs().max(a.y.abs()).max(apex.x.abs()).max(apex.y.abs()))
            }
            _ => size,
        });
        let step = 16.0 * f64::EPSILON * size;
        for (index, delta) in [(1, Vec2::new(step, 0.0)), (2, Vec2::new(0.0, -step))] {
            let mut moved_apex = ellipse.clone();
            if let Seg2::Conic { apex, .. } = &mut moved_apex.segs[index] {
                *apex += delta;
            }
            assert_eq!(moved_apex.as_ellipse(), None, "{end:?}");
            // The corner moves in both quarters that share it, so the join stays closed.
            let mut moved_corner = ellipse.clone();
            if let Seg2::Conic { a, .. } = &mut moved_corner.segs[index] {
                *a += delta;
            }
            if let Seg2::Conic { b, .. } = &mut moved_corner.segs[index - 1] {
                *b += delta;
            }
            assert!(moved_corner.is_closed(0.0));
            assert_eq!(moved_corner.as_ellipse(), None, "{end:?}");
            let mut gap = ellipse.clone();
            if let Seg2::Conic { a, .. } = &mut gap.segs[index] {
                *a += delta;
            }
            assert_eq!(gap.as_ellipse(), None, "{end:?}");
        }
    }

    // Inside their cells, the stored quarter points must also lie within sqrt(EPSILON) of
    // each semi-axis from the construction, so a loop whose shape the world spacing
    // decides stays four arcs, and an exact one is never refused for its size.
    #[test]
    fn profile_ellipse_quarters_need_points_the_ellipse_resolves() {
        // At (2^40, 2^40) the corners are rounded to 2^-12, far above sqrt(EPSILON) * 8.
        let far = Vec2::new(det::powi(2.0_f64, 40), det::powi(2.0_f64, 40));
        let turned = sketch_ellipse_quarters(far, far + Vec2::new(-25.0, -20.0), 8.0);
        assert_eq!(turned.as_ellipse(), None);
        // An exact turned ellipse thinner than sqrt(EPSILON) keeps its answer.
        let u = Vec2::new(det::powi(2.0_f64, 26), det::powi(2.0_f64, 26));
        let thin = ellipse_quarters(Vec2::ZERO, u, Vec2::new(-1.0, 1.0));
        assert_eq!(
            thin.as_ellipse(),
            Some((Vec2::ZERO, u, det::powi(2.0_f64, -26))),
            "{thin:?}"
        );
        // An exact turned circle at 2^52 keeps its answer: its points need no widening.
        let c = Vec2::new(det::powi(2.0_f64, 52) + 2.0, 0.0);
        let circle = ellipse_quarters(c, Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0));
        assert_eq!(
            circle.as_ellipse(),
            Some((c, Vec2::new(1.0, 1.0), 1.0)),
            "{circle:?}"
        );
        let quarters = |c: Vec2, corners: [Vec2; 4], controls: [Vec2; 4]| Loop2 {
            segs: (0..4)
                .map(|i| Seg2::Conic {
                    a: c + corners[i],
                    apex: c + controls[i],
                    b: c + corners[(i + 1) % 4],
                    w: FRAC_1_SQRT_2,
                })
                .collect(),
        };
        // A sliver one ULP wide at 2^28, every control at its parallelogram corner.
        let c = Vec2::new(det::powi(2.0_f64, 28) + 64.0, det::powi(2.0_f64, 28) + 64.0);
        let q = det::powi(2.0_f64, -24);
        let corners = [
            Vec2::new(32.0, 32.0),
            Vec2::new(16.0, 16.0),
            Vec2::new(-32.0, -32.0),
            Vec2::new(-16.0, -16.0 - q),
        ];
        let controls = [0, 1, 2, 3].map(|i| corners[i] + corners[(i + 1) % 4]);
        // A spike: the first quarter starts and ends at the same corner.
        let c2 = Vec2::new(det::powi(2.0_f64, 27) + 10.0, det::powi(2.0_f64, 27) + 10.0);
        let spike = [
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(-4.0, -4.0),
            Vec2::new(-4.0, -4.0 + det::powi(2.0_f64, -25)),
        ];
        let spike_controls = [
            Vec2::new(8.0, 8.0),
            Vec2::ZERO,
            Vec2::new(-8.0, -8.0),
            Vec2::ZERO,
        ];
        // A first quarter that goes out and back near the origin, thinner than even the
        // local cell resolves.
        let q = 3.0 * det::powi(2.0_f64, -55);
        let fold = [
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::ZERO,
            Vec2::new(0.0, q),
        ];
        let fold_controls = [
            Vec2::new(1.5, 1.5),
            Vec2::new(0.5, 0.5),
            Vec2::new(-0.5, -0.5 + det::powi(2.0_f64, -54)),
            Vec2::new(0.5, 0.5),
        ];
        for ellipse in [
            quarters(c, corners, controls),
            quarters(c2, spike, spike_controls),
            quarters(Vec2::ZERO, fold, fold_controls),
        ] {
            for mut path in [ellipse.clone(), ellipse.reversed()] {
                for _ in 0..4 {
                    assert_eq!(path.as_ellipse(), None, "{path:?}");
                    path.segs.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn profile_ellipse_recognition_does_not_replace_other_paths() {
        let ellipse = ellipse_quarters(
            Vec2::new(3.0, -2.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(0.0, 2.0),
        );
        let q = ellipse.segs[0];
        assert_eq!(
            Loop2 {
                segs: vec![q, q.reversed(), q, q.reversed()]
            }
            .as_ellipse(),
            None
        );
        assert_eq!(Loop2 { segs: vec![q; 4] }.as_ellipse(), None);
        assert_eq!(
            Loop2 {
                segs: ellipse.segs.repeat(2)
            }
            .as_ellipse(),
            None
        );
        assert_eq!(
            Loop2 {
                segs: ellipse.segs[..3].to_vec()
            }
            .as_ellipse(),
            None
        );
        assert_eq!(Loop2::circle(Vec2::ZERO, 2.0).as_ellipse(), None);
        assert_eq!(Loop2::default().as_ellipse(), None);
        for delta in [Vec2::new(0.001, 0.0), Vec2::new(f64::NAN, 0.0)] {
            let mut path = ellipse.clone();
            if let Seg2::Conic { a, .. } = &mut path.segs[1] {
                *a += delta;
            }
            assert_eq!(path.as_ellipse(), None);
        }
        for weight in [0.5, 1.0, 1.1, f64::NAN, f64::INFINITY] {
            let mut path = ellipse.clone();
            if let Seg2::Conic { w, .. } = &mut path.segs[1] {
                *w = weight;
            }
            assert_eq!(path.as_ellipse(), None);
        }
        // The world-coordinate midpoint rounds to c, but the x displacements are +4/-3
        // or +4/-3.5. Even when one offset reconstructs both rounded endpoints, the local
        // asymmetry is significant and must not be replaced by a full ellipse.
        let c = det::powi(2.0_f64, 52);
        for left in [3.0, 3.5] {
            let points = [
                Vec2::new(c + 4.0, 0.0),
                Vec2::new(c, 2.0),
                Vec2::new(c - left, 0.0),
                Vec2::new(c, -2.0),
            ];
            let apices = [
                Vec2::new(c + 4.0, 2.0),
                Vec2::new(c - left, 2.0),
                Vec2::new(c - left, -2.0),
                Vec2::new(c + 4.0, -2.0),
            ];
            let ellipse = Loop2 {
                segs: (0..4)
                    .map(|i| Seg2::Conic {
                        a: points[i],
                        apex: apices[i],
                        b: points[(i + 1) % 4],
                        w: FRAC_1_SQRT_2,
                    })
                    .collect(),
            };
            for mut path in [ellipse.clone(), ellipse.reversed()] {
                for _ in 0..4 {
                    assert_eq!(path.as_ellipse(), None, "{path:?}");
                    path.segs.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn profile_conic_ellipse_keeps_directed_endpoints_and_unclamped_ratio() {
        let ellipse = ellipse_quarters(
            Vec2::new(3.0, -2.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(0.0, 2.0),
        );
        for seg in &ellipse.segs {
            for (piece, positive) in [(*seg, true), (seg.reversed(), false)] {
                let Seg2::Conic { a, apex, b, w } = piece else {
                    panic!("fixture must be a conic")
                };
                let arc = conic_ellipse(a, apex, b, w).expect("elliptical quarter");
                assert_eq!(arc.end > arc.start, positive);
                for (t, expected) in [
                    (arc.start, a),
                    ((arc.start + arc.end) * 0.5, piece.point_at(0.5)),
                    (arc.end, b),
                ] {
                    let actual = arc.center
                        + arc.major * det::cos(t)
                        + arc.major.perp() * (arc.ratio * det::sin(t));
                    assert!(
                        actual.dist(expected) < 1e-12,
                        "{piece:?}: {actual:?} != {expected:?}"
                    );
                }
            }
        }
        let thin = ellipse_quarters(Vec2::ZERO, Vec2::new(1e12, 0.0), Vec2::new(0.0, 0.5));
        let (_, _, ratio) = thin
            .as_ellipse()
            .expect("thin ellipse from its original axes");
        assert!((ratio - 5e-13).abs() < 1e-25);
        for seg in thin.segs {
            let Seg2::Conic { a, apex, b, w } = seg else {
                panic!("fixture must be a conic")
            };
            if let Some(arc) = conic_ellipse(a, apex, b, w) {
                assert!(arc.ratio < 1e-12, "a small ratio must not be clamped");
            }
        }
        for w in [0.2, 0.5, 0.8] {
            assert!(conic_ellipse(
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 1.0),
                w
            )
            .is_some());
        }
        for w in [-1.0, 0.0, 1.0 - 1e-7, 1.0, 1.1, f64::NAN, f64::INFINITY] {
            assert!(conic_ellipse(
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 1.0),
                w
            )
            .is_none());
        }
        assert!(conic_ellipse(Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0), 0.5).is_none());
        assert!(conic_ellipse(Vec2::ZERO, Vec2::ZERO, Vec2::ZERO, 0.5).is_none());
        assert!(conic_ellipse(
            Vec2::new(f64::INFINITY, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            0.5
        )
        .is_none());
    }

    #[test]
    fn profile_conic_ellipse_keeps_local_displacements_far_from_the_origin() {
        // A quarter of the ellipse centred at (C+1, 0) with semi-axes 3 (along X) and 2, at
        // C = 2^52 where the coordinates' cells are 1 wide. The world sum a+b would round the
        // chord's midpoint (C+2.5, 1) to (C+2, 1) and move A from C+4 to C+3; built from the
        // apex, every displacement is a small integer or half-integer times the stored weight's
        // factor, so the axes come out as they are.
        let c = det::powi(2.0_f64, 52);
        for x_sign in [1.0, -1.0] {
            for reflect in [1.0, -1.0] {
                let a = Vec2::new(x_sign * (c + 4.0), 0.0);
                let apex = Vec2::new(x_sign * (c + 4.0), 2.0 * reflect);
                let b = Vec2::new(x_sign * (c + 1.0), 2.0 * reflect);
                let center = Vec2::new(x_sign * (c + 1.0), 0.0);
                for swap in [false, true] {
                    let flip = |p: Vec2| if swap { Vec2::new(p.y, p.x) } else { p };
                    let (a, apex, b, center) = (flip(a), flip(apex), flip(b), flip(center));
                    for (start, end) in [(a, b), (b, a)] {
                        let arc = conic_ellipse(start, apex, end, 0.5_f64.sqrt())
                            .expect("a quarter far from the origin");
                        // The centre's far coordinate is C+1 to within 3e-16 before it is
                        // rounded to its cell of 1, so it lands on C+1; the other is near 0.
                        assert!(
                            (arc.center - center).length_hypot() < 1e-12,
                            "{arc:?}, centre {center:?}"
                        );
                        assert!((arc.major.length_hypot() - 3.0).abs() < 1e-12, "{arc:?}");
                        assert!((arc.ratio - 2.0 / 3.0).abs() < 1e-12, "{arc:?}");
                        assert!(
                            ((arc.end - arc.start).abs() - FRAC_PI_2).abs() < 1e-12,
                            "{arc:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn profile_conic_ellipse_recognizes_every_quarter_of_a_turned_ellipse() {
        // A 20 x 10 ellipse (semi-axes 20 and 10) turned by whole degrees about centres away
        // from the origin. Each quarter, either way round, is the arc from its start to its end
        // on that ellipse: its centre, semi-axes and end points within 1e-12 of the drawn ones.
        let mut declined = Vec::new();
        for center in [Vec2::ZERO, Vec2::new(50.0, 30.0), Vec2::new(-123.4, 87.6)] {
            for degrees in (0..360).step_by(5) {
                let turn = f64::from(degrees).to_radians();
                let (cos, sin) = (det::cos(turn), det::sin(turn));
                let u = Vec2::new(20.0 * cos, 20.0 * sin);
                let v = Vec2::new(-10.0 * sin, 10.0 * cos);
                for seg in ellipse_quarters(center, u, v).segs {
                    for piece in [seg, seg.reversed()] {
                        let Seg2::Conic { a, apex, b, w } = piece else {
                            panic!("fixture must be a conic")
                        };
                        let Some(arc) = conic_ellipse(a, apex, b, w) else {
                            declined.push((center, degrees, a, b));
                            continue;
                        };
                        assert!(arc.center.dist(center) < 1e-12, "{arc:?}");
                        assert!((arc.major.length_hypot() - 20.0).abs() < 1e-12, "{arc:?}");
                        assert!((arc.ratio - 0.5).abs() < 1e-12, "{arc:?}");
                        for (t, expected) in [(arc.start, a), (arc.end, b)] {
                            let actual = arc.center
                                + arc.major * det::cos(t)
                                + arc.major.perp() * (arc.ratio * det::sin(t));
                            assert!(actual.dist(expected) < 1e-12, "{actual:?} != {expected:?}");
                        }
                    }
                }
            }
        }
        assert!(
            declined.is_empty(),
            "{} of {} quarters declined, first {:?}",
            declined.len(),
            3 * 72 * 8,
            declined.first()
        );
    }

    #[test]
    fn profile_conic_ellipse_recovers_nonquarter_analytic_parameters() {
        // For A=(0,-2), P=(4,0), B=(0,2), eliminating the rational parameter gives
        // (1-w²)x²/(16w²) + x/2 + y²/4 = 1. Completing its square gives these independent
        // centers and principal axes. At w=1/5 the longer axis is Y, not X.
        let cases = [
            (
                0.2,
                Vec2::new(-1.0 / 6.0, 0.0),
                Vec2::new(0.0, 5.0 / 6.0_f64.sqrt()),
                1.0 / 6.0_f64.sqrt(),
                2.0 / 3.0,
            ),
            (
                0.5,
                Vec2::new(-4.0 / 3.0, 0.0),
                Vec2::new(8.0 / 3.0, 0.0),
                3.0_f64.sqrt() / 2.0,
                4.0 / 3.0,
            ),
            (
                0.6,
                Vec2::new(-9.0 / 4.0, 0.0),
                Vec2::new(15.0 / 4.0, 0.0),
                2.0 / 3.0,
                1.5,
            ),
            (
                0.8,
                Vec2::new(-64.0 / 9.0, 0.0),
                Vec2::new(80.0 / 9.0, 0.0),
                3.0 / 8.0,
                16.0 / 9.0,
            ),
        ];
        let (a, apex, b) = (
            Vec2::new(0.0, -2.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 2.0),
        );
        for (w, center, major, ratio, middle_x) in cases {
            for (start, end, direction) in [(a, b, 1.0), (b, a, -1.0)] {
                let arc = conic_ellipse(start, apex, end, w).expect("non-quarter elliptic conic");
                assert_profile_ellipse_arc(
                    arc,
                    center,
                    major,
                    ratio,
                    direction * 2.0 * det::acos(w),
                    [start, Vec2::new(middle_x, 0.0), end],
                );
            }
        }
    }

    fn assert_profile_ellipse_arc(
        arc: EllipseArc,
        center: Vec2,
        major: Vec2,
        ratio: f64,
        sweep: f64,
        points: [Vec2; 3],
    ) {
        assert!(
            arc.center.dist(center) < 1e-12,
            "center: {arc:?}, expected {center:?}"
        );
        // Changing the major-axis sign and shifting both parameters describes the same arc.
        let aligned_major = if arc.major.dot(major) < 0.0 {
            -arc.major
        } else {
            arc.major
        };
        assert!(
            aligned_major.dist(major) < 1e-12,
            "major: {arc:?}, expected ±{major:?}"
        );
        assert!(
            (arc.ratio - ratio).abs() < 1e-12,
            "ratio: {arc:?}, expected {ratio}"
        );
        assert!(
            (arc.end - arc.start - sweep).abs() < 1e-12,
            "sweep: {arc:?}, expected {sweep}"
        );
        // Only the symmetric rational midpoint corresponds to the angular midpoint. The
        // rational parameter is not generally a linear fraction of this angular interval.
        for (t, expected) in [arc.start, (arc.start + arc.end) * 0.5, arc.end]
            .into_iter()
            .zip(points)
        {
            let actual =
                arc.center + arc.major * det::cos(t) + arc.major.perp() * (arc.ratio * det::sin(t));
            assert!(
                actual.dist(expected) < 1e-12,
                "point: {actual:?}, expected {expected:?}, {arc:?}"
            );
        }
    }

    #[test]
    fn profile_conic_ellipse_preserves_transformed_partial_arcs() {
        // Apply T(x,y)=(7-2y,-5+2x) to the w=3/5 conic above: rotate 90°, scale 2,
        // translate. Its independent center is (7,-19/2), semiaxes 15/2 and 5.
        // Reflecting Y then reverses the orientation while keeping both axis lengths.
        for reflection in [1.0, -1.0] {
            let (a, apex, b) = (
                Vec2::new(11.0, -5.0 * reflection),
                Vec2::new(7.0, 3.0 * reflection),
                Vec2::new(3.0, -5.0 * reflection),
            );
            for (start, end, direction) in [(a, b, reflection), (b, a, -reflection)] {
                let arc = conic_ellipse(start, apex, end, 0.6)
                    .expect("transformed non-quarter elliptic conic");
                assert_profile_ellipse_arc(
                    arc,
                    Vec2::new(7.0, -9.5 * reflection),
                    Vec2::new(0.0, 7.5),
                    2.0 / 3.0,
                    direction * 2.0 * det::acos(0.6_f64),
                    [start, Vec2::new(7.0, -2.0 * reflection), end],
                );
            }
        }
    }

    #[test]
    fn profile_conic_ellipse_declines_nonelliptic_weights_and_conservative_boundaries() {
        let (a, apex, b) = (
            Vec2::new(0.0, -2.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 2.0),
        );
        for w in [
            -f64::MAX,
            -1.0,
            -0.0,
            0.0,
            next_down(1e-9_f64),
            1e-9,
            1.0 - 1e-6,
            1.0 - 1e-7,
            next_down(1.0_f64),
            1.0,
            next_up(1.0_f64),
            1.5,
            f64::MAX,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(conic_ellipse(a, apex, b, w).is_none(), "w={w}");
            assert!(conic_ellipse(b, apex, a, w).is_none(), "reversed w={w}");
        }
        // Small positive weights and weights just below 1 still describe ellipses, but the
        // inherited extractor guards conservatively retain their original rational curves.
        // At w=1 this noncollinear conic is parabolic; above 1 it is hyperbolic.
    }

    #[test]
    fn profile_conic_ellipse_declines_nonfinite_controls_in_every_position() {
        let original = [
            Vec2::new(0.0, -2.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 2.0),
        ];
        for position in 0..3 {
            for coordinate in 0..2 {
                for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                    let mut controls = original;
                    if coordinate == 0 {
                        controls[position].x = invalid;
                    } else {
                        controls[position].y = invalid;
                    }
                    let [a, apex, b] = controls;
                    assert!(
                        conic_ellipse(a, apex, b, 0.6).is_none(),
                        "control={position}, coordinate={coordinate}, value={invalid}"
                    );
                }
            }
        }
    }

    #[test]
    fn profile_conic_ellipse_declines_degeneracy_and_unrepresentable_extraction() {
        for [a, apex, b] in [
            [Vec2::new(3.0, -2.0); 3],
            [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)],
            [
                Vec2::new(-3.0, -5.0),
                Vec2::new(1.0, 3.0),
                Vec2::new(5.0, 11.0),
            ],
            [
                Vec2::new(0.0, -2.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, -2.0),
            ],
            [
                Vec2::new(0.0, -2.0),
                Vec2::new(0.0, -2.0),
                Vec2::new(0.0, 2.0),
            ],
            [
                Vec2::new(0.0, -2.0),
                Vec2::new(0.0, 2.0),
                Vec2::new(0.0, 2.0),
            ],
            // Finite inputs can still overflow the derived dot products or chord midpoint.
            [
                Vec2::new(f64::MAX, 0.0),
                Vec2::new(f64::MAX, f64::MAX),
                Vec2::new(0.0, f64::MAX),
            ],
            [
                Vec2::new(f64::MAX, 0.0),
                Vec2::new(f64::MAX, 1.0),
                Vec2::new(f64::MAX, 2.0),
            ],
        ] {
            assert!(
                conic_ellipse(a, apex, b, 0.6).is_none(),
                "{a:?}, {apex:?}, {b:?}"
            );
            assert!(conic_ellipse(b, apex, a, 0.6).is_none());
        }
        // A real but very small ellipse is also outside the inherited extraction guard;
        // this is a conservative recognition miss, not a claim of geometric degeneracy.
        assert!(conic_ellipse(
            Vec2::new(0.0, -2e-10),
            Vec2::new(4e-10, 0.0),
            Vec2::new(0.0, 2e-10),
            0.6
        )
        .is_none());
    }

    fn ellipse_unequal_pieces(three: bool) -> Loop2 {
        // Original integer controls on x²/225+y²/400=1. The three-piece neighboring
        // unit-ellipse dot products are -3/5, -7/25, -3/5; their weights are
        // sqrt((1+h)/2) = 1/sqrt(5), 3/5, 1/sqrt(5), rounded to nearest binary64.
        let pieces = if three {
            vec![
                (
                    Vec2::new(15.0, 0.0),
                    Vec2::new(15.0, 40.0),
                    Vec2::new(-9.0, 16.0),
                    0.4472135954999579,
                ),
                (
                    Vec2::new(-9.0, 16.0),
                    Vec2::new(-25.0, 0.0),
                    Vec2::new(-9.0, -16.0),
                    0.6,
                ),
                (
                    Vec2::new(-9.0, -16.0),
                    Vec2::new(15.0, -40.0),
                    Vec2::new(15.0, 0.0),
                    0.4472135954999579,
                ),
            ]
        } else {
            vec![
                (
                    Vec2::new(9.0, -16.0),
                    Vec2::new(25.0, 0.0),
                    Vec2::new(9.0, 16.0),
                    0.6,
                ),
                (
                    Vec2::new(9.0, 16.0),
                    Vec2::new(0.0, 25.0),
                    Vec2::new(-9.0, 16.0),
                    0.8,
                ),
                (
                    Vec2::new(-9.0, 16.0),
                    Vec2::new(-25.0, 0.0),
                    Vec2::new(-9.0, -16.0),
                    0.6,
                ),
                (
                    Vec2::new(-9.0, -16.0),
                    Vec2::new(0.0, -25.0),
                    Vec2::new(9.0, -16.0),
                    0.8,
                ),
            ]
        };
        Loop2 {
            segs: pieces
                .into_iter()
                .map(|(a, apex, b, w)| Seg2::Conic { a, apex, b, w })
                .collect(),
        }
    }

    fn transform_ellipse_pieces(
        path: &Loop2,
        center: Vec2,
        scale: f64,
        rotated: bool,
        reflected: bool,
    ) -> Loop2 {
        let transform = |p: Vec2| {
            let p = if rotated { Vec2::new(-p.y, p.x) } else { p };
            let p = if reflected { Vec2::new(p.x, -p.y) } else { p };
            center + p * scale
        };
        Loop2 {
            segs: path
                .segs
                .iter()
                .map(|seg| match *seg {
                    Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                        a: transform(a),
                        apex: transform(apex),
                        b: transform(b),
                        w,
                    },
                    _ => panic!("analytic fixture contains only conics"),
                })
                .collect(),
        }
    }

    #[test]
    fn profile_ellipse_recognizes_unequal_integer_partitions_through_the_real_candidate() {
        let far = det::powi(2.0_f64, 52);
        for three in [false, true] {
            let original = ellipse_unequal_pieces(three);
            for (center, scale) in [
                (Vec2::ZERO, 1.0),
                (Vec2::new(7.0, -5.0), 2.0),
                (Vec2::new(far, far), 1.0),
            ] {
                for rotated in [false, true] {
                    for reflected in [false, true] {
                        let transformed =
                            transform_ellipse_pieces(&original, center, scale, rotated, reflected);
                        let major = if rotated {
                            Vec2::new(20.0 * scale, 0.0)
                        } else {
                            Vec2::new(0.0, 20.0 * scale)
                        };
                        for mut path in [transformed.clone(), transformed.reversed()] {
                            for _ in 0..path.segs.len() {
                                assert_eq!(
                                    path.as_ellipse(),
                                    Some((center, major, 0.75)),
                                    "three={three}, {path:?}"
                                );
                                path.segs.rotate_left(1);
                            }
                        }
                    }
                }
            }
            // T(x,y)=(3x-4y,4x+3y) preserves integer controls. Its support is
            // [[8425,-2100],[-2100,7200]], with eigenvalues 10000 and 5625.
            // This exercises both the non-diagonal candidate and the support cross term.
            let transform = |p: Vec2| Vec2::new(3.0 * p.x - 4.0 * p.y, 4.0 * p.x + 3.0 * p.y);
            let inclined = Loop2 {
                segs: original
                    .segs
                    .iter()
                    .map(|seg| match *seg {
                        Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                            a: transform(a),
                            apex: transform(apex),
                            b: transform(b),
                            w,
                        },
                        _ => panic!("analytic fixture contains only conics"),
                    })
                    .collect(),
            };
            assert!(inclined.is_closed(0.0));
            for mut path in [inclined.clone(), inclined.reversed()] {
                for _ in 0..path.segs.len() {
                    assert_eq!(
                        path.as_ellipse(),
                        Some((Vec2::ZERO, Vec2::new(80.0, -60.0), 0.75)),
                        "three={three}, {path:?}"
                    );
                    path.segs.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn profile_ellipse_rejects_distinct_supports_even_with_shared_endpoints() {
        for three in [false, true] {
            let path = ellipse_unequal_pieces(three);
            let mut different_apex = path.clone();
            if let Seg2::Conic { apex, .. } = &mut different_apex.segs[0] {
                apex.x += 1e-8;
            }
            let mut different_weight = path.clone();
            if let Seg2::Conic { w, .. } = &mut different_weight.segs[0] {
                *w += 1e-8;
            }
            let mut different_vertex = path.clone();
            if let Seg2::Conic { b, .. } = &mut different_vertex.segs[0] {
                b.x += 1e-8;
            }
            if let Seg2::Conic { a, .. } = &mut different_vertex.segs[1] {
                a.x += 1e-8;
            }
            let mut different_half = path.clone();
            if let Seg2::Conic { apex, .. } = &mut different_half.segs[1] {
                apex.y += 0.25;
            }
            for changed in [
                different_apex,
                different_weight,
                different_vertex,
                different_half,
            ] {
                assert!(changed.is_closed(0.0));
                for mut ordered in [changed.clone(), changed.reversed()] {
                    for _ in 0..ordered.segs.len() {
                        assert_eq!(ordered.as_ellipse(), None, "{ordered:?}");
                        ordered.segs.rotate_left(1);
                    }
                }
            }
        }
    }

    #[test]
    fn profile_ellipse_rejects_gaps_retracing_and_repeated_unequal_turns() {
        let ellipse = ellipse_unequal_pieces(false);
        let q = ellipse.segs[0];
        let mut one_step_gap = ellipse.clone();
        if let Seg2::Conic { a, .. } = &mut one_step_gap.segs[1] {
            a.x = next_up(a.x);
        }
        let mut reordered = ellipse.clone();
        reordered.segs.swap(1, 2);
        for path in [
            one_step_gap,
            reordered,
            Loop2 {
                segs: vec![q, q.reversed(), q, q.reversed()],
            },
            Loop2 { segs: vec![q; 4] },
            Loop2 {
                segs: ellipse.segs.repeat(2),
            },
            Loop2 {
                segs: ellipse.segs[..3].to_vec(),
            },
            Loop2 {
                segs: vec![
                    q,
                    Seg2::Line {
                        a: Vec2::new(1.0, 0.0),
                        b: Vec2::ZERO,
                    },
                ],
            },
        ] {
            assert_eq!(path.as_ellipse(), None, "{path:?}");
            assert_eq!(path.reversed().as_ellipse(), None, "{path:?}");
        }
    }

    #[test]
    fn profile_ellipse_uses_local_cells_at_large_world_coordinates() {
        let c = det::powi(2.0_f64, 52);
        let original = transform_ellipse_pieces(
            &ellipse_unequal_pieces(false),
            Vec2::new(c, c),
            1.0,
            false,
            false,
        );
        assert!(
            original.as_ellipse().is_some(),
            "large coordinates alone are not a refusal"
        );
        let mut changed = original.clone();
        if let Seg2::Conic { b, .. } = &mut changed.segs[1] {
            b.x += 0.5;
        }
        if let Seg2::Conic { a, .. } = &mut changed.segs[2] {
            a.x += 0.5;
        }
        assert!(changed.is_closed(0.0));
        assert_eq!(
            changed.as_ellipse(),
            None,
            "a resolved local displacement cannot fit a world-coordinate allowance"
        );
        // The canonical left chord still has length32. Changing its apex from -25 to -24
        // proposes a center with a fractional offset that cannot survive addition to c.
        let mut center_loss = original.clone();
        if let Seg2::Conic { apex, .. } = &mut center_loss.segs[2] {
            apex.x += 1.0;
        }
        assert_eq!(
            center_loss.as_ellipse(),
            None,
            "final-center loss must fit the local cell"
        );
        let mut outlier = original;
        if let Seg2::Conic { apex, .. } = &mut outlier.segs[0] {
            apex.x = 1e100;
        }
        assert_eq!(
            outlier.as_ellipse(),
            None,
            "an apex cannot enlarge the vertex budget"
        );
    }

    #[test]
    fn profile_ellipse_declines_hostile_general_partitions() {
        let original = ellipse_unequal_pieces(false);
        for weight in [
            0.0,
            -1.0,
            1e-9,
            1.0 - 1e-6,
            1.0,
            1.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let mut path = original.clone();
            if let Seg2::Conic { w, .. } = &mut path.segs[0] {
                *w = weight;
            }
            assert_eq!(path.as_ellipse(), None, "w={weight}");
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for control in 0..3 {
                for coordinate in 0..2 {
                    let mut path = original.clone();
                    if let Seg2::Conic { a, apex, b, .. } = &mut path.segs[0] {
                        let point = match control {
                            0 => a,
                            1 => apex,
                            _ => b,
                        };
                        if coordinate == 0 {
                            point.x = value;
                        } else {
                            point.y = value;
                        }
                    }
                    assert_eq!(path.as_ellipse(), None);
                }
            }
        }
        for scale in [0.0, 1e-200, 1e200] {
            assert_eq!(
                transform_ellipse_pieces(&original, Vec2::ZERO, scale, false, false).as_ellipse(),
                None
            );
        }
        let mut collinear = original.clone();
        for seg in &mut collinear.segs {
            if let Seg2::Conic { a, apex, b, .. } = seg {
                a.y = 0.0;
                apex.y = 0.0;
                b.y = 0.0;
            }
        }
        assert_eq!(collinear.as_ellipse(), None);
        // Keep exact joins and nonzero chords. The left chord of length 32 supplies
        // the known support; the first piece has antipodal endpoints on that support.
        let antipodal = Loop2 {
            segs: vec![
                Seg2::Conic {
                    a: Vec2::new(15.0, 0.0),
                    apex: Vec2::new(0.0, 20.0),
                    b: Vec2::new(-15.0, 0.0),
                    w: 0.6,
                },
                Seg2::Conic {
                    a: Vec2::new(-15.0, 0.0),
                    apex: Vec2::new(-15.0, -10.0),
                    b: Vec2::new(-9.0, -16.0),
                    w: 0.8944271909999159,
                },
                Seg2::Conic {
                    a: Vec2::new(-9.0, -16.0),
                    apex: Vec2::new(-25.0, 0.0),
                    b: Vec2::new(-9.0, 16.0),
                    w: 0.6,
                },
                Seg2::Conic {
                    a: Vec2::new(-9.0, 16.0),
                    apex: Vec2::new(15.0, 40.0),
                    b: Vec2::new(15.0, 0.0),
                    w: 0.4472135954999579,
                },
            ],
        };
        assert!(antipodal.is_closed(0.0));
        assert!(antipodal
            .segs
            .iter()
            .all(|seg| matches!(*seg, Seg2::Conic { a, b, .. } if a != b)));
        assert_eq!(antipodal.as_ellipse(), None);
    }

    #[test]
    fn profile_ellipse_arithmetic_retains_exact_dyadic_residuals() {
        use crate::prism::recognition::EllipseScalar as Number;
        let number = |x| Number::exact(x).expect("finite dyadic fixture");
        let large = det::powi(2.0_f64, 53);
        let sum = number(large).plus(number(1.0)).expect("finite sum");
        assert_eq!((sum.hi, sum.lo, sum.radius), (large, 1.0, 0.0));
        let cancellation = sum.minus(number(large)).expect("exact cancellation");
        assert_eq!(
            (cancellation.hi, cancellation.lo, cancellation.radius),
            (1.0, 0.0, 0.0)
        );
        let e = det::powi(2.0_f64, -27);
        let product = number(1.0 + e)
            .times(number(1.0 - e))
            .expect("finite product");
        // (1+2^-27)(1-2^-27) = 1-2^-54; the low term cannot be discarded.
        assert_eq!((product.hi, product.lo), (1.0, -e * e));
        assert!(product.radius < det::powi(2.0_f64, -100));
        let third = det::powi(2.0_f64, -108);
        let three_terms = number(1.0)
            .plus(number(det::powi(2.0_f64, -54)))
            .expect("pair")
            .plus(number(third))
            .expect("three terms");
        assert!(
            three_terms.radius >= third,
            "a discarded third component remains in the radius"
        );
    }

    #[test]
    fn profile_ellipse_arithmetic_certifies_quotients_and_roots() {
        use crate::prism::recognition::EllipseScalar as Number;
        let number = |x| Number::exact(x).expect("finite fixture");
        let dyadic = number(1.0)
            .plus(number(det::powi(2.0_f64, -53)))
            .expect("exact two-term numerator");
        let quotient = dyadic.divided_by(number(2.0)).expect("dyadic quotient");
        assert_eq!((quotient.hi, quotient.lo), (0.5, det::powi(2.0_f64, -54)));
        assert!(quotient.radius < det::powi(2.0_f64, -100));
        let third = number(1.0).divided_by(number(3.0)).expect("one third");
        let correction = third.minus(number(1.0 / 3.0)).expect("retain correction");
        // The exact correction is 1/(3*2^54), strictly between these independent dyadics.
        assert_eq!(
            correction
                .minus(number(det::powi(2.0_f64, -56)))
                .expect("lower comparison")
                .sign(),
            Some(1)
        );
        assert_eq!(
            number(det::powi(2.0_f64, -55))
                .minus(correction)
                .expect("upper comparison")
                .sign(),
            Some(1)
        );
        assert!(third.radius < det::powi(2.0_f64, -100));
        let e = det::powi(2.0_f64, -27);
        let square = number(1.0 + 2.0 * e)
            .plus(number(e * e))
            .expect("(1+e)^2 exactly");
        let root = square.square_root().expect("positive exact-dyadic square");
        assert!(root
            .minus(number(1.0 + e))
            .expect("compare analytic root")
            .fits(det::powi(2.0_f64, -100)));
    }

    #[test]
    fn profile_ellipse_arithmetic_refuses_uncertainty_and_preserves_subnormal_bounds() {
        use crate::prism::recognition::EllipseScalar as Number;
        let number = |x| Number::exact(x).expect("finite fixture");
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(Number::exact(invalid).is_none());
        }
        assert!(number(f64::MAX).plus(number(f64::MAX)).is_none());
        assert!(number(f64::MAX).times(number(2.0)).is_none());
        assert!(number(1.0).divided_by(number(0.0)).is_none());
        assert!(number(-1.0).square_root().is_none());
        assert!(number(0.0).square_root().is_none());
        let minimum = f64::from_bits(1);
        let underflow = number(minimum)
            .times(number(0.5))
            .expect("half a minimum subnormal is enclosed");
        assert_eq!((underflow.hi, underflow.lo), (0.0, 0.0));
        assert!(underflow.radius >= minimum);
        assert!(!underflow.fits(0.0));
        assert_eq!(underflow.sign(), None);
        let radius = det::powi(2.0_f64, -53);
        assert!(number(radius).fits(radius));
        assert!(!number(next_up(radius)).fits(radius));
        let uncertain = Number {
            hi: 0.0,
            lo: 0.0,
            radius: 2.0 * radius,
        };
        assert!(
            !uncertain.fits(radius),
            "intersection with the cell does not prove inclusion"
        );
        assert!(number(1.0).divided_by(uncertain).is_none());
    }

    #[test]
    fn profile_ellipse_weight_cells_are_asymmetric_and_local_extent_does_not_round_up() {
        use crate::prism::recognition::{ellipse_local_resolution, EllipseScalar as Number};
        let number = |x| Number::exact(x).expect("finite fixture");
        let center = number(0.5);
        let lower_midpoint = center
            .minus(number(det::powi(2.0_f64, -55)))
            .expect("lower midpoint");
        let upper_midpoint = center
            .plus(number(det::powi(2.0_f64, -54)))
            .expect("upper midpoint");
        assert_eq!(lower_midpoint.rounds_to(0.5), Some(false));
        assert_eq!(upper_midpoint.rounds_to(0.5), Some(false));
        assert_eq!(
            center
                .minus(number(det::powi(2.0_f64, -56)))
                .expect("inside lower cell")
                .rounds_to(0.5),
            Some(true)
        );
        assert_eq!(
            center
                .plus(number(det::powi(2.0_f64, -55)))
                .expect("inside upper cell")
                .rounds_to(0.5),
            Some(true)
        );
        assert_eq!(
            center
                .minus(number(3.0 * det::powi(2.0_f64, -56)))
                .expect("outside lower cell")
                .rounds_to(0.5),
            Some(false)
        );
        let local = det::powi(2.0_f64, -52);
        let c = det::powi(2.0_f64, 52);
        assert_eq!(ellipse_local_resolution(-4.0, 4.0), Some(local));
        assert_eq!(ellipse_local_resolution(c - 4.0, c + 4.0), Some(local));
        assert_eq!(
            ellipse_local_resolution(-4.0, next_down(4.0_f64)),
            Some(local),
            "rounded extent must not select a larger binade"
        );
        assert!(ellipse_local_resolution(0.0, f64::from_bits(1)).is_none());
        assert!(ellipse_local_resolution(-f64::MAX, f64::MAX).is_none());
        assert!(ellipse_local_resolution(1.0, 1.0).is_none());
    }
}

mod arc_conversion_regressions {
    use super::super::arc_conversion::*;
    use super::super::profile::Seg2;
    use super::super::recognition::RecognitionVector;
    use crate::math::det;
    use crate::math::Vec2;

    #[test]
    fn admitted_tiny_arc_preserves_the_source_but_refuses_collapsed_wire_angles() {
        let s = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 8.0,
            start: 0.0,
            sweep: 1e-16,
        };
        assert!(admit_piece(&s, 0, 3).is_ok());
        // An explicit coarse scalar encoding makes this a geometry refusal test,
        // independent of any file format's decimal spelling.
        let encoding = ScalarEncoding {
            length: |v| Some(if v.abs() < 1e-12 { 0.0 } else { v }),
            dimensionless: |v| Some(if v.abs() < 1e-12 { 0.0 } else { v }),
            min_ellipse_ratio: 1e-12,
            turn_snap_radians: 1e-12,
        };
        let err = exact_piece(&s, 0, 3, encoding).unwrap_err();
        assert_eq!(err.piece, Some((0, 3)));
        assert_eq!(
            err.reason,
            "arc endpoints collapse in the angular representation"
        );
    }

    #[test]
    fn arc_degree_conversion_refuses_large_phase_error_for_both_orientations() {
        for start in [det::powi(2.0_f64, 50), -det::powi(2.0_f64, 50)] {
            for sweep in [1.0, -1.0] {
                let arc = Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: 8.0,
                    start,
                    sweep,
                };
                assert!(admit_piece(&arc, 2, 5).is_ok());
                let error = exact_piece(&arc, 2, 5, scalar_encoding(Some)).unwrap_err();
                assert_eq!(error.piece, Some((2, 5)));
                assert_eq!(
                    error.reason,
                    "arc degree endpoints exceed the angular rounding budget"
                );
            }
        }
    }

    #[test]
    fn arc_degree_certificate_includes_the_source_addition_residual() {
        // The rounded end is within B of its emitted angle, but the exact
        // start+sweep is about 2.6944e-13 degrees away, beyond B. Certifying
        // the rounded end and only the span within 2B would accept this arc.
        let arc = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 8.0,
            start: -125.5,
            sweep: -5.09,
        };
        let error = exact_piece(&arc, 0, 1, scalar_encoding(Some)).unwrap_err();
        assert_eq!(
            error.reason,
            "arc degree endpoints exceed the angular rounding budget"
        );
    }

    #[test]
    fn certified_arc_degrees_keep_quadrants_wraparound_and_small_arcs() {
        use std::f64::consts::{FRAC_PI_2, PI};
        for (start, sweep, expected) in [
            (0.0, FRAC_PI_2, (0.0, 90.0)),
            (PI, -FRAC_PI_2, (90.0, 180.0)),
            (-FRAC_PI_2, FRAC_PI_2, (270.0, 0.0)),
        ] {
            let arc = Seg2::Arc {
                center: Vec2::ZERO,
                radius: 8.0,
                start,
                sweep,
            };
            let shape = exact_piece(&arc, 0, 1, scalar_encoding(Some)).unwrap();
            assert!(matches!(shape, PathShape::Arc { a0, a1, .. } if (a0, a1) == expected));
        }
        for start in [0.0, -1e-13, 1e-13, det::atan2(1.0_f64, 2.0)] {
            let arc = Seg2::Arc {
                center: Vec2::ZERO,
                radius: 8.0,
                start,
                sweep: 1.0,
            };
            assert!(exact_piece(&arc, 0, 1, scalar_encoding(Some)).is_ok());
        }
        for sweep in [1e-13, 1e-16] {
            let arc = Seg2::Arc {
                center: Vec2::ZERO,
                radius: 8.0,
                start: 0.0,
                sweep,
            };
            assert!(
                matches!(exact_piece(&arc, 0, 1, scalar_encoding(Some)).unwrap(),
                PathShape::Arc { a0: 0.0, a1, .. } if a1 > 0.0)
            );
        }
    }

    fn scalar_encoding(round_trip: fn(f64) -> Option<f64>) -> ScalarEncoding {
        ScalarEncoding {
            length: round_trip,
            dimensionless: round_trip,
            min_ellipse_ratio: 1e-12,
            turn_snap_radians: 1e-12,
        }
    }

    #[test]
    fn refused_line_endpoint_never_certifies_a_path_or_a_degenerate_line() {
        let encoding = scalar_encoding(|v| (v <= 10.0).then_some(v));
        for (a, b) in [
            (Vec2::ZERO, Vec2::new(11.0, 0.0)),
            (Vec2::new(11.0, 0.0), Vec2::ZERO),
            (Vec2::new(11.0, 0.0), Vec2::new(11.0, 0.0)),
        ] {
            let segs = [
                Seg2::Line {
                    a: Vec2::ZERO,
                    b: Vec2::new(1.0, 0.0),
                },
                Seg2::Line { a, b },
            ];
            let error =
                path_shapes(PlanarPath::Open(&segs), PathStyle::Exact, encoding).unwrap_err();
            assert_eq!(error.piece, Some((1, 2)));
            assert_eq!(error.reason, "line endpoint cannot be encoded");
        }
    }

    #[test]
    fn polylines_and_centres_are_admitted_only_as_the_encoding_writes_them() {
        // A caller whose lengths stop at 10, on a 1e-3 grid, with three decimals elsewhere.
        fn grid(v: f64) -> Option<f64> {
            (v.abs() <= 10.0).then_some((v * 1e3).round() / 1e3)
        }
        let encoding = ScalarEncoding {
            length: grid,
            dimensionless: |v| Some((v * 1e3).round() / 1e3),
            min_ellipse_ratio: 1e-12,
            turn_snap_radians: 1e-12,
        };
        let far = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(11.0, 0.0),
        };
        let error =
            path_shapes(PlanarPath::Open(&[far]), PathStyle::Polyline, encoding).unwrap_err();
        assert_eq!(error.reason, "line endpoint cannot be encoded");
        let off_grid = Seg2::Arc {
            center: Vec2::new(11.0, 0.0),
            radius: 2.0,
            start: 0.0,
            sweep: 0.5,
        };
        for style in [PathStyle::Exact, PathStyle::Polyline] {
            let error = path_shapes(PlanarPath::Open(&[off_grid]), style, encoding).unwrap_err();
            assert_eq!(error.reason, "arc centre cannot be encoded");
        }
        // A bulge of 0.00025 is written as 0, and two ends 0.0002 apart as one point: neither arc
        // is packed into a polyline, and each is written exactly instead.
        let flat = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 1.0,
            start: 0.0,
            sweep: 0.001,
        };
        let short = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 0.0002,
            start: 0.0,
            sweep: 1.0,
        };
        let packed = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 1.0,
            start: 0.0,
            sweep: 1.0,
        };
        assert!(matches!(
            path_shapes(PlanarPath::Open(&[flat]), PathStyle::Polyline, encoding).unwrap()[..],
            [PathShape::Arc { .. }]
        ));
        assert!(matches!(
            path_shapes(PlanarPath::Open(&[packed]), PathStyle::Polyline, encoding).unwrap()[..],
            [PathShape::BulgedPolyline { .. }]
        ));
        assert!(
            path_shapes(PlanarPath::Open(&[short]), PathStyle::Polyline, encoding)
                .map_or(true, |shapes| matches!(shapes[..], [PathShape::Arc { .. }]))
        );
    }

    #[test]
    fn polyline_piece_inside_one_writer_cell_joins_the_run_instead_of_refusing_the_path() {
        use super::super::profile::Loop2;
        // a drawing's hidden-line pass can leave a piece of an edge whose
        // projection is far below the writer's grid (a circle seen edge on, cut beside its fold).
        // A caller whose lengths are written on a 1e-3 grid, with three decimals elsewhere.
        let encoding = scalar_encoding(|v| Some((v * 1e3).round() / 1e3));
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let (a, b, c) = (Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0002, 1.0));
        // `b` and `b2` are distinct in storage but both written as (1, 0).
        let b2 = Vec2::new(1.0002, 0.0);
        let sliver = line(b, b2);
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };
        // Written, the sliver is the point where its neighbours meet. Each polyline vertex is the
        // stored start of the edge leaving it, so the joint is the next edge's start, `b2`.
        let through = [line(a, b), sliver, line(b2, c)];
        assert_eq!(
            path_shapes(PlanarPath::Open(&through), PathStyle::Polyline, encoding),
            Ok(vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(b2), vertex(c)],
                closed: false,
            }])
        );
        // A free-form piece whose controls are all written as one point is the same point.
        let curl = Seg2::Cubic {
            p0: b,
            p1: Vec2::new(1.0001, 0.0001),
            p2: Vec2::new(1.0002, 0.0001),
            p3: b2,
        };
        assert_eq!(
            path_shapes(
                PlanarPath::Open(&[line(a, b), curl, line(b2, c)]),
                PathStyle::Polyline,
                encoding
            ),
            Ok(vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(b2), vertex(c)],
                closed: false,
            }])
        );
        // A closed loop that starts with the sliver still closes: its last edge ends at the
        // written point the sliver is, where the first written edge starts.
        let lp = Loop2 {
            segs: vec![sliver, line(b2, c), line(c, a), line(a, b)],
        };
        assert_eq!(
            path_shapes(PlanarPath::Closed(&lp), PathStyle::Polyline, encoding),
            Ok(vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(b2), vertex(c), vertex(a)],
                closed: true,
            }])
        );
        // A path that is only the sliver draws nothing the file can hold: no entity, no refusal.
        assert_eq!(
            path_shapes(PlanarPath::Open(&[sliver]), PathStyle::Polyline, encoding),
            Ok(vec![])
        );
        // An authored zero-length line is not a sliver: it stays a two-vertex polyline.
        assert_eq!(
            path_shapes(
                PlanarPath::Open(&[line(b, b)]),
                PathStyle::Polyline,
                encoding
            ),
            Ok(vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(b), vertex(b)],
                closed: false,
            }])
        );
        // Exact output keeps each piece as its own entity, so it still refuses the sliver.
        let error =
            path_shapes(PlanarPath::Open(&through), PathStyle::Exact, encoding).unwrap_err();
        assert_eq!(error.piece, Some((1, 3)));
        assert_eq!(error.reason, "line endpoints collapse at writer precision");
    }

    #[test]
    fn zero_length_line_beside_sub_cell_sliver_never_emits_collapsing_distinct_vertices() {
        use super::super::profile::Loop2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let snap = |p: Vec2| Vec2::new(grid(p.x).unwrap(), grid(p.y).unwrap());
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let (a, b, c) = (Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0002, 1.0));
        let b2 = Vec2::new(1.0002, 0.0);
        let sliver = line(b, b2);

        let check_no_encoded_collapse = |shapes: &[PathShape<Vec2>]| {
            for shape in shapes {
                if let &PathShape::BulgedPolyline {
                    ref vertices,
                    closed,
                } = shape
                {
                    for pair in vertices.windows(2) {
                        assert!(
                            pair[0].at == pair[1].at || snap(pair[0].at) != snap(pair[1].at),
                            "distinct stored vertices collapse under encoding: {vertices:?}"
                        );
                    }
                    if closed && vertices.len() >= 2 {
                        let (first, last) =
                            (vertices.first().unwrap().at, vertices.last().unwrap().at);
                        assert_ne!(
                            first, last,
                            "closed polyline duplicates endpoint: {vertices:?}"
                        );
                        assert_ne!(
                            snap(first),
                            snap(last),
                            "closed polyline endpoints collapse under encoding: {vertices:?}"
                        );
                    }
                }
            }
        };

        for open_path in [
            vec![line(b, b), sliver, line(b2, c)],
            vec![line(a, b), line(b, b), line(b, b), sliver, line(b2, c)],
        ] {
            let shapes =
                path_shapes(PlanarPath::Open(&open_path), PathStyle::Polyline, encoding).unwrap();
            check_no_encoded_collapse(&shapes);
        }

        let end_only = path_shapes(
            PlanarPath::Open(&[line(b, b), sliver]),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&end_only);
        assert!(matches!(
            end_only.as_slice(),
            [PathShape::BulgedPolyline { vertices, closed: false }] if vertices.len() == 2
        ));

        let closed_start = Loop2 {
            segs: vec![line(b, b), sliver, line(b2, c), line(c, a), line(a, b)],
        };
        let closed_middle = Loop2 {
            segs: vec![line(a, b), line(b, b), sliver, line(b2, c), line(c, a)],
        };
        let closed_end = Loop2 {
            segs: vec![line(b2, c), line(c, a), line(a, b), line(b, b), sliver],
        };
        for (i, lp) in [&closed_start, &closed_middle, &closed_end]
            .into_iter()
            .enumerate()
        {
            let shapes =
                path_shapes(PlanarPath::Closed(lp), PathStyle::Polyline, encoding).unwrap();
            check_no_encoded_collapse(&shapes);
            if i == 0 {
                // `line(b, b)` is an authored zero-length piece (preserved), the sliver merges,
                // and the three remaining edges close back through `lead`: 4 vertices, closed.
                assert!(matches!(
                    shapes.as_slice(),
                    [PathShape::BulgedPolyline { vertices, closed: true }] if vertices.len() == 4
                ));
            }
        }
    }

    fn check_no_encoded_collapse(shapes: &[PathShape<Vec2>], grid: fn(f64) -> Option<f64>) {
        let snap = |p: Vec2| Vec2::new(grid(p.x).unwrap(), grid(p.y).unwrap());
        for shape in shapes {
            if let PathShape::BulgedPolyline { vertices, closed } = shape {
                for pair in vertices.windows(2) {
                    assert!(
                        pair[0].at == pair[1].at || snap(pair[0].at) != snap(pair[1].at),
                        "distinct stored vertices collapse under encoding: {vertices:?}"
                    );
                }
                if *closed && vertices.len() >= 2 {
                    let (first, last) = (vertices.first().unwrap().at, vertices.last().unwrap().at);
                    assert_ne!(
                        first, last,
                        "closed polyline duplicates endpoint: {vertices:?}"
                    );
                    assert_ne!(
                        snap(first),
                        snap(last),
                        "closed polyline endpoints collapse under encoding: {vertices:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn interleaved_zero_length_lines_and_slivers_preserve_vertices_and_loop_closure() {
        use super::super::profile::Loop2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };

        let p0 = Vec2::new(1.0, 0.0);
        let p1 = Vec2::new(1.0001, 0.0);
        let p2 = Vec2::new(1.0002, 0.0);
        let p3 = Vec2::new(1.0003, 0.0);
        let q = Vec2::new(1.0, 2.0);
        let r = Vec2::new(3.0, 2.0);

        let open_interleaved = [
            line(p0, p0),
            line(p0, p1),
            line(p1, p1),
            line(p1, p2),
            line(p2, p2),
            line(p2, p3),
            line(p3, q),
        ];
        let shapes = path_shapes(
            PlanarPath::Open(&open_interleaved),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p3), vertex(p3), vertex(p3), vertex(p3), vertex(q)],
                closed: false,
            }]
        );

        let open_end_only = [line(p0, p0), line(p0, p1), line(p1, p1), line(p1, p2)];
        let end_shapes = path_shapes(
            PlanarPath::Open(&open_end_only),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&end_shapes, grid);
        assert_eq!(
            end_shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p2), vertex(p2), vertex(p2)],
                closed: false,
            }]
        );

        // Closed loop starting with interleaved zero-length lines and slivers (exercises `lead`).
        let closed_start = Loop2 {
            segs: vec![
                line(p0, p0),
                line(p0, p1),
                line(p1, p1),
                line(p1, p2),
                line(p2, q),
                line(q, r),
                line(r, p0),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_start),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p2), vertex(p2), vertex(p2), vertex(q), vertex(r)],
                closed: true,
            }]
        );

        // Closed loop starting with a sliver before interleaved zero-length + sliver pairs.
        let closed_lead_sliver_first = Loop2 {
            segs: vec![
                line(p0, p1),
                line(p1, p1),
                line(p1, p2),
                line(p2, p2),
                line(p2, p3),
                line(p3, q),
                line(q, r),
                line(r, p0),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_lead_sliver_first),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p3), vertex(p3), vertex(p3), vertex(q), vertex(r)],
                closed: true,
            }]
        );

        // Closed loop with interleaved zero-length lines and slivers in the middle.
        let closed_middle = Loop2 {
            segs: vec![
                line(r, p0),
                line(p0, p0),
                line(p0, p1),
                line(p1, p1),
                line(p1, p2),
                line(p2, q),
                line(q, r),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_middle),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(r), vertex(p2), vertex(p2), vertex(p2), vertex(q)],
                closed: true,
            }]
        );

        // Closed loop ending with interleaved zero-length lines and slivers: first and last
        // vertices encode to the same point, so the polyline stays open.
        let closed_end = Loop2 {
            segs: vec![
                line(p2, q),
                line(q, r),
                line(r, p0),
                line(p0, p0),
                line(p0, p1),
                line(p1, p1),
                line(p1, p2),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_end),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![
                    vertex(p2),
                    vertex(q),
                    vertex(r),
                    vertex(p2),
                    vertex(p2),
                    vertex(p2),
                ],
                closed: false,
            }]
        );
    }

    #[test]
    fn nonzero_edge_or_arc_before_zero_length_sliver_suffix_is_never_shifted() {
        use std::f64::consts::FRAC_PI_2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };

        let a = Vec2::ZERO;
        let p0 = Vec2::new(1.0, 0.0);
        let p1 = Vec2::new(1.0001, 0.0);
        let p2 = Vec2::new(1.0002, 0.0);
        let q = Vec2::new(1.0, 2.0);

        let after_line = [
            line(a, p0),
            line(p0, p0),
            line(p0, p0),
            line(p0, p1),
            line(p1, p2),
            line(p2, q),
        ];
        let shapes =
            path_shapes(PlanarPath::Open(&after_line), PathStyle::Polyline, encoding).unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2), vertex(p2), vertex(q)],
                closed: false,
            }]
        );

        let after_line_trailing = [
            line(a, p0),
            line(p0, p0),
            line(p0, p1),
            line(p1, p1),
            line(p1, p2),
        ];
        let shapes = path_shapes(
            PlanarPath::Open(&after_line_trailing),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2), vertex(p2)],
                closed: false,
            }]
        );

        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 2.0,
            start: 0.0,
            sweep: FRAC_PI_2,
        };
        let arc_start = arc.start();
        let arc_end = arc.end();
        let arc_p1 = Vec2::new(arc_end.x + 1e-4, arc_end.y);
        let arc_p2 = Vec2::new(arc_end.x + 2e-4, arc_end.y);
        let expected_bulge = det::tan(FRAC_PI_2 * 0.25);

        let after_arc = [
            arc,
            line(arc_end, arc_end),
            line(arc_end, arc_end),
            line(arc_end, arc_p1),
            line(arc_p1, arc_p2),
            line(arc_p2, q),
        ];
        let shapes =
            path_shapes(PlanarPath::Open(&after_arc), PathStyle::Polyline, encoding).unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![
                    Vertex {
                        at: arc_start,
                        bulge: expected_bulge,
                    },
                    vertex(arc_p2),
                    vertex(arc_p2),
                    vertex(arc_p2),
                    vertex(q),
                ],
                closed: false,
            }]
        );

        let after_arc_trailing = [
            arc,
            line(arc_end, arc_end),
            line(arc_end, arc_p1),
            line(arc_p1, arc_p2),
        ];
        let shapes = path_shapes(
            PlanarPath::Open(&after_arc_trailing),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![
                    Vertex {
                        at: arc_start,
                        bulge: expected_bulge,
                    },
                    vertex(arc_p2),
                    vertex(arc_p2),
                ],
                closed: false,
            }]
        );
    }

    #[test]
    fn disjoint_run_or_exact_entity_after_zero_length_sliver_suffix_flushes_shifted_vertices() {
        use super::super::profile::Loop2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };

        let a = Vec2::ZERO;
        let p0 = Vec2::new(1.0, 0.0);
        let p1 = Vec2::new(1.0001, 0.0);
        let p2 = Vec2::new(1.0002, 0.0);
        let d = Vec2::new(5.0, 0.0);
        let e = Vec2::new(6.0, 0.0);

        let disjoint_line = [
            line(a, p0),
            line(p0, p0),
            line(p0, p0),
            line(p0, p1),
            line(p1, p2),
            line(d, e),
        ];
        let shapes = path_shapes(
            PlanarPath::Open(&disjoint_line),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![
                PathShape::BulgedPolyline {
                    vertices: vec![vertex(a), vertex(p2), vertex(p2), vertex(p2)],
                    closed: false,
                },
                PathShape::BulgedPolyline {
                    vertices: vec![vertex(d), vertex(e)],
                    closed: false,
                },
            ]
        );

        let cubic = Seg2::Cubic {
            p0: p2,
            p1: Vec2::new(2.0, 1.0),
            p2: Vec2::new(3.0, 1.0),
            p3: d,
        };
        let with_exact = [line(a, p0), line(p0, p0), line(p0, p1), line(p1, p2), cubic];
        let shapes =
            path_shapes(PlanarPath::Open(&with_exact), PathStyle::Polyline, encoding).unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(shapes.len(), 2);
        assert_eq!(
            shapes[0],
            PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2)],
                closed: false,
            }
        );
        assert!(matches!(shapes[1], PathShape::Spline { .. }));

        // Closed loop interrupted by an exact entity immediately after a zero-length + sliver suffix.
        let closed_interrupted = Loop2 {
            segs: vec![
                line(a, p0),
                line(p0, p0),
                line(p0, p1),
                line(p1, p2),
                cubic,
                line(d, a),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_interrupted),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(shapes.len(), 3);
        assert_eq!(
            shapes[0],
            PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2)],
                closed: false,
            }
        );
        assert!(matches!(shapes[1], PathShape::Spline { .. }));
        assert_eq!(
            shapes[2],
            PathShape::BulgedPolyline {
                vertices: vec![vertex(d), vertex(a)],
                closed: false,
            }
        );

        // Disconnected sliver after suffix neither corrupts the flushed run nor re-closes a loop.
        let disjoint_sliver = Loop2 {
            segs: vec![
                line(a, p0),
                line(p0, p0),
                line(p0, p1),
                line(p1, p2),
                line(d, Vec2::new(d.x + 1e-4, d.y)),
                line(p2, a),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&disjoint_sliver),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2), vertex(a)],
                closed: false,
            }]
        );
    }

    #[test]
    fn closed_loop_of_only_zero_length_lines_and_slivers_stays_open_at_final_endpoint() {
        use super::super::profile::Loop2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };

        let p0 = Vec2::new(1.0, 0.0);
        let p1 = Vec2::new(1.0001, 0.0);
        let p2 = Vec2::new(1.0002, 0.0);
        let p3 = Vec2::new(1.0003, 0.0);

        let zero_first = Loop2 {
            segs: vec![
                line(p0, p0),
                line(p0, p0),
                line(p0, p1),
                line(p1, p2),
                line(p2, p2),
                line(p2, p3),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&zero_first),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p3); 4],
                closed: false,
            }]
        );

        let sliver_first = Loop2 {
            segs: vec![
                line(p0, p1),
                line(p1, p1),
                line(p1, p2),
                line(p2, p2),
                line(p2, p3),
            ],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&sliver_first),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p3); 3],
                closed: false,
            }]
        );
    }

    #[test]
    fn curved_conic_sub_grid_slivers_after_zero_length_lines_shift_to_final_endpoint() {
        use super::super::profile::Loop2;
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let vertex = |at: Vec2| Vertex { at, bulge: 0.0 };

        let a = Vec2::ZERO;
        let p0 = Vec2::new(1.0, 0.0);
        let p0_apex = Vec2::new(1.0001, 0.0001);
        let p1 = Vec2::new(1.0002, 0.0);
        let p1_apex = Vec2::new(1.00025, -0.0001);
        let p2 = Vec2::new(1.0003, 0.0);
        let q = Vec2::new(1.0, 2.0);
        let r = Vec2::new(3.0, 2.0);

        // Conic with `a == b` and `apex != a` inside one writer cell.
        let conic_same_ends = Seg2::Conic {
            a: p0,
            apex: p0_apex,
            b: p0,
            w: 0.7,
        };
        let shapes = path_shapes(
            PlanarPath::Open(&[line(a, p0), line(p0, p0), conic_same_ends, line(p0, q)]),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p0), vertex(p0), vertex(q)],
                closed: false,
            }]
        );

        // Chained `Conic` slivers with `a != b` after zero-length lines.
        let conic_01 = Seg2::Conic {
            a: p0,
            apex: p0_apex,
            b: p1,
            w: 0.7,
        };
        let conic_12 = Seg2::Conic {
            a: p1,
            apex: p1_apex,
            b: p2,
            w: 0.7,
        };
        let shapes = path_shapes(
            PlanarPath::Open(&[
                line(a, p0),
                line(p0, p0),
                line(p0, p0),
                conic_01,
                conic_12,
                line(p2, q),
            ]),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(a), vertex(p2), vertex(p2), vertex(p2), vertex(q)],
                closed: false,
            }]
        );

        // Closed loop starting with zero-length line + conic sliver (`a != b`) closes via `lead`.
        let closed_conic = Loop2 {
            segs: vec![line(p0, p0), conic_01, line(p1, q), line(q, r), line(r, p0)],
        };
        let shapes = path_shapes(
            PlanarPath::Closed(&closed_conic),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        assert_eq!(
            shapes,
            vec![PathShape::BulgedPolyline {
                vertices: vec![vertex(p1), vertex(p1), vertex(q), vertex(r)],
                closed: true,
            }]
        );
    }

    #[test]
    fn signed_zero_across_zero_length_suffix_and_sliver_preserves_semantics() {
        let grid = |v: f64| Some((v * 1e3).round() / 1e3);
        let encoding = scalar_encoding(grid);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };

        let neg_a = Vec2::new(-1.0, 0.0);
        let pos_zero = Vec2::new(0.0, 0.0);
        let neg_zero = Vec2::new(-0.0, 0.0);
        let p1 = Vec2::new(1e-4, 0.0);
        let pos_b = Vec2::new(1.0, 0.0);

        // Without any sliver, untouched zero-length vertices preserve their original +/-0.0 sign bits.
        let unshifted = [
            line(neg_a, pos_zero),
            line(neg_zero, neg_zero),
            line(pos_zero, pos_zero),
            line(pos_zero, pos_b),
        ];
        let shapes =
            path_shapes(PlanarPath::Open(&unshifted), PathStyle::Polyline, encoding).unwrap();
        let [PathShape::BulgedPolyline {
            vertices,
            closed: false,
        }] = shapes.as_slice()
        else {
            panic!("expected single open polyline, got {shapes:?}");
        };
        assert_eq!(vertices.len(), 5);
        assert_eq!(vertices[0].at, neg_a);
        assert!(vertices[1].at.x == 0.0 && vertices[1].at.x.is_sign_negative());
        assert!(vertices[2].at.x == 0.0 && vertices[2].at.x.is_sign_positive());
        assert!(vertices[3].at.x == 0.0 && vertices[3].at.x.is_sign_positive());
        assert_eq!(vertices[4].at, pos_b);

        // With a sliver starting at +0.0 after a -0.0 zero-length line, the -0.0 vertex shifts to p1
        // while the earlier non-zero vertex at neg_a stays untouched.
        let shifted = [
            line(neg_a, pos_zero),
            line(neg_zero, neg_zero),
            line(pos_zero, p1),
            line(p1, pos_b),
        ];
        let shapes =
            path_shapes(PlanarPath::Open(&shifted), PathStyle::Polyline, encoding).unwrap();
        check_no_encoded_collapse(&shapes, grid);
        let [PathShape::BulgedPolyline {
            vertices,
            closed: false,
        }] = shapes.as_slice()
        else {
            panic!("expected single open polyline, got {shapes:?}");
        };
        assert_eq!(vertices.len(), 4);
        assert_eq!(vertices[0].at, neg_a);
        assert_eq!(vertices[1].at, p1);
        assert_eq!(vertices[2].at, p1);
        assert_eq!(vertices[3].at, pos_b);

        // A sliver landing on -0.0 before a real edge starting at +0.0 materializes the suffix at -0.0.
        let to_neg_zero = [line(p1, p1), line(p1, neg_zero), line(pos_zero, pos_b)];
        let shapes = path_shapes(
            PlanarPath::Open(&to_neg_zero),
            PathStyle::Polyline,
            encoding,
        )
        .unwrap();
        check_no_encoded_collapse(&shapes, grid);
        let [PathShape::BulgedPolyline {
            vertices,
            closed: false,
        }] = shapes.as_slice()
        else {
            panic!("expected single open polyline, got {shapes:?}");
        };
        assert_eq!(vertices.len(), 3);
        assert!(vertices[0].at.x == 0.0 && vertices[0].at.x.is_sign_negative());
        assert!(vertices[1].at.x == 0.0 && vertices[1].at.x.is_sign_positive());
        assert_eq!(vertices[2].at, pos_b);
    }

    #[test]
    fn zero_length_lines_and_many_slivers_export_in_linear_time() {
        use std::time::{Duration, Instant};
        let grid = |v: f64| Some((v * 1e9).round() / 1e9);
        let encoding = scalar_encoding(grid);

        let n = 80_000usize;
        let point = |i: usize| Vec2::new(1.0 + (i as f64) * 1e-15, 1.0);
        let p = point(0);
        let end = point(n);
        let q = Vec2::new(10.0, 1.0);

        // Block pattern: n zero-length lines followed by n chained sub-grid slivers + 1 real line.
        let block_elapsed = {
            let mut block = Vec::with_capacity(2 * n + 1);
            for _ in 0..n {
                block.push(Seg2::Line { a: p, b: p });
            }
            for i in 0..n {
                block.push(Seg2::Line {
                    a: point(i),
                    b: point(i + 1),
                });
            }
            block.push(Seg2::Line { a: end, b: q });

            let start = Instant::now();
            let shapes =
                path_shapes(PlanarPath::Open(&block), PathStyle::Polyline, encoding).unwrap();
            let elapsed = start.elapsed();
            assert!(matches!(
                shapes.as_slice(),
                [PathShape::BulgedPolyline { vertices, closed: false }]
                    if vertices.len() == n + 2
                        && vertices[..=n].iter().all(|v| v.at == end)
                        && vertices[n + 1].at == q
            ));
            elapsed
        };

        // Interleaved pattern: (zero-length line, sub-grid sliver) repeated n times + 1 real line.
        let interleaved_elapsed = {
            let mut interleaved = Vec::with_capacity(2 * n + 1);
            for i in 0..n {
                let pi = point(i);
                interleaved.push(Seg2::Line { a: pi, b: pi });
                interleaved.push(Seg2::Line {
                    a: pi,
                    b: point(i + 1),
                });
            }
            interleaved.push(Seg2::Line { a: end, b: q });

            let start = Instant::now();
            let shapes = path_shapes(
                PlanarPath::Open(&interleaved),
                PathStyle::Polyline,
                encoding,
            )
            .unwrap();
            let elapsed = start.elapsed();
            assert!(matches!(
                shapes.as_slice(),
                [PathShape::BulgedPolyline { vertices, closed: false }]
                    if vertices.len() == n + 2
                        && vertices[..=n].iter().all(|v| v.at == end)
                        && vertices[n + 1].at == q
            ));
            elapsed
        };

        assert!(
            block_elapsed < Duration::from_millis(3_000)
                && interleaved_elapsed < Duration::from_millis(3_000),
            "expected linear-time export (< 3000 ms), got block={block_elapsed:?}, interleaved={interleaved_elapsed:?}"
        );
    }

    #[test]
    fn refused_arc_angle_never_certifies_a_one_sided_encoding() {
        let arc = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 2.0,
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        // Angles are dimensionless: only that callback refuses them.
        for dimensionless in [
            (|v| (v != 90.0).then_some(v)) as fn(f64) -> Option<f64>,
            |v| (v != 0.0).then_some(v),
        ] {
            let encoding = ScalarEncoding {
                dimensionless,
                ..scalar_encoding(Some)
            };
            let error = exact_piece(&arc, 2, 4, encoding).unwrap_err();
            assert_eq!(error.piece, Some((2, 4)));
            assert_eq!(error.reason, "arc angle cannot be encoded");
        }
    }

    #[test]
    fn refused_ellipse_parameters_keep_the_exact_rational_controls() {
        let a = Vec2::new(2.0, 0.0);
        let apex = Vec2::new(2.0, 1.0);
        let b = Vec2::new(0.0, 1.0);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let conic = Seg2::Conic { a, apex, b, w };
        assert!(matches!(
            exact_piece(&conic, 0, 1, scalar_encoding(Some)).unwrap(),
            PathShape::Ellipse { .. }
        ));
        // The quarter ellipse's pi/2 parameter is refused; all its rational
        // controls, weights and knots are representable in this same encoding.
        let encoding = scalar_encoding(|v| (!(1.0..2.0).contains(&v) || v == 1.0).then_some(v));
        let PathShape::Spline {
            degree,
            knots,
            ctrl,
            weights,
        } = exact_piece(&conic, 0, 1, encoding).unwrap()
        else {
            panic!("unencodable ellipse parameter must keep the rational source");
        };
        assert_eq!(degree, 2);
        assert_eq!(knots, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(ctrl, [a, apex, b]);
        assert_eq!(weights, Some(vec![1.0, w, 1.0]));
        let error = exact_piece(
            &conic,
            0,
            1,
            scalar_encoding(|v| (!(1.9..2.1).contains(&v.abs())).then_some(v)),
        )
        .unwrap_err();
        assert_eq!(error.reason, "spline control cannot be encoded");
    }

    #[test]
    fn translated_conic_far_from_the_origin_is_its_exact_ellipse_in_public_arc_conversion() {
        // The quarter of the ellipse centred at (C+1, 0) with semi-axes 3 (along X) and 2, at
        // C = 2^52 where the coordinates' cells are 1 wide. Built from the apex, its axes come
        // out exactly (see profile_conic_ellipse_keeps_local_displacements_far_from_the_origin),
        // so it is written as that ELLIPSE, counter-clockwise, through the stored end points.
        let c = det::powi(2.0_f64, 52);
        let w = 0.5_f64.sqrt();
        let a = Vec2::new(c + 4.0, 0.0);
        let apex = Vec2::new(c + 4.0, 2.0);
        let b = Vec2::new(c + 1.0, 2.0);
        let center = Vec2::new(c + 1.0, 0.0);
        for swap in [false, true] {
            let flip = |p: Vec2| if swap { Vec2::new(p.y, p.x) } else { p };
            let (a, apex, b, center) = (flip(a), flip(apex), flip(b), flip(center));
            for (start, end) in [(a, b), (b, a)] {
                let segs = [
                    Seg2::Line {
                        a: Vec2::ZERO,
                        b: start,
                    },
                    Seg2::Conic {
                        a: start,
                        apex,
                        b: end,
                        w,
                    },
                ];
                let shapes = path_shapes(
                    PlanarPath::Open(&segs),
                    PathStyle::Exact,
                    scalar_encoding(Some),
                )
                .expect("a finite elliptic conic converts");
                assert_eq!(shapes.first(), Some(&PathShape::Line(Vec2::ZERO, start)));
                let Some(&PathShape::Ellipse {
                    c: at_center,
                    major,
                    ratio,
                    t0,
                    t1,
                }) = shapes.get(1)
                else {
                    panic!("not an ellipse: {shapes:?}")
                };
                assert!((at_center - center).length_hypot() < 1e-12, "{shapes:?}");
                assert!((major.length_hypot() - 3.0).abs() < 1e-12, "{shapes:?}");
                assert!((ratio - 2.0 / 3.0).abs() < 1e-12, "{shapes:?}");
                let at =
                    |t: f64| at_center + major * det::cos(t) + major.perp() * (ratio * det::sin(t));
                // Each end lands in its stored point's cell (C+4, C+1 or 0, 2 exactly).
                let ends = [at(t0), at(t1)];
                assert!(
                    ((ends[0] - start).length_hypot() < 1e-9
                        && (ends[1] - end).length_hypot() < 1e-9)
                        || ((ends[0] - end).length_hypot() < 1e-9
                            && (ends[1] - start).length_hypot() < 1e-9),
                    "{ends:?} != {start:?}, {end:?}"
                );
            }
        }
    }

    #[test]
    fn refused_spline_control_never_passes_a_partial_collapse_check() {
        let cubic = Seg2::Cubic {
            p0: Vec2::ZERO,
            p1: Vec2::new(1.0, 1.0),
            p2: Vec2::new(11.0, 1.0),
            p3: Vec2::new(2.0, 0.0),
        };
        let error =
            exact_piece(&cubic, 1, 3, scalar_encoding(|v| (v <= 10.0).then_some(v))).unwrap_err();
        assert_eq!(error.piece, Some((1, 3)));
        assert_eq!(error.reason, "spline control cannot be encoded");
    }

    #[test]
    fn nonfinite_decoded_scalars_never_certify_points_angles_or_positive_values() {
        for decoded in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let round_trip: fn(f64) -> Option<f64> = if decoded.is_nan() {
                |v| Some(if v == 2.0 { f64::NAN } else { v })
            } else if decoded.is_sign_positive() {
                |v| Some(if v == 2.0 { f64::INFINITY } else { v })
            } else {
                |v| Some(if v == 2.0 { f64::NEG_INFINITY } else { v })
            };
            let encoding = scalar_encoding(round_trip);
            let line = Seg2::Line {
                a: Vec2::ZERO,
                b: Vec2::new(2.0, 0.0),
            };
            assert_eq!(
                exact_piece(&line, 0, 1, encoding).unwrap_err().reason,
                "line endpoint cannot be encoded"
            );
            let circle = Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: std::f64::consts::TAU,
            };
            assert_eq!(
                exact_piece(&circle, 0, 1, encoding).unwrap_err().reason,
                "arc radius is not positive at writer precision"
            );
        }
        let arc = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 2.0,
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let error = exact_piece(
            &arc,
            0,
            1,
            scalar_encoding(|v| Some(if v == 90.0 { f64::INFINITY } else { v })),
        )
        .unwrap_err();
        assert_eq!(error.reason, "arc angle cannot be encoded");
    }

    #[test]
    fn bulge_bounds_include_the_directed_cardinal_extremum() {
        let pts = bulged_edge_points(
            Vertex {
                at: Vec2::new(1.0, 0.0),
                bulge: 1.0,
            },
            Vec2::new(-1.0, 0.0),
        )
        .unwrap();
        assert!(pts.contains(&Vec2::new(0.0, 1.0)));
        assert!(!pts.contains(&Vec2::new(0.0, -1.0)));
        assert_eq!(pts.len(), 5);
    }
}

/// Two regions share area when a piece of one boundary lies clear inside the other, or when
/// their boundaries run together the same way; touching along an edge or at a corner is none.
#[test]
fn regions_overlap_only_where_they_share_area() {
    use super::profile::regions_overlap;
    let eps = 1e-6;
    let sq = rectangle(p(0.0, 0.0), p(2.0, 2.0));
    // a plus sign: no corner of one inside the other
    let wide = rectangle(p(-1.0, 0.5), p(3.0, 1.5));
    let tall = rectangle(p(0.5, -1.0), p(1.5, 3.0));
    assert_eq!(regions_overlap(&wide, &tall, eps), Some(true));
    // one inside the other, either way round
    let inner = rectangle(p(0.5, 0.5), p(1.0, 1.0));
    assert_eq!(regions_overlap(&sq, &inner, eps), Some(true));
    assert_eq!(regions_overlap(&inner, &sq, eps), Some(true));
    // the same region
    assert_eq!(regions_overlap(&sq, &sq.clone(), eps), Some(true));
    // touching along an edge, at a corner, apart
    let right = rectangle(p(2.0, 0.0), p(4.0, 2.0));
    let corner = rectangle(p(2.0, 2.0), p(3.0, 3.0));
    let apart = rectangle(p(5.0, 5.0), p(6.0, 6.0));
    assert_eq!(regions_overlap(&sq, &right, eps), Some(false));
    assert_eq!(regions_overlap(&sq, &corner, eps), Some(false));
    assert_eq!(regions_overlap(&sq, &apart, eps), Some(false));
    // an inner square sitting in a hole: no shared area
    let framed = Region2 {
        outer: rectangle(p(-2.0, -2.0), p(4.0, 4.0)).outer,
        holes: vec![sq.outer.reversed()],
    };
    assert_eq!(regions_overlap(&framed, &inner, eps), Some(false));
    // a circle crossing the square's edge
    let disc = Region2 {
        outer: circle(p(2.0, 1.0), 0.5),
        holes: vec![],
    };
    assert_eq!(regions_overlap(&sq, &disc, eps), Some(true));
    assert_eq!(regions_overlap(&sq, &inner, 0.0), None);
}

/// A boundary running along the other one is kept whole, not halved down to `eps`: two equal
/// squares give one near chord per edge, two squares sharing an edge a few (the shared edge and
/// a short piece at each corner where the boundaries part), so the pair check stays small.
#[test]
fn regions_overlap_keeps_shared_edges_whole() {
    use super::profile::pieces_against;
    let eps = 1e-6;
    let sq = rectangle(p(0.0, 0.0), p(2.0, 2.0));
    let right = rectangle(p(2.0, 0.0), p(4.0, 2.0));
    let (inside, near) = pieces_against(&sq, &sq.clone(), eps).unwrap();
    assert!(!inside);
    assert_eq!(near.len(), 4);
    let (inside, near) = pieces_against(&sq, &right, eps).unwrap();
    assert!(!inside);
    assert!((1..=8).contains(&near.len()), "{} near chords", near.len());
    // a circle crossing the square's edge: the stretch of the edge inside the circle is clear of
    // the circle's flattened boundary (not of its arcs' hull boxes), so it is found inside
    let disc = Region2 {
        outer: circle(p(2.0, 1.0), 0.5),
        holes: vec![],
    };
    let (inside, near) = pieces_against(&sq, &disc, eps).unwrap();
    assert!(inside);
    assert!(near.len() <= 16, "{} near chords", near.len());
    // a curved boundary running along an equal one is kept whole once flat
    let (inside, near) = pieces_against(&disc, &disc.clone(), 1e-3).unwrap();
    assert!(!inside);
    assert!(near.len() <= 256, "{} near chords", near.len());
}

/// A long slanted line's box holds far more than the line. A boundary piece inside that box
/// but clear of the line is decided where it lies: a square beyond a triangle's slant shares
/// no area with it, one under the slant lies inside it, and two triangles drawn 0.22 apart
/// along a leg share the corner between them.
#[test]
fn regions_overlap_decides_pieces_inside_the_box_of_a_slanted_edge() {
    use super::profile::regions_overlap;
    let eps = 1e-6;
    let tri = |at: f64| Region2 {
        outer: polygon(&[p(0.0, at), p(4.0, at), p(0.0, at + 4.0)]),
        holes: vec![],
    };
    // the slant is x + y = 4: the square from (2.5, 2.5) lies past it, the one from (0.5, 0.5)
    // under it, and the one from (1.5, 1.5) to (2.5, 2.5) across it
    let beyond = rectangle(p(2.5, 2.5), p(3.5, 3.5));
    let under = rectangle(p(0.5, 0.5), p(1.5, 1.5));
    let across = rectangle(p(1.5, 1.5), p(2.5, 2.5));
    assert_eq!(regions_overlap(&tri(0.0), &beyond, eps), Some(false));
    assert_eq!(regions_overlap(&beyond, &tri(0.0), eps), Some(false));
    assert_eq!(regions_overlap(&tri(0.0), &under, eps), Some(true));
    assert_eq!(regions_overlap(&under, &tri(0.0), eps), Some(true));
    assert_eq!(regions_overlap(&tri(0.0), &across, eps), Some(true));
    // the same triangle 1 up its upright leg: the two share what lies between y = 1 and the
    // lower slant; 4 up they only touch at the corner (0, 4)
    assert_eq!(regions_overlap(&tri(0.0), &tri(1.0), eps), Some(true));
    assert_eq!(regions_overlap(&tri(0.0), &tri(4.0), eps), Some(false));
}

/// A sweep's ends lie back to back where the path comes back onto the plane it left, heading
/// the way it set out, less than the section's width from its start: a triangle with legs 0.3
/// and 0.7 at (1.25, 12), drawn again 0.22 along its short leg, shares the triangle between
/// 0.95 and 1.03. Moved a whole leg the two only touch at a corner; off the plane, facing the
/// other way or leaning across it they are not back to back at all.
#[test]
fn a_section_drawn_twice_in_one_plane_lies_back_to_back_where_the_two_share_area() {
    use super::profile::sections_back_to_back;
    let tri = polygon(&[p(-12.0, 1.25), p(-12.0, 0.95), p(-11.3, 1.25)]).segs;
    // the plane x = 0, the section's x along -z: its normal is +x
    let on = |origin: [f64; 3], x_axis: [f64; 3], y_axis: [f64; 3]| Frame {
        origin,
        x_axis,
        y_axis,
    };
    let start = on([0.0; 3], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);
    let moved = |by: f64| on([0.0, by, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);
    assert_eq!(
        sections_back_to_back(&tri, &start, &moved(-0.22), ZONE),
        Some(true)
    );
    // the path's end as the sweep reports it: a rounding off the plane
    let rounded = on(
        [6.98e-17, -0.22, 0.0],
        [1.2e-16, 0.0, -1.0],
        [0.0, 1.0, 0.0],
    );
    assert_eq!(
        sections_back_to_back(&tri, &start, &rounded, ZONE),
        Some(true)
    );
    // a whole leg along, the corner (-12, 1.25) lands on the corner (-12, 0.95) and the two
    // share that point alone; farther along they are apart
    assert_eq!(
        sections_back_to_back(&tri, &start, &moved(-0.3), ZONE),
        Some(false)
    );
    assert_eq!(
        sections_back_to_back(&tri, &start, &moved(-0.5), ZONE),
        Some(false)
    );
    // the same place: every point shared
    assert_eq!(
        sections_back_to_back(&tri, &start, &start, ZONE),
        Some(true)
    );
    // off the plane by a thousandth
    let lifted = on([1e-3, -0.22, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);
    assert_eq!(
        sections_back_to_back(&tri, &start, &lifted, ZONE),
        Some(false)
    );
    // facing the other way: the sweep came back heading against its start
    let facing = on([0.0, -0.22, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    assert_eq!(
        sections_back_to_back(&tri, &start, &facing, ZONE),
        Some(false)
    );
    // leaning one degree about the line y = -0.11 of the plane, as a path one degree short
    // of the plane ends: the section stands about 0.02 off it
    let (sin, cos) = (det::sin(PI / 180.0), det::cos(PI / 180.0));
    let leaning = on(
        [-0.11 * sin, -0.22 + 0.11 * (1.0 - cos), 0.0],
        [0.0, 0.0, -1.0],
        [sin, cos, 0.0],
    );
    assert_eq!(
        sections_back_to_back(&tri, &start, &leaning, ZONE),
        Some(false)
    );
    // turned in the plane: a square a quarter turn about its own centre covers itself
    let sq = rectangle(p(-1.0, -1.0), p(1.0, 1.0)).outer.segs;
    let turned = on([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    assert_eq!(
        sections_back_to_back(&sq, &start, &turned, ZONE),
        Some(true)
    );
    // a bar 4 by 1 turned a quarter turn and moved 5 across itself: clear of where it was
    let bar = rectangle(p(-2.0, -0.5), p(2.0, 0.5)).outer.segs;
    let away = on([0.0, 5.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    assert_eq!(
        sections_back_to_back(&bar, &start, &away, ZONE),
        Some(false)
    );
    assert_eq!(
        sections_back_to_back(&tri, &start, &moved(-0.22), 0.0),
        None
    );
    // segments that close no loop: undecided in one plane, and still not back to back off it
    assert_eq!(
        sections_back_to_back(&tri[..2], &start, &moved(-0.22), ZONE),
        None
    );
    assert_eq!(
        sections_back_to_back(&tri[..2], &start, &lifted, ZONE),
        Some(false)
    );
}

/// A flat list of segments is its loops one after another: each closes where it comes back to
/// its own start, the first is the outer loop, and a loop left open makes no region.
#[test]
fn a_region_is_read_from_its_loops_segments_in_order() {
    let outer = polygon(&[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)]);
    let hole = polygon(&[p(1.0, 1.0), p(1.0, 2.0), p(2.0, 2.0), p(2.0, 1.0)]);
    let flat: Vec<Seg2> = outer.segs.iter().chain(&hole.segs).copied().collect();
    let region = Region2::of_loops(&flat, ZONE).unwrap();
    assert_eq!(region.outer, outer);
    assert_eq!(region.holes, vec![hole]);
    assert_eq!(Region2::of_loops(&flat[..7], ZONE), None);
    assert_eq!(Region2::of_loops(&[], ZONE), None);
    // carried by a quarter turn and a shift, the shape and the loops' sense stay
    let placed = region.placed(p(0.0, 1.0), p(10.0, 0.0));
    assert_eq!(placed.outer.segs[0].start(), p(10.0, 0.0));
    assert_eq!(placed.outer.segs[0].end(), p(10.0, 4.0));
    assert_eq!(placed.signed_area().unwrap().value, 15.0);
}

#[test]
fn symmetric_offset_intervals_and_probes_are_symmetric_about_sketch_plane() {
    assert_eq!(
        symmetric_offset_intervals(3.0, 5.0),
        [(3.0, 8.0), (-8.0, -3.0)]
    );
    assert_eq!(
        symmetric_offset_intervals(-3.0, 5.0),
        [(3.0, 8.0), (-8.0, -3.0)]
    );

    // `base` in auto-operation is already shifted by `start` along `n`.
    let n = [0.0, 0.0, 1.0];
    let pos_start_probes = symmetric_offset_probe_points([0.0, 0.0, 3.0], n, 3.0, 10.0, 0.5);
    assert_eq!(
        pos_start_probes,
        [
            [0.0, 0.0, 3.5],
            [0.0, 0.0, 5.5],
            [0.0, 0.0, -3.5],
            [0.0, 0.0, -5.5],
        ]
    );
    let neg_start_probes = symmetric_offset_probe_points([0.0, 0.0, -3.0], n, -3.0, 10.0, 0.5);
    assert_eq!(neg_start_probes, pos_start_probes);
}

/// The plane `z = 1 + a x + b y` as a frame: through `(0, 0, 1)`, its x axis `(1, 0, a)`
/// normalised, its normal `(-a, -b, 1)` normalised and its y axis normal × x, so `x × y` is the
/// normal. Its level above the xy frame at sketch point `(x, y)` is `1 + a x + b y`.
fn sloped(a: f64, b: f64) -> Frame {
    let unit = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let x = unit([1.0, 0.0, a]);
    let n = unit([-a, -b, 1.0]);
    let y = [
        n[1] * x[2] - n[2] * x[1],
        n[2] * x[0] - n[0] * x[2],
        n[0] * x[1] - n[1] * x[0],
    ];
    Frame {
        origin: [0.0, 0.0, 1.0],
        x_axis: x,
        y_axis: y,
    }
}

/// `z = 1 + x / 2`.
fn half_slope() -> Frame {
    sloped(0.5, 0.0)
}

/// `frame` moved by `dz` along the world z axis.
fn raised(frame: &Frame, dz: f64) -> Frame {
    let [x, y, z] = frame.origin;
    Frame {
        origin: [x, y, z + dz],
        ..*frame
    }
}

/// The circular arc about `c` of radius `r` from angle `start` by `sweep`, closed by its chord.
fn arc_and_chord(c: Point2, r: f64, start: f64, sweep: f64) -> Region2 {
    let arc = Seg2::Arc {
        center: c,
        radius: r,
        start,
        sweep,
    };
    let chord = Seg2::Line {
        a: arc.end(),
        b: arc.start(),
    };
    outer(Loop2 {
        segs: vec![arc, chord],
    })
}

/// The cubic from `p0` by `p1` and `p2` to `p3`, closed by the line back.
fn cubic_and_chord(p0: Point2, p1: Point2, p2: Point2, p3: Point2) -> Region2 {
    let back = Seg2::Line { a: p3, b: p0 };
    outer(Loop2 {
        segs: vec![Seg2::Cubic { p0, p1, p2, p3 }, back],
    })
}

fn outer(lp: Loop2) -> Region2 {
    Region2 {
        outer: lp,
        holes: vec![],
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * (1.0 + b.abs())
}

/// `(lo, hi)` is `want` to 1e-12, and `lo` no lower and `hi` no higher than `want` past a few
/// roundings (1e-14): the extremes found are values the profile takes, not its enclosure's.
fn is_range((lo, hi): (f64, f64), want: (f64, f64)) -> bool {
    let past = |w: f64| 1e-14 * (1.0 + w.abs());
    close(lo, want.0)
        && close(hi, want.1)
        && lo >= want.0 - past(want.0)
        && hi <= want.1 + past(want.1)
}

#[test]
fn a_plane_meets_the_line_along_the_extrusion_at_its_closed_form_level() {
    use crate::geom::vector3d::Vec3;
    // At (4, 7, -3) the line along +z meets z = 1 + 4 / 2 = 3, whatever the point's own height.
    let level = level_on_plane(&xy(), Vec3::new(4.0, 7.0, -3.0), &half_slope()).unwrap();
    assert!(close(level, 3.0), "{level}");
    // Measured from a frame two above the origin: 3 - 2.
    let level =
        level_on_plane(&raised(&xy(), 2.0), Vec3::new(4.0, 7.0, 0.0), &half_slope()).unwrap();
    assert!(close(level, 1.0), "{level}");
    // The same part 1e8 above the world origin: the origins cancel first, so the level is as
    // exact as near the origin (a sum of `point` and the step along the normal before taking
    // off the frame's origin rounds to 1.5e-8 there).
    let far = 1e8;
    let level = level_on_plane(
        &raised(&xy(), far),
        Vec3::new(4.0, 7.0, far - 3.0),
        &raised(&half_slope(), far),
    )
    .unwrap();
    assert!(close(level, 3.0), "{level}");
    // A plane along the extrusion (x = 0) is never met.
    let wall = Frame {
        origin: [0.0; 3],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    assert!(level_on_plane(&xy(), Vec3::new(1.0, 0.0, 0.0), &wall).is_err());
    let square = [rectangle(p(0.0, 0.0), p(1.0, 1.0))];
    assert!(plane_rise(&xy(), &wall, &square).is_err());
    assert!(plane_gap(&xy(), &xy(), &wall, &square).is_err());
}

#[test]
fn a_plane_holding_a_turns_axis_gives_a_point_on_each_half() {
    use crate::geom::vector3d::Vec3;
    // The plane x = y through the z axis: its halves lie along (1, 1, 0) and (-1, -1, 0), one
    // unit off the axis, whatever length the axis is given with. The normal is
    // x × y = (r, -r, 0), and m̂ × â = (r, -r, 0) × (0, 0, 1) = (-r, -r, 0) comes first.
    let diagonal = Frame {
        origin: [0.0, 0.0, 5.0],
        x_axis: [FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let at = Vec3::new(0.0, 0.0, 2.0);
    let [a, b] = half_planes_about(at, Vec3::new(0.0, 0.0, 3.0), &diagonal).unwrap();
    let r = FRAC_1_SQRT_2;
    for (got, want) in [(a, Vec3::new(-r, -r, 2.0)), (b, Vec3::new(r, r, 2.0))] {
        assert!((got - want).length() <= 4.0 * f64::EPSILON, "{got:?}");
    }
    // An axis about 1e-8 off the plane, at a slant or beside it, as a solve can leave it, is held;
    // one about 1e-5 off is not. Off the plane x = y is along its normal (1, -1, 0) / √2: a step
    // (off, -off, 0) is √2 · off from it.
    for off in [1e-8, 1e-5] {
        let held = off < HOLDS_AXIS;
        let slant = Vec3::new(off, -off, 1.0);
        assert_eq!(
            half_planes_about(at, slant, &diagonal).is_ok(),
            held,
            "{off}"
        );
        let beside = Vec3::new(off, -off, 2.0);
        assert_eq!(
            half_planes_about(beside, Vec3::new(0.0, 0.0, 1.0), &diagonal).is_ok(),
            held,
            "{off}"
        );
    }
    // Nor an axis or a plane with no direction.
    assert!(half_planes_about(at, Vec3::new(0.0, 0.0, 0.0), &diagonal).is_err());
    assert!(half_planes_about(at, Vec3::new(f64::NAN, 0.0, 1.0), &diagonal).is_err());
    // The xy plane square to the z axis does not hold it.
    assert!(half_planes_about(at, Vec3::new(0.0, 0.0, 1.0), &xy()).is_err());
}

#[test]
fn a_slanted_planes_rise_over_a_profile_is_exact_at_lines_and_arcs() {
    let rise = |plane: Frame, r: Region2| plane_rise(&xy(), &plane, &[r]).unwrap();
    // x over [-2, 4]: 1 + x / 2 over [0, 3].
    let r = rise(half_slope(), rectangle(p(-2.0, 0.0), p(4.0, 1.0)));
    assert!(is_range(r, (0.0, 3.0)), "{r:?}");
    // A circle about (1, 0) of radius 2 spans x in [-1, 3], reached between the arc's ends.
    let r = rise(half_slope(), outer(circle(p(1.0, 0.0), 2.0)));
    assert!(is_range(r, (0.5, 2.5)), "{r:?}");
    // The right half of the unit circle (from -90° by 180°) spans x in [0, 1]: its leftmost
    // point on the full circle, x = -1, is not on the arc.
    let r = rise(
        half_slope(),
        arc_and_chord(p(0.0, 0.0), 1.0, -FRAC_PI_2, PI),
    );
    assert!(is_range(r, (1.0, 1.5)), "{r:?}");
    // The same arc running back (from 90° by -180°), and with a negative radius (the left half,
    // its points at the opposite angles).
    let r = rise(
        half_slope(),
        arc_and_chord(p(0.0, 0.0), 1.0, FRAC_PI_2, -PI),
    );
    assert!(is_range(r, (1.0, 1.5)), "{r:?}");
    let r = rise(
        half_slope(),
        arc_and_chord(p(0.0, 0.0), -1.0, -FRAC_PI_2, PI),
    );
    assert!(is_range(r, (0.5, 1.0)), "{r:?}");
    // A plane sloping along y, z = 1 + y / 2, over a circle of radius 2: [0, 2].
    let r = rise(sloped(0.0, 0.5), outer(circle(p(0.0, 0.0), 2.0)));
    assert!(is_range(r, (0.0, 2.0)), "{r:?}");
    // Sloping along both, z = 1 + (x + y) / 2, over a circle of radius √2 about (1, -1): x + y
    // there is ±2, at 45° and 225° off the axes, so [0, 2].
    let r = rise(
        sloped(0.5, 0.5),
        outer(circle(p(1.0, -1.0), 2.0_f64.sqrt())),
    );
    assert!(is_range(r, (0.0, 2.0)), "{r:?}");
}

#[test]
fn a_free_form_pieces_extremes_are_values_it_takes() {
    // The ellipse of semi-axes 3 and 1 as four exact conics, under z = 1 + (x + y) / 2: x + y
    // reaches ±√10 at (±9, ±1) / √10, inside two of the quarter conics, not at their ends.
    let r = plane_rise(
        &xy(),
        &sloped(0.5, 0.5),
        &[outer(ellipse(p(0.0, 0.0), 3.0, 1.0))],
    );
    let half = 10.0_f64.sqrt() / 2.0;
    let r = r.unwrap();
    assert!(is_range(r, (1.0 - half, 1.0 + half)), "{r:?}");
    // The cubic from (0, 0) by (-3, 0) and (0, 1) to (0, 2) runs along x = -9 t (1 - t)², least
    // at t = 1/3, where x = -4/3: under z = 1 + x / 2 the least level is 1/3, though its control
    // points say 1 - 3/2 = -1/2, and t = 1/3 is never an end of a halved piece.
    let lopsided = cubic_and_chord(p(0.0, 0.0), p(-3.0, 0.0), p(0.0, 1.0), p(0.0, 2.0));
    let r = plane_rise(&xy(), &half_slope(), &[lopsided]).unwrap();
    assert!(is_range(r, (1.0 / 3.0, 1.0)), "{r:?}");
    // A conic whose middle weight is not positive is no curve the search can enclose.
    let bad = outer(Loop2 {
        segs: vec![
            Seg2::Conic {
                a: p(0.0, 0.0),
                apex: p(-1.0, 1.0),
                b: p(0.0, 2.0),
                w: -1.0,
            },
            Seg2::Line {
                a: p(0.0, 2.0),
                b: p(0.0, 0.0),
            },
        ],
    });
    assert!(plane_rise(&xy(), &half_slope(), &[bad]).is_err());
}

#[test]
fn a_free_form_piece_that_touches_a_zero_level_settles_at_any_size() {
    // Under z = x the level is x. The cubic from (1, 0) by (-1, 0) and (0, 1) to (4, 1) runs
    // along x = (1 - 3t)², so its level spans [0, 4], touching 0 at t = 1/3, never an end of a
    // halved piece. Near there a piece's controls, its level and its coordinates all shrink as
    // its width squared, so a rounding taken from the piece's own coordinates shrinks with its
    // enclosure and never lets the search settle. Scaled by `s` the level spans [0, 4 s]; the
    // part also sits 1e8 above the world origin.
    let far = 1e8;
    let plane = raised(&sloped(1.0, 0.0), far - 1.0);
    for s in [1e-3, 1.0, 1e6] {
        let touching = cubic_and_chord(p(s, 0.0), p(-s, 0.0), p(0.0, s), p(4.0 * s, s));
        let (lo, hi) = plane_rise(&raised(&xy(), far), &plane, &[touching])
            .unwrap_or_else(|e| panic!("s = {s}: {e:?}"));
        let size = 4.0 * s;
        assert!(
            (-1e-14 * size..=1e-12 * size).contains(&lo),
            "s = {s}: least {lo}"
        );
        assert!(
            (hi - size).abs() <= 1e-12 * size && hi <= size * (1.0 + 1e-14),
            "s = {s}: most {hi}"
        );
    }
}

#[test]
fn the_gap_between_two_planes_over_a_profile_turns_negative_only_where_they_cross() {
    // From z = 0 to z = 1 + x / 2: the gap is 1 + x / 2.
    let gap = |r: Region2| plane_gap(&xy(), &xy(), &half_slope(), &[r]).unwrap();
    let g = gap(rectangle(p(-1.0, 0.0), p(1.0, 1.0)));
    assert!(is_range(g, (0.5, 1.5)), "{g:?}");
    // Over x in [-2, 1] it only touches 0, at the loop.
    let g = gap(rectangle(p(-2.0, 0.0), p(1.0, 1.0)));
    assert!(is_range(g, (0.0, 1.5)), "{g:?}");
    // A circle about the origin of radius 2.5 reaches x = -2.5, a gap of -1/4.
    let g = gap(outer(circle(p(0.0, 0.0), 2.5)));
    assert!(is_range(g, (-0.25, 2.25)), "{g:?}");
    // The right half of a unit circle about (-1.5, 0) spans x in [-1.5, -0.5]: the gap stays at
    // 1/4 or more, though the full circle's leftmost point (x = -2.5) would give -1/4.
    let g = gap(arc_and_chord(p(-1.5, 0.0), 1.0, -FRAC_PI_2, PI));
    assert!(is_range(g, (0.25, 0.75)), "{g:?}");
    // An ellipse of semi-axes 2.2 and 1 reaches x = -2.2, a gap of -0.1.
    let g = gap(outer(ellipse(p(0.0, 0.0), 2.2, 1.0)));
    assert!(is_range(g, (-0.1, 2.1)), "{g:?}");
    // The cubic from (0, 0) by (-8/3, 0) and (-8/3, 1) to (0, 1) runs along x = -8 t (1 - t),
    // reaching x = -2 at t = 1/2: the gap only touches 0 there, though its control points lie
    // past it (x = -8/3, a gap of -1/3).
    let touch = cubic_and_chord(
        p(0.0, 0.0),
        p(-8.0 / 3.0, 0.0),
        p(-8.0 / 3.0, 1.0),
        p(0.0, 1.0),
    );
    let (lo, _) = gap(touch);
    assert!(lo.abs() <= 1e-14, "{lo}");
    // Both planes and the sketch 1e8 above the origin: the same gap.
    let far = 1e8;
    let g = plane_gap(
        &raised(&xy(), far),
        &raised(&xy(), far),
        &raised(&half_slope(), far),
        &[rectangle(p(-2.0, 0.0), p(1.0, 1.0))],
    )
    .unwrap();
    assert!(is_range(g, (0.0, 1.5)), "{g:?}");
    // No profile has no gap.
    assert!(plane_gap(&xy(), &xy(), &half_slope(), &[]).is_err());
}

/// `frame` with its normal reversed (its y axis negated, so `x × y` turns over).
fn flipped(frame: &Frame) -> Frame {
    let [a, b, c] = frame.y_axis;
    Frame {
        y_axis: [-a, -b, -c],
        ..*frame
    }
}

#[test]
fn a_plane_raised_along_the_extrusion_rises_by_the_same_level_everywhere() {
    use crate::geom::vector3d::Vec3;
    // z = 1 + x / 2 raised by 2 along +z is z = 3 + x / 2: level 5 at x = 4, 2 at x = -2.
    let up = plane_raised(&xy(), &half_slope(), 2.0).unwrap();
    assert_eq!(up.origin, [0.0, 0.0, 3.0]);
    assert_eq!(
        (up.x_axis, up.y_axis),
        (half_slope().x_axis, half_slope().y_axis)
    );
    for (x, want) in [(4.0, 5.0), (-2.0, 2.0)] {
        let level = level_on_plane(&xy(), Vec3::new(x, 0.0, 0.0), &up).unwrap();
        assert!(close(level, want), "{x}: {level}");
    }
    // A sketch whose normal is +x (sketch x = world y, sketch y = world z): the line along +x
    // through world (0, u, v) meets z = 1 + x / 2 at x = 2 (v - 1); lowered by 3 it meets the
    // moved plane at x = 2 (v - 1) - 3, wherever u is.
    let side = Frame {
        origin: [0.0; 3],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let down = plane_raised(&side, &half_slope(), -3.0).unwrap();
    assert_eq!(down.origin, [-3.0, 0.0, 1.0]);
    for (u, v) in [(0.0, 1.0), (5.0, 4.0), (-7.0, -0.5)] {
        let level = level_on_plane(&side, Vec3::new(0.0, u, v), &down).unwrap();
        assert!(close(level, 2.0 * (v - 1.0) - 3.0), "({u}, {v}): {level}");
    }
    // 1e8 above the world origin: the same rise of 2.
    let far = 1e8;
    let up = plane_raised(&raised(&xy(), far), &raised(&half_slope(), far), 2.0).unwrap();
    let level = level_on_plane(&raised(&xy(), far), Vec3::new(4.0, 7.0, far), &up).unwrap();
    assert!(close(level, 5.0), "{level}");
    // A distance or an origin that is not finite is refused.
    for by in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(plane_raised(&xy(), &half_slope(), by).is_err(), "{by}");
    }
    assert!(plane_raised(
        &raised(&xy(), f64::MAX),
        &raised(&half_slope(), f64::MAX),
        f64::MAX
    )
    .is_err());
    // Axes that are not finite, or a frame with no normal, are refused, not copied or ignored.
    let mut bad = half_slope();
    bad.x_axis = [f64::NAN, 0.0, 0.0];
    assert!(plane_raised(&xy(), &bad, 1.0).is_err());
    let mut bad = half_slope();
    bad.y_axis = [0.0, f64::INFINITY, 0.0];
    assert!(plane_raised(&xy(), &bad, 1.0).is_err());
    let flat = Frame {
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [1.0, 0.0, 0.0],
        ..xy()
    };
    assert!(plane_raised(&flat, &half_slope(), 1.0).is_err());
    let mut bad = xy();
    bad.y_axis = [0.0, f64::NAN, 0.0];
    assert!(plane_raised(&bad, &half_slope(), 1.0).is_err());
}

#[test]
fn a_plane_whose_normal_rounds_away_from_a_travel_in_it_is_refused() {
    use crate::geom::vector3d::Vec3;
    // A skewed plane (its axes not square, as a hostile record may hold) and a travel inside it,
    // `t = a x + b y` up to the rounding of t's own sum: the exact `t·(x × y)` is 6.5e-20, but
    // the rounded cross product's own error turns the computed `t·m` to -3.0e-18, past
    // `gamma(3) |t| |m|`. Counting that error, `gamma(2) |t|_1 |x| |y|`, refuses the sign.
    let skewed = Frame {
        origin: [0.0; 3],
        x_axis: [0.7630602430259357, 0.5337981110040966, -0.6271414980178043],
        y_axis: [
            -0.2825470651847899,
            -0.21302882140758705,
            0.2364626900932829,
        ],
    };
    let travel = Vec3::new(
        -0.2427861617614619,
        -0.17197831559588642,
        0.20013036254154304,
    );
    assert!(slab_sides(travel, &skewed, &xy()).is_err());
    assert!(slab_sides(travel, &xy(), &skewed).is_err());
}

#[test]
fn the_cuts_between_two_planes_keep_the_side_each_plane_faces_along_the_travel() {
    use crate::geom::vector3d::Vec3;
    let up = Vec3::new(0.0, 0.0, 1.0);
    // Which side of `plane` a point is on, `true` for the side its normal points to.
    let side_of = |plane: &Frame, q: [f64; 3]| {
        let (o, n) = (
            Vec3::from(plane.origin),
            Vec3::from(plane.x_axis).cross(Vec3::from(plane.y_axis)),
        );
        (Vec3::from(q) - o).dot(n) > 0.0
    };
    // Each answer is the side of its plane a point between the planes lies on: from z = 0 up
    // to z = 1 + x / 2, the point (0, 0, 1/2); with either plane turned over, the other side.
    let between = [0.0, 0.0, 0.5];
    for (from, to) in [
        (xy(), half_slope()),
        (flipped(&xy()), half_slope()),
        (xy(), flipped(&half_slope())),
        (flipped(&xy()), flipped(&half_slope())),
    ] {
        let sides = slab_sides(up, &from, &to).unwrap();
        assert_eq!(
            sides,
            (side_of(&from, between), side_of(&to, between)),
            "{from:?} {to:?}"
        );
    }
    assert_eq!(slab_sides(up, &xy(), &half_slope()).unwrap(), (true, false));
    // The same two planes travelled downwards, from z = 1 + x / 2 to z = 0: past the slope is
    // below it, short of z = 0 is above it.
    let down = Vec3::new(0.0, 0.0, -1.0);
    assert_eq!(
        slab_sides(down, &half_slope(), &xy()).unwrap(),
        (false, true)
    );
    // A travel along x past planes steeper than 45 degrees: z = 1 + 3 x faces -x, so past it
    // along +x is its negative side; short of the plane x = 2 (normal +x) too.
    let wall_at_two = Frame {
        origin: [2.0, 0.0, 0.0],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let along_x = Vec3::new(1.0, 0.0, 0.0);
    assert_eq!(
        slab_sides(along_x, &sloped(3.0, 0.0), &wall_at_two).unwrap(),
        (false, false)
    );
    // The answers do not change with the travel's length or the planes' distance from the
    // world origin.
    assert_eq!(
        slab_sides(up * 1e-6, &raised(&xy(), 1e8), &raised(&half_slope(), 1e8)).unwrap(),
        (true, false)
    );
    // A plane along the travel never ends it, and a travel that is zero or not finite has no
    // direction: refused.
    assert!(slab_sides(along_x, &xy(), &half_slope()).is_err());
    assert!(slab_sides(up, &xy(), &wall_at_two).is_err());
    for travel in [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, f64::NAN),
        Vec3::new(0.0, 0.0, f64::INFINITY),
    ] {
        assert!(
            slab_sides(travel, &xy(), &half_slope()).is_err(),
            "{travel:?}"
        );
    }
}

#[test]
fn a_point_is_on_a_side_of_a_plane_only_where_the_rounding_of_its_height_proves_it() {
    use super::profile::side;
    use crate::geom::vector3d::Vec3;
    let tol = 1e-9;
    // Plainly above, below and on the plane z = 0, and the other way round with the plane
    // turned over; within `tol` of it, on neither side.
    assert_eq!(side(&xy(), Vec3::new(3.0, 4.0, 30.0), tol), Some(true));
    assert_eq!(side(&xy(), Vec3::new(3.0, 4.0, -30.0), tol), Some(false));
    assert_eq!(
        side(&flipped(&xy()), Vec3::new(3.0, 4.0, 30.0), tol),
        Some(false)
    );
    assert_eq!(side(&xy(), Vec3::new(1.0, 1.0, 0.0), tol), None);
    assert_eq!(side(&xy(), Vec3::new(0.0, 0.0, 5e-10), tol), None);
    // On the world's own axes every product is exact, so a height just past `tol` is proved
    // even 100 km out.
    assert_eq!(side(&xy(), Vec3::new(1e8, -1e8, 2e-9), tol), Some(true));
    // A plane at a slant through the origin, and a point 100 km out on it: its height computes
    // to 3.7e-9, past `tol`, but is 7.4e-10 on the given numbers (exact rational arithmetic),
    // within it. The rounding of the two products, each of about 2.6e7, is larger than that gap:
    // neither side is proved. A micrometre higher is.
    let slant = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 0.27245581322708806, 0.9621682960058319],
    };
    let out = Vec3::new(0.0, 27245581.322708808, 96216829.6005832);
    assert_eq!(side(&slant, out, tol), None);
    assert_eq!(
        side(&slant, Vec3::new(0.0, out.y, out.z + 1e-6), tol),
        Some(true)
    );
    // The skewed plane and the point in it of the test above: the exact height is 6.5e-20, the
    // computed one -3.0e-18, turned by the rounded cross product's own error. With no
    // tolerance at all, the sign is still not proved.
    let skewed = Frame {
        origin: [0.0; 3],
        x_axis: [0.7630602430259357, 0.5337981110040966, -0.6271414980178043],
        y_axis: [
            -0.2825470651847899,
            -0.21302882140758705,
            0.2364626900932829,
        ],
    };
    let inside = Vec3::new(
        -0.2427861617614619,
        -0.17197831559588642,
        0.20013036254154304,
    );
    assert_eq!(side(&skewed, inside, 0.0), None);
    // Numbers that are not finite, and a tolerance that is negative, prove nothing.
    assert_eq!(side(&xy(), Vec3::new(0.0, 0.0, f64::NAN), tol), None);
    assert_eq!(side(&xy(), Vec3::new(0.0, 0.0, f64::INFINITY), tol), None);
    assert_eq!(side(&xy(), Vec3::new(3.0, 4.0, 30.0), -1.0), None);
    // Nor do a height or a bound that overflow: a point at the largest coordinates, and axes so
    // long that their cross product does.
    assert_eq!(side(&xy(), Vec3::new(f64::MAX, f64::MAX, 1.0), tol), None);
    let huge = Frame {
        origin: [0.0; 3],
        x_axis: [1e200, 0.0, 0.0],
        y_axis: [0.0, 1e200, 0.0],
    };
    assert_eq!(side(&huge, Vec3::new(0.0, 0.0, 1.0), tol), None);
}

/// Two long edges running side by side closer than `eps` but not within `eps / 2` would halve
/// down to `eps` along their whole length; the walk stops at its piece cap and leaves the
/// overlap undecided instead of running out of memory.
#[test]
fn regions_overlap_caps_a_long_near_parallel_gap() {
    use super::profile::regions_overlap;
    let eps = 1e-6;
    let low = rectangle(p(0.0, 0.0), p(128.0, 1.0));
    let high = rectangle(p(0.0, 1.0 + 0.75 * eps), p(128.0, 2.0));
    assert_eq!(regions_overlap(&low, &high, eps), None);
}

/// Two regions thinner than `eps` stacked on a shared edge have boundaries running together the
/// same way, but no area in common: they are not reported as sharing area. Equal regions still
/// are.
#[test]
fn regions_overlap_thin_regions_touching_along_an_edge_share_no_area() {
    use super::profile::regions_overlap;
    let eps = 1e-6;
    let low = rectangle(p(0.0, 0.0), p(2.0, 0.25 * eps));
    let high = rectangle(p(0.0, 0.25 * eps), p(2.0, 0.5 * eps));
    assert_ne!(regions_overlap(&low, &high, eps), Some(true));
    let sq = rectangle(p(0.0, 0.0), p(2.0, 2.0));
    assert_eq!(regions_overlap(&sq, &sq.clone(), eps), Some(true));
}

/// A clamped spline of `n` controls and degree `p` on a circle of radius 10, with knots 0, 1, 2...
fn big_circle_net(k: &Kernel, n: usize, p: usize) -> (Curve, Vec<f64>) {
    let end = (n - p) as f64;
    let mut knots = vec![0.0; p + 1];
    knots.extend((1..n - p).map(|i| i as f64));
    knots.extend(std::iter::repeat_n(end, p + 1));
    let homogeneous = (0..n)
        .map(|i| {
            let t = TAU * (i as f64) / (n as f64);
            [10.0 * det::cos(t), 10.0 * det::sin(t), 0.0, 1.0]
        })
        .collect();
    let (c, _) = spline(k, knots.clone(), homogeneous);
    (c, knots)
}

/// Edges that share one big curve spend one budget between them. A net of `n` controls and
/// degree `p` is charged `n (p + 1) 2` units to cut, from the budget of nets a body shares; the
/// budget is `NET_WORK` units, so exactly `NET_WORK / (n (p + 1) 2)` (rounded down) of any number
/// of edges are read, in order, and the rest are not read, as an edge not read exactly is. A net
/// of 4096 controls or fewer is charged to the edge, as before, and takes nothing from it.
#[test]
fn edges_sharing_one_big_spline_spend_one_budget() {
    let k = Kernel::default();
    let n = 131_072;
    let edges = 300;
    for (p, reads) in [(3usize, 40usize), (16, 9)] {
        let unit = n * (p + 1) * 2;
        assert_eq!(NET_WORK / unit, reads, "degree {p}");
        let (c, knots) = big_circle_net(&k, n, p);
        let (lo, hi) = (knots[p], knots[n]);
        let width = 0.4 * (hi - lo);
        let mut nets = NET_WORK;
        let mut got = Vec::new();
        for i in 0..edges as u32 {
            let start = lo + 0.3 * (hi - lo) + f64::from(i % 7u32);
            let r = run(&k, &c, Extent1d::from_min_max(start, start + width), true);
            let mut work = 262_144usize;
            got.push(planar_curves_within(&k, &r, &xy(), 1e-7, &mut work, &mut nets).is_some());
        }
        let read = got.iter().filter(|g| **g).count();
        assert_eq!(read, reads, "degree {p}: edges read");
        assert!(
            got[..reads].iter().all(|g| *g),
            "degree {p}: the first edges are read"
        );
        assert!(
            got[reads..].iter().all(|g| !*g),
            "degree {p}: the rest are not"
        );
        assert_eq!(nets, NET_WORK - reads * unit, "degree {p}: budget left");

        // an ordinary edge of the same body is read, and takes nothing from the net budget
        let (small, sk) = big_circle_net(&k, 4_096, p);
        let r = run(
            &k,
            &small,
            Extent1d::from_min_max(sk[p] + 0.5, sk[4_096] - 0.5),
            true,
        );
        let mut work = 262_144usize;
        assert!(planar_curves_within(&k, &r, &xy(), 1e-7, &mut work, &mut nets).is_some());
        assert_eq!(
            nets,
            NET_WORK - reads * unit,
            "degree {p}: a small net is not charged to it"
        );
        // (the analytic attempt before it may take a little more)
        assert!(
            262_144 - work >= 4_096 * (p + 1) * 2,
            "degree {p}: a small net is charged to the edge"
        );
    }
}

/// One legal big edge is read whatever the body holds before it, and by the public entry that
/// takes no shared budget.
#[test]
fn one_big_spline_edge_is_read_from_a_fresh_budget() {
    let k = Kernel::default();
    let (n, p) = (131_072, 16);
    let (c, knots) = big_circle_net(&k, n, p);
    let (lo, hi) = (knots[p], knots[n]);
    let r = run(
        &k,
        &c,
        Extent1d::from_min_max(lo + 0.3 * (hi - lo), lo + 0.7 * (hi - lo)),
        true,
    );
    let mut work = 262_144usize;
    assert!(planar_curves_within(&k, &r, &xy(), 1e-7, &mut work, &mut { NET_WORK }).is_some());
    // Without a body budget the plain entry point reads no big net.
    assert!(planar_curves(&k, &r, &xy(), 1e-7, &mut 262_144usize).is_none());
}

/// The arc from `a` through `t` to `b`, counter-clockwise, turned `turn` radians about the origin.
fn turned_arc(a: (f64, f64), t: (f64, f64), b: (f64, f64), turn: f64) -> Seg2 {
    let (sn, cs) = det::sin_cos(turn);
    let turned = |q: (f64, f64)| p(q.0 * cs - q.1 * sn, q.0 * sn + q.1 * cs);
    let (a, t, b) = (turned(a), turned(t), turned(b));
    // the centre of the circle through the three points, from `a`
    let (u, v) = (t - a, b - a);
    let (uu, vv) = (u.x * u.x + u.y * u.y, v.x * v.x + v.y * v.y);
    let d = 2.0 * (u.x * v.y - u.y * v.x);
    let c = a + p((v.y * uu - u.y * vv) / d, (u.x * vv - v.x * uu) / d);
    let angle = |q: Point2| det::atan2(q.y - c.y, q.x - c.x);
    let start = angle(a);
    let mut sweep = angle(b) - start;
    if sweep <= 0.0 {
        sweep += TAU;
    }
    Seg2::Arc {
        center: c,
        radius: (a - c).length(),
        start,
        sweep,
    }
}

/// Three arcs of radius about 9.3 that meet at about 6 degrees, turned `turn` radians.
fn blunt_arcs(turn: f64) -> Region2 {
    let (a, b, c) = ((8.598, 2.66), (-6.602, 6.116), (-1.996, -8.776));
    Region2 {
        outer: Loop2 {
            segs: vec![
                turned_arc(a, (1.936, 8.515), b, turn),
                turned_arc(b, (-8.342, -2.58), c, turn),
                turned_arc(c, (6.406, -5.934), a, turn),
            ],
        },
        holes: Vec::new(),
    }
}

/// The area those arcs enclose: the triangle of their ends, 105.220032 by the shoelace sum, and
/// each arc's segment `r^2 (t - sin t) / 2` (`r` the circle through its three points, `t` twice
/// the angle the chord leaves of a half turn at the middle point): 46.475387, 46.470453 and
/// 46.478657.
const BLUNT_AREA: f64 = 244.644_528_96;

#[test]
fn an_end_of_a_prism_of_arcs_meeting_bluntly_moves_however_it_is_turned() {
    use super::end_move::prism_end_move;
    use super::shell::only_face;
    use crate::geom::vector3d::Vec3;
    use crate::mass::integrator::properties::brep_volume_default;

    for degrees in [0.0, 10.0, 90.0, 180.0] {
        for distance in [1.0, -1.0, 0.1, -0.1] {
            let mut k = Kernel::default();
            k.fixes.linear_sweep_arc_is_cylinder = true;
            let turn = degrees * PI / 180.0;
            let mut b = extrude_region(&mut k, &xy(), &blunt_arcs(turn), 0.0, 12.0).unwrap();
            for (level, height) in [(12.0, 12.0 + distance), (0.0, 12.0 + distance)] {
                let cap = only_face(&k, &mut b, Vec3::new(0.0, 0.0, level), 1e-6)
                    .unwrap()
                    .unwrap();
                let mut made = prism_end_move(&mut k, &mut b, &[cap], distance)
                    .unwrap()
                    .unwrap();
                let volume = brep_volume_default(&k, &mut made, 1e-9).unwrap();
                let want = BLUNT_AREA * height;
                assert!(
                    (volume - want).abs() < 1e-6 * want,
                    "{degrees} degrees, {level} moved {distance}: {volume} against {want}"
                );
                assert_eq!(made.face_list().len(), 5);
            }
            // moved in by its whole height, the walls would vanish
            let cap = only_face(&k, &mut b, Vec3::new(0.0, 0.0, 12.0), 1e-6)
                .unwrap()
                .unwrap();
            let gone = prism_end_move(&mut k, &mut b, &[cap], -12.0).unwrap();
            assert!(gone.is_none());
        }
    }
}

/// Only an end of a prism is taken: not where a wall leans to the end, nor where material stands
/// over the face (a slot's floor).
#[test]
fn a_face_that_is_no_end_of_a_prism_is_not_moved_as_one() {
    use super::end_move::prism_end_move;
    use super::shell::only_face;
    use crate::geom::vector3d::Vec3;

    // outlines in the xz plane, extruded 4 towards -y
    let xz = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let outline = |corners: &[(f64, f64)]| Region2 {
        outer: Loop2 {
            segs: corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(a, b)| Seg2::Line {
                    a: p(a.0, a.1),
                    b: p(b.0, b.1),
                })
                .collect(),
        },
        holes: Vec::new(),
    };
    let leaning = outline(&[(0.0, 0.0), (10.0, 0.0), (8.0, 5.0), (2.0, 5.0)]);
    let slotted = outline(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 10.0),
        (0.0, 10.0),
        (0.0, 7.0),
        (5.0, 7.0),
        (5.0, 3.0),
        (0.0, 3.0),
    ]);
    for (region, at) in [
        (leaning, Vec3::new(5.0, -2.0, 5.0)),
        (slotted, Vec3::new(2.5, -2.0, 3.0)),
    ] {
        let mut k = Kernel::default();
        let mut b = extrude_region(&mut k, &xz, &region, 0.0, 4.0).unwrap();
        let face = only_face(&k, &mut b, at, 1e-6).unwrap().unwrap();
        for distance in [1.0, -1.0] {
            let made = prism_end_move(&mut k, &mut b, &[face], distance).unwrap();
            assert!(made.is_none(), "{at:?} moved {distance}");
        }
    }
}

/// A stop is the error, not an answer that the body is no prism.
#[test]
fn a_stopped_end_move_says_it_was_stopped() {
    use super::end_move::prism_end_move;
    use super::shell::only_face;
    use crate::geom::vector3d::Vec3;
    use crate::{CancelToken, SolidError};

    let mut k = Kernel::default();
    k.fixes.linear_sweep_arc_is_cylinder = true;
    let mut b = extrude_region(&mut k, &xy(), &blunt_arcs(0.0), 0.0, 12.0).unwrap();
    let cap = only_face(&k, &mut b, Vec3::new(0.0, 0.0, 12.0), 1e-6)
        .unwrap()
        .unwrap();
    let token = CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    let stopped = prism_end_move(&mut k, &mut b, &[cap], 1.0);
    assert!(matches!(stopped, Err(SolidError::Cancelled { .. })));
}

/// A block 10 by 10, 1 high along y, whose far face is 4e-9 off along x. The proof takes it for a
/// prism: its size is about 14.2, so the two walls may be out by 8e-10 of it, 1.1e-8, over the
/// height. Moved by 1, the straight extrusion is 4e-9 off the walls continued; moved by 10000 it
/// would be 4e-5 off, past the body's 1e-5.
#[test]
fn a_leaning_wall_is_not_extruded_far_past_its_proof() {
    use super::end_move::prism_end_move;
    use super::shell::only_face;
    use crate::geom::vector3d::Vec3;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::primitive::api_primitives::create_wedge;

    let mut k = Kernel::default();
    let mut b = create_wedge(
        &mut k,
        Vec3::new(0.0, 0.0, 0.0),
        [10.0, 1.0, 10.0],
        [4e-9, 10.0 + 4e-9],
        [0.0, 10.0],
    )
    .unwrap();
    let cap = only_face(&k, &mut b, Vec3::new(5.0, 1.0, 5.0), 1e-6)
        .unwrap()
        .unwrap();
    let mut made = prism_end_move(&mut k, &mut b, &[cap], 1.0)
        .unwrap()
        .unwrap();
    let volume = brep_volume_default(&k, &mut made, 1e-9).unwrap();
    assert!((volume - 200.0).abs() < 1e-4, "{volume}");
    let far = prism_end_move(&mut k, &mut b, &[cap], 10_000.0).unwrap();
    assert!(far.is_none());
}

/// Two faces that share a reference attribute still share one after the move; a copy attribute on
/// both stays one each.
#[test]
fn a_shared_attribute_stays_shared_when_an_end_moves() {
    use super::end_move::prism_end_move;
    use super::shell::only_face;
    use crate::geom::attribute::{Attribute, AttributeValue, Behavior};
    use crate::geom::vector3d::Vec3;
    use solidcore_kernel::EntityRef;

    let mut k = Kernel::default();
    k.fixes.linear_sweep_arc_is_cylinder = true;
    let mut b = extrude_region(&mut k, &xy(), &blunt_arcs(0.0), 0.0, 12.0).unwrap();
    let cap = |b: &mut Brep, level: f64| {
        only_face(&k, b, Vec3::new(0.0, 0.0, level), 1e-6)
            .unwrap()
            .unwrap()
    };
    let (bottom, top) = (cap(&mut b, 0.0), cap(&mut b, 12.0));
    let held = b
        .add_attribute(
            EntityRef::Face(bottom),
            Attribute::long(10_007, 5, Behavior::Reference),
        )
        .unwrap();
    b.attach_attribute(EntityRef::Face(top), held).unwrap();
    for f in [bottom, top] {
        b.add_attribute(
            EntityRef::Face(f),
            Attribute::long(10_008, 6, Behavior::Copy),
        )
        .unwrap();
    }
    let made = prism_end_move(&mut k, &mut b, &[top], 1.0)
        .unwrap()
        .unwrap();
    let carrying = |id: u64, value: i64| {
        made.face_list()
            .iter()
            .flat_map(|&f| made.entity_attributes(EntityRef::Face(f)))
            .filter(|(_, a)| a.attribute_id() == id)
            .inspect(|(_, a)| assert_eq!(a.value(), &AttributeValue::Long(value)))
            .map(|(h, _)| h)
            .collect::<Vec<_>>()
    };
    let shared = carrying(10_007, 5);
    assert_eq!(shared.len(), 2);
    assert_eq!(shared.first(), shared.last());
    let copied = carrying(10_008, 6);
    assert_eq!(copied.len(), 2);
    assert_ne!(copied.first(), copied.last());
}
