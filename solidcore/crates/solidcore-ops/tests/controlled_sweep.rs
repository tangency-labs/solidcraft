//! `sweep::controlled::sweep_controlled` (#13664): a controlled sweep through the kernel's
//! stations, and which faces came from where, against closed forms.
//!
//! - a square of side 2 about the path, swept 10 along a line with end scale `k`: its sections
//!   vary linearly, which the cubic skin reproduces, so the volume is the frustum's
//!   `A L (1 + k + k^2) / 3`;
//! - its faces: one start cap in z = 0, one end cap in z = L, and a wall per profile line
//!   holding that line;
//! - twisted a quarter turn and scaled, the end cap's corners are the start's turned and scaled;
//! - opposite axial twists give mirrored valid tools and cylinder cuts of equal volumes,
//!   including a profile whose outer arc lies on the cylinder;
//! - round grooves of opposite twist that cross on a tube cut it alike wherever they are turned
//!   to, also where a groove's seam runs along the edge it cuts (#15636);
//! - one straight rail diverging from the path scales it as end scale `(d_0 + s L) / d_0`;
//! - a path with a corner and a closed path are refused, named; so are a twist and end scale
//!   past SolidCraft's limits, which live here, not in the kernel.
#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::eval::SurfaceEval;
use solidcore::math::det;
use solidcore::Vec3;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::controlled::{sweep_controlled, ControlledSweep, Piece, SweptFaces};
use solidcore_ops::sweep::{sweep_stations, Affine, Curve, Ends};
use solidcore_ops::{
    make_box, make_cylinder, make_sphere, session, Body, BooleanOp, CheckLevel, Error,
};
use solidcore_record::brep::{Brep as Record, Curve2, Loop, Surface};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const L: f64 = 10.0;
const STOCK_VOLUME: f64 = 3.0 * 6.0 * 8.0;
// Every rotated square is centrally symmetric. The stock contains exactly half
// of its 4 mm² section at each height between z = 1 and z = 9.
const OVERLAP_VOLUME: f64 = 2.0 * 8.0;
const CUT_VOLUME: f64 = STOCK_VOLUME - OVERLAP_VOLUME;
const VOLUME_TOL: f64 = 1e-5;

/// The square of side 2 about the origin in z = 0, counter-clockwise from (-1, -1).
fn square() -> Vec<Curve> {
    let c = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    (0..4)
        .map(|i| Curve::Line {
            start: [c[i][0], c[i][1], 0.0],
            end: [c[(i + 1) % 4][0], c[(i + 1) % 4][1], 0.0],
        })
        .collect()
}

fn up(len: f64) -> Vec<Piece> {
    vec![Piece::Line {
        a: [0.0, 0.0, 0.0],
        b: [0.0, 0.0, len],
    }]
}

fn swept(laws: &ControlledSweep) -> (Body, SweptFaces) {
    sweep_controlled(&square(), [0.0, 0.0, 1.0], &up(L), laws).unwrap()
}

/// The points of the vertices of face `f`'s loops.
fn face_points(r: &Record, f: usize) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for lp in &r.faces[f].loops {
        if let Loop::Edges { edges } = lp {
            for oe in edges {
                for v in r.edges[oe.edge as usize].vertices {
                    out.push(r.vertices[v as usize].point);
                }
            }
        }
    }
    out
}

fn has(points: &[[f64; 3]], p: [f64; 3]) -> bool {
    points
        .iter()
        .any(|q| (0..3).all(|i| (q[i] - p[i]).abs() < 1e-9))
}

#[test]
fn a_scaled_square_is_the_frustum() {
    for k in [1.0, 0.5, 2.0, 3.0] {
        let laws = ControlledSweep {
            end_scale: k,
            ..ControlledSweep::default()
        };
        let (b, _) = swept(&laws);
        let v = b.volume(1e-10).unwrap();
        let want = 4.0 * L * (1.0 + k + k * k) / 3.0;
        assert!((v - want).abs() <= 1e-9 * want, "k {k}: {v} vs {want}");
    }
}

#[test]
fn its_faces_are_the_caps_and_a_wall_per_profile_line() {
    let (b, faces) = swept(&ControlledSweep::default());
    let (r, _) = b.to_record().unwrap();
    assert_eq!(faces.start.len(), 1, "{faces:?}");
    assert_eq!(faces.end.len(), 1, "{faces:?}");
    assert_eq!(faces.walls.len(), 4, "{faces:?}");
    assert_eq!(r.faces.len(), 6);
    let at = |f: usize| face_points(&r, f);
    assert!(at(faces.start[0]).iter().all(|p| p[2].abs() < 1e-12));
    assert!(at(faces.end[0]).iter().all(|p| (p[2] - L).abs() < 1e-12));
    for (i, c) in square().iter().enumerate() {
        let Curve::Line { start, end } = c else {
            panic!("a line");
        };
        let wall = faces
            .walls
            .iter()
            .find(|(_, curve)| *curve == i)
            .expect("a wall for each line")
            .0;
        let points = at(wall);
        assert!(
            has(&points, *start) && has(&points, *end),
            "line {i}: {points:?}"
        );
    }
}

/// A profile given out of order, one side reversed: each wall still holds its own line (the
/// kernel's trace, not the skin's face order).
#[test]
fn a_shuffled_profile_s_walls_are_its_own_lines() {
    let mut profile = square();
    profile.swap(0, 2);
    profile.swap(1, 3);
    if let Curve::Line { start, end } = &mut profile[1] {
        std::mem::swap(start, end);
    }
    let (b, faces) = sweep_controlled(
        &profile,
        [0.0, 0.0, 1.0],
        &up(L),
        &ControlledSweep::default(),
    )
    .unwrap();
    let (r, _) = b.to_record().unwrap();
    assert_eq!(faces.walls.len(), 4, "{faces:?}");
    let mut seen: Vec<usize> = faces.walls.iter().map(|&(_, c)| c).collect();
    seen.sort_unstable();
    assert_eq!(seen, [0, 1, 2, 3], "{faces:?}");
    for &(wall, i) in &faces.walls {
        let Curve::Line { start, end } = profile[i] else {
            panic!("a line");
        };
        let points = face_points(&r, wall);
        // the wall runs from its line at the start to the line moved up L at the end
        let up_l = |p: [f64; 3]| [p[0], p[1], p[2] + L];
        assert!(
            has(&points, start) && has(&points, end) && has(&points, up_l(start)),
            "line {i}: {points:?}"
        );
    }
}

#[test]
fn a_twisted_scaled_square_ends_turned_and_scaled() {
    let (twist, k) = (FRAC_PI_2, 2.0);
    let laws = ControlledSweep {
        twist,
        end_scale: k,
        ..ControlledSweep::default()
    };
    let (b, faces) = swept(&laws);
    let (r, _) = b.to_record().unwrap();
    let end = face_points(&r, faces.end[0]);
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        // a quarter turn: sin 1, cos 0 (ops computes no trigonometry, docs/layers.md)
        let (s, c) = (1.0, 0.0);
        let want = [k * (x * c - y * s), k * (x * s + y * c), L];
        assert!(has(&end, want), "{want:?} in {end:?}");
    }
}

/// Reflection in y = 0 changes the sign of an axial twist. Both profiles below are
/// invariant under that reflection, so both the tools and the cylinder cuts must have
/// equal volumes for opposite twists. The inner corner has a unique radius, identifying
/// the same vertex at the far end without relying on face or vertex ordering.
fn opposite_twist_cuts(profile: &[Curve], inner_radius: f64) {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let cylinder_volume = PI * 36.0 * L;
    // A modest twist first, then the angle of the reported end mill (#20171).
    for degrees in [30.0_f64, 343.8] {
        let mut volumes = Vec::new();
        let mut end_angles = Vec::new();
        for sign in [1.0, -1.0] {
            let twist = sign * degrees.to_radians();
            let laws = ControlledSweep {
                twist,
                ..ControlledSweep::default()
            };
            let (tool, faces) = sweep_controlled(profile, [0.0, 0.0, 1.0], &up(L), &laws)
                .unwrap_or_else(|e| panic!("{degrees} degrees, sign {sign}: sweep: {e:?}"));
            assert!(tool.is_manifold_solid().unwrap());
            let report = tool.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "twist {twist}: tool: {}", report.text);

            let (record, _) = tool.to_record().unwrap();
            assert_eq!(faces.end.len(), 1, "twist {twist}: {faces:?}");
            let end = face_points(&record, faces.end[0]);
            let corners: Vec<_> = end
                .iter()
                .filter(|p| (det::hypot(p[0], p[1]) - inner_radius).abs() < 1e-8)
                .collect();
            assert!(!corners.is_empty(), "twist {twist}: end {end:?}");
            for p in corners {
                assert!((p[2] - L).abs() < 1e-9, "twist {twist}: {p:?}");
                let angle = det::atan2(p[1], p[0]);
                let error = (angle - twist).rem_euclid(TAU);
                assert!(
                    error.min(TAU - error) < 1e-9,
                    "twist {twist}: far-end vertex angle {angle}"
                );
                end_angles.push(angle);
            }

            let tool_volume = tool.volume(1e-8).unwrap();
            assert!(tool_volume > 0.0 && tool_volume < cylinder_volume);
            let cylinder = make_cylinder([0.0; 3], 6.0, L).unwrap();
            let cut = boolean(cylinder, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{degrees} degrees, sign {sign}: cut: {e:?}"))
                .expect("the cut leaves cylinder material");
            assert!(cut.is_manifold_solid().unwrap());
            let report = cut.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "twist {twist}: cut: {}", report.text);
            let cut_volume = cut.volume(1e-8).unwrap();
            assert!(cut_volume > 0.0 && cut_volume < cylinder_volume);
            volumes.push((tool_volume, cut_volume));
        }
        // Ten times the requested integration accuracy covers the two integrations;
        // the expected equality follows from reflection, independently of the skin fit.
        let [(positive_tool, positive_cut), (negative_tool, negative_cut)] = volumes.as_slice()
        else {
            panic!("one result for each sign");
        };
        for (positive, negative) in [
            (*positive_tool, *negative_tool),
            (*positive_cut, *negative_cut),
        ] {
            assert!(
                (positive - negative).abs() <= 1e-7 * positive,
                "{degrees} degrees: positive volume {positive}, negative volume {negative}"
            );
        }
        assert!(
            end_angles.iter().any(|a| *a > 0.0) && end_angles.iter().any(|a| *a < 0.0),
            "{degrees} degrees: opposite far-end angles: {end_angles:?}"
        );
    }
}

#[test]
fn opposite_axial_twists_cut_a_cylinder_with_equal_volumes() {
    let points = [[1.0, 0.0, 0.0], [2.0, -0.5, 0.0], [2.0, 0.5, 0.0]];
    let profile: Vec<_> = (0..3)
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % 3],
        })
        .collect();
    opposite_twist_cuts(&profile, 1.0);
}

/// The reported flute closes against an arc of the cylinder being cut. Unlike an
/// interior polygon, this exercises the contact between the skinned arc wall and the
/// cylinder. Two lines and a circular arc are enough; no splines or pattern are needed.
#[test]
fn opposite_axial_twists_cut_a_profile_touching_the_cylinder() {
    let half_angle = PI / 9.0;
    let (s, c) = det::sin_cos(half_angle);
    let inner = [4.0, 0.0, 0.0];
    let lower = [6.0 * c, -6.0 * s, 0.0];
    let upper = [6.0 * c, 6.0 * s, 0.0];
    let profile = [
        Curve::Line {
            start: inner,
            end: lower,
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 6.0,
            start: -half_angle,
            end: half_angle,
        },
        Curve::Line {
            start: upper,
            end: inner,
        },
    ];
    opposite_twist_cuts(&profile, 4.0);
}

/// One side of a square has a smooth change of parameter speed at x = -1/4.
fn square_sweep_with_a_smooth_knot(degrees: f64) -> Body {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let mut profile = square();
    profile[0] = Curve::Nurbs {
        degree: 1,
        points: vec![
            [-1.0, -1.0, 0.0, 1.0],
            [-0.25, -1.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
    };
    sweep_controlled(
        &profile,
        [0.0, 0.0, 1.0],
        &up(L),
        &ControlledSweep {
            twist: degrees.to_radians(),
            ..ControlledSweep::default()
        },
    )
    .unwrap_or_else(|e| panic!("{degrees} degrees: sweep: {e:?}"))
    .0
}

fn boolean_with_swept_square(tool: Body, op: BooleanOp) -> Body {
    let stock = make_box([-3.0, -3.0, 1.0], [3.0, 6.0, 8.0]).unwrap();
    boolean(stock, tool, op).unwrap().unwrap()
}

fn check_solid_volume(body: &Body, expected: f64) -> f64 {
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    assert_eq!(body.solid_count().unwrap(), 1);
    let volume = body.volume(1e-8).unwrap();
    assert!(
        (volume - expected).abs() <= VOLUME_TOL,
        "volume {volume}, expected {expected}"
    );
    volume
}

fn cut_with_twisted_square(degrees: f64) -> Body {
    let tool = square_sweep_with_a_smooth_knot(degrees);
    let cut = boolean_with_swept_square(tool, BooleanOp::Subtract);
    check_solid_volume(&cut, CUT_VOLUME);
    cut
}

/// A 30-degree twist carries the knot through the stock's side x = 0.
#[test]
fn twisted_sweep_cuts_across_a_smooth_knot() {
    let twist = 30.0_f64;
    let knot_height = L * det::atan2(0.25, 1.0) / twist.to_radians();
    assert!(1.0 < knot_height && knot_height < 9.0);

    let cut = cut_with_twisted_square(twist);
    // The slot splits the stock's side into two faces, contributes three tool walls,
    // and adds four vertices on each of the two ends. Euler's formula gives 24 edges.
    assert_eq!(cut.counts().unwrap(), [10, 24, 16]);
    let (record, _) = cut.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    let crossing = Vec3::new(0.0, -det::sqrt(1.0 + 0.25 * 0.25), knot_height);
    assert!(
        has_trim_knot_at(&record, crossing),
        "expected a trim knot at {crossing:?}"
    );
}

#[test]
fn twisted_sweep_cut_at_10_degrees() {
    cut_with_twisted_square(10.0);
}

#[test]
fn twisted_sweep_cut_at_45_degrees() {
    cut_with_twisted_square(45.0);
}

#[test]
fn twisted_sweep_cut_at_90_degrees() {
    cut_with_twisted_square(90.0);
}

#[test]
fn twisted_sweep_cut_at_180_degrees() {
    cut_with_twisted_square(180.0);
}

#[test]
fn twisted_sweep_cut_at_360_degrees() {
    cut_with_twisted_square(360.0);
}

#[test]
fn twisted_sweep_joins_stock() {
    let tool = square_sweep_with_a_smooth_knot(180.0);
    let joined = boolean_with_swept_square(tool, BooleanOp::Union);
    check_solid_volume(&joined, STOCK_VOLUME + 4.0 * L - OVERLAP_VOLUME);
}

#[test]
fn twisted_sweep_new_body_then_combine_cut_matches_direct_cut() {
    let direct = cut_with_twisted_square(180.0);
    let tool = square_sweep_with_a_smooth_knot(180.0);
    check_solid_volume(&tool, 4.0 * L);
    // Keep the new body as a B-rep operand before subtracting it in Combine Cut.
    let (record, _) = tool.to_record().unwrap();
    let (recorded_tool, _) = Body::from_record(&record, true).unwrap();
    let combined = boolean_with_swept_square(recorded_tool, BooleanOp::Subtract);
    let combined_volume = check_solid_volume(&combined, CUT_VOLUME);
    let direct_volume = direct.volume(1e-8).unwrap();
    assert!(
        (combined_volume - direct_volume).abs() <= VOLUME_TOL,
        "Combine Cut volume {combined_volume}, direct Cut volume {direct_volume}"
    );
    assert_eq!(combined.counts().unwrap(), direct.counts().unwrap());
}

/// A ball of radius 40 about (0, 0, 50) cut by a 20 mm square swept 100 mm up z with a half
/// turn. One side of the square is a degree-1 curve whose middle control point sits at 9/10 of
/// the side on a knot at 1/2: straight in space, but 19 times faster in its parameter after the
/// knot than before it. The ball crosses that knot line on the swept wall, and its trims must
/// pass the body check (on main each crossing left a near kink, `Bad CurveCusp`).
#[test]
fn twisted_sweep_cuts_a_ball_across_a_knot_with_a_speed_jump() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (s, length, radius, centre) = (10.0, 100.0, 40.0, 50.0);
    let mut profile: Vec<Curve> = square()
        .into_iter()
        .map(|c| match c {
            Curve::Line { start, end } => Curve::Line {
                start: start.map(|x| s * x),
                end: end.map(|x| s * x),
            },
            other => other,
        })
        .collect();
    profile[0] = Curve::Nurbs {
        degree: 1,
        points: vec![
            [-s, -s, 0.0, 1.0],
            [0.9 * s, -s, 0.0, 1.0],
            [s, -s, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
    };
    let path = [Piece::Line {
        a: [0.0; 3],
        b: [0.0, 0.0, length],
    }];
    let laws = ControlledSweep {
        twist: PI,
        ..ControlledSweep::default()
    };
    let (tool, _) = sweep_controlled(&profile, [0.0, 0.0, 1.0], &path, &laws).unwrap();
    let ball = || make_sphere([0.0, 0.0, centre], radius).unwrap();
    let cut = boolean(ball(), tool, BooleanOp::Subtract).unwrap().unwrap();

    let report = cut.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // The same check on the body read back from its record, as every later step reads it.
    let (record, _) = cut.to_record().unwrap();
    let (reread, _) = Body::from_record(&record, true).unwrap();
    let report = reread.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "read back: {}", report.text);
    assert!(cut.is_manifold_solid().unwrap());
    assert_eq!(cut.solid_count().unwrap(), 1);
    // The ball's face and the four walls. Each mouth of the hole is four edges and four
    // vertices, the walls meet in four edges, and the ball's seam runs from mouth to mouth,
    // splitting one edge of each: V - E + F = 10 - 15 + 5 = 0, a body with one hole.
    assert_eq!(cut.counts().unwrap(), [5, 15, 10]);

    // The ball is round about the path, so turning each section about it removes the same area
    // at every height: the twisted cut keeps the volume of the cut by the untwisted square prism.
    let prism = make_box([-s, -s, 0.0], [2.0 * s, 2.0 * s, length]).unwrap();
    let straight = boolean(ball(), prism, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let want = straight.volume(1e-8).unwrap();
    let got = cut.volume(1e-8).unwrap();
    assert!(
        (got - want).abs() <= VOLUME_TOL,
        "volume {got}, expected {want}"
    );
}

fn has_trim_knot_at(record: &Record, crossing: Vec3) -> bool {
    for face in &record.faces {
        if !matches!(
            &face.surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        ) {
            continue;
        }
        let surface =
            solidcore_convert::surface(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap();
        let evaluator = SurfaceEval::new(&surface).unwrap();
        for lp in &face.loops {
            let Loop::Edges { edges } = lp else { continue };
            for edge in edges {
                let [lo, hi] = record.edges[edge.edge as usize].interval;
                let (knots, count) = match &*edge.pcurve {
                    Curve2::Spline { knots, points } => (knots, points.len()),
                    Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
                };
                let degree = knots.len() - count - 1;
                let pcurve = solidcore_convert::curve2(&edge.pcurve).evaluator().unwrap();
                for repeated in knots.windows(degree) {
                    let t = repeated[0];
                    if lo < t && t < hi && repeated[degree - 1] == t {
                        let point = evaluator.point(pcurve.eval(t).unwrap()).unwrap();
                        if point.distance(crossing) <= 1e-5 {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

#[test]
fn a_diverging_rail_scales_as_its_distance() {
    let (d0, slope) = (4.0, 0.1);
    let rail = Curve::Line {
        start: [d0, 0.0, 0.0],
        end: [d0 + slope * L, 0.0, L],
    };
    let laws = ControlledSweep {
        rails: vec![rail],
        ..ControlledSweep::default()
    };
    let (b, _) = swept(&laws);
    let k = (d0 + slope * L) / d0;
    let want = 4.0 * L * (1.0 + k + k * k) / 3.0;
    let v = b.volume(1e-10).unwrap();
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
}

#[test]
fn a_cornered_or_closed_path_is_refused() {
    let corner = vec![
        Piece::Line {
            a: [0.0, 0.0, 0.0],
            b: [0.0, 0.0, L],
        },
        Piece::Line {
            a: [0.0, 0.0, L],
            b: [L, 0.0, L],
        },
    ];
    let err = sweep_controlled(
        &square(),
        [0.0, 0.0, 1.0],
        &corner,
        &ControlledSweep::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, Error::Unsupported(w) if w.contains("corners")),
        "{err:?}"
    );
    let closed = vec![Piece::Arc {
        centre: [-20.0, 0.0, 0.0],
        axis: [0.0, 1.0, 0.0],
        start: [0.0, 0.0, 0.0],
        angle: 2.0 * PI,
    }];
    let err = sweep_controlled(
        &square(),
        [0.0, 0.0, 1.0],
        &closed,
        &ControlledSweep::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, Error::Unsupported(w) if w.contains("closed")),
        "{err:?}"
    );
}

/// solidcraft#16145: past four turns, a square twisted ten turns either way keeps its volume, the
/// square's area times the length (every section is the square turned), and its six faces.
#[test]
fn ten_turns_of_twist_keep_the_volume() {
    for turns in [10.0, -10.0] {
        let (b, faces) = swept(&ControlledSweep {
            twist: turns * TAU,
            ..ControlledSweep::default()
        });
        let v = b.volume(1e-10).unwrap();
        assert!((v - 4.0 * L).abs() <= 1e-7 * 4.0 * L, "{turns} turns: {v}");
        assert_eq!(faces.walls.len(), 4, "{turns} turns: {faces:?}");
    }
}

/// The farthest the points of the walls of a square twisted by `twist` lie from the walls it has
/// by definition: at height `z` the square turned by `twist z / L`, whose sides stand 1 from the
/// path. The points are taken at 3 places in each section, 4,000 sections up.
fn farthest_off_the_twist(twist: f64) -> f64 {
    let (b, faces) = swept(&ControlledSweep {
        twist,
        ..ControlledSweep::default()
    });
    assert_eq!(faces.walls.len(), 4, "{faces:?}");
    let (record, _) = b.to_record().unwrap();
    let mut farthest: f64 = 0.0;
    for (wall, line) in &faces.walls {
        let face = &record.faces[*wall];
        let surface =
            solidcore_convert::surface(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap();
        let evaluator = SurfaceEval::new(&surface).unwrap();
        let [us, vs] = evaluator.domain().range.map(Option::unwrap);
        // The direction out of side `line` of the square before it turns.
        let out = -FRAC_PI_2 + FRAC_PI_2 * *line as f64;
        let mut heights = [f64::INFINITY, f64::NEG_INFINITY];
        for i in 0..=4_000 {
            for j in 0..=2 {
                let (s, t) = (f64::from(i) / 4_000.0, f64::from(j) / 2.0);
                let at = |(lo, hi): (f64, f64), x: f64| lo + (hi - lo) * x;
                // Which parameter runs up the path is the skin's own choice.
                for uv in [[at(us, s), at(vs, t)], [at(us, t), at(vs, s)]] {
                    let p = evaluator.point(uv).unwrap();
                    heights = [heights[0].min(p.z), heights[1].max(p.z)];
                    let turned = out + twist * p.z / L;
                    let from_path = p.x * turned.cos() + p.y * turned.sin();
                    farthest = farthest.max((from_path - 1.0).abs());
                }
            }
        }
        assert!(heights[0].abs() < 1e-9 && (heights[1] - L).abs() < 1e-9);
    }
    farthest
}

/// solidcraft#16145: past four turns, each wall of a twisted square turns the way and by the angle
/// asked, all the way up. A cubic through sections `h` radians apart strays from a circle of
/// radius `r` by at most `5/384 r h^4`; twice that is allowed here for the two ends, where up to
/// 1.5 times was measured. The 2048 sections of 50 turns, the most taken, leave 2e-5 of the
/// profile's reach.
#[test]
fn walls_of_many_turns_follow_the_twist() {
    let reach = 2.0_f64.sqrt();
    for turns in [10.0, -10.0, 50.0] {
        let step = turns * TAU / 2047.0;
        let bound = 2.0 * 5.0 / 384.0 * reach * step.powi(4);
        let off = farthest_off_the_twist(turns * TAU);
        assert!(
            off <= bound,
            "{turns} turns: {off:e} off, at most {bound:e}"
        );
    }
}

/// SolidCraft's limits are the ops entry's, passed to the kernel's laws: 51 turns of twist
/// and an end scale past 0.01 to 100 are refused, though the kernel's own defaults take them.
#[test]
fn solidcraft_s_limits_refuse_here() {
    use solidcore_ops::sweep::controlled::{MAX_SCALE, MAX_TWIST, MIN_SCALE};
    let refused = |laws: ControlledSweep| {
        let got = sweep_controlled(&square(), [0.0, 0.0, 1.0], &up(L), &laws);
        assert!(
            matches!(got, Err(Error::Refused { .. })),
            "{laws:?}: {got:?}"
        );
    };
    refused(ControlledSweep {
        twist: 51.0 * TAU,
        ..ControlledSweep::default()
    });
    for end_scale in [0.5 * MIN_SCALE, 2.0 * MAX_SCALE] {
        refused(ControlledSweep {
            end_scale,
            ..ControlledSweep::default()
        });
    }
    assert_eq!(MAX_TWIST.to_bits(), (100.0 * PI).to_bits(), "50 turns");
}

/// Turned by `angle` about the z axis and moved `z` along it.
fn turned(angle: f64, z: f64) -> [[f64; 4]; 4] {
    let (s, c) = det::sin_cos(angle);
    [
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, z],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// A round groove of radius 1.25 down the outside of a tube of radius 10 and length 30, twisted
/// by `degrees` on the way, as copy `copy` of 11 round the axis. Its circle is drawn as the two
/// arcs SolidCraft splits it into, so its wall closes up to rounding only.
fn groove(degrees: i32, copy: i32) -> Body {
    let arc = |start: f64, end: f64| Curve::Arc {
        center: [-10.0, 0.0, 30.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.25,
        start,
        end,
    };
    let first = 1.508_255_564_998_405_3;
    let split = 4.774_929_742_181_181;
    let stations: Vec<_> = (0..=30)
        .map(|i| {
            let [x, y, ..] = turned(f64::from(degrees * i).to_radians() / 30.0, 0.0);
            Affine {
                m: [[x[0], y[0], 0.0], [x[1], y[1], 0.0], [0.0, 0.0, 1.0]],
                t: [0.0, 0.0, -f64::from(i)],
            }
        })
        .collect();
    let profile = [arc(split, first + TAU), arc(first, split)];
    let tool = sweep_stations(&profile, &stations, Ends::Capped).unwrap();
    tool.transform(&turned(TAU * f64::from(copy) / 11.0, 0.0))
        .unwrap();
    tool
}

/// Two neighbouring grooves of one twist, then the same two of the other, which cross them.
/// Turning all four about the tube's axis changes nothing but the last digits, so the volume is
/// that of the first place. At the sixth of 11 places the seam of a groove runs along the edge it
/// cuts into the tube, and the cut was refused: "Face Near missing Seam" (#15636).
#[test]
fn crossing_grooves_cut_a_tube_alike_at_every_place_round_it() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let cut = |body: Body, tool: Body| {
        boolean(body, tool, BooleanOp::Subtract)
            .unwrap()
            .expect("the cut leaves the tube")
    };
    let volume = |copy: i32| {
        let mut body = cut(
            make_cylinder([0.0; 3], 10.0, 30.0).unwrap(),
            make_cylinder([0.0, 0.0, -1.0], 7.5, 32.0).unwrap(),
        );
        for (degrees, copy) in [(-30, copy), (-30, copy + 1), (30, copy), (30, copy + 1)] {
            body = cut(body, groove(degrees, copy));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{degrees}, {copy}: {}", report.text);
        }
        body.volume(1e-6).unwrap()
    };
    let first = volume(0);
    let sixth = volume(5);
    assert!((sixth - first).abs() < 1e-5 * first, "{sixth} not {first}");
}
