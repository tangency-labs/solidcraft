//! Regression test for WR-590 (the fork's tangency-labs/smlib@e4f1377, capi test
//! `sweeps`, "revolve horn disc"): the whole disc of radius 5 centred 5 from the Z axis,
//! in the XZ plane, touching the axis at the origin, turned a quarter, half and three
//! quarters of a turn and capped (a horn torus part). Its circle starts on the far side
//! (10, 0, 0), up at (5, 0, 5), or at the origin. Upstream's
//! `SmRotationalSweepGeometry::CheckCurveSweep` refuses a curve that meets the axis
//! anywhere but at its ends (`SM_SC_ROT_ON_CURVE`), so the first two starts fail with
//! `SM_ERR`. The sweep splits the circle at the origin first (and joins its last piece back onto its first), and every start gives
//! one turned face and two end discs of volume turn * 2 pi 5 * pi 25 (Pappus).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::sweep::api_brep::create_rotational_sweep;
use solidcore::{Kernel, Point3, Vec3};
use std::f64::consts::PI;

/// The circle's reference directions: it starts at (10, 0, 0), (5, 0, 5) and the origin.
const REFS: [Vec3; 3] = [
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
    Vec3::new(-1.0, 0.0, 0.0),
];
const TURNS: [f64; 3] = [0.25, 0.5, 0.75];

/// The disc's circle: centre (5, 0, 0), normal -Y, starting along `reference`.
fn disc(k: &Kernel, reference: Vec3) -> Curve {
    let normal = Vec3::new(0.0, -1.0, 0.0);
    let frame = Axis2Placement::new(
        Point3::new(5.0, 0.0, 0.0),
        reference,
        normal.cross(reference),
    );
    Curve::from(Ellipse::create_canonical_circle(k, &frame, 5.0, None, None).unwrap())
}

/// The capped turn of the disc about Z by `turn` of a whole turn.
fn revolve(reference: Vec3, turn: f64) -> (Kernel, solidcore::Result<solidcore::Brep>) {
    let mut k = Kernel::default();
    let c = disc(&k, reference);
    let r = create_rotational_sweep(
        &mut k,
        &[Some(&c)],
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        360.0 * turn,
        true,
    );
    (k, r)
}

fn volume(k: &Kernel, b: &mut solidcore::Brep) -> f64 {
    volume_to(k, b, 1e-3)
}

/// The volume of `b`, integrated to `accuracy`.
fn volume_to(k: &Kernel, b: &mut solidcore::Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

/// An exact surface of revolution about Z a face of the turned rectangle must lie on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Exact {
    /// The plane `z = c`.
    Plane(f64),
    /// The cylinder of radius `r` about Z.
    Cylinder(f64),
}

impl Exact {
    fn distance(self, p: Point3) -> f64 {
        match self {
            Self::Plane(c) => (p.z - c).abs(),
            Self::Cylinder(r) => (det::hypot(p.x, p.y) - r).abs(),
        }
    }
}

/// Each face of `b` lies on exactly one of `surfaces`, each surface carrying one face: a 5 x 5
/// grid over the face's UV domain is within `1e-9` of it (a plane face's domain box reaches
/// past its disc, still on the plane; a turned line is exactly its cylinder).
fn faces_on_exact_surfaces(k: &Kernel, b: &solidcore::Brep, surfaces: &[Exact]) {
    use solidcore::math::Point2;
    use solidcore::topology::face;
    let mut carried = vec![0usize; surfaces.len()];
    for &f in b.face_list() {
        let surface = face::p2::surface(b, f).unwrap().unwrap();
        let dom = face::p2::uv_domain(b, f).unwrap();
        let (u, v) = (dom.u_interval(), dom.v_interval());
        let mut worst = vec![0.0f64; surfaces.len()];
        for i in 0..=4 {
            for j in 0..=4 {
                let uv = Point2::new(
                    u.min() + (u.max() - u.min()) * f64::from(i) / 4.0,
                    v.min() + (v.max() - v.min()) * f64::from(j) / 4.0,
                );
                let p = surface.evaluate_point(k, uv).unwrap();
                for (w, s) in worst.iter_mut().zip(surfaces) {
                    *w = w.max(s.distance(p));
                }
            }
        }
        let on: Vec<usize> = (0..surfaces.len()).filter(|&i| worst[i] <= 1e-9).collect();
        assert_eq!(
            on.len(),
            1,
            "face {f:?}: distances {worst:?} to {surfaces:?}"
        );
        carried[on[0]] += 1;
    }
    assert!(
        carried.iter().all(|&c| c == 1),
        "faces per surface {carried:?} of {surfaces:?}"
    );
}

/// At the half turn (the integration is slow on the horn torus's apex): the Pappus
/// volume, to the integration tolerance.
fn check_volume(k: &Kernel, b: &mut solidcore::Brep, reference: Vec3, turn: f64) {
    if (turn - 0.5).abs() > 1e-12 {
        return;
    }
    let want = turn * 2.0 * PI * 5.0 * PI * 25.0;
    let got = volume(k, b);
    assert!(
        (got - want).abs() <= 1e-3 * want,
        "ref {reference:?} turn {turn}: volume {got}, want {want}"
    );
}

#[test]
fn wr_590_on_every_start_turns_into_three_faces_of_the_pappus_volume() {
    for reference in REFS {
        for turn in TURNS {
            let (k, r) = revolve(reference, turn);
            let mut b = r.unwrap_or_else(|e| panic!("ref {reference:?} turn {turn}: {e}"));
            solidcore::topology::integrity::check(&b).unwrap();
            assert_eq!(b.face_list().len(), 3, "ref {reference:?} turn {turn}");
            assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
            check_volume(&k, &mut b, reference, turn);
        }
    }
}

/// A crossing radial segment sweeps each inner radius twice. Closed, the reported
/// rectangle used to produce an annulus of radii 10 and 50 rather than a disc.
#[test]
fn full_revolution_refuses_crossing_profiles_but_keeps_axis_contacts() {
    use solidcore::curve::line::Line;
    for cap in [false, true] {
        for inner in [-10.0, 0.0, 5.0] {
            let mut k = Kernel::default();
            let points = [
                Point3::new(inner, 0.0, 0.0),
                Point3::new(50.0, 0.0, 0.0),
                Point3::new(50.0, 0.0, 10.0),
                Point3::new(inner, 0.0, 10.0),
            ];
            let curves: Vec<Curve> = (0..4)
                .map(|i| {
                    Curve::from(
                        Line::create_line_segment(3, points[i], points[(i + 1) % 4], None).unwrap(),
                    )
                })
                .collect();
            let refs: Vec<_> = curves.iter().map(Some).collect();
            for angle in [359.999999, 360.0] {
                let result =
                    create_rotational_sweep(&mut k, &refs, Point3::ZERO, Vec3::Z, angle, cap);
                if inner < 0.0 {
                    let Err(error) = result else {
                        panic!("overlapping full turn must be refused")
                    };
                    assert!(
                        error.to_string().contains("crosses the revolution axis"),
                        "{error}"
                    );
                } else {
                    let mut body = result.expect("a profile touching or clear of the axis builds");
                    solidcore::topology::integrity::check(&body).unwrap();
                    // Each profile line off the axis turns into one face on its exact
                    // surface: the outer side (x = 50) the cylinder r = 50, the bottom and top
                    // the planes z = 0 and z = 10, and at inner = 5 the inner side the
                    // cylinder r = 5. At inner = 0 the inner side lies on the axis and sweeps
                    // no face: the bottom and top become discs that close at the axis.
                    // Each profile corner off the axis traces one closed circle edge with one
                    // vertex on it; a corner on the axis traces nothing (no vertex, no edge).
                    // A cylinder face keeps the line it was turned from as its one seam edge;
                    // a plane face needs no seam (its loops are the circles). So, with L loops
                    // and V - E + F - (L - F) = 2 (1 - genus):
                    // axis contact: 3 faces, 2 circles + 1 seam = 3 edges, 2 vertices, one
                    // loop per face; 2 - 3 + 3 - 0 = 2, genus 0 (a solid cylinder).
                    // annular: 4 faces, 4 circles + 2 seams = 6 edges, 4 vertices, the two
                    // annuli two loops each (L = 6); 4 - 6 + 4 - 2 = 0, genus 1 (a tube).
                    let (faces, edges, vertices, surfaces) = if inner == 0.0 {
                        (
                            3,
                            3,
                            2,
                            vec![Exact::Cylinder(50.0), Exact::Plane(0.0), Exact::Plane(10.0)],
                        )
                    } else {
                        (
                            4,
                            6,
                            4,
                            vec![
                                Exact::Cylinder(50.0),
                                Exact::Cylinder(inner),
                                Exact::Plane(0.0),
                                Exact::Plane(10.0),
                            ],
                        )
                    };
                    let counts = (
                        body.face_list().len(),
                        body.edge_list().len(),
                        body.vertex_list().len(),
                    );
                    assert_eq!(
                        counts,
                        (faces, edges, vertices),
                        "inner {inner} angle {angle} cap {cap}: (faces, edges, vertices)"
                    );
                    faces_on_exact_surfaces(&k, &body, &surfaces);
                    // Every vertex is a profile corner off the axis: on a side's radius, at
                    // z = 0 or 10.
                    for &v in body.vertex_list() {
                        let p = solidcore::topology::vertex::point(&body, v).unwrap();
                        let r = det::hypot(p.x, p.y);
                        assert!(
                            [inner, 50.0].iter().any(|&c| (r - c).abs() <= 1e-9)
                                && [0.0, 10.0].iter().any(|&c| (p.z - c).abs() <= 1e-9),
                            "vertex at {p:?}"
                        );
                    }
                    let want = PI * (2500.0 - inner * inner) * 10.0;
                    let got = volume(&k, &mut body);
                    assert!((got - want).abs() < 1e-3 * want, "{got} != {want}");
                }
            }
            // An open crossing line must also report the overlap, rather than make
            // a single annular sheet which covers the inner ten millimetres twice.
            if inner < 0.0 {
                let error = create_rotational_sweep(
                    &mut k,
                    &[Some(&curves[0])],
                    Point3::ZERO,
                    Vec3::Z,
                    360.0,
                    false,
                )
                .err()
                .unwrap_or_else(|| panic!("crossing open profile must be refused"));
                assert!(error.to_string().contains("crosses the revolution axis"));
            }
        }
    }
}

/// A trimmed arc is read over its own interval (#25645): the half circle x >= 2 of the circle
/// of radius 4 centred (2, 0, 5), closed by its chord on x = 2, turned a whole turn about Z.
/// The whole circle reaches x = -2, across the axis, and alone is refused; the arc stays
/// between x = 2 and x = 6, so the half disc builds a ring. Its volume (Pappus): the half
/// disc's area 8 pi times the turn of its centroid, 2 pi (2 + 4 r / (3 pi)) with r = 4,
/// 32 pi^2 + 256 pi / 3.
#[test]
fn full_revolution_reads_a_trimmed_arc_over_its_interval() {
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::nurbs::b_spline_curve_n_lib::TrimMode;
    let mut k = Kernel::default();
    // Angle 0 at (2, 0, 1), 90 at (6, 0, 5), 180 at (2, 0, 9).
    let frame = Axis2Placement::new(
        Point3::new(2.0, 0.0, 5.0),
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    let whole = Curve::from(Ellipse::create_canonical_circle(&k, &frame, 4.0, None, None).unwrap());
    let error =
        create_rotational_sweep(&mut k, &[Some(&whole)], Point3::ZERO, Vec3::Z, 360.0, true)
            .err()
            .unwrap_or_else(|| panic!("the whole circle crosses the axis"));
    assert!(
        error.to_string().contains("crosses the revolution axis"),
        "{error}"
    );

    let mut arc = whole.clone();
    let lo = arc.convert_t_from_step_to_nurbs(&k, 0.0).unwrap();
    let hi = arc.convert_t_from_step_to_nurbs(&k, 180.0).unwrap();
    let mut ivl = Extent1d::from_min_max(lo, hi);
    arc.trim(&k, &mut ivl, TrimMode::Silent).unwrap();
    let ends = arc.ends(&k).unwrap();
    assert!(
        (ends.start - Point3::new(2.0, 0.0, 1.0)).length() < 1e-12,
        "{:?}",
        ends.start
    );
    assert!(
        (ends.end - Point3::new(2.0, 0.0, 9.0)).length() < 1e-12,
        "{:?}",
        ends.end
    );
    let chord = Curve::from(
        Line::create_line_segment(
            3,
            Point3::new(2.0, 0.0, 9.0),
            Point3::new(2.0, 0.0, 1.0),
            None,
        )
        .unwrap(),
    );
    let mut body = create_rotational_sweep(
        &mut k,
        &[Some(&arc), Some(&chord)],
        Point3::ZERO,
        Vec3::Z,
        360.0,
        true,
    )
    .unwrap_or_else(|e| panic!("an arc clear of the axis builds: {e}"));
    solidcore::topology::integrity::check(&body).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&body).unwrap());
    let want = 32.0 * PI * PI + 256.0 * PI / 3.0;
    let got = volume_to(&k, &mut body, 1e-6);
    assert!((got - want).abs() <= 1e-6 * want, "{got} != {want}");
}

/// An undecided side of the axis is never taken as proof (#25645). An open wire: the radial
/// line from x = 50 to x = 1, then a quadratic B-spline whose first span's radial Bézier
/// controls are [1, -3, 1] (reaching x = -1, across the axis) and whose 5000 following spans'
/// are [1, -1, 1] (touching the axis at their middles). The search takes the spans from the
/// last, and each touching span takes one halving to rule out, so the search's 4096 halvings
/// run out before the crossing span is decided: the sweep is refused, naming that bound,
/// rather than built as if the curve kept to one side.
#[test]
fn full_revolution_refuses_when_the_axis_side_search_runs_out() {
    use solidcore::curve::line::Line;
    use solidcore::nurbs::b_spline_curve::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    const TOUCHING: usize = 5000;
    let mut k = Kernel::default();
    let mut points = vec![
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(-3.0, 0.0, 1.0),
        Point3::new(1.0, 0.0, 2.0),
    ];
    for i in 0..TOUCHING {
        let z = 2.0 * (i as f64) + 3.0;
        points.push(Point3::new(-1.0, 0.0, z));
        points.push(Point3::new(1.0, 0.0, z + 1.0));
    }
    let spans = TOUCHING + 1;
    let knots: Vec<f64> = (0..=spans).map(|i| i as f64).collect();
    let mut mult = vec![2usize; spans + 1];
    mult[0] = 3;
    mult[spans] = 3;
    let spline = Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mult,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap(),
    );
    let line = Curve::from(
        Line::create_line_segment(
            3,
            Point3::new(50.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            None,
        )
        .unwrap(),
    );
    let error = create_rotational_sweep(
        &mut k,
        &[Some(&line), Some(&spline)],
        Point3::ZERO,
        Vec3::Z,
        360.0,
        false,
    )
    .err()
    .unwrap_or_else(|| panic!("an undecided crossing must not build"));
    assert!(
        matches!(
            error.sweep_failure(),
            Some(solidcore::error::sweep::SweepFailure::AxisSideUndecided { pieces: 4096 })
        ),
        "{error}"
    );
    assert!(error.to_string().contains("not decided within"), "{error}");
}
