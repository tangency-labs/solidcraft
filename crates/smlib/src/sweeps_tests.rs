//! The sweeps against analytic volumes, each result a valid closed solid.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use super::*;
use crate::{CheckLevel, Error};

fn solid_volume(b: &Brep, what: &str) -> f64 {
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {} failed validity tests:\n{}", report.failures, report.text);
    b.volume(1e-7).unwrap()
}

fn assert_close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: {got} vs analytic {want}");
}

fn polygon(pts: &[[f64; 3]]) -> Vec<Curve> {
    (0..pts.len()).map(|i| Curve::Line { start: pts[i], end: pts[(i + 1) % pts.len()] }).collect()
}

fn circle(center: [f64; 3], radius: f64) -> Curve {
    Curve::Arc { center, axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius, start: 0.0, end: TAU }
}

#[test]
fn extrusions_straight_and_drafted() {
    let rect = polygon(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 6.0, 0.0], [0.0, 6.0, 0.0]]);
    let b = Brep::extrude(&rect, [0.0, 0.0, 1.0], 5.0, 0.0, DraftCorner::default(), true).unwrap();
    assert_close(solid_volume(&b, "prism"), 300.0, 1e-9, "prism");
    // A disc drafted 5 degrees in over 4 mm: a frustum of radii 5 and 5 - 4 tan 5.
    let r2 = 5.0 - 4.0 * 5f64.to_radians().det_tan();
    let b = Brep::extrude(&[circle([0.0; 3], 5.0)], [0.0, 0.0, 1.0], 4.0, 5f64.to_radians(), DraftCorner::default(), true).unwrap();
    assert_close(solid_volume(&b, "frustum"), PI * 4.0 / 3.0 * (25.0 + r2 * r2 + 5.0 * r2), 1e-6, "drafted disc");
}

/// #32256: a body read back is checked twice, as the document does after an operation that judged
/// its own result. The first check raises the tolerances it builds the missing trims under; the
/// second skips the tests the first passed, and refused an edge whose end is that far from its
/// vertex ("Test #17").
#[test]
fn a_body_that_passed_its_check_passes_it_again() {
    let outline = polygon(&[[7.04428, 30.1587, 0.0], [-25.86076, 10.39724, 0.0], [-34.68866, -10.29224, 0.0], [33.57132, -14.03161, 0.0]]);
    let taper = 54.67888620961474f64.to_radians();
    solidcore_ops::session::certifying(false, || {
        let made = Brep::extrude(&outline, [0.0, 0.0, 1.0], 12.657563350286646, taper, DraftCorner::Tangent, true).unwrap();
        let (record, _) = made.to_native_ordered().unwrap();
        for time in ["first", "second", "third"] {
            let report = Brep::from_record(&record, true).unwrap().check_owned(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{time} check: {}", report.text);
        }
    });
}

/// #29629: a section from a drawing with two consecutive arcs of nearly one circle (centres
/// 6.4e-6 apart, radii 0.5 and 0.5000059) and three lines, extruded 100. The arcs join into one
/// that ends where the lines start, and the prism is a valid closed solid of the section's area
/// (its lines' shoelace sum and each arc's segment, r² (θ - sin θ) / 2) times 100: 705.5612549.
/// The joined arc ended 5.7e-6 from the line after it, and the check refused the body.
#[test]
fn an_extrusion_of_arcs_of_nearly_one_circle_is_valid() {
    let arc = |c: [f64; 2], radius: f64, from: f64, to: f64| Curve::Arc {
        center: [c[0], c[1], -50.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start: from.to_radians(),
        end: to.to_radians(),
    };
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], -50.0], end: [b[0], b[1], -50.0] };
    let profile = [
        arc([-5.930429996274423, -22.47064000154307], 0.4999999868724225, 314.9999998231548, 359.99999896937163),
        arc([-5.930435892062919, -22.470642463827772], 0.5000058826669371, 0.00028112310683724997, 52.775691578052836),
        line([-5.627963834513, -22.072501110659005], [-7.82419, -20.57688]),
        line([-7.82419, -20.57688], [-10.573654433848, -23.326345566151]),
        line([-10.573654433848, -23.326345566151], [-5.576876616055, -22.824193383945]),
    ];
    let b = Brep::extrude(&profile, [0.0, 0.0, 1.0], 100.0, 0.0, DraftCorner::default(), true).unwrap();
    assert_close(solid_volume(&b, "nearly one circle"), 705.5612549265004, 1e-6, "nearly one circle");
}

/// Two cubic pieces of a closed spline that run within 3e-7 mm of one straight line, from the
/// design of #22584, closed into a stadium by two half circles and a line, drafted 10 degrees
/// outward over 80 mm. Each piece's wall is a ruled patch a plane fits to within the zone
/// tolerance (1e-5) but not to within half its edges' (5e-6): taken as that plane, the wall
/// missed its corner by 7.03e-6 and the check refused the solid. The volume is the profile's
/// area A, its length L and the offset d = z tan 10 at depth z, integrated over the height
/// (A + L d + pi d^2: the profile is convex, so each section is its parallel curve).
#[test]
fn a_drafted_nearly_straight_spline_keeps_its_walls_on_their_corners() {
    let z = 80.0;
    let cubic = |p: [[f64; 2]; 4]| Curve::Nurbs {
        degree: 3,
        points: p.iter().map(|q| [q[0], q[1], z, 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let pieces = [
        [
            [22.9046875, 108.60000000000001],
            [22.1226345485602, 108.59999969569137],
            [21.340581597201535, 108.59999991448386],
            [20.558528645833334, 108.60000000000001],
        ],
        [
            [20.558528645833334, 108.60000000000001],
            [19.740407986132755, 108.60000008946011],
            [18.922287326421745, 108.60000003306719],
            [18.104166666666668, 108.60000000000001],
        ],
    ];
    let (start, end, r) = (pieces[0][0], pieces[1][3], 24.3);
    let arc = |c: [f64; 2], from: f64| Curve::Arc {
        center: [c[0], c[1], z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: from,
        end: from + PI,
    };
    let profile = vec![
        cubic(pieces[0]),
        cubic(pieces[1]),
        arc([end[0], end[1] - r], PI / 2.0),
        Curve::Line { start: [end[0], end[1] - 2.0 * r, z], end: [start[0], start[1] - 2.0 * r, z] },
        arc([start[0], start[1] - r], 1.5 * PI),
    ];
    let taper = 10f64.to_radians();
    let b = Brep::extrude(&profile, [0.0, 0.0, -1.0], z, -taper, DraftCorner::Curvature, true).unwrap();
    // A and L by Green's theorem and arc length, 16-point Gauss-Legendre on each piece (exact
    // for the cubics' area, the circles' closed forms for theirs).
    let nodes: Vec<(f64, f64)> = (1..=16)
        .map(|i| {
            let mut x = (PI * (f64::from(i) - 0.25) / 16.5).det_cos();
            let mut dp = 1.0;
            for _ in 0..100 {
                let (mut p0, mut p1) = (1.0, x);
                for k in 2..=16 {
                    let k = f64::from(k);
                    (p0, p1) = (p1, ((2.0 * k - 1.0) * x * p1 - (k - 1.0) * p0) / k);
                }
                dp = 16.0 * (x * p1 - p0) / (x * x - 1.0);
                x -= p1 / dp;
            }
            (0.5 * (x + 1.0), 1.0 / ((1.0 - x * x) * dp * dp))
        })
        .collect();
    let (mut area, mut length) = (0.0, 0.0);
    for p in pieces {
        for &(t, w) in &nodes {
            let m = 1.0 - t;
            let (b, db) = (
                [m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t],
                [-3.0 * m * m, 3.0 * m * m - 6.0 * m * t, 6.0 * m * t - 3.0 * t * t, 3.0 * t * t],
            );
            let at = |c: &[f64; 4], i: usize| c.iter().zip(&p).map(|(c, q)| c * q[i]).sum::<f64>();
            let (x, y, dx, dy) = (at(&b, 0), at(&b, 1), at(&db, 0), at(&db, 1));
            area += w * 0.5 * (x * dy - y * dx);
            length += w * dx.det_hypot(dy);
        }
    }
    // The half circles about (cx, cy) from angle a over pi: 0.5 (r^2 pi + r (cx (sin b - sin a) - cy (cos b - cos a))).
    for (c, a) in [([end[0], end[1] - r], PI / 2.0), ([start[0], start[1] - r], 1.5 * PI)] {
        let b2 = a + PI;
        area += 0.5 * (r * r * PI + r * (c[0] * (b2.det_sin() - a.det_sin()) - c[1] * (b2.det_cos() - a.det_cos())));
        length += r * PI;
    }
    let (y0, x0, x1) = (end[1] - 2.0 * r, end[0], start[0]);
    area += 0.5 * (x0 * (start[1] - 2.0 * r) - y0 * x1);
    length += (x1 - x0).det_hypot(start[1] - end[1]);
    let t = taper.det_tan();
    let want = z * area + length * t * z * z / 2.0 + PI * t * t * z * z * z / 3.0;
    assert_close(solid_volume(&b, "drafted stadium"), want, 1e-6, "drafted stadium");
}

/// #11394: a profile with a cubic 0.89 mm long and 4.3e-7 mm off its chord, extruded 10 mm. The
/// kernel's sweep took the cubic for an arc of the circle through three of its points (radius
/// 216 985 mm; 252 423 mm with the profile drawn the other way round) and made its wall that
/// circle's cylinder, which the kernel did not take back from the cylinder's own NURBS form: the
/// body read back from its record was refused ("a NURBS form that is not its analytic surface"),
/// and the extrude with it. A polynomial curve is no arc. Its wall is the spline swept as it is,
/// on the cubic's own control points, so the body is the prism under the profile whichever way
/// round it is drawn, reads back, and joins with a box apart from it.
///
/// So do the issue's round-number profile and a symmetric one, whose cubics lie within 1e-12 mm
/// of the circles through their points (radius 135 000 and 137 030 mm): no distance tells those
/// from arcs.
///
/// Each expected volume is the profile's area times the height, worked out by hand in exact
/// rationals from the control points and written here as that fraction. The area is Green's
/// theorem, `1/2 ∮ (x dy - y dx)`: a straight side from a to b gives `(a × b) / 2`, and the Bézier
/// `(6 p0×p1 + 3 p0×p2 + p0×p3 + 3 p1×p2 + 3 p1×p3 + 6 p2×p3) / 20` (`×` the 2D cross product).
#[test]
fn an_almost_straight_spline_extrudes_as_itself_and_its_body_reads_back() {
    use solidcore_record::brep::Surface;
    let height = 10.0;
    let profiles: [(&str, [[f64; 2]; 4], [[f64; 2]; 2], f64); 3] = [
        (
            "the issue's",
            [[-69.446366, 2.808157], [-69.743002617, 2.828967043], [-70.039639304, 2.849776091], [-70.336276, 2.870585]],
            [[-70.336276, -5.0], [-69.446366, -5.0]],
            5_581_067_920_105_950_431.0 / 80_000_000_000_000_000.0,
        ),
        ("round numbers", [[0.0, 0.0], [0.3, 1e-6], [0.6, 1e-6], [0.9, 0.0]], [[0.9, 5.0], [0.0, 5.0]], 89_999_991.0 / 2_000_000.0),
        ("symmetric", [[20.0, 3.0], [20.3, 2.969999], [20.6, 2.939999], [20.9, 2.91]], [[20.9, -5.0], [20.0, -5.0]], 143_189_991.0 / 2_000_000.0),
    ];
    for (name, cubic, rest, want) in profiles {
        // The loop as drawn, and the same loop the other way round.
        let corners: Vec<[f64; 2]> = std::iter::once(cubic[3]).chain(rest).chain([cubic[0]]).collect();
        let at = |q: [f64; 2]| [q[0], q[1], 0.0];
        let spline = |p: &[[f64; 2]]| Curve::Nurbs {
            degree: 3,
            points: p.iter().map(|q| [q[0], q[1], 0.0, 1.0]).collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let forward: Vec<Curve> =
            std::iter::once(spline(&cubic)).chain(corners.windows(2).map(|w| Curve::Line { start: at(w[0]), end: at(w[1]) })).collect();
        let reversed: Vec<[f64; 2]> = cubic.iter().rev().copied().collect();
        let backward: Vec<Curve> =
            corners.windows(2).rev().map(|w| Curve::Line { start: at(w[1]), end: at(w[0]) }).chain([spline(&reversed)]).collect();
        for (way, profile) in [("as drawn", forward), ("the other way round", backward)] {
            let what = format!("{name} profile, {way}");
            let b = Brep::extrude(&profile, [0.0, 0.0, 1.0], height, 0.0, DraftCorner::default(), true).unwrap();
            // A wall a curve and two caps; the cubic's wall is the one spline, on the cubic's control
            // points at the profile's plane and `height` above it, and no face is a cylinder.
            let record = b.to_native().unwrap();
            assert_eq!(record.faces.len(), 6, "{what}");
            let walls: Vec<&Vec<Vec<[f64; 3]>>> = record
                .faces
                .iter()
                .filter_map(|f| match &f.surface {
                    Surface::Spline { points, .. } => Some(points),
                    Surface::Plane { .. } => None,
                    other => panic!("{what}: a face on {other:?}"),
                })
                .collect();
            let [net] = walls.as_slice() else { panic!("{what}: {} spline walls", walls.len()) };
            let net: Vec<[f64; 3]> = net.iter().flatten().copied().collect();
            assert_eq!(net.len(), 8, "{what}: {net:?}");
            for q in cubic {
                for z in [0.0, height] {
                    assert!(net.contains(&[q[0], q[1], z]), "{what}: the wall's net lacks ({}, {}, {z}): {net:?}", q[0], q[1]);
                }
            }
            assert_close(solid_volume(&b, &what), want, 1e-7, &what);
            // As every later operation takes it: read back from its record.
            let back = Brep::from_record(&record, true).unwrap_or_else(|e| panic!("{what}: read back: {e}"));
            assert_close(solid_volume(&back, &what), want, 1e-7, &what);
            // The issue's join: a unit box apart from the body.
            let cube = Brep::make_box([100.0, 100.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
            let joined = cube.boolean(&back, crate::BooleanOp::Union).unwrap_or_else(|e| panic!("{what}: join: {e}")).unwrap();
            assert_eq!(joined.counts().unwrap()[0], 12, "{what}: the box's faces and the body's");
            assert_close(solid_volume(&joined, &what), want + 1.0, 1e-7, &what);
        }
    }
}

#[test]
fn revolutions_whole_and_partial() {
    // A half disc on the z axis, in the xz plane: a sphere; a quarter turn of a square off it.
    let half = vec![
        Curve::Line { start: [0.0, 0.0, -5.0], end: [0.0, 0.0, 5.0] },
        Curve::Arc { center: [0.0; 3], axis: [0.0, -1.0, 0.0], reference: [0.0, 0.0, 1.0], radius: 5.0, start: 0.0, end: PI },
    ];
    let b = Brep::revolve(&half, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    assert_close(solid_volume(&b, "sphere"), 4.0 / 3.0 * PI * 125.0, 1e-5, "sphere");
    let sq = polygon(&[[6.0, 0.0, 0.0], [8.0, 0.0, 0.0], [8.0, 0.0, 2.0], [6.0, 0.0, 2.0]]);
    let b = Brep::revolve(&sq, [0.0; 3], [0.0, 0.0, 1.0], PI / 2.0, true).unwrap();
    assert_close(solid_volume(&b, "quarter ring"), PI / 2.0 * 7.0 * 4.0, 1e-6, "quarter ring");
}

#[test]
fn a_stopped_revolve_refuses_before_parsing_its_profile() {
    let stop = crate::stop::Stop::new();
    stop.stop();
    let r = stop.within(|| Brep::revolve_joining_arcs(&[], [0.0; 3], [0.0, 0.0, 1.0], TAU, true));
    assert_eq!(r.err(), Some(Error::Cancelled("smlib_revolve")));
}

#[test]
fn a_revolved_arc_split_into_pieces_keeps_one_spherical_wall() {
    // The open path in issue #18537 splits one circular sketch arc. Its pieces still
    // define one sphere; the extra face boundary used to block the handle's fillet.
    let arc = |start, end| Curve::Arc { center: [0.0; 3], axis: [0.0, -1.0, 0.0], reference: [0.0, 0.0, 1.0], radius: 5.0, start, end };
    let profile = vec![arc(0.0, PI / 3.0), arc(PI / 3.0, PI), Curve::Line { start: [0.0, 0.0, -5.0], end: [0.0, 0.0, 5.0] }];
    for angle in [TAU, PI / 2.0] {
        for offset in 0..profile.len() {
            let mut pieces = profile.clone();
            pieces.rotate_left(offset);
            let b = Brep::revolve_joining_arcs(&pieces, [0.0; 3], [0.0, 0.0, 1.0], angle, true).unwrap();
            let record = b.to_native().unwrap();
            assert_eq!(record.faces.len(), if angle == TAU { 1 } else { 3 }, "angle {angle}, offset {offset}");
            assert_close(solid_volume(&b, "split sphere"), angle / TAU * 4.0 / 3.0 * PI * 125.0, 1e-5, "split sphere");
        }
    }
}

/// A half disc of radius 14 centred 14 off the axis, its rim outward, three quarters of a turn
/// (rig sweeps/4007): a horn torus, which SMLib gives a major radius a rounding below its minor.
/// The record's torus is a ring torus, so the face comes out as its NURBS form, unlabelled, and
/// the record validates. Pappus: 3/4 turn · 2π (14 + 4·14 / 3π) · π 14² / 2.
#[test]
fn a_horn_torus_comes_out_as_its_nurbs() {
    let half = vec![
        Curve::Arc { center: [14.0, 0.0, 0.0], axis: [0.0, -1.0, 0.0], reference: [1.0, 0.0, 0.0], radius: 14.0, start: -PI / 2.0, end: PI / 2.0 },
        Curve::Line { start: [14.0, 0.0, 14.0], end: [14.0, 0.0, -14.0] },
    ];
    let b = Brep::revolve(&half, [0.0; 3], [0.0, 0.0, 1.0], 1.5 * PI, true).unwrap();
    let want = 1.5 * PI * (14.0 + 56.0 / (3.0 * PI)) * PI * 98.0;
    assert_close(solid_volume(&b, "horn torus"), want, 1e-6, "horn torus");
    let record = b.to_native().unwrap();
    solidcore_ops::record_check::validate(&record).unwrap();
    assert!(record.faces.iter().all(|f| !matches!(f.surface, solidcore_record::brep::Surface::Torus { .. })), "a torus label on a horn torus");
}

/// #27927: a thread starts 40 mm up a 60 mm shaft and runs off the far end.
#[test]
fn all_lateral_faces_of_a_partial_thread_offset_together() {
    use solidcore_record::brep::Surface;

    let axis = [0.0, 0.0, 1.0];
    let seam = 0.6131;
    let root_radius = 3.6468353065868144;
    let outer_radius = 5.0;
    let stock_profile = [Curve::Arc { center: [0.0; 3], axis, reference: [1.0, 0.0, 0.0], radius: outer_radius, start: seam, end: seam + TAU }];
    let stock = Brep::extrude(&stock_profile, axis, 60.0, 0.0, DraftCorner::default(), true).unwrap();
    let stock = Brep::from_round_shaft_record(&stock.to_native().unwrap(), true, &[]).unwrap().expect("a single round shaft");
    // The groove section has the modeled thread's 2.5 mm pitch and continues beyond the shaft.
    let section =
        polygon(&[[0.0, root_radius, 39.6875], [0.0, 5.125, 38.834081216351294], [0.0, 5.125, 41.165918783648706], [0.0, root_radius, 40.3125]]);
    let settings = ScrewSweepOptions { law: None, join_spline_walls: true, tolerance: 0.00025 };
    let cutter = Brep::screw_sweep_with_options(&section, [0.0, 0.0, 40.0], axis, 2.5, 9.000000000000004, settings).unwrap();
    let cutter = Brep::from_record(&cutter.to_native().unwrap(), true).unwrap();
    let cut = stock.boolean(&cutter, crate::BooleanOp::Subtract).unwrap().unwrap();
    let design = cut.to_native().unwrap();
    let selected: Vec<_> =
        design.faces.iter().enumerate().filter(|(_, face)| !matches!(face.surface, Surface::Plane { .. })).map(|(index, _)| index).collect();
    assert_eq!(selected.len(), 27, "all cylindrical and screw-swept surfaces");
    for &face in &selected {
        if let Surface::Cylinder { frame, radius } = &design.faces[face].surface {
            let [x, y, _] = frame.origin;
            assert_eq!((x, y), (0.0, 0.0), "face {face} must keep the construction axis");
            assert!([root_radius, outer_radius].contains(radius), "face {face} must keep its construction radius, was {radius:.17}");
        }
    }
    let cut = Brep::from_record(&design, true).unwrap();
    let (moved, _) = cut.offset_faces_by_index(&selected, -0.2).expect("all 27 lateral faces must move together");
    let record = moved.to_native().unwrap();
    let reopened = Brep::from_record(&record, true).unwrap();
    // A solid has a bounded material region as well as the infinite exterior region.
    let [_, material] = record.regions.as_slice() else { panic!("the offset must keep one bounded region") };
    assert!(!material.void);
    assert_eq!(material.shells.len(), 1);
    assert_eq!(record.shells.len(), 1);
    assert!(solid_volume(&reopened, "reopened offset thread") < cut.volume(1e-7).unwrap());
}

#[test]
fn sweeps_lofts_and_screws() {
    let disc = [circle([5.0, 0.0, 0.0], 2.0)];
    let bend =
        [Curve::Arc { center: [-20.0, 0.0, 0.0], axis: [0.0, -1.0, 0.0], reference: [1.0, 0.0, 0.0], radius: 20.0, start: 0.0, end: PI / 2.0 }];
    // The disc keeps its 5 mm offset from the path: Pappus about the arc's centre at 25.
    let b = Brep::sweep(&disc, &bend, SweepFrame::Follow, true).unwrap();
    assert_close(solid_volume(&b, "bent tube"), PI * 4.0 * (PI / 2.0 * 25.0), 1e-4, "bent tube");
    let sections = vec![vec![circle([0.0; 3], 5.0)], vec![circle([0.0, 0.0, 6.0], 3.0)]];
    let b = Brep::loft(&sections, 1, true).unwrap();
    assert_close(solid_volume(&b, "frustum"), PI * 2.0 * (25.0 + 9.0 + 15.0), 1e-5, "lofted frustum");
    // A ring lofted to a ring: the outline and the hole are one section, lofted loop to loop.
    let ring = |z: f64| {
        let hole = Curve::Arc { center: [0.0, 0.0, z], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: 12.0, start: 0.0, end: TAU };
        vec![circle([0.0, 0.0, z], 20.0), hole]
    };
    let b = Brep::loft(&[ring(0.0), ring(20.0)], 1, true).unwrap();
    assert_close(solid_volume(&b, "tube"), PI * (400.0 - 144.0) * 20.0, 1e-5, "lofted tube");
    // A square to a point 15 above it: a pyramid, A h / 3.
    let base = polygon(&[[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]);
    let b = Brep::loft_to_point(&base, [0.0, 0.0, 15.0]).unwrap();
    assert_close(solid_volume(&b, "pyramid"), 2000.0, 1e-9, "pyramid");
    assert_eq!(Brep::loft_to_point(&base, [3.0, 4.0, 0.0]).err(), Some(Error::Argument), "apex in the base's plane");
    // A circle to a point 5 above it: the cone, pi r^2 h / 3 (#11216); in its plane it is refused.
    let b = Brep::loft_to_point(&[circle([0.0; 3], 5.0)], [0.0, 0.0, 5.0]).unwrap();
    assert_close(solid_volume(&b, "cone"), 125.0 * PI / 3.0, 1e-6, "cone");
    assert_eq!(Brep::loft_to_point(&[circle([0.0; 3], 5.0)], [1.0, 2.0, 0.0]).err(), Some(Error::Argument), "circle, apex in its plane");
    // With a tangent tip the same circle and point make the hemisphere, 2/3 pi r^3, and the
    // square a dome of 2/3 A h (#12195); in the base's plane the point is refused.
    let b = Brep::loft_to_point_tangent(&[circle([0.0; 3], 5.0)], [0.0, 0.0, 5.0]).unwrap();
    assert_close(solid_volume(&b, "hemisphere"), 250.0 * PI / 3.0, 1e-6, "hemisphere");
    let b = Brep::loft_to_point_tangent(&base, [0.0, 0.0, 15.0]).unwrap();
    assert_close(solid_volume(&b, "dome"), 4000.0, 1e-6, "dome");
    assert_eq!(Brep::loft_to_point_tangent(&base, [3.0, 4.0, 0.0]).err(), Some(Error::Argument), "tangent tip, apex in the base's plane");
    let tooth = polygon(&[[4.0, 0.0, 0.0], [4.4, 0.0, 0.0], [4.4, 0.0, 0.4], [4.0, 0.0, 0.4]]);
    let b = Brep::screw_sweep(&tooth, [0.0; 3], [0.0, 0.0, 1.0], 1.0, 3.0, 1e-4).unwrap();
    assert_close(solid_volume(&b, "screw"), 0.16 * TAU * 4.2 * 3.0, 1e-4, "screw sweep");
    let historical = b.to_native().unwrap();
    assert!(historical.faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Sweep { .. })).count() > 2);
    let options = crate::sweeps::ScrewSweepOptions { law: None, join_spline_walls: true, tolerance: 1e-4 };
    let b = Brep::screw_sweep_with_options(&tooth, [0.0; 3], [0.0, 0.0, 1.0], 1.0, 3.0, options).unwrap();
    let record = b.to_native().unwrap();
    let flanks = record.faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Sweep { .. })).count();
    assert_eq!(flanks, 2, "each screw flank must remain one face across the cylinder seams");
    // The tooth moved out 1 mm over its three turns, linearly: A 2 pi (c turns + int offset dt).
    let b = Brep::screw_sweep_with_options(
        &tooth,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        1.0,
        3.0,
        crate::sweeps::ScrewSweepOptions { law: Some(&[(0.0, 0.0), (3.0, 1.0)]), join_spline_walls: true, tolerance: 1e-4 },
    )
    .unwrap();
    assert_close(solid_volume(&b, "radial screw"), 0.16 * TAU * (4.2 * 3.0 + 1.5), 1e-4, "radial screw sweep");
    assert_eq!(b.to_native().unwrap().faces.len(), 6, "a linear radial law needs four continuous walls and two caps");
    // Two constant intervals around a sloping interval, with a partial last turn: keep the
    // law's corners as face boundaries, while joining the half-turn pieces within each interval.
    let law = [(0.0, 0.0), (0.65, 0.0), (1.9, 0.4), (3.2, 0.4)];
    let b = Brep::screw_sweep_with_options(
        &tooth,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        1.0,
        3.2,
        crate::sweeps::ScrewSweepOptions { law: Some(&law), join_spline_walls: true, tolerance: 1e-4 },
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let record = b.to_native().unwrap();
    let splines = record.faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Sweep { .. })).count();
    assert_eq!(splines, 8, "two flanks across three law intervals and two sloping radial walls");
    assert_eq!(Brep::screw_sweep_radial(&tooth, [0.0; 3], [0.0, 0.0, 1.0], 1.0, 3.0, &[(2.0, 0.0), (1.0, 1.0)], 1e-4).err(), Some(Error::Argument));
}

/// a 40×20 rounded rectangle, corner radius 2, and a centred rectangle of width
/// `2 w` and height 1. Pappus: the centroid rides the path, length `104 + 4π` (straights
/// 36+16+36+16 and four quarter circles of radius 2), times the profile area `2 w`.
#[test]
fn near_centre_closed_rounded_rectangle_keeps_its_offset() {
    let z = [0.0, 0.0, 1.0];
    let arc = |center: [f64; 3], reference: [f64; 3]| Curve::Arc { center, axis: z, reference, radius: 2.0, start: 0.0, end: PI / 2.0 };
    let path = vec![
        Curve::Line { start: [-18.0, -10.0, 0.0], end: [18.0, -10.0, 0.0] },
        arc([18.0, -8.0, 0.0], [0.0, -1.0, 0.0]),
        Curve::Line { start: [20.0, -8.0, 0.0], end: [20.0, 8.0, 0.0] },
        arc([18.0, 8.0, 0.0], [1.0, 0.0, 0.0]),
        Curve::Line { start: [18.0, 10.0, 0.0], end: [-18.0, 10.0, 0.0] },
        arc([-18.0, 8.0, 0.0], [0.0, 1.0, 0.0]),
        Curve::Line { start: [-20.0, 8.0, 0.0], end: [-20.0, -8.0, 0.0] },
        arc([-18.0, -8.0, 0.0], [-1.0, 0.0, 0.0]),
    ];
    for w in [2.0 - 1e-6, 2.0 - 1e-9, 2.0, 1.5] {
        let profile = polygon(&[[-18.0, -10.0 - w, 0.0], [-18.0, -10.0 + w, 0.0], [-18.0, -10.0 + w, 1.0], [-18.0, -10.0 - w, 1.0]]);
        let want = (2.0 * w) * (104.0 + 4.0 * PI);
        let (b, _) = Brep::sweep_placed(&profile, &path, SweepFrame::Follow, true).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "w={w}: {} failed\n{}", report.failures, report.text);
        let got = b.volume(1e-12).unwrap();
        assert_close(got, want, 1e-9, &format!("w={w}"));
    }
}

/// the same closed sweep with the inner edge `delta` mm inside the corner centres,
/// `delta` from `6e-6` to `1.5e-5`. Pappus volume `(2 w) (104 + 4 pi)`, and a valid solid.
#[test]
fn a_closed_rounded_sweep_inner_edge_8e_6_to_1_2e_5_inside_builds() {
    let z = [0.0, 0.0, 1.0];
    let arc = |center: [f64; 3], reference: [f64; 3]| Curve::Arc { center, axis: z, reference, radius: 2.0, start: 0.0, end: PI / 2.0 };
    let path = vec![
        Curve::Line { start: [-18.0, -10.0, 0.0], end: [18.0, -10.0, 0.0] },
        arc([18.0, -8.0, 0.0], [0.0, -1.0, 0.0]),
        Curve::Line { start: [20.0, -8.0, 0.0], end: [20.0, 8.0, 0.0] },
        arc([18.0, 8.0, 0.0], [1.0, 0.0, 0.0]),
        Curve::Line { start: [18.0, 10.0, 0.0], end: [-18.0, 10.0, 0.0] },
        arc([-18.0, 8.0, 0.0], [0.0, 1.0, 0.0]),
        Curve::Line { start: [-20.0, 8.0, 0.0], end: [-20.0, -8.0, 0.0] },
        arc([-18.0, -8.0, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let mut failed = String::new();
    for delta in [6e-6, 8e-6, 9e-6, 1e-5, 1.2e-5, 1.5e-5] {
        let w = 2.0 - delta;
        let profile = polygon(&[[-18.0, -10.0 - w, 0.0], [-18.0, -10.0 + w, 0.0], [-18.0, -10.0 + w, 1.0], [-18.0, -10.0 - w, 1.0]]);
        let want = (2.0 * w) * (104.0 + 4.0 * PI);
        let (b, _) = match Brep::sweep_placed(&profile, &path, SweepFrame::Follow, true) {
            Ok(built) => built,
            Err(e) => {
                failed.push_str(&format!("delta={delta}: {e}\n"));
                continue;
            }
        };
        let report = match b.check(CheckLevel::All) {
            Ok(report) => report,
            Err(e) => {
                failed.push_str(&format!("delta={delta}: {e}\n"));
                continue;
            }
        };
        if !report.is_valid() {
            failed.push_str(&format!("delta={delta}: {} failed\n{}", report.failures, report.text));
            continue;
        }
        let got = match b.volume(1e-12) {
            Ok(got) => got,
            Err(e) => {
                failed.push_str(&format!("delta={delta}: {e}\n"));
                continue;
            }
        };
        assert_close(got, want, 1e-9, &format!("delta={delta}"));
    }
    assert!(failed.is_empty(), "{failed}");
}

/// `x` turned by `a` about z, then lifted `z`.
fn turn_up(a: f64, k: f64, z: f64) -> Affine {
    let (s, c) = a.det_sin_cos();
    Affine { m: [[k * c, k * s, 0.0], [-k * s, k * c, 0.0], [0.0, 0.0, 1.0]], t: [0.0, 0.0, z] }
}

#[test]
fn sweeps_through_stations() {
    // A 10 x 10 square up 40, turning 90 degrees: the section area stays, V = 100 * 40.
    let sq = polygon(&[[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
    // Stations 1.4 degrees of twist apart: the skin's free ends keep it within 2e-7 of V = A L.
    let n = 65;
    let f = |i: usize| i as f64 / (n - 1) as f64;
    let twist: Vec<Affine> = (0..n).map(|i| turn_up(PI / 2.0 * f(i), 1.0, 40.0 * f(i))).collect();
    let b = Brep::sweep_stations(&sq, &twist, Ends::Capped).unwrap();
    assert_close(solid_volume(&b, "twisted square"), 4000.0, 1e-6, "twisted square");
    // A disc of radius 5 grown to 10 over 30: a cone frustum.
    let grow: Vec<Affine> = (0..n).map(|i| turn_up(0.0, 1.0 + f(i), 30.0 * f(i))).collect();
    let b = Brep::sweep_stations(&[circle([0.0; 3], 5.0)], &grow, Ends::Capped).unwrap();
    assert_close(solid_volume(&b, "frustum"), 10.0 * PI * 175.0, 1e-6, "scaled disc");
    // The square turned a quarter about z at every station: it ends on itself, joined.
    let ring = polygon(&[[26.0, 0.0, -4.0], [34.0, 0.0, -4.0], [34.0, 0.0, 4.0], [26.0, 0.0, 4.0]]);
    let m = 97;
    let round: Vec<Affine> = (0..m).map(|i| turn_up(TAU * i as f64 / (m - 1) as f64, 1.0, 0.0)).collect();
    let b = Brep::sweep_stations(&ring, &round, Ends::Joined).unwrap();
    assert_close(solid_volume(&b, "ring"), 64.0 * TAU * 30.0, 1e-5, "joined ring");
    // A singular station, too few stations.
    let mut flat = twist.clone();
    flat[4].m[0] = [0.0; 3];
    assert_eq!(Brep::sweep_stations(&sq, &flat, Ends::Capped).err(), Some(Error::Argument));
    assert_eq!(Brep::sweep_stations(&sq, &twist[..1], Ends::Capped).err(), Some(Error::Argument));
}

/// A D (an arc of radius 8 about z from -60 to 240 degrees and its chord) up 20 through a
/// station a degree, turning `twist` and growing to `grow` times its size: the volume after the
/// check passes and the faces on cylinders. With `hole` the D is a hole in a 40 square.
fn d_through_stations(twist: f64, grow: f64, hole: bool) -> (f64, usize) {
    let (a0, a1) = ((-60f64).to_radians(), 240f64.to_radians());
    let at = |a: f64| [8.0 * a.det_cos(), 8.0 * a.det_sin(), 0.0];
    let reference = [a0.det_cos(), a0.det_sin(), 0.0];
    let arc = Curve::Arc { center: [0.0; 3], axis: [0.0, 0.0, 1.0], reference, radius: 8.0, start: 0.0, end: a1 - a0 };
    let d = vec![arc, Curve::Line { start: at(a1), end: at(a0) }];
    let profile = if hole {
        // the hole runs the other way: its arc clockwise about z
        let back = Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, -1.0],
            reference: [a1.det_cos(), a1.det_sin(), 0.0],
            radius: 8.0,
            start: 0.0,
            end: a1 - a0,
        };
        let mut p = polygon(&[[-20.0, -20.0, 0.0], [20.0, -20.0, 0.0], [20.0, 20.0, 0.0], [-20.0, 20.0, 0.0]]);
        p.extend([Curve::Line { start: at(a0), end: at(a1) }, back]);
        p
    } else {
        d
    };
    let n = 1 + (twist.abs().to_degrees().ceil() as usize).max(8);
    let f = |i: usize| i as f64 / (n - 1) as f64;
    let stations: Vec<Affine> = (0..n).map(|i| turn_up(twist * f(i), 1.0 + (grow - 1.0) * f(i), 20.0 * f(i))).collect();
    let b = Brep::sweep_stations(&profile, &stations, Ends::Capped).unwrap();
    let what = format!("D twist {twist} grow {grow} hole {hole}");
    let volume = solid_volume(&b, &what);
    let record = b.to_native().unwrap();
    let cylinders = record.faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Cylinder { .. })).count();
    (volume, cylinders)
}

/// A sweep whose stations carry an arc about its axis onto one cylinder (turning about the arc's
/// axis and moving along it: a twisted straight sweep's rim) makes that arc's wall the exact
/// cylinder, facing out on a solid's rim and in on a hole's, with the volume the section's area
/// times the height. A wall turning a whole turn or more, and a profile that grows (no longer
/// on one cylinder), keep their B-spline walls.
#[test]
fn a_twisted_arc_about_the_axis_sweeps_its_cylinder() {
    let (a0, a1) = ((-60f64).to_radians(), 240f64.to_radians());
    let area = 32.0 * (a1 - a0) + 32.0 * (TAU - (a1 - a0)).det_sin();
    let cases: [(f64, f64, bool, usize, f64, f64, String); 8] = [
        (PI / 4.0, 1.0, false, 1, 20.0 * area, 1e-7, format!("twist {}", PI / 4.0)),
        (PI / 4.0, 1.0, true, 1, 20.0 * (1600.0 - area), 1e-7, format!("hole, twist {}", PI / 4.0)),
        (-PI / 4.0, 1.0, false, 1, 20.0 * area, 1e-7, format!("twist {}", -PI / 4.0)),
        (-PI / 4.0, 1.0, true, 1, 20.0 * (1600.0 - area), 1e-7, format!("hole, twist {}", -PI / 4.0)),
        (0.0, 1.0, false, 1, 20.0 * area, 1e-7, format!("twist {}", 0.0)),
        (0.0, 1.0, true, 1, 20.0 * (1600.0 - area), 1e-7, format!("hole, twist {}", 0.0)),
        // 300 degrees of arc turned 70 more: past a whole turn.
        (70f64.to_radians(), 1.0, false, 0, 20.0 * area, 1e-6, "past a turn".into()),
        // Grown to 1.2 times: the sections' arcs leave the first one's cylinder.
        (PI / 4.0, 1.2, false, 0, 20.0 * area * (1.0 + 0.2 + 0.04 / 3.0), 1e-6, "grown".into()),
    ];
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let cases = &cases;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((twist, scale, hole, expect_cyl, expect_vol, tol, label)) = cases.get(idx) else { break };
                            let (volume, cylinders) = d_through_stations(*twist, *scale, *hole);
                            assert_eq!(cylinders, *expect_cyl, "{label}");
                            assert_close(volume, *expect_vol, *tol, label);
                        }
                    })
                    .expect("spawn twisted arc worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn hostile_curve_lists_are_refused() {
    let nan = [Curve::Line { start: [0.0, f64::NAN, 0.0], end: [1.0, 0.0, 0.0] }];
    assert_eq!(Brep::extrude(&nan, [0.0, 0.0, 1.0], 1.0, 0.0, DraftCorner::default(), true).err(), Some(Error::Argument));
    let bad = [Curve::Nurbs { degree: 3, points: vec![[0.0, 0.0, 0.0, 1.0]; 2], knots: vec![0.0; 6] }];
    assert_eq!(Brep::extrude(&bad, [0.0, 0.0, 1.0], 1.0, 0.0, DraftCorner::default(), true).err(), Some(Error::Argument));
    for profile in [&nan[..], &bad[..], &[]] {
        assert_eq!(Brep::revolve_joining_arcs(profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).err(), Some(Error::Argument));
    }
    assert_eq!(Brep::loft(&[vec![circle([0.0; 3], 1.0)]], 1, true).err(), Some(Error::Argument));
    let sq = polygon(&[[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(Brep::revolve_joining_arcs(&sq, [0.0; 3], [0.0, 1.0, 0.0], 7.0, true).err(), Some(Error::Argument));
    assert_eq!(Brep::screw_sweep(&sq, [0.0; 3], [0.0, 0.0, 1.0], 0.0, 1.0, 1e-4).err(), Some(Error::Argument));
}

/// #21092: a circle of radius 2 in the XZ plane, swept round a circle of radius 30 in the same
/// plane, turning with it, moves within its own plane, so its walls lie on top of each other.
/// Fitting a trim curve to them, the drop of an edge onto the folded wall reached a span one
/// parameter step long across the wall's seam, whose midpoint rounds onto its start: split there,
/// its empty half passed, and the span came back unchanged for ever. The sweep must return, and
/// not with a valid sheet. Run on a thread so that a hang fails the test instead of stalling it.
#[test]
fn a_circle_swept_round_a_circle_in_its_own_plane_returns() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ring = [Curve::Arc { center: [30.0, 0.0, 0.0], axis: [0.0, -1.0, 0.0], reference: [1.0, 0.0, 0.0], radius: 2.0, start: 0.0, end: TAU }];
        let path = [
            Curve::Arc { center: [0.0; 3], axis: [0.0, 1.0, 0.0], reference: [1.0, 0.0, 0.0], radius: 30.0, start: 0.0, end: PI },
            Curve::Arc { center: [0.0; 3], axis: [0.0, 1.0, 0.0], reference: [-1.0, 0.0, 0.0], radius: 30.0, start: 0.0, end: PI },
        ];
        let valid =
            Brep::sweep(&ring, &path, SweepFrame::Follow, false).ok().and_then(|b| b.check(CheckLevel::All).ok()).is_some_and(|r| r.is_valid());
        let _ = tx.send(valid);
    });
    let valid = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the sweep did not return within 60 s");
    assert!(!valid, "a circle swept within its own plane is no valid sheet");
}

/// the closed rounded sweep scaled by `s = 1e-3`, with an absolute inner offset of
/// 1e-5 (not scaled). Path length `(104 + 4 pi) s`, profile area `2 w * s`. A refusal must name
/// its reason. A body must pass `check(All)` and match Pappus within 1e-9 relative: a valid
/// solid whose volume misses that is a silent drift.
#[test]
fn small_closed_rounded_sweep_absolute_offset_does_not_drift() {
    let s = 1e-3;
    let z = [0.0, 0.0, 1.0];
    let arc = |center: [f64; 3], reference: [f64; 3]| Curve::Arc { center, axis: z, reference, radius: 2.0 * s, start: 0.0, end: PI / 2.0 };
    let path = vec![
        Curve::Line { start: [-18.0 * s, -10.0 * s, 0.0], end: [18.0 * s, -10.0 * s, 0.0] },
        arc([18.0 * s, -8.0 * s, 0.0], [0.0, -1.0, 0.0]),
        Curve::Line { start: [20.0 * s, -8.0 * s, 0.0], end: [20.0 * s, 8.0 * s, 0.0] },
        arc([18.0 * s, 8.0 * s, 0.0], [1.0, 0.0, 0.0]),
        Curve::Line { start: [18.0 * s, 10.0 * s, 0.0], end: [-18.0 * s, 10.0 * s, 0.0] },
        arc([-18.0 * s, 8.0 * s, 0.0], [0.0, 1.0, 0.0]),
        Curve::Line { start: [-20.0 * s, 8.0 * s, 0.0], end: [-20.0 * s, -8.0 * s, 0.0] },
        arc([-18.0 * s, -8.0 * s, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let w = 2.0 * s - 1e-5;
    let profile = polygon(&[
        [-18.0 * s, -10.0 * s - w, 0.0],
        [-18.0 * s, -10.0 * s + w, 0.0],
        [-18.0 * s, -10.0 * s + w, 1.0 * s],
        [-18.0 * s, -10.0 * s - w, 1.0 * s],
    ]);
    let path_length = (104.0 + 4.0 * PI) * s;
    let area = (2.0 * w) * s;
    let want = area * path_length;
    match Brep::sweep_placed(&profile, &path, SweepFrame::Follow, true) {
        Err(e) => {
            let reason = e.to_string();
            assert!(!reason.trim().is_empty(), "refusal has an empty reason");
        }
        Ok((b, _)) => {
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{} failed\n{}", report.failures, report.text);
            assert_close(b.volume(1e-12).unwrap(), want, 1e-9, "scaled closed sweep");
        }
    }
}

/// a corner under 0.5 mm, inner edge between the scaled band and the sweep tolerance,
/// must still build the base's valid solid. The 8-segment rounded rectangle scaled by
/// `s = 5e-4` (corner radius `2 s = 1e-3`). Inner edge `delta` inside the corner centres,
/// profile height `s`. Pappus is `2 w s (104 + 4 pi) s`, within 1e-9 relative.
#[test]
fn closed_sweep_corner_under_half_mm_keeps_base_on_axis() {
    let s = 5e-4;
    let delta = 1.555_634_918_610_404_7e-7_f64;
    let z = [0.0, 0.0, 1.0];
    let arc = |center: [f64; 3], reference: [f64; 3]| Curve::Arc { center, axis: z, reference, radius: 2.0 * s, start: 0.0, end: PI / 2.0 };
    let path = vec![
        Curve::Line { start: [-18.0 * s, -10.0 * s, 0.0], end: [18.0 * s, -10.0 * s, 0.0] },
        arc([18.0 * s, -8.0 * s, 0.0], [0.0, -1.0, 0.0]),
        Curve::Line { start: [20.0 * s, -8.0 * s, 0.0], end: [20.0 * s, 8.0 * s, 0.0] },
        arc([18.0 * s, 8.0 * s, 0.0], [1.0, 0.0, 0.0]),
        Curve::Line { start: [18.0 * s, 10.0 * s, 0.0], end: [-18.0 * s, 10.0 * s, 0.0] },
        arc([-18.0 * s, 8.0 * s, 0.0], [0.0, 1.0, 0.0]),
        Curve::Line { start: [-20.0 * s, 8.0 * s, 0.0], end: [-20.0 * s, -8.0 * s, 0.0] },
        arc([-18.0 * s, -8.0 * s, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let w = 1e-3 - delta;
    let profile =
        polygon(&[[-18.0 * s, -10.0 * s - w, 0.0], [-18.0 * s, -10.0 * s + w, 0.0], [-18.0 * s, -10.0 * s + w, s], [-18.0 * s, -10.0 * s - w, s]]);
    let want = 2.0 * w * s * (104.0 + 4.0 * PI) * s;
    let (b, _) = match Brep::sweep_placed(&profile, &path, SweepFrame::Follow, true) {
        Ok(built) => built,
        Err(e) => panic!("{e}"),
    };
    let report = match b.check(CheckLevel::All) {
        Ok(report) => report,
        Err(e) => panic!("{e}"),
    };
    assert!(report.is_valid(), "{} failed\n{}", report.failures, report.text);
    let got = match b.volume(1e-12) {
        Ok(got) => got,
        Err(e) => panic!("{e}"),
    };
    assert_close(got, want, 1e-9, "sub-0.5 mm closed sweep");
}

/// the open run `l1`, `a1`, `l2` of the rounded rectangle (a curve sweep along an open path),
/// the inner edge `delta` mm inside the corner centre, `delta` from `1e-6` to `1.5e-5`. Only a
/// closed path refuses a wall within tolerance of singular (the piece-by-piece sweep takes
/// over there), so an open path still builds, with the Pappus volume: profile area `2 w`
/// times the run's length `36 + pi + 16`.
#[test]
fn an_open_rounded_sweep_with_the_inner_edge_near_a_corner_centre_still_builds() {
    let z = [0.0, 0.0, 1.0];
    let path = vec![
        Curve::Line { start: [-18.0, -10.0, 0.0], end: [18.0, -10.0, 0.0] },
        Curve::Arc { center: [18.0, -8.0, 0.0], axis: z, reference: [0.0, -1.0, 0.0], radius: 2.0, start: 0.0, end: PI / 2.0 },
        Curve::Line { start: [20.0, -8.0, 0.0], end: [20.0, 8.0, 0.0] },
    ];
    let mut failed = String::new();
    for delta in [1e-6, 6e-6, 1e-5, 1.5e-5] {
        let w = 2.0 - delta;
        let profile = polygon(&[[-18.0, -10.0 - w, 0.0], [-18.0, -10.0 + w, 0.0], [-18.0, -10.0 + w, 1.0], [-18.0, -10.0 - w, 1.0]]);
        let want = (2.0 * w) * (36.0 + PI + 16.0);
        match Brep::sweep(&profile, &path, SweepFrame::Follow, true).map(|b| b.volume(1e-12)) {
            Ok(Ok(got)) if (got - want).abs() <= 1e-9 * want => {}
            other => failed.push_str(&format!("delta={delta}: {other:?} vs {want}\n")),
        }
    }
    assert!(failed.is_empty(), "{failed}");
}
