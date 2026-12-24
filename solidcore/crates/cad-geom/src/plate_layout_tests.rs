//! The plate layout maths' tests ([`crate::plate_layout`]): analytic values for each function, and
//! degenerate input (a NaN or zero direction, an empty loop, a zero radius) that returns without
//! panicking.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::det;
use crate::plate_layout::*;
use crate::prelude::*;
use cad_values::{Loop2, Seg2, Vec2};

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
};

#[test]
fn plate_outline_of_a_t_joint() {
    let o = plate_outline(&[arm(0.0, true), arm(90.0, false)], &SHAPE, &LIMITS).unwrap();
    assert!(!o.arc_refused && !o.cutback_limited);
    assert_eq!(o.boundary.segs.len(), 3, "{o:?}");
    // The triangle (260, -50), (0, 260), (-260, -50).
    assert!((o.boundary.signed_area() - 80600.0).abs() < 1e-6, "{o:?}");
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
