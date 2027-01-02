//! The plate layout maths' tests ([`crate::plate_layout`]): analytic values for each function, and
//! degenerate input (a NaN or zero direction, an empty loop, a zero radius) that returns without
//! panicking.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::det;
use crate::plate_layout::*;
use crate::prelude::*;
use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// The square from `(lo, lo)` to `(hi, hi)`, counter-clockwise from `(lo, lo)`.
fn square(lo: f64, hi: f64) -> Loop2 {
    let c = [v(lo, lo), v(hi, lo), v(hi, hi), v(lo, hi)];
    Loop2 {
        segs: c
            .iter()
            .zip(c.iter().cycle().skip(1))
            .map(|(&a, &b)| Seg2::Line { a, b })
            .collect(),
    }
}

fn along_x(width: f64, start: Option<f64>) -> Strip {
    Strip {
        dir: v(1.0, 0.0),
        side: 0.0,
        width,
        start,
    }
}

fn along_y(width: f64, start: Option<f64>) -> Strip {
    Strip {
        dir: v(0.0, 1.0),
        side: 0.0,
        width,
        start,
    }
}

const NAN: Vec2 = Vec2::new(f64::NAN, f64::NAN);

#[test]
fn collinear_corners_have_no_circle() {
    let (u, p0) = (Vec2::new(0.5, 0.75f64.sqrt()), Vec2::new(12.5, -40.0));
    let ps = [p0 - u * 260.0, p0, p0 + u * 260.0];
    assert_eq!(circle_fit(&ps), None);
}

#[test]
fn circle_fit_of_four_points_on_a_circle() {
    let ps = [v(10.0, 0.0), v(0.0, 10.0), v(-10.0, 0.0), v(0.0, -10.0)];
    assert_eq!(circle_fit(&ps), Some((v(0.0, 0.0), 10.0, 0.0)));
    assert_eq!(circle_fit(&[]), None);
    assert_eq!(circle_fit(&[NAN, v(1.0, 0.0), v(0.0, 1.0)]), None);
}

#[test]
fn meet_of_two_lines() {
    assert_eq!(
        lines_meet(v(0.0, 0.0), v(1.0, 0.0), v(5.0, -3.0), v(0.0, 1.0)),
        Some(v(5.0, 0.0))
    );
    assert_eq!(
        lines_meet(v(0.0, 0.0), v(1.0, 0.0), v(5.0, -3.0), v(-1.0, 0.0)),
        None
    );
    assert_eq!(
        lines_meet(v(0.0, 0.0), NAN, v(5.0, -3.0), v(0.0, 1.0)),
        None
    );
    assert_eq!(
        lines_meet(v(0.0, 0.0), v(0.0, 0.0), v(5.0, -3.0), v(0.0, 1.0)),
        None
    );
}

#[test]
fn angle_about_a_centre() {
    assert_eq!(angle_about(v(1.0, 1.0), v(1.0, 3.0)), FRAC_PI_2);
    assert_eq!(angle_about(v(1.0, 1.0), v(-1.0, 1.0)), PI);
    assert!(angle_about(NAN, v(1.0, 0.0)).is_nan());
}

#[test]
fn onto_circle_radially_and_along_a_direction() {
    let c = v(0.0, 0.0);
    let p = onto_circle(c, 10.0, v(3.0, 4.0), None).unwrap();
    assert!(p.distance(v(6.0, 8.0)) < 1e-12, "{p:?}");
    assert_eq!(
        onto_circle(c, 10.0, v(3.0, 0.0), Some(v(1.0, 0.0))),
        Some(v(10.0, 0.0))
    );
    assert_eq!(
        onto_circle(c, 10.0, v(-3.0, 0.0), Some(v(1.0, 0.0))),
        Some(v(-10.0, 0.0))
    );
    assert_eq!(onto_circle(c, 10.0, v(0.0, 20.0), Some(v(1.0, 0.0))), None);
    // Degenerate: a zero radius lands on the centre; a NaN direction misses.
    assert_eq!(onto_circle(c, 0.0, v(3.0, 4.0), None), Some(c));
    assert_eq!(onto_circle(c, 10.0, v(3.0, 4.0), Some(NAN)), None);
}

fn quarter(sweep: f64) -> Seg2 {
    Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 10.0,
        start: 0.0,
        sweep,
    }
}

#[test]
fn seg_distance_to_lines_and_arcs() {
    let arc = quarter(FRAC_PI_2);
    assert_eq!(seg_distance(&arc, v(20.0, 0.0)), 10.0);
    // Past the arc's start: to its end point (10, 0).
    let far = seg_distance(&arc, v(0.0, -5.0));
    assert_eq!(far, (det::powi(0.0 - 10.0, 2) + det::powi(-5.0, 2)).sqrt());
    assert_eq!(seg_distance(&arc, v(0.0, 0.0)), 10.0);
    let line = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 0.0),
    };
    assert_eq!(seg_distance(&line, v(5.0, 3.0)), 3.0);
    assert_eq!(seg_distance(&line, v(13.0, 4.0)), 5.0);
    // Degenerate: a point segment and a zero radius.
    let point = Seg2::Line {
        a: v(1.0, 1.0),
        b: v(1.0, 1.0),
    };
    assert_eq!(seg_distance(&point, v(4.0, 5.0)), 5.0);
    let zero = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 0.0,
        start: 0.0,
        sweep: FRAC_PI_2,
    };
    assert_eq!(seg_distance(&zero, v(3.0, 4.0)), 5.0);
}

#[test]
fn seg_length_tangent_and_piece() {
    let line = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(3.0, 4.0),
    };
    assert_eq!(seg_length(&line), 5.0);
    assert_eq!(seg_tangent(&line, 0.5), v(0.6, 0.8));
    assert_eq!(seg_length(&quarter(-FRAC_PI_2)), 5.0 * PI);
    let t = seg_tangent(&quarter(FRAC_PI_2), 0.0);
    assert!(t.distance(v(0.0, 1.0)) < 1e-15, "{t:?}");
    let t = seg_tangent(&quarter(-FRAC_PI_2), 0.0);
    assert!(t.distance(v(0.0, -1.0)) < 1e-15, "{t:?}");
    let ten = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 0.0),
    };
    assert_eq!(
        seg_piece(&ten, 0.25, 0.5),
        Seg2::Line {
            a: v(2.5, 0.0),
            b: v(5.0, 0.0)
        }
    );
    assert_eq!(seg_piece(&ten, 0.0, 1.0), ten);
    assert_eq!(
        seg_piece(&quarter(FRAC_PI_2), 0.5, 1.0),
        Seg2::Arc {
            center: v(0.0, 0.0),
            radius: 10.0,
            start: FRAC_PI_2 * 0.5,
            sweep: FRAC_PI_2 * 0.5
        }
    );
    // Degenerate: a point has no tangent, a zero radius no length.
    let point = Seg2::Line {
        a: v(1.0, 1.0),
        b: v(1.0, 1.0),
    };
    assert!(!seg_tangent(&point, 0.5).x.is_finite());
    let zero = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 0.0,
        start: 0.0,
        sweep: FRAC_PI_2,
    };
    assert_eq!(seg_length(&zero), 0.0);
    // A NaN parameter gives a NaN arc, not a panic; a curve comes back whole.
    assert!(matches!(
        seg_piece(&zero, f64::NAN, 0.5),
        Seg2::Arc { start, sweep, .. } if start.is_nan() && sweep.is_nan()
    ));
    let cubic = Seg2::Cubic {
        p0: v(0.0, 0.0),
        p1: v(1.0, 1.0),
        p2: v(2.0, 1.0),
        p3: v(3.0, 0.0),
    };
    assert_eq!(seg_piece(&cubic, 0.25, 0.5), cubic);
}

#[test]
fn line_crossings_of_lines_and_arcs() {
    let ten = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 0.0),
    };
    assert_eq!(line_crossings(&ten, v(4.0, 0.0), v(1.0, 0.0)), [0.4]);
    // Past its end, or at it: none.
    assert!(line_crossings(&ten, v(10.0, 0.0), v(1.0, 0.0)).is_empty());
    let circle = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 10.0,
        start: 0.0,
        sweep: TAU,
    };
    let ts = line_crossings(&circle, v(0.0, 5.0), v(0.0, 1.0));
    assert_eq!(ts.len(), 2, "{ts:?}");
    for (t, want) in ts.iter().zip([1.0 / 12.0, 5.0 / 12.0]) {
        assert!((t - want).abs() < 1e-12, "{ts:?}");
    }
    // Touching or missing the circle: none.
    assert!(line_crossings(&circle, v(0.0, 10.0), v(0.0, 1.0)).is_empty());
    assert!(line_crossings(&circle, v(0.0, 20.0), v(0.0, 1.0)).is_empty());
    // Degenerate: a zero radius and a NaN normal.
    let zero = Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 0.0,
        start: 0.0,
        sweep: TAU,
    };
    assert!(line_crossings(&zero, v(0.0, 0.0), v(0.0, 1.0)).is_empty());
    assert!(line_crossings(&ten, v(4.0, 0.0), NAN).is_empty());
}

#[test]
fn seg_cuts_drop_tiny_pieces() {
    let ten = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 0.0),
    };
    assert_eq!(
        seg_cuts(&ten, vec![0.5, 0.2]),
        [(0.0, 0.2), (0.2, 0.5), (0.5, 1.0)]
    );
    assert_eq!(seg_cuts(&ten, vec![0.5, 0.5]), [(0.0, 0.5), (0.5, 1.0)]);
    let point = Seg2::Line {
        a: v(1.0, 1.0),
        b: v(1.0, 1.0),
    };
    assert!(seg_cuts(&point, vec![0.5]).is_empty());
}

#[test]
fn strip_distance_lines_and_point() {
    let s = along_x(10.0, Some(0.0));
    assert_eq!(strip_distance(v(0.0, 20.0), &s), 15.0);
    assert_eq!(strip_distance(v(-3.0, 9.0), &s), 5.0);
    assert_eq!(strip_distance(v(5.0, 2.0), &s), 0.0);
    // Through: no start line.
    assert_eq!(strip_distance(v(-30.0, 2.0), &along_x(10.0, None)), 0.0);
    assert_eq!(
        strip_lines(&s),
        [
            (v(0.0, 5.0), v(0.0, 1.0)),
            (v(0.0, -5.0), v(0.0, -1.0)),
            (v(0.0, 0.0), v(-1.0, 0.0))
        ]
    );
    assert_eq!(strip_lines(&along_x(10.0, None)).len(), 2);
    let up = Strip {
        dir: v(0.0, 1.0),
        side: 2.0,
        width: 10.0,
        start: None,
    };
    assert_eq!(strip_point(&up, 3.0, 1.0), v(-3.0, 3.0));
    // Degenerate: a NaN direction.
    let nan = Strip { dir: NAN, ..s };
    // A NaN direction reads as on the strip (`max` drops the NaN): the caller checks directions.
    assert_eq!(strip_distance(v(0.0, 20.0), &nan), 0.0);
    assert!(
        strip_lines(&nan)
            .iter()
            .all(|(p, n)| !p.x.is_finite() && !n.x.is_finite())
    );
    assert!(!strip_point(&nan, 1.0, 1.0).x.is_finite());
}

#[test]
fn clip_half_plane_of_a_square() {
    let sq = square(0.0, 10.0);
    let half = clip_half_plane(&sq, v(5.0, 0.0), v(1.0, 0.0));
    assert!(half.is_closed(1e-9), "{half:?}");
    assert!((half.signed_area() - 50.0).abs() < 1e-12, "{half:?}");
    assert!(
        clip_half_plane(&sq, v(-1.0, 0.0), v(1.0, 0.0))
            .segs
            .is_empty()
    );
    // Degenerate: an empty loop, a zero normal.
    assert!(
        clip_half_plane(&Loop2::default(), v(5.0, 0.0), v(1.0, 0.0))
            .segs
            .is_empty()
    );
    // A zero normal has no side: the whole boundary is kept.
    assert_eq!(clip_half_plane(&sq, v(5.0, 0.0), v(0.0, 0.0)), sq);
}

const CUT: CornerCut = CornerCut {
    cutback: 1.0,
    max_angle: 170.0 * PI / 180.0,
    share: 0.45,
    sharp_angle: 0.0,
    sharp_cutback: 0.0,
};

#[test]
fn cut_corners_of_a_square() {
    let (cut, limited) = cut_corners(&square(0.0, 10.0), &CUT);
    assert!(!limited);
    assert_eq!(cut.segs.len(), 8, "{cut:?}");
    // Each corner loses a right triangle of legs √2.
    assert!((cut.signed_area() - 96.0).abs() < 1e-9, "{cut:?}");
    let (_, limited) = cut_corners(
        &square(0.0, 10.0),
        &CornerCut {
            cutback: 100.0,
            ..CUT
        },
    );
    assert!(limited);
    // Degenerate: an empty loop.
    assert_eq!(
        cut_corners(&Loop2::default(), &CUT),
        (Loop2::default(), false)
    );
}

fn arm(deg: f64, through: bool) -> Arm {
    let a = deg.to_radians();
    Arm {
        strip: Strip {
            dir: v(det::cos(a), det::sin(a)),
            side: 0.0,
            width: 100.0,
            start: (!through).then_some(0.0),
        },
        reach: 260.0,
    }
}

const SHAPE: OutlineShape = OutlineShape {
    arc: false,
    setback: 0.0,
    cut: CornerCut {
        cutback: 0.0,
        ..CUT
    },
};

const LIMITS: OutlineLimits = OutlineLimits {
    max_reach: 1500.0,
    arc_tolerance: 0.5,
    open: PI - 1e-6,
    min_gap: PI / 180.0,
    shallow_angle: 30.0 * PI / 180.0,
};

#[test]
fn plate_outline_of_a_t_joint() {
    let o = plate_outline(&[arm(0.0, true), arm(90.0, false)], &SHAPE, &LIMITS).unwrap();
    assert!(!o.arc_refused && !o.cutback_limited);
    assert_eq!(o.boundary.segs.len(), 3, "{o:?}");
    // The triangle (260, -50), (0, 260), (-260, -50).
    assert!((o.boundary.signed_area() - 80600.0).abs() < 1e-6, "{o:?}");
}

/// Arc edges with a gap over 120° (#32043's review): a chord through the joint and a brace at
/// 138.45°, reach 180, keep the one arc through the three corners that the corners sit on, as before
/// square ends, rather than straight edges with square ends.
#[test]
fn plate_outline_arc_over_a_wide_gap_keeps_its_circle() {
    let brace = det::atan2(344.9022, -389.1561).to_degrees();
    let arms = [arm(0.0, true), arm(brace, false)].map(|a| Arm { reach: 180.0, ..a });
    let o = plate_outline(&arms, &OutlineShape { arc: true, ..SHAPE }, &LIMITS).unwrap();
    assert!(!o.arc_refused, "{o:?}");
    let radii: Vec<f64> = o
        .boundary
        .segs
        .iter()
        .filter_map(|s| match s {
            Seg2::Arc { radius, .. } => Some(*radius),
            _ => None,
        })
        .collect();
    assert!(
        !radii.is_empty() && radii.iter().all(|r| (r - 184.977).abs() < 1e-3),
        "{o:?}"
    );
    assert!((o.boundary.signed_area() - 69374.17).abs() < 0.01, "{o:?}");
}

#[test]
fn plate_outline_refuses_members_too_close_and_no_plate() {
    assert_eq!(
        plate_outline(&[arm(0.0, true), arm(0.5, false)], &SHAPE, &LIMITS),
        Err(OutlineRefused::MembersTooClose)
    );
    // Degenerate: no arms, or a NaN direction, leave no plate.
    assert_eq!(
        plate_outline(&[], &SHAPE, &LIMITS),
        Err(OutlineRefused::NoPlate)
    );
    let mut nan = arm(90.0, false);
    nan.strip.dir = NAN;
    assert!(plate_outline(&[arm(0.0, true), nan], &SHAPE, &LIMITS).is_err());
}

#[test]
fn boundary_runs_on_a_strip() {
    let runs = boundary_runs(&[along_x(10.0, None)], &square(-10.0, 10.0));
    assert_eq!(runs.len(), 8, "{runs:?}");
    let on: Vec<f64> = runs
        .iter()
        .filter(|(_, on)| *on == Some(0))
        .map(|(s, _)| seg_length(s))
        .collect();
    assert_eq!(on, [10.0, 10.0]);
    let total: f64 = runs.iter().map(|(s, _)| seg_length(s)).sum();
    assert_eq!(total, 80.0);
    // Degenerate: an empty loop.
    assert!(boundary_runs(&[along_x(10.0, None)], &Loop2::default()).is_empty());
}

#[test]
fn overhang_pieces_of_a_strip() {
    let got = overhang_pieces(&[along_x(10.0, None)], &[20.0], &square(-10.0, 10.0), 0.5);
    assert_eq!(got.len(), 2, "{got:?}");
    for (member, seg, len) in &got {
        assert_eq!(*member, 0);
        assert!((len - 20.0).abs() < 1e-12, "{len}");
        assert!((seg.start().x + 10.0).abs() < 1e-12, "{seg:?}");
    }
    // Degenerate: no reaches, or a NaN direction.
    assert!(overhang_pieces(&[along_x(10.0, None)], &[], &square(-10.0, 10.0), 0.5).is_empty());
    let nan = Strip {
        dir: NAN,
        ..along_x(10.0, None)
    };
    assert!(overhang_pieces(&[nan], &[20.0], &square(-10.0, 10.0), 0.5).is_empty());
}

#[test]
fn hole_runs_keep_clear_of_the_edge_and_the_other_strip() {
    let runs = hole_runs(
        &along_x(10.0, None),
        0.0,
        -100.0,
        0.5,
        401,
        &square(-100.0, 100.0),
        10.0,
        &[along_y(20.0, None)],
        10.0,
        |_, _| true,
    );
    assert_eq!(runs, [(-90.0, -20.0), (20.0, 90.0)]);
    // Degenerate: an empty loop, or no samples.
    let none = hole_runs(
        &along_x(10.0, None),
        0.0,
        -100.0,
        0.5,
        401,
        &Loop2::default(),
        10.0,
        &[],
        10.0,
        |_, _| true,
    );
    assert!(none.is_empty());
    let none = hole_runs(
        &along_x(10.0, None),
        0.0,
        -100.0,
        0.5,
        0,
        &square(-100.0, 100.0),
        10.0,
        &[],
        10.0,
        |_, _| true,
    );
    assert!(none.is_empty());
}

#[test]
fn strip_contact_and_packer_pieces() {
    let sq = square(-100.0, 100.0);
    let on = strip_contact(&sq, &along_x(20.0, Some(0.0)));
    assert!((on.signed_area() - 2000.0).abs() < 1e-9, "{on:?}");
    let own = along_x(20.0, None);
    let ps = packer_pieces(&sq, &own, &[along_y(20.0, None)]);
    assert_eq!(ps.len(), 2, "{ps:?}");
    for p in &ps {
        assert!((p.signed_area() - 1800.0).abs() < 1e-9, "{p:?}");
    }
    let whole = packer_pieces(&sq, &own, &[]);
    assert_eq!(whole.len(), 1);
    assert!((whole[0].signed_area() - 4000.0).abs() < 1e-9);
    // Degenerate: an empty loop.
    assert!(strip_contact(&Loop2::default(), &own).segs.is_empty());
    assert!(packer_pieces(&Loop2::default(), &own, &[along_y(20.0, None)]).is_empty());
}

/// The plane through (1, 2, 3) tilted 30° about x: x = (1, 0, 0), y = (0, cos 30°, sin 30°).
fn tilted() -> Plane {
    let (s, c) = (0.5, 0.75f64.sqrt());
    Plane {
        origin: Vec3::new(1.0, 2.0, 3.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, c, s),
    }
}

/// The plane z = 50, x = (1, 0, 0), y = (0, 1, 0).
fn at_50() -> Plane {
    Plane {
        origin: Vec3::new(0.0, 0.0, 50.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    }
}

/// `q` through `m` as a column-major map with the translation in `m[3]`.
fn apply(m: &[[f64; 4]; 4], q: Vec3) -> Vec3 {
    let r = |i: usize| m[0][i] * q.x + m[1][i] * q.y + m[2][i] * q.z + m[3][i];
    Vec3::new(r(0), r(1), r(2))
}

#[test]
fn plane_point_and_to_local_round_trip_on_a_tilted_plane() {
    let p = tilted();
    let (s, c) = (0.5, 0.75f64.sqrt());
    let q = plane_point(&p, v(4.0, 6.0), 0.0);
    assert!(
        q.distance(Vec3::new(5.0, 2.0 + 6.0 * c, 3.0 + 6.0 * s)) < 1e-12,
        "{q:?}"
    );
    assert!(p.to_local(q).distance(v(4.0, 6.0)) < 1e-12);
    // 7 along the normal x × y = (0, -sin 30°, cos 30°): the same point in the plane, 7 above it.
    let up = plane_point(&p, v(4.0, 6.0), 7.0);
    assert!(
        (up - q).distance(Vec3::new(0.0, -7.0 * s, 7.0 * c)) < 1e-12,
        "{up:?}"
    );
    assert!(p.to_local(up).distance(v(4.0, 6.0)) < 1e-12);
    assert!((p.height(up) - 7.0).abs() < 1e-12);
    // Degenerate: a NaN point stays NaN, without panicking.
    assert!(plane_point(&p, v(f64::NAN, 0.0), 0.0).x.is_nan());
}

#[test]
fn plane_is_orthonormal_wants_unit_square_finite_axes() {
    assert!(plane_is_orthonormal(&tilted()));
    assert!(plane_is_orthonormal(&at_50()));
    let skew = Plane {
        y: Vec3::new(1.0, 0.0, 0.0),
        ..at_50()
    };
    let long = Plane {
        x: Vec3::new(2.0, 0.0, 0.0),
        ..at_50()
    };
    let nan = Plane {
        origin: Vec3::new(f64::NAN, 0.0, 0.0),
        ..at_50()
    };
    let zero = Plane {
        x: Vec3::ZERO,
        ..at_50()
    };
    for p in [skew, long, nan, zero] {
        assert!(!plane_is_orthonormal(&p), "{p:?}");
    }
}

#[test]
fn line_in_plane_gives_ends_and_direction() {
    let p = at_50();
    let (a, b, u) = line_in_plane(
        &p,
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(300.0, 300.0, 0.0),
        1e-6,
    )
    .unwrap();
    let c = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!((a, b), (v(0.0, 0.0), v(300.0, 300.0)));
    assert!(u.distance(v(c, c)) < 1e-15, "{u:?}");
    // On the tilted plane: the ends' coordinates in it.
    let t = tilted();
    let (pa, pb) = (
        plane_point(&t, v(-3.0, 1.0), 0.0),
        plane_point(&t, v(5.0, 1.0), 0.0),
    );
    let (a, b, u) = line_in_plane(&t, pa, pb, 1e-6).unwrap();
    assert!(a.distance(v(-3.0, 1.0)) < 1e-12 && b.distance(v(5.0, 1.0)) < 1e-12);
    assert!(u.distance(v(1.0, 0.0)) < 1e-15, "{u:?}");
    // A vertical line, one rising 1 in 300, no length, and degenerate ends.
    let up = line_in_plane(&p, Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0), 1e-6);
    assert_eq!(up, Err(LineInPlane::NotParallel));
    let rising = line_in_plane(&p, Vec3::ZERO, Vec3::new(300.0, 0.0, 1.0), 1e-6);
    assert_eq!(rising, Err(LineInPlane::NotParallel));
    let dot = Vec3::new(1.0, 2.0, 3.0);
    assert_eq!(
        line_in_plane(&p, dot, dot, 1e-6),
        Err(LineInPlane::NoLength)
    );
    let nan = Vec3::new(f64::NAN, 0.0, 0.0);
    assert_eq!(
        line_in_plane(&p, nan, dot, 1e-6),
        Err(LineInPlane::NoLength)
    );
}

#[test]
fn line_at_origin_tells_through_from_start_and_end() {
    let x = v(1.0, 0.0);
    assert_eq!(
        line_at_origin(v(-5.0, 0.0), v(5.0, 0.0), x, 0.5),
        Some((x, true))
    );
    assert_eq!(
        line_at_origin(v(0.2, 0.0), v(5.0, 0.0), x, 0.5),
        Some((x, false))
    );
    assert_eq!(
        line_at_origin(v(-5.0, 0.0), v(-0.2, 0.0), x, 0.5),
        Some((-x, false))
    );
    // Through but only 0.3 past one end: an end at it.
    assert_eq!(
        line_at_origin(v(-0.3, 0.0), v(5.0, 0.0), x, 0.5),
        Some((x, false))
    );
    // 1 beside the origin, ending 1 short of it, and degenerate input.
    assert_eq!(line_at_origin(v(-5.0, 1.0), v(5.0, 1.0), x, 0.5), None);
    assert_eq!(line_at_origin(v(1.0, 0.0), v(5.0, 0.0), x, 0.5), None);
    assert_eq!(line_at_origin(v(f64::NAN, 0.0), v(5.0, 0.0), x, 0.5), None);
    assert_eq!(
        line_at_origin(v(-5.0, 0.0), v(5.0, 0.0), v(f64::NAN, 0.0), 0.5),
        None
    );
    // A start at the origin with a far end not finite: none, not a branch.
    assert_eq!(line_at_origin(v(0.0, 0.0), v(f64::NAN, 0.0), x, 0.5), None);
    assert_eq!(line_at_origin(v(0.0, 0.0), v(5.0, 0.0), x, f64::NAN), None);
}

#[test]
fn member_frame_maps_the_world_into_the_member() {
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let m = member_frame(&at_50(), v(c, c));
    let q = apply(&m, Vec3::new(300.0 * c, 300.0 * c, 50.0));
    assert!(q.distance(Vec3::new(300.0, 0.0, 0.0)) < 1e-9, "{q:?}");
    // Its y is the left normal in the plane, its z the plane's normal.
    let q = apply(&m, Vec3::new(-c, c, 51.0));
    assert!(q.distance(Vec3::new(0.0, 1.0, 1.0)) < 1e-12, "{q:?}");
    // Degenerate: a NaN direction gives NaN entries, without panicking.
    assert!(member_frame(&at_50(), v(f64::NAN, 0.0))[0][0].is_nan());
}

#[test]
fn lifted_moves_a_plane_along_its_normal() {
    let up = lifted(&at_50(), 10.0);
    assert_eq!(up.origin, Vec3::new(0.0, 0.0, 60.0));
    assert_eq!((up.x, up.y), (at_50().x, at_50().y));
    // x × y = (0, -1, 0) on this wall.
    let wall = Plane {
        y: Vec3::new(0.0, 0.0, 1.0),
        ..at_50()
    };
    assert!(
        lifted(&wall, -5.0)
            .origin
            .distance(Vec3::new(0.0, 5.0, 50.0))
            < 1e-12
    );
    // Degenerate: a NaN height gives a NaN origin, without panicking.
    assert!(lifted(&at_50(), f64::NAN).origin.z.is_nan());
}

#[test]
fn meets_mean_and_lines_pass_near() {
    let x_axis = (v(-5.0, 0.0), v(5.0, 0.0), v(1.0, 0.0));
    let y_axis = (v(0.0, -5.0), v(0.0, 5.0), v(0.0, 1.0));
    assert_eq!(meets_mean(&[x_axis, y_axis]), Some(v(0.0, 0.0)));
    // Three lines meeting pairwise at (0, 0), (0, 3) and (3, 0): the mean of the three.
    let slant = (v(3.0, 0.0), v(0.0, 3.0), v(-1.0, 1.0) / 2f64.sqrt());
    let j = meets_mean(&[x_axis, y_axis, slant]).unwrap();
    assert!(j.distance(v(1.0, 1.0)) < 1e-12, "{j:?}");
    assert!(lines_pass_near(&[x_axis, y_axis], v(0.3, -0.4), 0.5));
    assert!(!lines_pass_near(&[x_axis, y_axis], v(0.6, 0.0), 0.5));
    // Degenerate: parallel lines only, none, and a NaN point.
    let above = (v(-5.0, 1.0), v(5.0, 1.0), v(1.0, 0.0));
    assert_eq!(meets_mean(&[x_axis, above]), None);
    assert_eq!(meets_mean(&[]), None);
    assert!(!lines_pass_near(&[x_axis], v(f64::NAN, 0.0), 0.5));
}

#[test]
fn any_pair_within_checks_every_pair() {
    let ps = [v(0.0, 0.0), v(30.0, 0.0), v(30.0, 22.0)];
    assert!(any_pair_within(&ps, 22.0));
    assert!(!any_pair_within(&ps, 21.9));
    assert!(!any_pair_within(&ps[..1], 1e9));
    // Degenerate: no points, and a NaN one.
    assert!(!any_pair_within(&[], 1.0));
    assert!(!any_pair_within(&[v(f64::NAN, 0.0), v(0.0, 0.0)], 1.0));
}

#[test]
fn circle_loops_are_one_clockwise_arc_each() {
    let ls = circle_loops(&[v(1.0, 2.0), v(-3.0, 4.0)], 11.0);
    assert_eq!(ls.len(), 2);
    for (l, c) in ls.iter().zip([v(1.0, 2.0), v(-3.0, 4.0)]) {
        assert_eq!(
            l.segs,
            [Seg2::Arc {
                center: c,
                radius: 11.0,
                start: 0.0,
                sweep: -TAU
            }]
        );
        assert!((l.signed_area() + PI * 121.0).abs() < 1e-9, "{l:?}");
    }
    assert!(circle_loops(&[], 11.0).is_empty());
    // Degenerate: a zero, negative or NaN radius gives no loops.
    for r in [0.0, -1.0, f64::NAN] {
        assert!(circle_loops(&[v(0.0, 0.0)], r).is_empty(), "{r}");
    }
}

/// A line from `a` to `b` with its unit direction, as [`line_meets_inside`] takes it.
fn line(a: Vec2, b: Vec2) -> (Vec2, Vec2, Vec2) {
    (a, b, (b - a) * (1.0 / (b - a).length()))
}

#[test]
fn line_meets_inside_gives_meets_on_both_lines_or_just_past_an_end() {
    // Two crossing segments meet at their crossing point.
    let x = line_meets_inside(
        &[
            line(v(-5.0, 1.0), v(5.0, 1.0)),
            line(v(2.0, -4.0), v(2.0, 6.0)),
        ],
        0.1,
    );
    assert_eq!(x, [v(2.0, 1.0)]);
    // A meet at an end, or past one by less than `tol`, is a meet; past it by more is not.
    let near_end = [
        line(v(0.0, 0.0), v(10.0, 0.0)),
        line(v(10.05, -5.0), v(10.05, 5.0)),
    ];
    assert_eq!(line_meets_inside(&near_end, 0.1), [v(10.05, 0.0)]);
    assert!(line_meets_inside(&near_end, 0.01).is_empty());
    let on_end = [
        line(v(0.0, 0.0), v(10.0, 0.0)),
        line(v(4.0, 0.0), v(4.0, 5.0)),
    ];
    assert_eq!(line_meets_inside(&on_end, 0.1), [v(4.0, 0.0)]);
    // Two branches starting 0.4 short of where their lines meet, pointing away.
    let apart = [
        line(v(0.4, 0.0), v(300.0, 0.0)),
        line(v(0.0, 0.4), v(0.0, 300.0)),
    ];
    assert_eq!(line_meets_inside(&apart, 0.5), [v(0.0, 0.0)]);
    assert!(line_meets_inside(&apart, 0.3).is_empty());
    // Segments whose lines meet beyond them don't cross.
    let short = [
        line(v(0.0, 0.0), v(1.0, 0.0)),
        line(v(4.0, -1.0), v(4.0, 1.0)),
    ];
    assert!(line_meets_inside(&short, 0.1).is_empty());
    // Every pair, in order: three lines of a triangle's sides extended.
    let three = [
        line(v(-10.0, 0.0), v(10.0, 0.0)),
        line(v(-1.0, -10.0), v(-1.0, 10.0)),
        line(v(3.0, -10.0), v(3.0, 10.0)),
    ];
    assert_eq!(line_meets_inside(&three, 0.1), [v(-1.0, 0.0), v(3.0, 0.0)]);
    // Degenerate: parallel lines, no lines, a NaN direction.
    let parallel = [
        line(v(0.0, 0.0), v(10.0, 0.0)),
        line(v(0.0, 1.0), v(10.0, 1.0)),
    ];
    assert!(line_meets_inside(&parallel, 0.1).is_empty());
    assert!(line_meets_inside(&[], 0.1).is_empty());
    let nan = (v(-5.0, 1.0), v(5.0, 1.0), v(f64::NAN, 0.0));
    assert!(line_meets_inside(&[nan, line(v(2.0, -4.0), v(2.0, 6.0))], 0.1).is_empty());
}

#[test]
fn lines_near_finds_every_segment_through_a_point() {
    // A star of 7 lines through (3, 4): all 7, in order.
    let c = v(3.0, 4.0);
    let star: Vec<(Vec2, Vec2)> = (0..7)
        .map(|k| {
            let d = Vec2::new(det::cos(f64::from(k) * 0.4), det::sin(f64::from(k) * 0.4));
            (c - d * 10.0, c + d * 10.0)
        })
        .collect();
    assert_eq!(lines_near(&star, c, 1e-6), [0, 1, 2, 3, 4, 5, 6]);
    // As segments: one ending short of the point is not near it; one ending at it is.
    let segs = [
        (v(0.0, 0.0), v(10.0, 0.0)),
        (v(5.0, 1.0), v(5.0, 9.0)),
        (v(5.0, 0.05), v(5.0, 9.0)),
        (v(-5.0, 0.0), v(5.0, 0.0)),
    ];
    assert_eq!(lines_near(&segs, v(5.0, 0.0), 0.1), [0, 2, 3]);
    // Degenerate: no lines, a NaN point, a zero-length line at the point.
    assert!(lines_near(&[], c, 0.1).is_empty());
    assert!(lines_near(&star, v(f64::NAN, 0.0), 0.1).is_empty());
    assert_eq!(lines_near(&[(c, c)], c, 0.1), [0]);
}

#[test]
fn distances_to_measures_each_point() {
    let d = distances_to(&[v(3.0, 4.0), v(0.0, 0.0), v(-6.0, 8.0)], v(0.0, 0.0));
    assert_eq!(d, [5.0, 0.0, 10.0]);
    assert!(distances_to(&[], v(1.0, 1.0)).is_empty());
    // Degenerate: a NaN point's distance is NaN; nothing panics.
    assert!(distances_to(&[v(f64::NAN, 0.0)], v(0.0, 0.0))[0].is_nan());
}

#[test]
fn bore_point_sits_on_the_bore_half_way_through_the_depth() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let p = bore_point(Vec3::new(0.0, 0.0, 0.0), z, 5.0, (0.0, 10.0)).expect("a point");
    assert!((p.z - 5.0).abs() <= 1e-12, "{p:?}");
    assert!((det::hypot(p.x, p.y) - 5.0).abs() <= 1e-12, "{p:?}");
    // Down a tilted axis from an offset origin: still `radius` off the axis, half way along it.
    let (o, d) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, -0.8));
    let p = bore_point(o, d, 2.0, (4.0, 6.0)).expect("a point");
    let along = (p - o).dot(d);
    assert!((along - 5.0).abs() <= 1e-12, "{p:?}");
    assert!(((p - o - d * along).length() - 2.0).abs() <= 1e-12, "{p:?}");
    // Degenerate: a zero or NaN direction gives no point.
    assert_eq!(
        bore_point(o, Vec3::new(0.0, 0.0, 0.0), 5.0, (0.0, 10.0)),
        None
    );
    assert_eq!(
        bore_point(o, Vec3::new(f64::NAN, 0.0, 1.0), 5.0, (0.0, 10.0)),
        None
    );
}

#[test]
fn hole_runs_take_the_callers_test_too() {
    let runs = hole_runs(
        &along_x(10.0, None),
        0.0,
        -100.0,
        0.5,
        401,
        &square(-100.0, 100.0),
        10.0,
        &[],
        10.0,
        |along, _| along >= 0.0,
    );
    assert_eq!(runs, [(0.0, 90.0)]);
}

#[test]
fn plate_outline_of_a_butt_joint_is_a_rectangle() {
    let o = plate_outline(&[arm(0.0, false), arm(180.0, false)], &SHAPE, &LIMITS).unwrap();
    assert!(!o.arc_refused);
    assert_eq!(o.boundary.segs.len(), 4, "{o:?}");
    assert!(
        (o.boundary.signed_area() - 520.0 * 100.0).abs() < 1e-6,
        "{o:?}"
    );
    let arc = OutlineShape { arc: true, ..SHAPE };
    assert!(
        plate_outline(&[arm(0.0, false), arm(180.0, false)], &arc, &LIMITS)
            .unwrap()
            .arc_refused
    );
}

#[test]
fn cut_corners_cuts_sharp_corners_by_their_own_cut_back() {
    // The right triangle (0, 0), (10, 0), (0, 10): two 45° corners and one 90° corner.
    let c = [v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0)];
    let tri = Loop2 {
        segs: c
            .iter()
            .zip(c.iter().cycle().skip(1))
            .map(|(&a, &b)| Seg2::Line { a, b })
            .collect(),
    };
    let sharp = CornerCut {
        cutback: 0.0,
        sharp_angle: 60.0 * PI / 180.0,
        sharp_cutback: 0.5,
        ..CUT
    };
    let (cut, limited) = cut_corners(&tri, &sharp);
    assert!(!limited);
    // Only the two 45° corners are cut: a triangle becomes a pentagon.
    assert_eq!(cut.segs.len(), 5, "{cut:?}");
    assert!(cut.signed_area() < 50.0);
}

#[test]
fn shared_end_finds_a_collinear_butt_joint() {
    let x = v(1.0, 0.0);
    let left = (v(-10.0, 0.0), v(0.0, 0.0), x);
    let right = (v(0.2, 0.0), v(10.0, 0.0), x);
    let j = shared_end(&[left, right], 0.5).unwrap();
    assert!(j.distance(v(0.1, 0.0)) < 1e-15, "{j:?}");
    // Ends 1 apart, and side by side: no shared end.
    let apart = (v(1.0, 0.0), v(10.0, 0.0), x);
    assert_eq!(shared_end(&[left, apart], 0.5), None);
    let beside = (v(-10.0, 3.0), v(0.0, 3.0), x);
    assert_eq!(shared_end(&[left, beside], 0.5), None);
    // Degenerate: no lines, and a NaN end.
    assert_eq!(shared_end(&[], 0.5), None);
    let nan = (v(f64::NAN, 0.0), v(10.0, 0.0), x);
    assert_eq!(shared_end(&[left, nan], 0.5), None);
}

fn seg_line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line {
        a: v(a.0, a.1),
        b: v(b.0, b.1),
    }
}

#[test]
fn join_mitres_a_square_corner_along_its_bisector() {
    let (a, b) = (
        seg_line((-10.0, 0.0), (0.0, 0.0)),
        seg_line((0.0, 0.0), (0.0, 10.0)),
    );
    // The plate on the left: the convex corner's mitre points into it, √2 long, so the point `w`
    // in from both edges is the corner plus `w m`.
    let Some(BevelJoin::Mitre(m)) = bevel_join(&a, &b, 1.0, 1.0, 1e-6) else {
        panic!("not a mitre");
    };
    assert!((m.length() - 2f64.sqrt()).abs() <= 1e-12, "{m:?}");
    assert!((m - v(-1.0, 1.0)).length() <= 1e-12, "{m:?}");
    // The plate on the right: a reflex corner, its mitre's reach (1) under either piece's length.
    assert_eq!(
        bevel_join(&a, &b, -1.0, 1.0, 1e-6),
        Some(BevelJoin::Mitre(v(1.0, -1.0)))
    );
    // Reaching past the shorter piece, it ends square.
    assert_eq!(
        bevel_join(&a, &b, -1.0, 20.0, 1e-6),
        Some(BevelJoin::Square)
    );
    // A corner touching an arc ends square.
    assert_eq!(
        bevel_join(&a, &quarter(FRAC_PI_2), 1.0, 1.0, 1e-6),
        Some(BevelJoin::Square)
    );
}

#[test]
fn join_refuses_a_hairpin() {
    let (a, b) = (
        seg_line((0.0, 0.0), (10.0, 0.0)),
        seg_line((10.0, 0.0), (0.0, 0.0)),
    );
    assert_eq!(bevel_join(&a, &b, 1.0, 1.0, 1e-6), None);
    // Degenerate: a piece of no length, or a NaN end, has no tangent.
    let point = seg_line((10.0, 0.0), (10.0, 0.0));
    assert_eq!(bevel_join(&a, &point, 1.0, 1.0, 1e-6), None);
    let nan = seg_line((10.0, 0.0), (f64::NAN, 5.0));
    assert_eq!(bevel_join(&a, &nan, 1.0, 1.0, 1e-6), None);
}

#[test]
fn joined_merges_collinear_lines_and_arcs_of_one_circle() {
    let lines = [
        seg_line((0.0, 0.0), (1.0, 0.0)),
        seg_line((1.0, 0.0), (3.0, 0.0)),
    ];
    assert_eq!(
        joined_pieces(&lines),
        vec![seg_line((0.0, 0.0), (3.0, 0.0))]
    );
    let arc = |start: f64, sweep: f64| Seg2::Arc {
        center: v(0.0, 0.0),
        radius: 5.0,
        start,
        sweep,
    };
    assert_eq!(
        joined_pieces(&[arc(0.0, 0.5), arc(0.5, 0.25)]),
        vec![arc(0.0, 0.75)]
    );
    // A turn, or an arc back the other way, stays two pieces.
    let turn = [
        seg_line((0.0, 0.0), (1.0, 0.0)),
        seg_line((1.0, 0.0), (1.0, 1.0)),
    ];
    assert_eq!(joined_pieces(&turn), turn.to_vec());
    assert_eq!(joined_pieces(&[arc(0.0, 0.5), arc(0.5, -0.25)]).len(), 2);
    // Degenerate: no pieces give none.
    assert!(joined_pieces(&[]).is_empty());
}

#[test]
fn wedge_triangle_is_counter_clockwise_with_half_its_legs_area() {
    for (land, face, edge, inner) in [
        (-8.0, 0.0, 0.0, 8.0),
        (-8.0, 0.0, 0.0, -8.0),
        (-2.0, -10.0, 50.0, 42.0),
        (-2.0, -10.0, 50.0, 58.0),
    ] {
        let t = wedge_triangle(land, face, edge, inner);
        assert_eq!(t.segs.len(), 3);
        let want = 0.5 * f64::abs(face - land) * f64::abs(inner - edge);
        assert!((t.signed_area() - want).abs() <= 1e-12, "{t:?}");
    }
    // Degenerate: a bevel of no width is a triangle of no area.
    assert!(wedge_triangle(-8.0, 0.0, 3.0, 3.0).signed_area().abs() <= 1e-12);
}

#[test]
fn upright_stands_a_plane_on_a_direction() {
    let p = upright_plane(&at_50(), v(4.0, 5.0), v(0.0, 1.0));
    assert_eq!(p.origin, Vec3::new(4.0, 5.0, 50.0));
    assert_eq!(p.x, Vec3::new(0.0, 1.0, 0.0));
    assert_eq!(p.y, Vec3::new(0.0, 0.0, 1.0));
    assert!(plane_is_orthonormal(&upright_plane(
        &tilted(),
        v(1.0, 2.0),
        v(0.6, 0.8)
    )));
    // Degenerate: a zero direction gives a plane that is not orthonormal; nothing panics.
    assert!(!plane_is_orthonormal(&upright_plane(
        &at_50(),
        v(1.0, 1.0),
        v(0.0, 0.0)
    )));
}

#[test]
fn line_tool_sections_end_square_or_on_the_mitre() {
    let (a, b) = (v(0.0, 0.0), v(30.0, 0.0));
    let [s, e] = line_tool_sections(
        &at_50(),
        a,
        b,
        BevelJoin::Square,
        BevelJoin::Square,
        -8.0,
        0.0,
        8.0,
        1.0,
    )
    .expect("two sections");
    // Square ends: each section's x across the edge into the plate, y the plane's normal.
    assert_eq!(s.plane.origin, Vec3::new(0.0, 0.0, 50.0));
    assert_eq!(e.plane.origin, Vec3::new(30.0, 0.0, 50.0));
    for t in [&s, &e] {
        assert_eq!(t.plane.x, Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(t.plane.y, Vec3::new(0.0, 0.0, 1.0));
        assert!((t.profile.signed_area() - 32.0).abs() <= 1e-12, "{t:?}");
    }
    // A mitre of (−1, 1) at the end: its section runs along the bisector, √2 times as wide.
    let [_, e] = line_tool_sections(
        &at_50(),
        a,
        b,
        BevelJoin::Square,
        BevelJoin::Mitre(v(-1.0, 1.0)),
        -8.0,
        0.0,
        8.0,
        1.0,
    )
    .expect("two sections");
    let h = 0.5f64.sqrt();
    assert!(
        (e.plane.x - Vec3::new(-h, h, 0.0)).length() <= 1e-12,
        "{e:?}"
    );
    assert!(
        (e.profile.signed_area() - 0.5 * 8.0 * 8.0 * 2f64.sqrt()).abs() <= 1e-9,
        "{e:?}"
    );
    // Degenerate: a line of no length has no sections.
    assert!(
        line_tool_sections(
            &at_50(),
            a,
            a,
            BevelJoin::Square,
            BevelJoin::Square,
            -8.0,
            0.0,
            8.0,
            1.0
        )
        .is_none()
    );
}

#[test]
fn arc_tool_section_stands_radially_at_the_arc_s_higher_end() {
    let s = arc_tool_section(
        &at_50(),
        v(0.0, 0.0),
        50.0,
        0.0,
        FRAC_PI_2,
        -8.0,
        0.0,
        8.0,
        1.0,
    )
    .expect("a section");
    assert_eq!(s.plane.origin, Vec3::new(0.0, 0.0, 50.0));
    assert!(
        (s.plane.x - Vec3::new(0.0, 1.0, 0.0)).length() <= 1e-12,
        "{s:?}"
    );
    // The plate toward the centre: the bevel reaches in from the radius to 42.
    assert!((s.profile.signed_area() - 32.0).abs() <= 1e-12, "{s:?}");
    let xs: Vec<f64> = s.profile.segs.iter().map(|q| q.start().x).collect();
    assert!(xs.contains(&50.0) && xs.contains(&42.0), "{xs:?}");
    // The plate away from the centre: out to 58.
    let s = arc_tool_section(
        &at_50(),
        v(0.0, 0.0),
        50.0,
        0.0,
        FRAC_PI_2,
        -8.0,
        0.0,
        8.0,
        -1.0,
    )
    .expect("a section");
    assert!(s.profile.segs.iter().any(|q| q.start().x == 58.0), "{s:?}");
    // Degenerate: an arc no wider than the bevel, with the plate toward its centre, has none.
    assert!(arc_tool_section(&at_50(), v(0.0, 0.0), 5.0, 0.0, PI, -8.0, 0.0, 8.0, 1.0).is_none());
    assert!(arc_tool_section(&at_50(), v(0.0, 0.0), 0.0, 0.0, PI, -8.0, 0.0, 8.0, 1.0).is_none());
}

#[test]
fn seg_points_give_line_ends_and_sample_arcs() {
    let center = v(10.0, 100.0);
    let arc = Seg2::Arc {
        center,
        radius: 100.0,
        start: -FRAC_PI_2,
        sweep: FRAC_PI_2,
    };
    let segs = [seg_line((0.0, 0.0), (10.0, 0.0)), arc];
    let pts = seg_points(&tilted(), &segs, 0.5, 10_000).expect("points");
    // Steps of at most 2 acos(1 - 0.5/100) = 0.2002 rad: 8 over the quarter turn.
    assert_eq!(pts.len(), 10, "{pts:?}");
    let at = |x, y| plane_point(&tilted(), v(x, y), 0.0);
    assert_eq!(pts[0], at(0.0, 0.0));
    assert_eq!(pts[1], at(10.0, 0.0));
    assert_eq!(pts[9], at(110.0, 100.0));
    for w in pts[1..].windows(2) {
        let (a, b) = (tilted().to_local(w[0]), tilted().to_local(w[1]));
        assert!((a.distance(center) - 100.0).abs() < 1e-9);
        let sag = 100.0 - ((a + b) * 0.5).distance(center);
        assert!((0.0..=0.5).contains(&sag), "{sag}");
    }
    // Over the cap, or a huge radius's step of almost none: none.
    assert!(seg_points(&tilted(), &segs, 0.5, 9).is_none());
    let huge = Seg2::Arc {
        center,
        radius: 1e9,
        start: 0.0,
        sweep: TAU,
    };
    assert!(seg_points(&tilted(), &[huge], 0.5, 10_000).is_none());
    // A NaN radius (the caller's to refuse) gives points, not a panic.
    let nan = Seg2::Arc {
        center,
        radius: f64::NAN,
        start: 0.0,
        sweep: 1.0,
    };
    assert!(seg_points(&tilted(), &[nan], 0.5, 10_000).is_some());
    // Degenerate: no pieces give no points.
    assert_eq!(seg_points(&tilted(), &[], 0.5, 10_000), Some(Vec::new()));
}

#[test]
fn seg_midpoints_lie_in_the_middle_of_each_piece() {
    let segs = [seg_line((0.0, 0.0), (10.0, 0.0)), quarter(FRAC_PI_2)];
    let pts = seg_midpoints(&tilted(), &segs);
    assert_eq!(pts.len(), 2);
    for (q, s) in pts.iter().zip(&segs) {
        assert_eq!(*q, plane_point(&tilted(), s.point_at(0.5), 0.0));
    }
    assert!(seg_midpoints(&tilted(), &[]).is_empty());
}

/// A branch along x, mitred at the joint end: the mitre is its only joint end, and its far end is
/// 100 out. A through member has none; an empty face set has none and no far end.
#[test]
fn face_joint_ends_find_the_mitre_edge_only() {
    let c = [v(0.0, -5.0), v(100.0, -5.0), v(100.0, 5.0), v(10.0, 5.0)];
    let mitred = Loop2 {
        segs: c
            .iter()
            .zip(c.iter().cycle().skip(1))
            .map(|(&a, &b)| Seg2::Line { a, b })
            .collect(),
    };
    let mitre = Seg2::Line {
        a: v(10.0, 5.0),
        b: v(0.0, -5.0),
    };
    let branch = along_x(10.0, Some(0.0));
    assert_eq!(
        face_joint_ends(&branch, std::slice::from_ref(&mitred), 1e-2),
        (vec![mitre], 100.0)
    );
    // Clockwise, the same edge still faces the joint.
    let cw = Loop2 {
        segs: mitred
            .segs
            .iter()
            .rev()
            .map(crate::profile::Seg2Geom::reversed)
            .collect(),
    };
    assert_eq!(
        face_joint_ends(&branch, &[cw], 1e-2).0,
        vec![Seg2::Line {
            a: v(0.0, -5.0),
            b: v(10.0, 5.0)
        }]
    );
    assert_eq!(
        face_joint_ends(&along_x(10.0, None), &[mitred], 1e-2),
        (Vec::new(), 100.0)
    );
    assert_eq!(
        face_joint_ends(&branch, &[], 1e-2),
        (Vec::new(), f64::NEG_INFINITY)
    );
    let nan = Strip { dir: NAN, ..branch };
    assert!(
        face_joint_ends(&nan, &[square(0.0, 1.0)], 1e-2)
            .0
            .is_empty()
    );
}

/// A face cut at 45° at its far end: the cut is a branch's only far end, a through member's square
/// near end is one too, and the seam of a face in two pieces is none.
#[test]
fn face_far_ends_find_the_cuts_away_from_the_joint() {
    let face = |c: &[(f64, f64)]| Loop2 {
        segs: c
            .iter()
            .zip(c.iter().cycle().skip(1))
            .map(|(&a, &b)| seg_line(a, b))
            .collect(),
    };
    let whole = face(&[(0.0, -5.0), (100.0, -5.0), (90.0, 5.0), (0.0, 5.0)]);
    let cut = seg_line((100.0, -5.0), (90.0, 5.0));
    let near = seg_line((0.0, 5.0), (0.0, -5.0));
    let (branch, through) = (along_x(10.0, Some(0.0)), along_x(10.0, None));
    assert_eq!(
        face_far_ends(&branch, std::slice::from_ref(&whole), 1e-2),
        vec![cut]
    );
    assert_eq!(face_far_ends(&through, &[whole], 1e-2), vec![cut, near]);
    let pieces = [
        face(&[(0.0, -5.0), (50.0, -5.0), (50.0, 5.0), (0.0, 5.0)]),
        face(&[(50.0, -5.0), (100.0, -5.0), (90.0, 5.0), (50.0, 5.0)]),
    ];
    assert_eq!(face_far_ends(&branch, &pieces, 1e-2), vec![cut]);
    assert_eq!(face_far_ends(&through, &pieces, 1e-2), vec![near, cut]);
    assert!(face_far_ends(&branch, &[], 1e-2).is_empty());
}

/// A loop's box takes a line's ends and an arc's whole circle; an empty loop has none. Boxes a
/// little apart meet within a tolerance that spans the gap.
#[test]
fn loop_boxes_and_their_overlap() {
    let b = loop_box(&square(0.0, 2.0));
    assert_eq!(
        b,
        Some(crate::Aabb2 {
            min: v(0.0, 0.0),
            max: v(2.0, 2.0)
        })
    );
    let arc = Loop2 {
        segs: vec![Seg2::Arc {
            center: v(5.0, 0.0),
            radius: -1.0,
            start: 0.0,
            sweep: FRAC_PI_2,
        }],
    };
    assert_eq!(
        loop_box(&arc),
        Some(crate::Aabb2 {
            min: v(4.0, -1.0),
            max: v(6.0, 1.0)
        })
    );
    assert_eq!(loop_box(&Loop2 { segs: Vec::new() }), None);
    let near = loop_box(&square(2.5, 3.0));
    let (a, n) = (b.unwrap_or_default(), near.unwrap_or_default());
    assert!(!boxes_overlap(&a, &n, 0.1));
    assert!(boxes_overlap(&a, &n, 0.5));
    assert!(boxes_overlap(&n, &a, 0.5));
    let nan = crate::Aabb2 { min: NAN, max: NAN };
    assert!(!boxes_overlap(&a, &nan, 1.0));
}

#[test]
fn outside_convex_leaves_what_the_polygon_does_not_hold() {
    let area = |parts: &[Loop2]| parts.iter().map(Loop2::signed_area).sum::<f64>();
    let corners = |lo: f64, hi: f64| [v(lo, lo), v(hi, lo), v(hi, hi), v(lo, hi)];
    let ten = square(0.0, 10.0);
    // A square hole in the middle: 100 - 16, in four parts.
    let round = outside_convex(&ten, &corners(3.0, 7.0), 0.0);
    assert_eq!(round.len(), 4);
    assert!((area(&round) - 84.0).abs() < 1e-9);
    // Half a millimetre wider each way: 100 - 25.
    let wider = outside_convex(&ten, &corners(3.0, 7.0), 0.5);
    assert!((area(&wider) - 75.0).abs() < 1e-9);
    // Over one corner of the square, and clear of it.
    let corner = outside_convex(&ten, &corners(6.0, 14.0), 0.0);
    assert!((area(&corner) - 84.0).abs() < 1e-9);
    let clear = outside_convex(&ten, &corners(20.0, 24.0), 0.0);
    assert!((area(&clear) - 100.0).abs() < 1e-9);
    // Held by the polygon, edges on edges: nothing is left.
    assert!(outside_convex(&ten, &corners(0.0, 10.0), 0.0).is_empty());
    assert!(outside_convex(&ten, &corners(-1.0, 11.0), 0.0).is_empty());
    // No polygon holds nothing.
    assert!((area(&outside_convex(&ten, &corners(3.0, 7.0)[..2], 0.0)) - 100.0).abs() < 1e-9);
}

#[test]
fn inside_convex_leaves_what_the_polygon_holds() {
    let corners = |lo: f64, hi: f64| [v(lo, lo), v(hi, lo), v(hi, hi), v(lo, hi)];
    let ten = square(0.0, 10.0);
    let area = |corners: &[Vec2], margin: f64| inside_convex(&ten, corners, margin).signed_area();
    assert!((area(&corners(3.0, 7.0), 0.0) - 16.0).abs() < 1e-9);
    // Half a millimetre wider each way, and narrower.
    assert!((area(&corners(3.0, 7.0), 0.5) - 25.0).abs() < 1e-9);
    assert!((area(&corners(3.0, 7.0), -0.5) - 9.0).abs() < 1e-9);
    // Over one corner of the square, clear of it, and touching it at a corner.
    assert!((area(&corners(6.0, 14.0), 0.0) - 16.0).abs() < 1e-9);
    assert!(
        inside_convex(&ten, &corners(20.0, 24.0), 0.0)
            .segs
            .is_empty()
    );
    assert!(
        inside_convex(&ten, &corners(10.0, 24.0), 0.0)
            .segs
            .is_empty()
    );
    assert!(
        inside_convex(&ten, &corners(3.0, 7.0)[..2], 0.0)
            .segs
            .is_empty()
    );
}

#[test]
fn distances_off_a_line_are_square_to_it() {
    let off = distances_off_line(
        &[v(0.0, 0.0), v(5.0, 0.0), v(7.0, 1.0)],
        v(0.0, 0.0),
        v(4.0, 3.0),
    );
    // Off the line 3x = 4y: 0, 15/5 and 17/5.
    assert!(
        off.len() == 3
            && off
                .iter()
                .zip([0.0, 3.0, 3.4])
                .all(|(got, want)| (got - want).abs() < 1e-12),
        "{off:?}"
    );
    assert!(distances_off_line(&[v(1.0, 1.0)], v(2.0, 2.0), v(2.0, 2.0)).is_empty());
}

/// Seen up the y axis: a line across it 3 below; a line at 45 degrees, whose closest point to
/// (4, 0) is (2, 2); the upper half of a circle of radius 5, whose closest point to (6, 8) is
/// (3, 4). A point on the segment is 0 from it, and past a line's end the end is the closest.
#[test]
fn the_closest_point_of_a_segment_is_measured_along_a_direction() {
    let up = v(0.0, 1.0);
    let across = Seg2::Line {
        a: v(-10.0, -3.0),
        b: v(10.0, -3.0),
    };
    let slant = Seg2::Line {
        a: v(0.0, 0.0),
        b: v(10.0, 10.0),
    };
    let arc = Seg2::Arc {
        center: Vec2::ZERO,
        radius: 5.0,
        start: 0.0,
        sweep: PI,
    };
    for (seg, p, dir, want) in [
        (&across, v(1.0, 0.0), up, -3.0),
        (&across, v(1.0, 0.0), -up, 3.0),
        (&across, v(1.0, 0.0), v(1.0, 0.0), 0.0),
        (&across, v(1.0, -3.0), up, 0.0),
        (&across, v(14.0, 0.0), v(1.0, 0.0), -4.0),
        (&slant, v(4.0, 0.0), up, 2.0),
        (&slant, v(4.0, 0.0), v(1.0, 0.0), -2.0),
        (&arc, v(6.0, 8.0), up, -4.0),
        (&arc, v(6.0, 8.0), v(1.0, 0.0), -3.0),
        (&arc, v(0.0, 5.0), up, 0.0),
    ] {
        let got = seg_closest_along(seg, p, dir);
        assert!(
            (got - want).abs() < 1e-12,
            "{seg:?} from {p:?} along {dir:?}: {got}"
        );
    }
}
