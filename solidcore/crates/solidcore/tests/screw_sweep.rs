//! `sweep::screw` (the SolidCraft fork's `smlib_screw_sweep`, #1162, #1163): a profile in
//! the half-plane `y = 0, x > 0` carried about `+z` through the origin.
//!
//! - Every B-spline wall, sampled five points across each knot span both ways, lies within
//!   the tolerance asked of its true screw surface, end spans included (#1162). A point's
//!   distance is taken in its meridian plane to the profile the motion carries there,
//!   which bounds its distance to the screw surface from above.
//! - A profile line parallel to the axis sweeps exact cylinders of its radius (#1163).
//! - A screw motion keeps volume as a revolution does: a square tooth's sweep is its area
//!   times `2 pi` times its centroid radius times the turns (Pappus).
//! - Every B-spline wall is its definition's net (#2572): the profile under the screw
//!   motion in closed form, within the certified bound of the wall at parameters off its
//!   knots, the bound at most the tolerance asked and no looser than the wall's true
//!   distance; read through `NetScope` as a blend is, and carried through the net's edits.
//!   Every wall face is a definition or of a kind `data/sweep_definition_ledger/` lists.
//! - A joined flank's trims, one along each half turn beside a cylinder piece, are proved
//!   within their edges' tolerance by their control points, with no bisection (stress
//!   corpus S0252).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point2, Point3, Vec3};
use solidcore::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use solidcore::nurbs::b_spline_surface::SurfParamType;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::query::curve_surface_gap::{
    trim_image_gap_bound_within, trim_same_parameter_gap_bound_within,
};
use solidcore::surface::procedural_blend::NetScope;
use solidcore::surface::procedural_sweep::{ProceduralSweep, MAX_HALF_ANGLE};
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::sweep::screw::MAX_STATIONS;
use solidcore::sweep::screw::{
    screw_sweep, screw_sweep_body, screw_sweep_radial, screw_sweep_radial_body, screw_sweep_walls,
    screw_sweep_with, Walls,
};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::brep::{p1, p2};
use solidcore::topology::{edgeuse, face};
use solidcore::SolidError;
use solidcore::{Brep, Kernel};

use solidcore::math::det;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

const O: Point3 = Point3::new(0.0, 0.0, 0.0);
const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// A profile in the meridian half-plane: polygon corners `(r, z)`, or one circle.
enum Meridian {
    Polygon(Vec<(f64, f64)>),
    Circle { r: f64, z: f64, radius: f64 },
}

impl Meridian {
    /// The distance in the meridian plane from `(r, z)` to the profile's boundary.
    fn distance(&self, r: f64, z: f64) -> f64 {
        match self {
            Self::Circle {
                r: cr,
                z: cz,
                radius,
            } => (det::hypot(r - cr, z - cz) - radius).abs(),
            Self::Polygon(rz) => {
                let mut best = f64::INFINITY;
                for (&(ax, az), &(bx, bz)) in rz.iter().zip(rz.iter().cycle().skip(1)) {
                    let (dx, dz) = (bx - ax, bz - az);
                    let t = (((r - ax) * dx + (z - az) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
                    best = best.min(det::hypot(r - ax - t * dx, z - az - t * dz));
                }
                best
            }
        }
    }

    fn curves(&self) -> Vec<Curve> {
        match self {
            Self::Polygon(rz) => rz
                .iter()
                .zip(rz.iter().cycle().skip(1))
                .map(|(&(ar, az), &(br, bz))| {
                    Curve::from(
                        create_line_segment(Point3::new(ar, 0.0, az), Point3::new(br, 0.0, bz))
                            .unwrap(),
                    )
                })
                .collect(),
            Self::Circle { r, z, radius } => {
                let frame = Axis2Placement::new(Point3::new(*r, 0.0, *z), Vec3::X, Vec3::Z);
                let c = BSplineCurve::create_circle_segment(
                    3,
                    &frame,
                    *radius,
                    0.0,
                    360.0,
                    NurbCircleParam::Quadratic,
                )
                .unwrap();
                vec![Curve::from(c)]
            }
        }
    }
}

/// The radial offset of a law at `turn` (piecewise linear, held beyond).
fn law_offset(law: &[(f64, f64)], turn: f64) -> f64 {
    let Some(&(t0, o0)) = law.first() else {
        return 0.0;
    };
    if turn <= t0 {
        return o0;
    }
    for w in law.windows(2) {
        let ((ta, oa), (tb, ob)) = (w[0], w[1]);
        if turn <= tb {
            return oa + (ob - oa) * (turn - ta) / (tb - ta);
        }
    }
    law.last().unwrap().1
}

/// The farthest the B-spline walls of `b` stray from the true screw surfaces of `m`,
/// and the cylinder faces' radii.
fn screw_deviation(
    k: &Kernel,
    b: &Brep,
    m: &Meridian,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
) -> (f64, Vec<f64>) {
    let mut worst: f64 = 0.0;
    let mut cylinders = Vec::new();
    for f in p1::faces(b, None).unwrap() {
        let surface = face::p2::surface(b, f).unwrap().unwrap();
        match surface.kind() {
            SurfaceKind::Cone(c) => {
                assert!(c.is_cylinder(), "a cone face");
                cylinders.push(c.radius(0.0));
            }
            SurfaceKind::BSpline(s) => {
                let can = s.canonical().unwrap();
                for u in can.u_knots.windows(2) {
                    for v in can.v_knots.windows(2) {
                        if u[1] <= u[0] || v[1] <= v[0] {
                            continue;
                        }
                        for a in 0..=4 {
                            for c in 0..=4 {
                                let uu = u[0] + (u[1] - u[0]) * f64::from(a) / 4.0;
                                let vv = v[0] + (v[1] - v[0]) * f64::from(c) / 4.0;
                                let q = surface.evaluate_point(k, Point2::new(uu, vv)).unwrap();
                                let r = det::hypot(q.x, q.y);
                                let mut theta = det::atan2(q.y, q.x);
                                if theta < 0.0 {
                                    theta += 2.0 * PI;
                                }
                                let mut best = f64::INFINITY;
                                for kk in -1..=(turns as i32 + 1) {
                                    let angle = theta + 2.0 * PI * f64::from(kk);
                                    if !(-1e-9..=2.0 * PI * turns + 1e-9).contains(&angle) {
                                        continue;
                                    }
                                    let turn = angle / (2.0 * PI);
                                    best = best.min(
                                        m.distance(r - law_offset(law, turn), q.z - pitch * turn),
                                    );
                                }
                                worst = worst.max(best);
                            }
                        }
                    }
                }
            }
            // the caps
            SurfaceKind::Plane(_) => {}
            _ => panic!("unexpected face surface"),
        }
    }
    (worst, cylinders)
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-6, &attrs).unwrap()
}

/// SolidCraft's coil of case 2552: a 0.9 square from r 4.1 to 5, pitch 1.5, 10 high.
fn coil() -> Meridian {
    Meridian::Polygon(vec![(4.1, 0.0), (5.0, 0.0), (5.0, 0.9), (4.1, 0.9)])
}

/// The groove of an M10x1.5 thread (ISO 68-1).
fn m10_groove(p: f64) -> Meridian {
    let h = p * 3f64.sqrt() / 2.0;
    let slope = det::tan(PI / 6.0);
    let r0 = 5.0 - 5.0 * h / 8.0;
    let w0 = p / 8.0;
    let r1 = 5.0 + 0.05 * p;
    let w1 = (p / 4.0 + 2.0 * (r1 - r0) * slope) / 2.0;
    Meridian::Polygon(vec![
        (r0, -p - w0),
        (r1, -p - w1),
        (r1, -p + w1),
        (r0, -p + w0),
    ])
}

#[test]
fn issue_1162_coil_walls_stay_within_the_tolerance() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 10.0 / 1.5);
    let tol = p * 1e-4;
    let m = coil();
    let b = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    let (dev, cylinders) = screw_deviation(&k, &b, &m, p, turns, &[]);
    assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
    assert!(!cylinders.is_empty());
}

#[test]
fn issue_1162_round_wire_walls_stay_within_the_tolerance() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 2.25);
    let tol = p * 1e-4;
    let m = Meridian::Circle {
        r: 4.55,
        z: 0.45,
        radius: 0.4,
    };
    let b = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    let (dev, cylinders) = screw_deviation(&k, &b, &m, p, turns, &[]);
    assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
    // a curved profile sweeps no cylinder
    assert!(cylinders.is_empty());
}

#[test]
fn issue_1163_axial_lines_sweep_exact_cylinders() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 3.0);
    let tol = p * 1e-4;
    for (m, radii) in [
        (coil(), vec![4.1, 5.0]),
        (m10_groove(p), {
            let h = p * 3f64.sqrt() / 2.0;
            vec![5.0 - 5.0 * h / 8.0, 5.0 + 0.05 * p]
        }),
    ] {
        let b = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
        assert!(p2::is_manifold_solid(&b).unwrap());
        let (dev, cylinders) = screw_deviation(&k, &b, &m, p, turns, &[]);
        assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
        // both lines along the axis, in half turns: at least 2 x 6 cylinder faces
        assert!(cylinders.len() >= 12, "{} cylinder faces", cylinders.len());
        for r in cylinders {
            assert!(
                radii.iter().any(|&x| (r - x).abs() <= 1e-12),
                "cylinder radius {r}, profile lines at {radii:?}"
            );
        }
    }
}

#[test]
fn square_tooth_volume_is_pappus() {
    let mut k = Kernel::default();
    let tooth = Meridian::Polygon(vec![(4.0, 0.0), (4.4, 0.0), (4.4, 0.4), (4.0, 0.4)]);
    let expected = 0.16 * 2.0 * PI * 4.2 * 3.0;
    for pitch in [1.0, -1.0] {
        let mut b = screw_sweep(&mut k, &tooth.curves(), O, Z, pitch, 3.0, 1e-4).unwrap();
        let v = volume(&k, &mut b);
        assert!(
            (v - expected).abs() <= 2e-3 * expected,
            "pitch {pitch}: volume {v}, expected {expected}"
        );
    }
}

/// A case of [`a_section_with_an_edge_on_the_axis_builds_its_coil`]: the section's corners
/// #23809: a section with an edge on the axis is a valid coil, its walls meeting along the
/// axis. A 4 x 2 rectangle from the axis out (area 8, centroid 2 off it), pitch 8, 3 turns: by
/// Pappus its volume is `2 pi * 3 * 8 * 2 = 96 pi`; half of it cut off along a diagonal, a
/// triangle of area 4 with its centroid 4/3 off the axis, `2 pi * 3 * 4 * 4/3 = 32 pi`. A
/// triangle that only touches the axis at its corner (centroid 8/3 off it) builds as well:
/// `2 pi * 3 * 4 * 8/3 = 64 pi`. The rectangle also builds an eighth of a turn, which rises 1,
/// less than the edge, so the caps meet along the axis (`2 pi / 8 * 8 * 2 = 4 pi`), a part turn
/// (`2.6 * 32 pi`), and turns that meet at pitch 1.5: along each radius the union of three
/// intervals 2 long, 1.5 apart, is `3 * 2 - 2 * 0.5 = 5` long, `2 pi * 8 * 5 = 80 pi`. Moved
/// 0.5 off the axis by a radial law, the edge sweeps a wall again: centroid 2.5 off the axis,
/// `2 pi * 3 * 8 * 2.5 = 120 pi`. An edge a little off the axis sweeps its own cylinder.
#[test]
fn a_section_with_an_edge_on_the_axis_builds_its_coil() {
    // a section, pitch, turns, radial law and expected volume
    type Case<'a> = (Vec<(f64, f64)>, f64, f64, Option<&'a [(f64, f64)]>, f64);
    let mut k = Kernel::default();
    let rectangle = vec![(0.0, -1.0), (4.0, -1.0), (4.0, 1.0), (0.0, 1.0)];
    let moved: &[(f64, f64)] = &[(0.0, 0.5), (3.0, 0.5)];
    let mut cases: Vec<Case<'_>> = Vec::new();
    for (section, expected) in [
        (rectangle.clone(), 96.0 * PI),
        (vec![(0.0, -1.0), (4.0, -1.0), (0.0, 1.0)], 32.0 * PI),
        (vec![(0.0, 0.0), (4.0, -1.0), (4.0, 1.0)], 64.0 * PI),
    ] {
        for pitch in [8.0, -8.0] {
            cases.push((section.clone(), pitch, 3.0, None, expected));
        }
    }
    cases.push((rectangle.clone(), 8.0, 0.125, None, 4.0 * PI));
    cases.push((rectangle.clone(), 8.0, 2.6, None, 2.6 * 32.0 * PI));
    cases.push((rectangle.clone(), 1.5, 3.0, None, 80.0 * PI));
    cases.push((rectangle, 8.0, 3.0, Some(moved), 120.0 * PI));
    // An edge only 5e-4 off the axis is no edge on it: it sweeps its own thin cylinder, area
    // times centroid `2 (4 - a) (4 + a) / 2 = 16 - a^2`.
    let a = 5e-4;
    let near = vec![(a, -1.0), (4.0, -1.0), (4.0, 1.0), (a, 1.0)];
    cases.push((near, 8.0, 3.0, None, 6.0 * PI * (16.0 - a * a)));
    for (section, pitch, turns, law, expected) in cases {
        let m = Meridian::Polygon(section.clone());
        let what = format!("{section:?}, pitch {pitch}, {turns} turns, law {law:?}");
        let tol = pitch.abs() * 1e-4;
        let mut b = match law {
            Some(law) => screw_sweep_radial(&mut k, &m.curves(), O, Z, pitch, turns, law, tol),
            None => screw_sweep(&mut k, &m.curves(), O, Z, pitch, turns, tol),
        }
        .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(p2::is_manifold_solid(&b).unwrap(), "{what}");
        for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
            let checked = check_brep(&mut k, &mut b, level).unwrap();
            assert!(
                checked.is_valid(),
                "{what}, {level:?}: {:?}",
                checked.lines()
            );
        }
        // Every wall lies within `tol` of its screw surface, so the volume is off by at most
        // `tol` times the walls' area, at most 0.4 mm^3 of the 32 pi triangle (the worst: under
        // 500 mm^2 of walls at tol 8e-4), 4e-3 of it.
        let v = volume(&k, &mut b);
        assert!(
            (v - expected).abs() <= 4e-3 * expected,
            "{what}: volume {v}, expected {expected}"
        );
    }
}

/// #23808: a section on a plane through the axis that crosses it is refused with the reason,
/// by the sweep and by `holds_axis` (the test SolidCraft routes a coil by). Each side of the axis
/// sweeps a coil reaching the axis, the two half a turn apart. A point of the axis inside the
/// section at the start has been carried only a little way round when the motion lifts the
/// section past it, so square to the axis there the two coils are two thin wedges on opposite
/// sides of it, meeting at the axis alone: the sweep is pinched to a line along the axis, which
/// no closed manifold solid holds, at any pitch, turns or section. The issue's 4 x 2 rectangle
/// across the axis (pitch 8 and -8, 3 turns; its two sides never meet off the axis), the same at
/// pitch 1.5 (its sides overlap) and for an eighth of a turn, a triangle and a circle (one curve)
/// across it, a rectangle 5e-4 past it and a curve that dips past it for a 1/64 of its parameter
/// are refused. A section that only comes near the axis
/// is not: an arc bulging towards it, whose middle control point lies 2 past it while the arc
/// keeps 1/7 off it, builds its coil.
#[test]
fn a_section_across_the_axis_is_refused_with_the_reason() {
    use solidcore::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    use solidcore::sweep::screw::holds_axis;
    let mut k = Kernel::default();
    let rectangle = Meridian::Polygon(vec![(-2.0, -1.0), (2.0, -1.0), (2.0, 1.0), (-2.0, 1.0)]);
    let triangle = Meridian::Polygon(vec![(-1.0, -1.0), (3.0, 0.0), (-1.0, 1.0)]);
    let circle = Meridian::Circle {
        r: 0.5,
        z: 0.0,
        radius: 1.0,
    };
    let a = 5e-4;
    let past = Meridian::Polygon(vec![(-a, -1.0), (4.0, -1.0), (4.0, 1.0), (-a, 1.0)]);
    let cases: [(&Meridian, f64, f64); 7] = [
        (&rectangle, 8.0, 3.0),
        (&rectangle, -8.0, 3.0),
        (&rectangle, 1.5, 3.0),
        (&rectangle, 8.0, 0.125),
        (&triangle, 8.0, 3.0),
        (&circle, 8.0, 3.0),
        (&past, 8.0, 3.0),
    ];
    for (section, pitch, turns) in cases {
        let what = match section {
            Meridian::Polygon(rz) => format!("{rz:?}, pitch {pitch}, {turns} turns"),
            Meridian::Circle { .. } => format!("the circle, pitch {pitch}, {turns} turns"),
        };
        let curves = section.curves();
        let tol = pitch.abs() * 1e-4;
        let err = screw_sweep(&mut k, &curves, O, Z, pitch, turns, tol).err();
        let text = err.map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("crosses the axis"), "{what}: {text}");
        let held = holds_axis(&curves, O, Z).err();
        let text = held.map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("crosses the axis"), "{what}: {text}");
    }
    // A quadratic in the plane y = 0 from `(r, z)` = `ends.0` to `ends.1` through the control
    // point `mid` of weight `w`.
    let quadratic = |ends: ((f64, f64), (f64, f64)), mid: (f64, f64), w: f64| {
        let ((r0, z0), (r1, z1)) = ends;
        let control = [
            Point3::new(r0, 0.0, z0),
            Point3::new(mid.0, 0.0, mid.1),
            Point3::new(r1, 0.0, z1),
        ];
        let c = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &control,
            form: BSplineCurveForm::default(),
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::default(),
            weights: Some(&[1.0, w, 1.0]),
            trim: None,
        })
        .unwrap();
        Curve::from(c)
    };
    // A dip past the axis between any points one might sample (solidcraft#24481's review): the
    // quadratic from (0.75, 1) through the control point (-63.25, 0) to (3968.75, -1) lies
    // (64 t - 1)^2 - 0.25 from the axis, past it only for t within 1/128 of 1/64; lines through
    // (4000, -1) and (4000, 1) close it. Refused too.
    let mut dip = vec![quadratic(
        ((0.75, 1.0), (3968.75, -1.0)),
        (-63.25, 0.0),
        1.0,
    )];
    dip.extend(
        Meridian::Polygon(vec![
            (3968.75, -1.0),
            (4000.0, -1.0),
            (4000.0, 1.0),
            (0.75, 1.0),
        ])
        .curves(),
    );
    dip.pop();
    let err = screw_sweep(&mut k, &dip, O, Z, 8.0, 3.0, 8e-4).err();
    let text = err.map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("crosses the axis"), "the dip: {text}");
    let held = holds_axis(&dip, O, Z).err();
    let text = held.map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("crosses the axis"), "the dip: {text}");
    // The bulge: lines (1, -1) to (3, -1) to (3, 1) to (1, 1), then back to (1, -1) along the
    // rational quadratic through the control point (-2, 0) of weight 0.4, whose distance from
    // the axis is (1 - 3.6 t + 3.6 t^2) / (1 - 1.2 t + 1.2 t^2), at least 0.1 / 0.7 at t = 1/2.
    let mut bulge =
        Meridian::Polygon(vec![(1.0, -1.0), (3.0, -1.0), (3.0, 1.0), (1.0, 1.0)]).curves();
    bulge.pop();
    bulge.push(quadratic(((1.0, 1.0), (1.0, -1.0)), (-2.0, 0.0), 0.4));
    assert!(!holds_axis(&bulge, O, Z).unwrap());
    let mut b = screw_sweep(&mut k, &bulge, O, Z, 8.0, 3.0, 8e-4).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
        let checked = check_brep(&mut k, &mut b, level).unwrap();
        assert!(checked.is_valid(), "{level:?}: {:?}", checked.lines());
    }
    // Pappus: 2 pi * 3 turns * the integral of r over the section, by Green's theorem the
    // integral of r^2 / 2 dz anticlockwise round it: 9 up the line r = 3, less the arc's from
    // (1, -1) up to (1, 1) (Simpson's rule, 2000 steps, far below the bound).
    let along = |t: f64| {
        let w = 1.0 - 1.2 * t + 1.2 * t * t;
        let r = (1.0 - 3.6 * t + 3.6 * t * t) / w;
        let z = ((1.0 - t) * (1.0 - t) - t * t) / w;
        (r, z)
    };
    let n = 2000u32;
    let mut arc_integral = 0.0;
    for i in 0..n {
        let (t0, t1) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
        let f = |t: f64| {
            let h = 1e-6;
            let dz = (along(t + h).1 - along(t - h).1) / (2.0 * h);
            along(t).0 * along(t).0 / 2.0 * dz
        };
        arc_integral += (t1 - t0) / 6.0 * (f(t0) + 4.0 * f(0.5 * (t0 + t1)) + f(t1));
    }
    // the arc runs from (1, 1) at t = 0 down to (1, -1): up it is the negative
    let expected = TAU * 3.0 * (9.0 + arc_integral);
    // Every wall within 8e-4 of its screw surface, under 600 mm^2 of them: per turn a point r
    // from the axis moves sqrt(r^2 + c^2) per radian, c = 8 / 2 pi < 1.28, so the top and bottom
    // helicoids are each under 3 x 2 pi (9/2 + 3 c), the cylinder 3 x 2 pi x 3 x 2, the arc's
    // wall (under 2.8 long, within 1 of the axis) under 3 x 2 pi x sqrt(1 + c^2) x 2.8, 513 in
    // all: within 0.48 mm^3.
    let v = volume(&k, &mut b);
    assert!(
        (v - expected).abs() <= 0.48,
        "volume {v}, expected {expected}"
    );
}

#[test]
fn radial_runout_stays_within_the_tolerance() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 4.0);
    let tol = p * 1e-4;
    let m = Meridian::Circle {
        r: 4.55,
        z: 0.45,
        radius: 0.4,
    };
    // full depth after a turn and a half, out again over the last
    let law = [(0.0, -0.3), (1.5, 0.0), (2.5, 0.0), (4.0, -0.3)];
    let b = screw_sweep_radial(&mut k, &m.curves(), O, Z, p, turns, &law, tol).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    let (dev, _) = screw_deviation(&k, &b, &m, p, turns, &law);
    assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
}

#[test]
fn out_of_range_inputs_are_refused() {
    let mut k = Kernel::default();
    let c = coil().curves();
    assert!(screw_sweep(&mut k, &c, O, Z, 0.0, 3.0, 1e-4).is_err());
    assert!(screw_sweep(&mut k, &c, O, Z, 1.0, 0.0, 1e-4).is_err());
    assert!(screw_sweep(&mut k, &c, O, Z, 1.0, 3.0, 0.0).is_err());
    assert!(screw_sweep(&mut k, &c, O, Vec3::ZERO, 1.0, 3.0, 1e-4).is_err());
    assert!(screw_sweep(&mut k, &[], O, Z, 1.0, 3.0, 1e-4).is_err());
    // a law with turns out of order, or past the turns
    let bad = [(1.0, 0.1), (0.5, 0.0)];
    assert!(screw_sweep_radial(&mut k, &c, O, Z, 1.0, 3.0, &bad, 1e-4).is_err());
    let late = [(0.0, 0.1), (4.0, 0.0)];
    assert!(screw_sweep_radial(&mut k, &c, O, Z, 1.0, 3.0, &late, 1e-4).is_err());
}

/// #22577: a thread along a whole rod, 202 turns of pitch 1.25 (the fork stopped at 200).
/// Its section is a V 1 wide at radius 8.5 with its point at 7.2; the top line runs along
/// the axis, so every wall comes in half turns.
fn rod_thread() -> Meridian {
    Meridian::Polygon(vec![(7.2, 0.5), (8.5, 0.0), (8.5, 1.0)])
}

#[test]
fn issue_22577_a_thread_of_202_turns_builds() {
    let mut k = Kernel::default();
    let (p, turns) = (1.25, 202.0);
    // SolidCraft's tolerance: a ten-thousandth of the pitch
    let tol = p * 1e-4;
    let m = rod_thread();
    let mut b = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    // 404 half turns of three walls and two caps; a section of three vertices and three
    // edges at each of the 405 breaks and ends, three edges along each half turn
    let halves = 2 * turns as usize;
    assert_eq!(p1::faces(&b, None).unwrap().len(), 3 * halves + 2);
    assert_eq!(
        p1::edges(&b, None).unwrap().len(),
        3 * (halves + 1) + 3 * halves
    );
    assert_eq!(p1::vertices(&b, None).unwrap().len(), 3 * (halves + 1));
    // one closed boundary: the solid's region and the infinite one, a shell each
    assert_eq!(p1::regions(&b, None).unwrap().len(), 2);
    assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 2);
    // Pappus: the section's area times 2 pi times its centroid's radius, per turn. Each
    // wall lies within `tol` of its screw surface, so the volume is off by at most `tol`
    // times the walls' area; a wall of a line of length l is at most l times the helix at
    // its outer end, turn for turn.
    let (area, centroid) = (0.5 * 1.0 * 1.3, (7.2 + 8.5 + 8.5) / 3.0);
    let expected = area * 2.0 * PI * centroid * turns;
    let flank = det::hypot(0.5f64, 1.3);
    let helix = det::hypot(2.0 * PI * 8.5, p) * turns;
    let bound = tol * (1.0 + 2.0 * flank) * helix;
    let v = volume(&k, &mut b);
    assert!(
        (v - expected).abs() <= bound,
        "volume {v}, expected {expected} within {bound}"
    );
}

/// #22577: a 446 mm lead screw thread of 281 turns at pitch 1.5875 (tolerance 1e-4 of pitch)
/// decides positive volume through the certified enclosure (`volume_sign`), holding Pappus's
/// volume within the wall tolerance bound.
#[test]
fn issue_22577_a_lead_screw_coil_of_281_turns_decides_positive_volume() {
    use solidcore::mass::enclosure::{volume_sign, EnclosureStop, VolumeSign};
    let mut k = Kernel::default();
    let (p, turns) = (1.5875, 281.0);
    let tol = p * 1e-4;
    let m = Meridian::Polygon(vec![(7.2, 0.6), (8.5, 0.0), (8.5, 1.2)]);
    let mut b = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    let halves = 2 * turns as usize;
    assert_eq!(p1::faces(&b, None).unwrap().len(), 3 * halves + 2);
    let (area, centroid) = (0.5 * 1.2 * 1.3, (7.2 + 8.5 + 8.5) / 3.0);
    let expected = area * 2.0 * PI * centroid * turns;
    let flank = det::hypot(0.6f64, 1.3);
    let helix = det::hypot(2.0 * PI * 8.5, p) * turns;
    let bound = tol * (1.2 + 2.0 * flank) * helix;
    match volume_sign(&k, &mut b).unwrap() {
        VolumeSign::Positive(e) => {
            assert_eq!(e.stop, EnclosureStop::Reached, "{e:?}");
            assert!(
                e.lo > 0.0 && e.lo <= expected + bound && expected - bound <= e.hi,
                "enclosure [{}, {}] misses {expected} +- {bound} ({e:?})",
                e.lo,
                e.hi
            );
        }
        other => panic!("expected Positive volume sign for 281-turn lead screw, got {other:?}"),
    }
}

#[test]
fn issue_22577_more_turns_than_the_spans_hold_are_refused_by_the_spans() {
    // At this tolerance a half turn takes eight spans: 1000 turns take 16000, more than
    // `MAX_STATIONS`, and the refusal says so.
    let mut k = Kernel::default();
    let tol = 1.25e-4;
    let refusal = screw_sweep(&mut k, &rod_thread().curves(), O, Z, 1.25, 1000.0, tol);
    assert!(
        matches!(
            refusal,
            Err(SolidError::InvalidInput {
                reason: "too many turns for the tolerance: more spans than a screw sweep takes",
                ..
            })
        ),
        "{refusal:?}"
    );
    // past what the span bound can ever hold (a span turns at most an eighth of a turn), the
    // turns themselves are refused, before any span is counted
    let past = MAX_STATIONS / 8.0 + 1.0;
    let early = screw_sweep(&mut k, &rod_thread().curves(), O, Z, 1.25, past, 1.0);
    assert!(
        matches!(
            early,
            Err(SolidError::InvalidInput {
                reason: "origin, pitch, turns or tolerance out of range",
                ..
            })
        ),
        "{early:?}"
    );
}

#[test]
fn body_variants_stop_before_the_solid_check() {
    // The `_body` variants give the same body as the checked entry points where it is a
    // solid, and refuse out-of-range input as `InvalidInput` (the C API's
    // `SMLIB_ERR_ARG`).
    let mut k = Kernel::default();
    let c = coil().curves();
    let checked = screw_sweep(&mut k, &c, O, Z, 1.5, 2.0, 1.5e-4).unwrap();
    let body = screw_sweep_body(&mut k, &c, O, Z, 1.5, 2.0, 1.5e-4).unwrap();
    assert!(p2::is_manifold_solid(&body).unwrap());
    assert_eq!(
        p1::faces(&body, None).unwrap().len(),
        p1::faces(&checked, None).unwrap().len()
    );
    let law = [(0.0, -0.2), (2.0, 0.0)];
    let body = screw_sweep_radial_body(&mut k, &c, O, Z, 1.5, 2.0, &law, 1.5e-4).unwrap();
    assert!(p2::is_manifold_solid(&body).unwrap());
    assert!(matches!(
        screw_sweep_body(&mut k, &c, O, Z, 0.0, 2.0, 1.5e-4),
        Err(SolidError::InvalidInput { .. })
    ));
    assert!(matches!(
        screw_sweep_radial_body(&mut k, &c, O, Z, 1.5, 2.0, &[(3.0, 0.0)], 1.5e-4),
        Err(SolidError::InvalidInput { .. })
    ));
}

// ---- #2572: every wall is its definition's net ------------------------------------------

/// The B-spline wall faces' surfaces of `b`.
fn walls(b: &Brep) -> Vec<Surface> {
    p1::faces(b, None)
        .unwrap()
        .into_iter()
        .filter_map(|f| {
            let s = face::p2::surface(b, f).unwrap().unwrap();
            matches!(s.kind(), SurfaceKind::BSpline(_)).then(|| s.clone())
        })
        .collect()
}

/// The screw surface about `+z` through the origin in closed form, written out here: the
/// profile point `p` moved `offset` along `+x` (the profile's half-plane), turned by
/// `theta`, lifted `pitch theta / (2 pi)`.
fn screw_point(p: Point3, offset: f64, theta: f64, pitch: f64) -> Point3 {
    let (x, y) = (p.x + offset, p.y);
    Point3::new(
        x * det::cos(theta) - y * det::sin(theta),
        x * det::sin(theta) + y * det::cos(theta),
        p.z + pitch * theta / (2.0 * PI),
    )
}

/// The angle the net's arcs turn to at `v` on the span `[v0, v1]` of half angle `half`.
fn arc_angle(v0: f64, v1: f64, half: f64, v: f64) -> f64 {
    let s = 2.0 * (v - v0) / (v1 - v0) - 1.0;
    0.5 * (v0 + v1) + 2.0 * det::atan(det::tan(0.5 * half) * s)
}

/// The face's `(u, v)` of the definition's `(w, t)`, through its map.
fn face_uv(d: &ProceduralSweep, w: f64, t: f64) -> Point2 {
    let ([a0, a1], [b0, b1], swapped) = d.definition_map();
    let (p, q) = ((w - a0) / b0, (t - a1) / b1);
    if swapped {
        Point2::new(q, p)
    } else {
        Point2::new(p, q)
    }
}

/// What one wall's checks found: its bound and the farthest its net strays from its
/// definition at the parameters sampled.
struct WallCheck {
    bound: f64,
    farthest: f64,
    half: f64,
}

/// Checks a wall against its definition over every span of its net, at parameters off
/// its knots (the lift's error is largest at `s = +-1 / sqrt 3` of a span, the offset's at
/// its middle), read through the definition's map (the face's construction may have
/// swapped or reparametrised its net): the net lies within the bound of S, and S is the
/// closed-form screw surface of the profile at the angle the net's arc turns to (with the
/// law's offset), to rounding.
fn check_wall(wall: &Surface, pitch: f64, law: &[(f64, f64)]) -> WallCheck {
    let sweep = wall
        .procedural_sweep()
        .expect("a screw wall is its definition");
    let d: &ProceduralSweep = sweep.definition();
    let net = sweep.net();
    assert_eq!(d.screw().unwrap().pitch(), pitch);
    assert_eq!(d.screw().unwrap().axis(), Z);
    assert_eq!(d.screw().unwrap().origin(), O);
    assert_eq!(d.screw().unwrap().law().is_some(), !law.is_empty());
    assert!(d.half_angle() > 0.0 && d.half_angle() <= MAX_HALF_ANGLE);
    assert_eq!(d.half_angles().len() + 1, d.stations().len());
    let ([_, a1], [_, b1], swapped) = d.definition_map();
    // the definition's stations are the net's knots across the turns, through the map
    let can = net.canonical().unwrap();
    let across = if swapped { &can.u_knots } else { &can.v_knots };
    let mut knots: Vec<f64> = across.iter().map(|&q| a1 + b1 * q).collect();
    knots.sort_by(f64::total_cmp);
    assert_eq!(knots.len(), d.stations().len());
    for (q, t) in knots.iter().zip(d.stations()) {
        assert!(
            (q - t).abs() <= 1e-12 * (1.0 + t.abs()),
            "knot {q}, station {t}"
        );
    }
    let bound = sweep.bound();
    assert!(bound > 0.0 && bound == d.bound());
    let profile = d.profile().natural_interval();
    let r = 1.0 / 3f64.sqrt();
    let mut farthest: f64 = 0.0;
    for (span, &half) in d.stations().windows(2).zip(d.half_angles()) {
        for s in [-0.93, -r, -0.31, 0.0, 0.17, r, 0.88] {
            let t = span[0] + 0.5 * (s + 1.0) * (span[1] - span[0]);
            let theta = arc_angle(span[0], span[1], half, t);
            assert_eq!(d.turn_at(t).0, theta);
            for a in [0.13, 0.5, 0.87] {
                let w = profile.min() + a * (profile.max() - profile.min());
                let uv = face_uv(d, w, t);
                let at = d.definition_parameters(uv);
                assert!((at.x - w).abs() <= 1e-12 && (at.y - t).abs() <= 1e-12 * (1.0 + t));
                let b = net.evaluate_point(uv).unwrap();
                let def = d.evaluate_definition_point(uv).unwrap();
                let gap = (b - def).length();
                assert!(gap <= bound, "the net strays {gap} from S, bound {bound}");
                farthest = farthest.max(gap);
                let (theta, _) = d.turn_at(at.y);
                let p = d.profile().evaluate_point(at.x).unwrap();
                let offset = law_offset(law, theta / (2.0 * PI));
                let expected = screw_point(p, offset, theta, pitch);
                assert!(
                    (def - expected).length() <= 1e-12 * (1.0 + expected.length()),
                    "S {def:?} is not the screw surface's {expected:?}"
                );
            }
        }
    }
    WallCheck {
        bound,
        farthest,
        half: d.half_angle(),
    }
}

#[test]
fn issue_2572_m10_groove_walls_are_their_definitions() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 3.0);
    let tol = p * 1e-4;
    let b = screw_sweep_with(
        &mut k,
        &m10_groove(p).curves(),
        O,
        Z,
        p,
        turns,
        None,
        tol,
        Walls::Joined,
    )
    .unwrap();
    let walls = walls(&b);
    // Cylinder seams split only the analytic axial walls, not the two flanks.
    assert_eq!(walls.len(), 2, "one multi-turn definition per flank");
    let mut bounds = Vec::new();
    for wall in &walls {
        let c = check_wall(wall, p, &[]);
        // the wall was built within the tolerance of its screw surface, so its certified
        // bound is too; and it is the wall's own distance, not a looser number
        assert!(c.bound <= tol, "bound {} past the tolerance {tol}", c.bound);
        assert!(
            c.farthest >= 0.99 * c.bound,
            "bound {} loose: the wall strays {}",
            c.bound,
            c.farthest
        );
        bounds.push(c.bound);
    }
    println!("M10x1.5 groove walls: bounds {bounds:?}");
}

#[test]
fn continuous_screw_walls_keep_their_definition_on_a_partial_last_turn() {
    let mut k = Kernel::default();
    let pitch = 2.5;
    let turns = 3.271;
    let tolerance = pitch * 1e-4;
    let body = screw_sweep_with(
        &mut k,
        &m10_groove(pitch).curves(),
        O,
        Z,
        pitch,
        turns,
        None,
        tolerance,
        Walls::Joined,
    )
    .unwrap();
    let flanks = walls(&body);
    assert_eq!(flanks.len(), 2);
    for flank in flanks {
        let def = flank.procedural_sweep().unwrap().definition();
        assert_eq!(def.stations().first(), Some(&0.0));
        assert_eq!(def.stations().last(), Some(&(turns * 2.0 * PI)));
        let checked = check_wall(&flank, pitch, &[]);
        assert!(checked.bound <= tolerance);
    }
}

/// Joined walls: each flank of an M10 groove is one face across its half turns (the
/// cylinders keep theirs), its net the pieces' spans joined, so spans of the last, shorter
/// piece keep their own half angle; every wall is still its definition within the
/// tolerance, and the solid is the pieces' (the same volume, the same cylinders).
#[test]
fn joined_walls_run_on_across_the_half_turns() {
    let mut k = Kernel::default();
    // 2.7 turns: five half turns, then a shorter piece of 0.2 turns
    let (p, turns) = (1.5, 2.7);
    let tol = p * 1e-4;
    let m = m10_groove(p);
    let mut pieces = screw_sweep(&mut k, &m.curves(), O, Z, p, turns, tol).unwrap();
    let mut joined = screw_sweep_with(
        &mut k,
        &m.curves(),
        O,
        Z,
        p,
        turns,
        None,
        tol,
        Walls::Joined,
    )
    .unwrap();
    assert!(p2::is_manifold_solid(&joined).unwrap());
    let flanks = walls(&joined);
    assert_eq!(flanks.len(), 2, "one face per flank");
    for wall in &flanks {
        let c = check_wall(wall, p, &[]);
        assert!(c.bound <= tol, "bound {} past the tolerance {tol}", c.bound);
        let d = wall.procedural_sweep().unwrap();
        let mut halves = d.definition().half_angles().to_vec();
        halves.dedup();
        assert_eq!(
            halves.len(),
            2,
            "the half turns' spans and the last piece's: {halves:?}"
        );
        let (first, last) = (
            d.definition().stations()[0],
            *d.definition().stations().last().unwrap(),
        );
        assert!(first == 0.0 && (last - turns * 2.0 * PI).abs() <= 1e-12);
    }
    let (dev, cylinders) = screw_deviation(&k, &joined, &m, p, turns, &[]);
    assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
    let (_, piece_cylinders) = screw_deviation(&k, &pieces, &m, p, turns, &[]);
    assert_eq!(cylinders.len(), piece_cylinders.len());
    let (vj, vp) = (volume(&k, &mut joined), volume(&k, &mut pieces));
    assert!((vj - vp).abs() <= 1e-9 * vp, "joined {vj}, pieces {vp}");
    // a law's angle still ends a face: over the first turn, where the offset changes, the
    // axial lines sweep B-spline walls too (four), then the two flanks run on (two)
    let law = [(0.0, -0.3), (1.0, 0.0)];
    let b = screw_sweep_with(
        &mut k,
        &m.curves(),
        O,
        Z,
        p,
        turns,
        Some(&law),
        tol,
        Walls::Joined,
    )
    .unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    assert_eq!(walls(&b).len(), 6);
    let (dev, _) = screw_deviation(&k, &b, &m, p, turns, &law);
    assert!(dev <= tol, "a wall strays {dev}, {tol} asked");
}

/// Stress corpus S0252 (a modelled M100x6 thread on a 100 mm stud): a joined flank runs on
/// across the half turns, and each cylinder piece beside it meets it along half a turn of its
/// row, so the flank holds a trim along each such piece of its row, under the edge the stitch
/// keeps, the piece's path. The stitch's cover proves every joined edge's trims within its
/// tolerance, and a move's cover proves them again before and after it (a boolean moves its
/// operands near the origin and back when their box is far from it). Each flank trim is proved
/// from the control points of its piece of the row at once, as sets as well as at equal
/// parameters: no bisection runs (before, each was bisected down to just under its tolerance,
/// and at radius 50 the thread's 22 turns took most of the minutes its cut ran). Here 4 turns
/// of the M100x6 groove: 8 half turns, 2 flanks, each beside the root's and the crest's
/// cylinder pieces, so 32 such trims, and the bounds within `1e-9` (the piece's data is the
/// row's, up to the rounding of the stitched trims' ends).
#[test]
fn a_joined_flanks_trims_along_its_half_turns_are_proved_without_bisecting() {
    use solidcore::query::curve_surface_gap::trim_image_gap_bound_within;
    use solidcore::topology::edgeuse;

    let mut k = Kernel::default();
    let (p, turns) = (6.0, 4.0);
    let tol = p * 1e-4;
    // (the M100x6 groove as `m10_groove` takes ISO 68-1's, at radius 50)
    let h = p * 3f64.sqrt() / 2.0;
    let slope = det::tan(PI / 6.0);
    let r0 = 50.0 - 5.0 * h / 8.0;
    let w0 = p / 8.0;
    let r1 = 50.0 + 0.05 * p;
    let w1 = (p / 4.0 + 2.0 * (r1 - r0) * slope) / 2.0;
    let m = Meridian::Polygon(vec![
        (r0, -p - w0),
        (r1, -p - w1),
        (r1, -p + w1),
        (r0, -p + w0),
    ]);
    let b = screw_sweep_with(
        &mut k,
        &m.curves(),
        O,
        Z,
        p,
        turns,
        None,
        tol,
        Walls::Joined,
    )
    .unwrap();
    assert_eq!(walls(&b).len(), 2, "one face per flank");
    // (each trim once: an edge use without its own reads its mate's)
    let mut held_by = Vec::new();
    for e in p1::edges(&b, None).unwrap() {
        let rec = b.edge(e).unwrap();
        let (edge_tol, ivl) = (rec.tolerance, rec.interval);
        let range = [ivl.min(), ivl.max()];
        let curve = rec.curve.as_ref().unwrap();
        for &eu in &rec.edgeuses {
            let (Some(trim), Some(holder)) = edgeuse::p1::uv_trim_curve(&b, eu).unwrap() else {
                continue;
            };
            if held_by.contains(&holder) {
                continue;
            }
            let f = edgeuse::p1::face(&b, holder).unwrap().unwrap();
            let held = b.face(f).unwrap().surface.as_ref().unwrap();
            // (a flank's trim of an edge along half a turn, not of a cap's profile line, whose
            // parameters run over [0, 1])
            if held.procedural_sweep().is_none() || range[1] - range[0] <= 3.0 {
                continue;
            }
            // (each as the kernel's covers read them: copies for evaluation)
            let surface = held.clone_for_evaluation().unwrap();
            let (curve, trim) = (
                curve.clone_for_evaluation().unwrap(),
                trim.clone_for_evaluation().unwrap(),
            );
            held_by.push(holder);
            let before = k.work_counters.fitted_trim_bisections();
            let g = trim_image_gap_bound_within(
                &k,
                &surface,
                &curve,
                &trim,
                range,
                1e-3 * edge_tol,
                [edge_tol, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                k.work_counters.fitted_trim_bisections(),
                before,
                "edge {e:?}: the flank's trim over {range:?} was bisected"
            );
            assert!(g <= 1e-9, "edge {e:?}: {g:e}");
        }
    }
    assert_eq!(held_by.len(), 32, "the flanks' trims along the half turns");
}

/// A caller reads through the net at a tolerance of at least the bound, and through the
/// definition tighter than that or outside every scope.
#[test]
fn issue_2572_net_scope_reads_the_net_at_or_above_the_bound() {
    let mut k = Kernel::default();
    let p = 1.5;
    let b = screw_sweep(&mut k, &m10_groove(p).curves(), O, Z, p, 2.0, p * 1e-4).unwrap();
    let ordinary = walls(&b).into_iter().next().unwrap();
    let saved = ordinary.procedural_sweep().unwrap();
    let wall =
        ProceduralSweep::from_record(&saved.definition().to_record(saved.net()).unwrap()).unwrap();
    let sweep = wall.procedural_sweep().unwrap();
    let bound = sweep.bound();
    let d = sweep.definition();
    let profile = d.profile().natural_interval();
    let uv = face_uv(
        d,
        profile.min() + 0.3 * (profile.max() - profile.min()),
        0.6 * d.stations()[0] + 0.4 * d.stations()[1],
    );
    let net = sweep.net().evaluate_point(uv).unwrap();
    let def = sweep.definition().evaluate_definition_point(uv).unwrap();
    assert_ne!(net, def);
    assert_eq!(ordinary.evaluate_point(&k, uv).unwrap(), net);
    assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), def);
    assert_eq!(wall.evaluate_point(&k, uv).unwrap(), def);
    {
        let _at = NetScope::within(&k, bound);
        assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), net);
        assert_eq!(wall.evaluate_point(&k, uv).unwrap(), net);
        let _below = NetScope::within(&k, 0.5 * bound);
        assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), def);
        assert_eq!(wall.evaluate_point(&k, uv).unwrap(), def);
    }
    let _any = NetScope::new(&k);
    assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), net);
    assert_eq!(wall.evaluate_point(&k, uv).unwrap(), net);
    // the definition's partials are those of its points
    let _exact = NetScope::exact(&k);
    let d = sweep.evaluate(&k, uv, 1, 1).unwrap();
    assert_eq!(d[0][0], def);
    let step = 1e-6;
    let at = |du: f64, dv: f64| {
        sweep
            .evaluate_point(&k, Point2::new(uv.x + du, uv.y + dv))
            .unwrap()
    };
    let su = (at(step, 0.0) - at(-step, 0.0)) * (0.5 / step);
    let sv = (at(0.0, step) - at(0.0, -step)) * (0.5 / step);
    let wide = 1e-4;
    let suv = (at(wide, wide) - at(wide, -wide) - at(-wide, wide) + at(-wide, -wide))
        * (0.25 / (wide * wide));
    assert!(
        (d[1][0] - su).length() <= 1e-6 * su.length(),
        "{:?} {su:?}",
        d[1][0]
    );
    assert!(
        (d[0][1] - sv).length() <= 1e-6 * sv.length(),
        "{:?} {sv:?}",
        d[0][1]
    );
    assert!(
        (d[1][1] - suv).length() <= 1e-3 * suv.length(),
        "{:?} {suv:?}",
        d[1][1]
    );
}

/// A tapered thread: the groove moved in along a radial law over the whole length. Its
/// walls (the axial lines' too, the offset changing along them) are definitions with the
/// law, the law's error in their bound.
#[test]
fn issue_2572_tapered_thread_walls_carry_their_law() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 3.0);
    let tol = p * 1e-4;
    let taper = [(0.0, 0.0), (turns, -0.4)];
    let curves = m10_groove(p).curves();
    let b = screw_sweep_radial(&mut k, &curves, O, Z, p, turns, &taper, tol).unwrap();
    let walls = walls(&b);
    // no cylinders: every one of the four profile lines makes B-spline walls
    let faces = p1::faces(&b, None).unwrap().len();
    assert_eq!(
        walls.len() + 2,
        faces,
        "{} walls of {faces} faces",
        walls.len()
    );
    for wall in &walls {
        let law = wall
            .procedural_sweep()
            .unwrap()
            .definition()
            .screw()
            .unwrap()
            .law()
            .unwrap();
        assert_eq!(law.direction(), Vec3::X);
        assert_eq!(law.offsets(), [0.0, -0.4]);
        assert_eq!(law.angles(), [0.0, 2.0 * PI * turns]);
        let c = check_wall(wall, p, &taper);
        assert!(c.bound <= tol, "bound {} past the tolerance {tol}", c.bound);
        assert!(
            c.farthest >= 0.9 * c.bound,
            "bound {} loose: {}",
            c.bound,
            c.farthest
        );
        // the wall strays past what its lift alone could make it (the rational lift's
        // largest error on a span of its half angle): the law's error is real, and the
        // bound holds it
        let tau = det::tan(0.5 * c.half);
        let kk = 2.0 * (1.0 + tau * tau) * det::atan(tau) / tau;
        let x = ((kk - 2.0) / (kk + 2.0)).sqrt();
        let lift = p / (2.0 * PI) * (kk * x / (1.0 + x * x) - 2.0 * det::atan(x));
        assert!(
            c.farthest > 2.0 * lift,
            "strays {}, the lift {lift}",
            c.farthest
        );
    }
}

#[test]
fn issue_2572_runout_and_round_wire_walls_are_their_definitions() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 4.0);
    let tol = p * 1e-4;
    let wire = Meridian::Circle {
        r: 4.55,
        z: 0.45,
        radius: 0.4,
    };
    let law = [(0.0, -0.3), (1.5, 0.0), (2.5, 0.0), (4.0, -0.3)];
    let b = screw_sweep_radial(&mut k, &wire.curves(), O, Z, p, turns, &law, tol).unwrap();
    for wall in &walls(&b) {
        let c = check_wall(wall, p, &law);
        assert!(c.bound <= tol, "bound {} past the tolerance {tol}", c.bound);
    }
    // a left-handed coil
    let b = screw_sweep(&mut k, &coil().curves(), O, Z, -p, 2.0, tol).unwrap();
    for wall in &walls(&b) {
        assert!(check_wall(wall, -p, &[]).bound <= tol);
    }
}

/// The definition follows its net: a motion moves both (the bound taking in the motion's
/// rounding), a reversal, a swap and a reparametrisation move its map, a piece keeps it;
/// a scale that is not uniform leaves no screw motion, and the net moves without it.
#[test]
fn issue_2572_the_definition_follows_its_nets_edits() {
    let mut k = Kernel::default();
    let p = 1.5;
    let b = screw_sweep(&mut k, &m10_groove(p).curves(), O, Z, p, 2.0, p * 1e-4).unwrap();
    let wall = walls(&b).into_iter().next().unwrap();
    let bound = wall.procedural_sweep().unwrap().bound();
    // the net within the bound of S at a grid of the face's (u, v)
    let within = |s: &Surface| -> f64 {
        let sweep = s.procedural_sweep().expect("still a definition");
        let dom = sweep.net().natural_uv_domain();
        let (u, v) = (dom.u_interval(), dom.v_interval());
        let mut far: f64 = 0.0;
        // a square grid, symmetric both ways, so a reversal or a swap samples the same points
        for i in 1..48 {
            for j in 1..48 {
                let uv = Point2::new(
                    u.min() + (u.max() - u.min()) * f64::from(i) / 48.0,
                    v.min() + (v.max() - v.min()) * f64::from(j) / 48.0,
                );
                let gap = (sweep.net().evaluate_point(uv).unwrap()
                    - sweep.definition().evaluate_definition_point(uv).unwrap())
                .length();
                assert!(gap <= sweep.bound(), "{gap} past {}", sweep.bound());
                far = far.max(gap);
            }
        }
        far
    };
    let base = within(&wall);
    assert!(base > 0.5 * bound);
    let place = Axis2Placement::new(
        Point3::new(10.0, -3.0, 7.0),
        Vec3::new(0.6, 0.8, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let mut moved = wall.copy(&k).unwrap();
    moved
        .transform(&k, &place, Some(Vec3::new(2.0, 2.0, 2.0)))
        .unwrap();
    let m = moved
        .procedural_sweep()
        .unwrap()
        .definition()
        .screw()
        .unwrap()
        .clone();
    assert_eq!(m.pitch(), 2.0 * p);
    assert!((m.axis() - place.z_axis()).length() <= 1e-15);
    assert!((m.origin() - place.origin()).length() <= 1e-15);
    let moved_bound = moved.procedural_sweep().unwrap().bound();
    assert!(moved_bound >= 2.0 * bound && moved_bound <= 2.0 * bound * (1.0 + 1e-9));
    assert!((within(&moved) - 2.0 * base).abs() <= 1e-9 * base);
    for edit in 0..4 {
        let mut e = wall.copy(&k).unwrap();
        match edit {
            0 => e.reverse(&k, SurfParamType::U).unwrap(),
            1 => e.reverse(&k, SurfParamType::V).unwrap(),
            2 => e.swap_uv(&k).unwrap(),
            _ => {
                let dom = solidcore::geom::extent2d::Extent2d::from_bounds(-1.0, 3.0, 2.0, 9.0);
                e.reparameterize(&k, &dom).unwrap();
            }
        }
        assert!((within(&e) - base).abs() <= 1e-9 * base, "edit {edit}");
    }
    let dom = wall.procedural_sweep().unwrap().net().natural_uv_domain();
    let at = 0.5 * (dom.v_interval().min() + dom.v_interval().max());
    let (l, r) = wall.split_at(&k, at, SurfParamType::V).unwrap();
    within(&l);
    within(&r);
    let mut squashed = wall.copy(&k).unwrap();
    squashed
        .transform(
            &k,
            &Axis2Placement::default(),
            Some(Vec3::new(1.0, 1.0, 2.0)),
        )
        .unwrap();
    assert!(squashed.procedural_sweep().is_none());
    assert!(matches!(squashed.kind(), SurfaceKind::BSpline(_)));
}

/// The ledger: each kind of wall face that is not a definition yet, with its issue (the
/// first `#n` of its file).
fn sweep_ledger() -> BTreeMap<String, u32> {
    // (the `path-` kinds are the general-path sweeps', tests/general_path_sweep.rs)
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/sweep_definition_ledger"
    );
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        if stem.starts_with("path-") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let issue = text
            .split('#')
            .nth(1)
            .and_then(|t| {
                t.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse()
                    .ok()
            })
            .unwrap_or_else(|| panic!("{stem}: the ledger entry names no issue"));
        out.insert(stem, issue);
    }
    out
}

/// Every wall face of every screw sweep case (the caps aside) is a definition, or of a
/// kind the ledger lists; and every listed kind still appears.
#[test]
fn issue_2572_every_wall_is_a_definition_or_in_the_ledger() {
    let mut k = Kernel::default();
    let (p, tol) = (1.5, 1.5e-4);
    let wire = Meridian::Circle {
        r: 4.55,
        z: 0.45,
        radius: 0.4,
    };
    let runout = [(0.0, -0.3), (1.5, 0.0), (2.5, 0.0), (4.0, -0.3)];
    let taper = [(0.0, 0.0), (3.0, -0.4)];
    let cases = vec![
        screw_sweep(&mut k, &coil().curves(), O, Z, p, 10.0 / p, tol).unwrap(),
        screw_sweep(&mut k, &m10_groove(p).curves(), O, Z, p, 3.0, tol).unwrap(),
        screw_sweep(&mut k, &m10_groove(p).curves(), O, Z, -p, 3.0, tol).unwrap(),
        screw_sweep(&mut k, &wire.curves(), O, Z, p, 2.25, tol).unwrap(),
        screw_sweep_radial(&mut k, &wire.curves(), O, Z, p, 4.0, &runout, tol).unwrap(),
        screw_sweep_radial(&mut k, &m10_groove(p).curves(), O, Z, p, 3.0, &taper, tol).unwrap(),
    ];
    let ledger = sweep_ledger();
    let mut bare: BTreeSet<String> = BTreeSet::new();
    let mut definitions = 0;
    for b in &cases {
        for f in p1::faces(b, None).unwrap() {
            let s = face::p2::surface(b, f).unwrap().unwrap();
            if s.procedural_definition().is_some() {
                definitions += 1;
                continue;
            }
            let kind = match s.kind() {
                // the caps
                SurfaceKind::Plane(_) => continue,
                SurfaceKind::Cone(c) if c.is_cylinder() => "screw-cylinder",
                SurfaceKind::BSpline(_) => "screw-b-spline",
                _ => "screw-other",
            };
            bare.insert(kind.to_owned());
        }
    }
    assert!(definitions > 0);
    let unlisted: Vec<&String> = bare.iter().filter(|kd| !ledger.contains_key(*kd)).collect();
    assert!(
        unlisted.is_empty(),
        "bare wall faces of kinds the ledger does not list: {unlisted:?}"
    );
    let fixed: Vec<&String> = ledger.keys().filter(|kd| !bare.contains(*kd)).collect();
    assert!(
        fixed.is_empty(),
        "listed kinds no case makes bare any more (fixed? delete their ledger files): {fixed:?}"
    );
}

/// Offset checks use the original exact surface normal, independently of the
/// offset generator and its approximation. Parameter edits change that normal.
#[test]
fn screw_normal_offsets_keep_distance_certification_and_source_after_edits() {
    let mut k = Kernel::default();
    let pitch = 2.5;
    let Meridian::Polygon(mut polygon) = m10_groove(pitch) else {
        unreachable!()
    };
    for p in &mut polygon {
        p.0 += 5.0;
    }
    let body = screw_sweep(
        &mut k,
        &Meridian::Polygon(polygon).curves(),
        O,
        Z,
        pitch,
        1.271,
        1e-5,
    )
    .unwrap();
    for original in walls(&body) {
        for edit in 0..5 {
            let mut source = original.copy(&k).unwrap();
            match edit {
                1 => source.reverse(&k, SurfParamType::U).unwrap(),
                2 => source.reverse(&k, SurfParamType::V).unwrap(),
                3 => source.swap_uv(&k).unwrap(),
                4 => source
                    .reparameterize(
                        &k,
                        &solidcore::geom::extent2d::Extent2d::from_bounds(-1.0, 3.0, 2.0, 9.0),
                    )
                    .unwrap(),
                _ => {}
            }
            let input = source.procedural_sweep().unwrap();
            let domain = input.net().natural_uv_domain();
            for distance in [-0.1, 0.1] {
                let result = input
                    .definition()
                    .normal_offset(input.net(), distance, 1e-4)
                    .unwrap_or_else(|e| panic!("edit {edit}, distance {distance}: {e:?}"));
                let output = result.procedural_sweep().unwrap();
                assert!(output.bound() <= 1e-4);
                let record = output.definition().to_record(output.net()).unwrap();
                let restored = ProceduralSweep::from_record(&record).unwrap();
                let restored = restored.procedural_sweep().unwrap();
                for i in 1..9 {
                    for j in 1..9 {
                        let uv = Point2::new(
                            domain.u_min() + (domain.u_max() - domain.u_min()) * f64::from(i) / 9.0,
                            domain.v_min() + (domain.v_max() - domain.v_min()) * f64::from(j) / 9.0,
                        );
                        let first = input.definition().evaluate_definition(uv, 1, 1).unwrap();
                        let n = first[1][0].cross(first[0][1]);
                        let expected = first[0][0] + n * (distance / n.length());
                        let exact = output.definition().evaluate_definition_point(uv).unwrap();
                        assert!(
                            (exact - expected).length() < 2e-12,
                            "edit {edit}, d {distance}"
                        );
                        let net = output.net().evaluate_point(uv).unwrap();
                        assert!((exact - net).length() <= output.bound());
                        assert_eq!(
                            exact,
                            restored.definition().evaluate_definition_point(uv).unwrap()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn screw_offset_derivatives_through_four_are_derivatives_of_the_exact_wall() {
    let mut k = Kernel::default();
    let body = screw_sweep(&mut k, &m10_groove(2.5).curves(), O, Z, 2.5, 1.271, 1e-5).unwrap();
    let wall = walls(&body).remove(0);
    let source = wall.procedural_sweep().unwrap();
    let offset = source
        .definition()
        .normal_offset(source.net(), 0.1, 1e-4)
        .unwrap();
    let d = offset.procedural_sweep().unwrap().definition();
    let profile = d.profile().natural_interval();
    let uv = face_uv(
        d,
        profile.min() + 0.37 * (profile.max() - profile.min()),
        0.63 * d.stations()[0] + 0.37 * d.stations()[1],
    );
    let exact = d.evaluate_definition(uv, 4, 4).unwrap();
    for axis in 0..2 {
        let h = 1e-5;
        let shift = if axis == 0 {
            Point2::new(h, 0.0)
        } else {
            Point2::new(0.0, h)
        };
        let before = d.evaluate_definition(uv - shift, 4, 4).unwrap();
        let after = d.evaluate_definition(uv + shift, 4, 4).unwrap();
        for i in 0..4 {
            for j in 0..4 {
                let finite = (after[i][j] - before[i][j]) * (0.5 / h);
                let next = if axis == 0 {
                    exact[i + 1][j]
                } else {
                    exact[i][j + 1]
                };
                assert!(
                    (finite - next).length() < 2e-6 * next.length().max(1.0),
                    "axis {axis}, derivative ({i},{j}): {finite:?} != {next:?}"
                );
            }
        }
    }
}

#[test]
fn offset_screw_sections_intersect_in_a_helix_with_paired_parameters() {
    let mut k = Kernel::default();
    let body = screw_sweep(&mut k, &m10_groove(2.5).curves(), O, Z, 2.5, 1.271, 1e-5).unwrap();
    let offset: Vec<_> = walls(&body)
        .iter()
        .map(|wall| {
            let s = wall.procedural_sweep().unwrap();
            let (_, b, swapped) = s.definition().definition_map();
            let sign = (b[0] * b[1]).signum() * if swapped { -1.0 } else { 1.0 };
            s.definition()
                .normal_offset(s.net(), 0.4 * sign, 1e-4)
                .unwrap()
        })
        .collect();
    let (a, b) = (&offset[0], &offset[1]);
    let da = a.procedural_sweep().unwrap().net().natural_uv_domain();
    let db = b.procedural_sweep().unwrap().net().natural_uv_domain();
    let curves = a
        .global_surface_intersect(&k, &da, b, &db, [false, false], Some(1e-6), None)
        .unwrap();
    assert_eq!(curves.curves_3d.len(), 1);
    let c = &curves.curves_3d[0];
    assert!(matches!(
        c.kind(),
        solidcore::curve::curve::CurveKind::CrvOnSurf(_)
    ));
    let saved = solidcore::curve::from_parameters::record_of(&k, c, &c.natural_interval())
        .expect("the exact screw section curve must have a portable record");
    assert_eq!(
        saved.interval,
        [c.natural_interval().min(), c.natural_interval().max()]
    );
    let restored =
        solidcore::curve::from_parameters::from_parameters(&k, &saved.curve, saved.interval)
            .expect("the exact screw section record must reconstruct");
    assert!(matches!(
        restored.curve.kind(),
        solidcore::curve::curve::CurveKind::CrvOnSurf(_)
    ));
    assert_eq!(restored.interval, c.natural_interval());
    let solidcore::curve::curve::CurveKind::CrvOnSurf(original_cos) = c.kind() else {
        panic!("source curve")
    };
    let solidcore::curve::curve::CurveKind::CrvOnSurf(restored_cos) = restored.curve.kind() else {
        panic!("restored curve")
    };
    let original_sweep = original_cos.surface().procedural_sweep().unwrap();
    let restored_sweep = restored_cos.surface().procedural_sweep().unwrap();
    assert_eq!(
        original_sweep.definition().screw(),
        restored_sweep.definition().screw()
    );
    assert_eq!(
        original_sweep.definition().definition_map(),
        restored_sweep.definition().definition_map()
    );
    assert_eq!(
        original_sweep.definition().stations(),
        restored_sweep.definition().stations()
    );
    let original_record = original_sweep
        .definition()
        .to_record(original_sweep.net())
        .unwrap();
    let restored_record = restored_sweep
        .definition()
        .to_record(restored_sweep.net())
        .unwrap();
    let solidcore::eval::geometry::sweep::SweepDefinitionRecord::Screw {
        profile: ap,
        motion: am,
        offset: ao,
    } = &original_record.definition;
    let solidcore::eval::geometry::sweep::SweepDefinitionRecord::Screw {
        profile: bp,
        motion: bm,
        offset: bo,
    } = &restored_record.definition;
    assert_eq!((ap, am), (bp, bm));
    assert_eq!(
        ao.as_ref().map(|o| (&o.source, o.signed_distance)),
        bo.as_ref().map(|o| (&o.source, o.signed_distance))
    );
    assert_eq!(original_cos.uv_domain(), restored_cos.uv_domain());
    let saved_again =
        solidcore::curve::from_parameters::record_of(&k, &restored.curve, &restored.interval)
            .unwrap();
    let (
        solidcore::eval::Curve::OnSurface {
            uv_curve: before_uv,
            domain: before_domain,
            ..
        },
        solidcore::eval::Curve::OnSurface {
            uv_curve: after_uv,
            domain: after_domain,
            ..
        },
    ) = (&saved.curve, &saved_again.curve)
    else {
        panic!("lost UV record")
    };
    assert_eq!(before_uv, after_uv);
    assert_eq!(before_domain, after_domain);
    let plain_eval = solidcore::eval::CurveEval::new(&saved.curve).unwrap();
    let mut bad_domain = saved.curve.clone();
    if let solidcore::eval::Curve::OnSurface { domain, .. } = &mut bad_domain {
        domain[0][0] = f64::NAN;
    }
    assert!(
        solidcore::curve::from_parameters::from_parameters(&k, &bad_domain, saved.interval)
            .is_err()
    );
    let mut bad_weight = saved.curve.clone();
    if let solidcore::eval::Curve::OnSurface { uv_curve, .. } = &mut bad_weight {
        let solidcore::eval::Curve2::Spline { knots, points } = uv_curve else {
            panic!("expected polynomial UV spline")
        };
        *uv_curve = solidcore::eval::Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: points.iter().map(|p| [p[0], p[1], -1.0]).collect(),
        };
    }
    assert!(
        solidcore::curve::from_parameters::from_parameters(&k, &bad_weight, saved.interval)
            .is_err()
    );
    for fraction in [0.173, 0.619] {
        let t = saved.interval[0] + fraction * (saved.interval[1] - saved.interval[0]);
        let original = c.evaluate(&k, t, 2, false, false).unwrap();
        let reopened = restored.curve.evaluate(&k, t, 2, false, false).unwrap();
        for (a, b) in original.iter().zip(&reopened) {
            assert!((*a - *b).length() <= 1e-11 * (1.0 + a.length()));
        }
        let (p, d) = plain_eval.derivs(t).unwrap();
        assert!((p - original[0]).length() <= 1e-11 * (1.0 + original[0].length()));
        assert!((d - original[1]).length() <= 1e-11 * (1.0 + original[1].length()));
    }
    let pa = curves.surface1_uv_curves[0].as_ref().unwrap();
    let pb = curves.surface2_uv_curves[0].as_ref().unwrap();
    let domain = c.natural_interval();
    let mut radial_height: Option<(f64, f64)> = None;
    for i in 1..100 {
        let t = domain.min() + (domain.max() - domain.min()) * f64::from(i) / 100.0;
        let p = c.evaluate_point(&k, t).unwrap();
        {
            let _loose = NetScope::new(&k);
            assert_eq!(c.evaluate_point(&k, t).unwrap(), p);
            assert!((c.evaluate(&k, t, 3, false, false).unwrap()[0] - p).length() < 2e-12);
        }
        let auv = pa.evaluate_point(&k, t).unwrap();
        let buv = pb.evaluate_point(&k, t).unwrap();
        let qa = a.evaluate_point(&k, Point2::new(auv.x, auv.y)).unwrap();
        let qb = b.evaluate_point(&k, Point2::new(buv.x, buv.y)).unwrap();
        assert!((p - qa).length() <= curves.deviations[0]);
        assert!((p - qb).length() <= curves.deviations[0]);
        let d = a.procedural_sweep().unwrap().definition();
        let theta = d
            .turn_at(d.definition_parameters(Point2::new(auv.x, auv.y)).y)
            .0;
        let invariant = (det::hypot(p.x, p.y), p.z - 2.5 * theta / (2.0 * PI));
        if let Some((radius, height)) = radial_height {
            assert!((invariant.0 - radius).abs() < 2e-12);
            assert!((invariant.1 - height).abs() < 2e-12);
        } else {
            radial_height = Some(invariant);
        }
    }
}

/// #22930: a cylinder piece's path is a chain of rational quadratic arcs, and its trim the
/// path taken back through the cylinder's net exactly, on the same breakpoints. Each such
/// trim is proved within the tolerance at once, by the net composed with the trim (some
/// 1e-10, the roundings and the move of the trim's ends into their patches), both as a set
/// and at equal parameters, where the bisection cut each into thousands of pieces and
/// stopped just under the tolerance.
#[test]
fn issue_22930_a_cylinder_pieces_path_trims_are_proved_at_once() {
    let mut k = Kernel::default();
    let (p, turns) = (1.5, 3.0);
    let tol = p * 1e-4;
    let m = m10_groove(p);
    let b = screw_sweep_with(
        &mut k,
        &m.curves(),
        O,
        Z,
        p,
        turns,
        None,
        tol,
        Walls::Joined,
    )
    .unwrap();
    let mut proved = 0;
    for e in p1::edges(&b, None).unwrap() {
        let rec = b.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        if !matches!(curve.kind(), solidcore::curve::curve::CurveKind::BSpline(_)) {
            continue;
        }
        let range = [rec.interval.min(), rec.interval.max()];
        for &eu in &rec.edgeuses {
            let Some(f) = edgeuse::p1::face(&b, eu).unwrap() else {
                continue;
            };
            let s = face::p2::surface(&b, f).unwrap().unwrap();
            if !matches!(s.kind(), SurfaceKind::Cone(_)) {
                continue;
            }
            let (Some(trim), _) = edgeuse::p1::uv_trim_curve(&b, eu).unwrap() else {
                continue;
            };
            let limits = [tol, f64::INFINITY];
            let floor = 1e-3 * tol;
            let set = trim_image_gap_bound_within(&k, s, curve, trim, range, floor, limits, None)
                .unwrap();
            // (at once: the same-parameter query does not bisect)
            let before = k.work_counters.same_parameter_bisections();
            let same = trim_same_parameter_gap_bound_within(
                &k, s, curve, trim, range, floor, limits, None,
            )
            .unwrap();
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "edge {e:?}: its same-parameter bound bisected"
            );
            for g in [set, same] {
                assert!(g.is_some_and(|g| g <= 1e-9), "edge {e:?}: {g:?}");
            }
            proved += 1;
        }
    }
    // (two cylinders, an edge along each side of each of their six half-turn pieces)
    assert!(proved >= 24, "{proved} cylinder piece trims");
}

/// tangency-labs/solidcore#3446: the coil of SolidCraft's helical groove cut from a shaft's
/// end face, a circle of radius 1 about (10, 0, 30) in the plane z = 30, carried 6 turns at
/// pitch 3 down the axis (-z through (0, 0, 30)). Every point of the circle lies on the
/// wall: the wall's first station is the profile itself (`sweep::screw`, "a point at turn 0
/// is the point itself"), so a point's drop onto the wall is that point, up to the drop's
/// convergence; the B-rep holds an edge on the circle on the wall only within the wall's
/// zone tolerance, so the drop must land within it. Near the circle's
/// inner point (9, 0, 30), where its tangent runs almost along the screw motion (the wall's
/// partials there 3° apart), the distance from a point of the circle has a saddle about
/// 0.0137 away, which the drop returned: its Newton step converged to it, and the check
/// measured the cut's edge on the circle that far off the wall. The points are those the
/// check's gap function samples on the cut's edge, the circle's inner arc between its
/// crossings with radius 10 at parameters 0.2587536620883 and 0.7412463379116 (21 even
/// steps; the 12th, next to the inner point at 0.5, dropped to the saddle), and the steps
/// between them; each is dropped without a guess and seeded with the previous point's
/// foot, as the gap function does.
#[test]
fn issue_3446_a_point_of_a_walls_start_station_drops_onto_it() {
    use solidcore::curve::arc::ArcDefinition;
    use solidcore::curve::path::PathPiece;
    use solidcore::surface::surface::p4::NoObject;
    use solidcore::surface::surface::p5::DropPointOptions;
    let mut k = Kernel::default();
    let arc = PathPiece::of_arc(
        &k,
        &ArcDefinition {
            centre: Point3::new(10.0, 0.0, 30.0),
            axis: Z,
            reference: Vec3::X,
            radius: 1.0,
            start: 0.0,
            end: 2.0 * PI,
        },
    )
    .unwrap();
    let circle = arc.curve().clone();
    let (pitch, turns) = (3.0, 6.0);
    let b = screw_sweep(
        &mut k,
        std::slice::from_ref(&circle),
        Point3::new(0.0, 0.0, 30.0),
        -Z,
        pitch,
        turns,
        pitch * 1e-4,
    )
    .unwrap();
    let wall = p1::faces(&b, None)
        .unwrap()
        .into_iter()
        .find(|&f| {
            let s = face::p2::surface(&b, f).unwrap().unwrap();
            matches!(s.kind(), SurfaceKind::BSpline(_))
        })
        .unwrap();
    let s = face::p2::surface(&b, wall).unwrap().unwrap();
    let domain = face::p2::uv_domain(&b, wall).unwrap();
    let zone = face::p2::tolerance(&b, wall).unwrap();
    let (first, last) = (0.258_753_662_088_38, 0.741_246_337_911_62);
    for n in [20_u32, 40] {
        let mut guess = None;
        for i in 0..=n {
            let t = first + (last - first) * f64::from(i) / f64::from(n);
            let p = circle.evaluate_point(&k, t).unwrap();
            for (seed, opts) in [
                ("no guess", DropPointOptions::default()),
                (
                    "the previous foot",
                    DropPointOptions {
                        guess_uv: guess,
                        ..Default::default()
                    },
                ),
            ] {
                let d = s.drop_point::<NoObject>(&k, p, &domain, &opts).unwrap();
                assert!(d.success, "t {t}, {seed}");
                let foot = s.evaluate_point(&k, d.result_uv).unwrap();
                assert!(
                    d.gap <= zone && (foot - p).length() <= zone,
                    "t {t}, {seed}: dropped to {:?}, {} off",
                    d.result_uv,
                    d.gap
                );
                if seed == "the previous foot" {
                    guess = Some(d.result_uv);
                }
            }
        }
    }
}

/// The union's closed forms, for the section `w(r) = 5 - 0.55 r` on `[6, 8]` of issue 22576:
/// `I(a, b)` is the integral of `w(r) r dr` from `a` to `b`, `O` the overlap's, where `w`
/// exceeds the pitch 1.6 (`r* = 3.4 / 0.55`).
fn section_integral(a: f64, b: f64) -> f64 {
    let f = |r: f64| 2.5 * r * r - (0.55 / 3.0) * r * r * r;
    f(b) - f(a)
}

fn overlap_integral() -> f64 {
    let f = |r: f64| 1.7 * r * r - (0.55 / 3.0) * r * r * r;
    f(3.4 / 0.55) - f(6.0)
}

fn union_volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-10, &attrs).unwrap()
}

#[test]
fn issue_22576_turns_that_overlap_build_their_union() {
    let mut k = Kernel::default();
    // Eight turns of pitch 1.6; the section is 1.7 tall, so each turn meets its neighbour.
    let m = Meridian::Polygon(vec![(8.0, -1.3), (8.0, -0.7), (6.0, -0.15), (6.0, -1.85)]);
    let mut b = screw_sweep(&mut k, &m.curves(), O, Z, 1.6, 8.0, 1.6e-4).unwrap();
    assert!(p2::is_manifold_solid(&b).unwrap());
    // The union is the sweep of the section's interval along each radius: 8 w - 7 (w - 1.6)
    // where w exceeds the pitch.
    let want = TAU * (8.0 * section_integral(6.0, 8.0) - 7.0 * overlap_integral());
    let got = union_volume(&k, &mut b);
    assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
}

#[test]
fn issue_22576_touching_round_wires_are_refused_with_the_reason() {
    let mut k = Kernel::default();
    // A round wire of diameter 2 at pitch 2: each turn touches the next along a line.
    let m = Meridian::Circle {
        r: 10.0,
        z: 0.0,
        radius: 1.0,
    };
    let err = screw_sweep(&mut k, &m.curves(), O, Z, 2.0, 3.0, 2e-4).err();
    let text = err.map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("touch along a line"), "{text}");
}

#[test]
fn issue_22576_round_wires_that_overlap_build_their_union() {
    let mut k = Kernel::default();
    // Circles of radius 2 at r = 20, a pitch of 1: three discs 1 apart in every half-plane.
    // Their union's area is one disc plus two crescents, and by symmetry its centroid lies
    // on the circle of radius 20, so the volume is the Pappus volume of that area.
    let m = Meridian::Circle {
        r: 20.0,
        z: 0.0,
        radius: 2.0,
    };
    let area = 12.0 * PI - 16.0 * det::acos(0.25) + 15f64.sqrt();
    let want = TAU * 20.0 * area;
    for tol in [1e-3, 1e-4, 1e-5, 1e-6] {
        let mut b = screw_sweep(&mut k, &m.curves(), O, Z, 1.0, 3.0, tol).unwrap();
        assert!(p2::is_manifold_solid(&b).unwrap());
        let got = union_volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "tolerance {tol}: {got} vs {want}"
        );
    }
}

#[test]
fn issue_22576_every_trimmed_wall_reports_its_profile_curve() {
    const PITCH: f64 = 1.6;
    let mut k = Kernel::default();
    let corners = [(8.0, -1.3), (8.0, -0.7), (6.0, -0.15), (6.0, -1.85)];
    let m = Meridian::Polygon(corners.to_vec());
    let s = screw_sweep_walls(&mut k, &m.curves(), O, Z, 1.6, 8.0, 1.6e-4).unwrap();
    assert!(p2::is_manifold_solid(&s.brep).unwrap());
    let faces = p1::faces(&s.brep, None).unwrap();
    // every face but the two caps is a wall, listed once, with a profile curve's index
    assert_eq!(s.walls.len(), faces.len() - 2);
    let mut listed: Vec<_> = s.walls.iter().map(|&(f, _)| f).collect();
    listed.sort();
    listed.dedup();
    assert_eq!(listed.len(), s.walls.len());
    // every profile curve has walls, and no index is out of the profile
    for curve in 0..corners.len() {
        assert!(s.walls.iter().any(|&(_, c)| c == curve), "curve {curve}");
    }
    assert!(s.walls.iter().all(|&(_, c)| c < corners.len()));
    // A B-spline wall of curve i lies over the radii and heights that curve spans. The two
    // flanks span the same radii, so the height decides: a point's height less its turn's
    // rise is its profile's height plus whole pitches.
    for &(face, curve) in &s.walls {
        let surface = face::p2::surface(&s.brep, face).unwrap().unwrap();
        let Some(sweep) = surface.procedural_sweep() else {
            continue;
        };
        let net = sweep.net();
        let dom = net.natural_uv_domain();
        let (a, b) = (corners[curve], corners[(curve + 1) % corners.len()]);
        let (z_lo, z_span) = (a.1.min(b.1).rem_euclid(PITCH), (a.1 - b.1).abs());
        let v_span = dom.v_interval();
        for j in 0..=4 {
            let v = v_span.min() + v_span.length() * f64::from(j) / 4.0;
            let uv = Point2::new(dom.u_interval().mid(), v);
            let p = sweep.definition().evaluate_definition_point(uv).unwrap();
            let r = det::hypot(p.x, p.y);
            assert!(
                r >= a.0.min(b.0) - 1e-9 && r <= a.0.max(b.0) + 1e-9,
                "curve {curve}: radius {r}"
            );
            let turn = det::atan2(p.y, p.x).rem_euclid(TAU) / TAU;
            let z_in_profile = (p.z - PITCH * turn - z_lo).rem_euclid(PITCH);
            assert!(
                z_in_profile <= z_span + 1e-9 || z_in_profile >= PITCH - 1e-9,
                "curve {curve}: height {} is not the curve's",
                p.z
            );
        }
    }
}
