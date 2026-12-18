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
    let b = screw_sweep(&mut k, &m10_groove(p).curves(), O, Z, p, turns, tol).unwrap();
    let walls = walls(&b);
    // the two flanks, in half-turn pieces (the groove's axial lines make cylinders)
    assert!(walls.len() >= 12, "{} walls", walls.len());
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
    let wall = walls(&b).into_iter().next().unwrap();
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
    assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), def);
    {
        let _at = NetScope::within(&k, bound);
        assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), net);
        let _below = NetScope::within(&k, 0.5 * bound);
        assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), def);
    }
    let _any = NetScope::new(&k);
    assert_eq!(sweep.evaluate_point(&k, uv).unwrap(), net);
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

/// A coaxial cylinder whose radius stays strictly off a multi-turn screw wall's profile certifies
/// disjointness on the net's control grid without running general SSI starts,
/// while an intersecting cylinder still produces the exact crossing helix with zero SSI starts.
#[test]
fn disjoint_coaxial_cylinder_intersection_uses_zero_ssi_starts() {
    use solidcore::surface::cone::Cone;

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
    let flanks = walls(&b);
    assert_eq!(flanks.len(), 2, "expected two joined flank walls");
    let wall = &flanks[0];
    let wall_dom = wall.natural_uv_domain_with_nurb(&k).unwrap();

    // Disjoint cylinders strictly inside (r = 2.0, 4.15) and strictly outside (r = 5.10, 8.0) the
    // groove profile's radial span [4.188, 5.075] — including radii whose boxes overlap the NURBS
    // control polygon's bulge/chord: both surface orders must certify empty with 0 SSI work.
    for radius in [2.0, 4.15, 5.10, 8.0] {
        let cyl = Surface::from(Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            radius,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        ));
        let cyl_dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();

        for (first, d1, second, d2) in [
            (wall, &wall_dom, &cyl, &cyl_dom),
            (&cyl, &cyl_dom, wall, &wall_dom),
        ] {
            k.work_counters.reset();
            let (out, status) = first.global_surface_intersect_with_partial(
                &k,
                d1,
                second,
                d2,
                [true, true],
                None,
                None,
            );
            assert!(status.is_ok(), "radius {radius}: {status:?}");
            assert!(
                out.curves_3d.is_empty(),
                "radius {radius}: expected empty intersection, got {} curves",
                out.curves_3d.len()
            );
            assert_eq!(
                k.work_counters.ssi_starts_solved(),
                0,
                "radius {radius}: disjoint coaxial cylinder should not invoke general SSI"
            );
            assert_eq!(
                k.work_counters.line_scratch_boxes(),
                0,
                "radius {radius}: disjoint coaxial cylinder should not walk SSI boxes"
            );
        }
    }

    // A cylinder just outside the profile's outer radius: farther than the intersection's
    // tolerance (`zone_tol_3d`), so the profile does not cross or touch it, but closer than the
    // tolerance plus the certificate's rounding margin, so the certificate declines and the general
    // intersection runs (a certificate that always said "empty" would do no SSI work here).
    let r_outer = 5.0 + 0.05 * p;
    let gap = k.tolerances.zone_tol_3d + 1e-13;
    let near = Surface::from(Cone::new_cylinder_bounded(
        Vec3::new(0.0, 0.0, -2.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        r_outer + gap,
        0.0,
        360.0,
        10.0,
        false,
        false,
        false,
    ));
    let near_dom = near.natural_uv_domain_with_nurb(&k).unwrap();
    k.work_counters.reset();
    let (_, status) = wall.global_surface_intersect_with_partial(
        &k,
        &wall_dom,
        &near,
        &near_dom,
        [true, true],
        None,
        None,
    );
    assert!(status.is_ok(), "{status:?}");
    let c = &k.work_counters;
    let work = [
        c.ssi_starts_solved(),
        c.ssi_starts_skipped(),
        c.ssi_leaf_pairs_apart(),
        c.line_scratch_boxes(),
    ];
    assert!(
        work.iter().sum::<u64>() > 0,
        "a cylinder inside the certificate's margin must go the general way, work {work:?}"
    );

    // Crossing cylinder at r = 4.5 (strictly inside [4.0, 5.0]) still returns the exact helix.
    let cross_cyl = Surface::from(Cone::new_cylinder_bounded(
        Vec3::new(0.0, 0.0, -2.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        4.5,
        0.0,
        360.0,
        10.0,
        false,
        false,
        false,
    ));
    let cross_dom = cross_cyl.natural_uv_domain_with_nurb(&k).unwrap();
    k.work_counters.reset();
    let (out, status) = wall.global_surface_intersect_with_partial(
        &k,
        &wall_dom,
        &cross_cyl,
        &cross_dom,
        [true, true],
        None,
        None,
    );
    assert!(status.is_ok(), "{status:?}");
    // The profile lies in the xz-plane, so the wall starts and ends on the cylinder's seam (its
    // x-axis); the seam cuts the three-turn helix once per turn, into three pieces that each run
    // from the seam to the seam.
    assert_eq!(
        out.curves_3d.len(),
        3,
        "crossing cylinder at r=4.5: one helix piece per turn"
    );
    assert_eq!(k.work_counters.ssi_starts_solved(), 0);
    for crv in &out.curves_3d {
        let ivl = crv.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let end = crv.evaluate_point(&k, t).unwrap();
            assert!(
                end.y.abs() <= 1e-5 && end.x > 0.0,
                "helix piece ends off the seam at {end:?}"
            );
        }
        for i in 0..=8 {
            let t = ivl.min() + ivl.length() * f64::from(i) / 8.0;
            let pt = crv.evaluate_point(&k, t).unwrap();
            let r = det::hypot(pt.x, pt.y);
            assert!((r - 4.5).abs() <= 1e-5, "point radius {r} off 4.5");
        }
    }
}

/// A normal offset of an M20 thread and its lands has shallow cap intersections.
/// A coarse cap–flank rail can miss the land's corner even when its fit passes
/// the face tolerance, leaving the exact attempt to fall back to spline faces.
#[test]
fn an_inward_offset_keeps_the_exact_flanks_at_the_m20_caps() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::tol::{brep_approx_tol_3d, SmallTopoType};
    use solidcore::offset::offset_faces::OffsetFacesExecutive;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::sweep::screw::verified_screw_definition;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let axis_origin = Point3::new(-1.0, -64.0, 0.0);
    let pitch = 2.5;
    let crest = 10.0;
    let root = crest - 5.0 * pitch * 3.0_f64.sqrt() / 16.0;
    let outer = crest + pitch / 20.0;
    let root_half_width = pitch / 8.0;
    let outer_half_width = root_half_width + (outer - root) / 3.0_f64.sqrt();
    let profile = [
        (root, -pitch - root_half_width),
        (outer, -pitch - outer_half_width),
        (outer, -pitch + outer_half_width),
        (root, -pitch + root_half_width),
    ]
    .map(|(radius, z)| axis_origin + Vec3::new(radius, 0.0, z));
    let curves = profile
        .iter()
        .zip(profile.iter().cycle().skip(1))
        .map(|(&a, &b)| Curve::from(create_line_segment(a, b).unwrap()))
        .collect::<Vec<_>>();
    let stock = create_cylinder(&mut k, axis_origin, crest, 20.0).unwrap();
    let tolerance = brep_approx_tol_3d(&k, &stock, SmallTopoType::NormalSize);
    let tool = screw_sweep_with(
        &mut k,
        &curves,
        axis_origin,
        Z,
        pitch,
        10.0,
        None,
        tolerance,
        Walls::Joined,
    )
    .unwrap();
    let mut body = boolean_difference(&mut k, stock, tool).unwrap();
    let mut flanks = 0;
    let mut selected = Vec::new();
    for (id, face) in body.faces().iter() {
        let surface = face.surface.as_ref().unwrap();
        if surface.kept_sweep().is_some() {
            flanks += 1;
            selected.push(id);
        } else if matches!(surface.kind_with_nurb(&k).unwrap(), SurfaceKind::Cone(c) if c.is_cylinder())
        {
            selected.push(id);
        }
    }
    assert_eq!(flanks, 2);
    assert!(selected.len() > flanks);

    OffsetFacesExecutive::new()
        .offset_faces(&mut k, &mut body, &selected, -0.1)
        .unwrap();
    let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
    assert!(check.lines().is_empty(), "{:?}", check.lines());
    let moved = body
        .faces()
        .iter()
        .filter(|(_, face)| {
            let surface = face.surface.as_ref().unwrap();
            surface
                .kept_sweep()
                .and_then(ProceduralSweep::normal_offset_source)
                .is_some_and(|source| source.distance.abs() == 0.1)
                && verified_screw_definition(&k, surface).unwrap().is_some()
        })
        .count();
    assert_eq!(moved, flanks);
}

/// A rod of radius 5 and height 6 with an M10x1.5 groove cut along `axis` (a unit vector),
/// one flank offset by `distance`: the body's volume before and after, and the moved
/// flank's area.
fn m10_rod_flank_offset(axis: Vec3, distance: f64) -> solidcore::Result<(f64, f64, f64)> {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::mass::integrator::properties::face_area;
    use solidcore::offset::offset_faces::OffsetFacesExecutive;
    use solidcore::primitive::api_primitives::create_cylinder_on;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let p = 1.5;
    // a radial direction square to the axis, and the third of the rod's frame
    let x = if axis.x.abs() < 0.5 { Vec3::X } else { Vec3::Y };
    let x = x - axis * x.dot(axis);
    let x = x * (1.0 / x.length());
    let y = axis.cross(x);
    let stock = create_cylinder_on(&mut k, &Axis2Placement::new(O, x, y), 5.0, 6.0)?;
    let Meridian::Polygon(section) = m10_groove(p) else {
        unreachable!("the groove is a polygon")
    };
    let corners: Vec<Point3> = section.iter().map(|&(r, z)| O + x * r + axis * z).collect();
    let curves = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| create_line_segment(a, b).map(Curve::from))
        .collect::<solidcore::Result<Vec<_>>>()?;
    // from a pitch below the base to past the top
    let tool = screw_sweep_with(
        &mut k,
        &curves,
        O,
        axis,
        p,
        6.0,
        None,
        p * 1e-4,
        Walls::Joined,
    )?;
    let mut body = boolean_difference(&mut k, stock, tool)?;
    let before = volume(&k, &mut body);
    let flank = body
        .faces()
        .iter()
        .find(|(_, face)| {
            face.surface
                .as_ref()
                .is_some_and(|s| s.kept_sweep().is_some())
        })
        .map(|(id, _)| id)
        .expect("the groove has flanks");
    let area = face_area(&k, &mut body, flank, 1e-6)?;
    OffsetFacesExecutive::new().offset_faces(&mut k, &mut body, &[flank], distance)?;
    let check = check_brep(&mut k, &mut body, CheckLevel::Level2)?;
    assert!(check.lines().is_empty(), "{:?}", check.lines());
    assert!(p2::is_manifold_solid(&body)?);
    Ok((before, volume(&k, &mut body), area))
}

/// tangency-labs/solidcraft#30105: a thread flank on a rod turned off the world axes is
/// moved as on the same rod along Z. The groove's root cylinder comes in pieces whose axes,
/// computed apart, are a few roundings apart; at the corners where the flank meets two of
/// them they are one surface (near-parallel, as the edges and the corners of quadrics alone
/// take them), not refused as two quadrics with no certified meeting with the flank.
#[test]
fn issue_30105_a_flank_on_a_tilted_rod_moves_as_on_a_z_rod() {
    // the axis SolidCraft's cylinder along (0, 1, 1) carries, a few roundings off the unit
    // vector
    let tilted = Vec3::new(
        -1.387_778_780_781_445_7e-16,
        0.707_106_781_186_547_7,
        0.707_106_781_186_547_5,
    );
    let (z_before, z_after, z_area) = m10_rod_flank_offset(Z, -0.05).unwrap();
    let (before, after, area) = m10_rod_flank_offset(tilted, -0.05).unwrap();
    // a rigid motion keeps volumes and areas: the rods agree within the rig's relative 1e-3
    // (`tests/kernel_cases/README.md`), far below the 0.05 x 108 = 5.4 mm³ the flank takes
    for (tilted, along_z) in [(before, z_before), (area, z_area), (after, z_after)] {
        assert!(
            (tilted - along_z).abs() <= 1e-3 * along_z,
            "tilted {tilted} against {along_z} along Z"
        );
    }
    // moved into the material by 0.05, the flank takes about 0.05 times its area
    assert!(after < before - 0.5 * 0.05 * area, "{before} -> {after}");
}

fn m6_external_thread_profile(pitch: f64, radius: f64, z0: f64) -> Vec<Curve> {
    let h = 3.0_f64.sqrt() / 2.0 * pitch;
    let root_r = radius - (5.0 / 8.0) * h;
    let outer_r = radius + 0.1 * pitch;
    let half_root = pitch / 8.0;
    let half_outer = half_root + (outer_r - root_r) * det::tan(30.0_f64.to_radians());
    let pts = [
        (root_r, -half_root),
        (outer_r, -half_outer),
        (outer_r, half_outer),
        (root_r, half_root),
    ];
    pts.iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(&(ar, az), &(br, bz))| {
            Curve::from(
                create_line_segment(Point3::new(ar, 0.0, z0 + az), Point3::new(br, 0.0, z0 + bz))
                    .unwrap(),
            )
        })
        .collect()
}

fn build_m6_16mm_thread(k: &mut Kernel, runout_turns: f64, left_hand: bool) -> (Brep, Brep) {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::create_cylinder;

    let pitch = 1.0;
    let radius = 3.0;
    let length = 16.0;
    let turns = length / pitch + 1.0;
    let shaft = create_cylinder(k, O, radius, length).unwrap();
    let z0 = if left_hand { length + pitch } else { -pitch };
    let profile = m6_external_thread_profile(pitch, radius, z0);
    let h = 3.0_f64.sqrt() / 2.0 * pitch;
    let fade_offset = (5.0 / 8.0) * h + 0.1 * pitch;
    let law_vec = if runout_turns > 0.0 {
        vec![
            (0.0, 0.0),
            (turns - runout_turns, 0.0),
            (turns, fade_offset),
        ]
    } else {
        Vec::new()
    };
    let law = (!law_vec.is_empty()).then_some(law_vec.as_slice());
    let groove = screw_sweep_with(
        k,
        &profile,
        O,
        Z,
        if left_hand { -pitch } else { pitch },
        turns,
        law,
        1e-4,
        Walls::Joined,
    )
    .unwrap();
    let cut = boolean_difference(
        k,
        shaft,
        groove.clone_for_trial_keeping_definitions().unwrap(),
    )
    .unwrap();
    (groove, cut)
}

/// Check direct screw-sweep assembly and cylinder sections on a 16-turn M6x1 thread
/// with both hands and both runout settings. Face counts and volumes come from the
/// original stitched construction.
#[test]
fn m6_16mm_external_thread_exact_geometry_and_runout() {
    for &(runout, expected_tool_faces, expected_cut_faces, expected_vol) in &[
        (0.0_f64, 72_usize, 55_usize, 367.733_643_899_f64),
        (2.0_f64, 68_usize, 52_usize, 374.212_918_189_f64),
    ] {
        for left_hand in [false, true] {
            let mut k = Kernel::default();
            let (groove, mut cut) = build_m6_16mm_thread(&mut k, runout, left_hand);
            assert!(p2::is_manifold_solid(&groove).unwrap());
            assert!(p2::is_manifold_solid(&cut).unwrap());
            assert_eq!(
                p1::faces(&groove, None).unwrap().len(),
                expected_tool_faces,
                "tool faces runout={runout} left_hand={left_hand}"
            );
            assert_eq!(
                p1::faces(&cut, None).unwrap().len(),
                expected_cut_faces,
                "cut faces runout={runout} left_hand={left_hand}"
            );
            let check = check_brep(&mut k, &mut cut, CheckLevel::Level2).unwrap();
            assert!(
                check.lines().is_empty(),
                "Level2 check failed runout={runout} left_hand={left_hand}: {:?}",
                check.lines()
            );
            let vol = volume(&k, &mut cut);
            assert!(
                (vol - expected_vol).abs() <= 1e-5,
                "volume mismatch runout={runout} left_hand={left_hand}: got {vol}, expected {expected_vol}"
            );
        }
    }
}

/// Verifies that the read-only parallel `check_brep(Level2)` precomputations produce exact
/// agreement with serial execution (`CancelToken::after_polls(u64::MAX)`, which forces
/// `beside::declines`) on both a clean multi-turn threaded solid and a perturbed defective copy.
#[test]
fn parallel_and_serial_level2_check_agree_on_clean_and_defective_threads() {
    use solidcore::kernel::CancelToken;

    let mut k_build = Kernel::default();
    let (_, clean_template) = build_m6_16mm_thread(&mut k_build, 2.0, false);

    // 1. Clean threaded solid: parallel and serial must both pass with zero reports.
    let mut clean_par = clean_template
        .clone_for_trial_keeping_definitions()
        .unwrap();
    let mut clean_ser = clean_template
        .clone_for_trial_keeping_definitions()
        .unwrap();
    let mut k_par = Kernel::default();
    let mut k_ser = Kernel::default();
    k_ser.set_cancel_token(CancelToken::after_polls(u64::MAX));
    let rep_par = check_brep(&mut k_par, &mut clean_par, CheckLevel::Level2).unwrap();
    let rep_ser = check_brep(&mut k_ser, &mut clean_ser, CheckLevel::Level2).unwrap();
    assert!(rep_par.lines().is_empty());
    assert_eq!(rep_par.lines(), rep_ser.lines());

    // 2. Deliberately perturbed solid (vertex displaced past tolerance): parallel and serial
    // must report the exact same defects in the exact same order.
    let mut bad_template = clean_template
        .clone_for_trial_keeping_definitions()
        .unwrap();
    let first_v = p1::vertices(&bad_template, None).unwrap()[0];
    bad_template.vertex_mut(first_v).unwrap().point += Vec3::new(0.05, 0.0, 0.0);
    let mut bad_par = bad_template.clone_for_trial_keeping_definitions().unwrap();
    let mut bad_ser = bad_template;
    let mut k_par = Kernel::default();
    let mut k_ser = Kernel::default();
    k_ser.set_cancel_token(CancelToken::after_polls(u64::MAX));
    let bad_rep_par = check_brep(&mut k_par, &mut bad_par, CheckLevel::Level2).unwrap();
    let bad_rep_ser = check_brep(&mut k_ser, &mut bad_ser, CheckLevel::Level2).unwrap();
    assert!(
        !bad_rep_par.lines().is_empty(),
        "perturbed vertex should produce Level2 validation reports"
    );
    assert_eq!(
        bad_rep_par.lines(),
        bad_rep_ser.lines(),
        "parallel and serial Level2 reports diverged on defective body"
    );
}

/// Verifies that the parallel and serial (`CancelToken::after_polls(u64::MAX)`, which forces
/// `beside::declines`) Boolean paths agree on topology, volume, Level2 validation, and work
/// counters on M6x16 external threads across both hands and both runout settings.
#[test]
fn parallel_and_serial_m6_thread_boolean_agree() {
    use solidcore::kernel::CancelToken;

    for runout in [0.0, 2.0] {
        for left_hand in [false, true] {
            let mut k_par = Kernel::default();
            let (_, mut cut_par) = build_m6_16mm_thread(&mut k_par, runout, left_hand);
            let mut k_ser = Kernel::default();
            k_ser.set_cancel_token(CancelToken::after_polls(u64::MAX));
            let (_, mut cut_ser) = build_m6_16mm_thread(&mut k_ser, runout, left_hand);

            assert_eq!(
                p1::faces(&cut_par, None).unwrap().len(),
                p1::faces(&cut_ser, None).unwrap().len()
            );
            assert_eq!(
                p1::edges(&cut_par, None).unwrap().len(),
                p1::edges(&cut_ser, None).unwrap().len()
            );
            assert_eq!(
                p1::vertices(&cut_par, None).unwrap().len(),
                p1::vertices(&cut_ser, None).unwrap().len()
            );
            let vol_par = volume(&k_par, &mut cut_par);
            let vol_ser = volume(&k_ser, &mut cut_ser);
            assert!(
                (vol_par - vol_ser).abs() <= 1e-11,
                "volume diverged runout={runout} lh={left_hand}: par={vol_par} ser={vol_ser}"
            );
            assert_eq!(
                k_par.work_counters.face_pairs(),
                k_ser.work_counters.face_pairs()
            );
            assert_eq!(
                k_par.work_counters.face_intersections(),
                k_ser.work_counters.face_intersections()
            );
            assert_eq!(
                k_par.work_counters.split_face_classifications(),
                k_ser.work_counters.split_face_classifications()
            );
            assert!(check_brep(&mut k_ser, &mut cut_ser, CheckLevel::Level2)
                .unwrap()
                .lines()
                .is_empty());
            let chk = check_brep(&mut k_par, &mut cut_par, CheckLevel::Level2).unwrap();
            assert!(
                chk.lines().is_empty(),
                "Level2 failed on parallel cut runout={runout} lh={left_hand}: {:?}",
                chk.lines()
            );
        }
    }
}

fn build_m6_16mm_operands(k: &mut Kernel, ease_out: f64, left_hand: bool) -> (Brep, Brep) {
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::threads::catalogue;
    use solidcore::threads::types::Side;

    let pitch = 1.0;
    let radius = 3.0;
    let length = 16.0;
    let thread = catalogue::find("M6").unwrap();
    let groove = thread.modelled_groove(Side::External, None).unwrap();
    let (section_rz, _) = groove.section(radius);
    let r0 = section_rz
        .iter()
        .map(|p| p[0])
        .fold(f64::INFINITY, f64::min);
    let s0 = -pitch;
    let s1 = if ease_out > 0.0 {
        length
    } else {
        length + pitch
    };
    let turns = (s1 - s0) / pitch;
    let out = radius - r0 + 0.05 * pitch;
    let law_vec = if ease_out > 0.0 {
        vec![(turns - ease_out, 0.0), (turns, out)]
    } else {
        Vec::new()
    };
    let law = (!law_vec.is_empty()).then_some(law_vec.as_slice());

    let shaft = create_cylinder(k, O, radius, length).unwrap();
    let base = Point3::new(0.0, 0.0, s0);
    let u = Vec3::new(0.0, 1.0, 0.0);
    let pts: Vec<Point3> = section_rz
        .iter()
        .map(|&[r, z]| base + u * r + Z * z)
        .collect();
    let curves: Vec<Curve> = pts
        .iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(&a, &b)| Curve::from(create_line_segment(a, b).unwrap()))
        .collect();
    let (axis, signed_pitch) = if left_hand { (-Z, -pitch) } else { (Z, pitch) };
    let tool = screw_sweep_with(
        k,
        &curves,
        base,
        axis,
        signed_pitch,
        turns,
        law,
        (pitch * 1e-4).clamp(1e-6, 1e-2),
        Walls::Joined,
    )
    .unwrap();
    (shaft, tool)
}

#[test]
fn m6_external_shaft_cut_exact_all_runouts_and_hands() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::mass::integrator::properties::face_area;

    for (ease_out, expected_vol, expected_area) in [
        (2.0, Some(373.896_936_248_765), Some(485.216_402_754_337_4)),
        (1.0, Some(370.606_276_802_674), None),
        (0.0, None, None),
    ] {
        let mut rh_measure: Option<(f64, f64)> = None;
        for left_hand in [false, true] {
            let mut k = Kernel {
                fixes: solidcore::kernel::UpstreamFixes::all(),
                ..Kernel::default()
            };
            let (shaft, tool) = build_m6_16mm_operands(&mut k, ease_out, left_hand);
            let before_isects = k.work_counters.face_intersections();
            let mut cut = boolean_difference(&mut k, shaft, tool).unwrap();
            assert_eq!(
                k.work_counters.face_intersections(),
                before_isects,
                "ease_out={ease_out} lh={left_hand} should use direct shaft cut"
            );
            assert!(
                p2::is_manifold_solid(&cut).unwrap(),
                "ease_out={ease_out} lh={left_hand} must be a manifold solid"
            );
            let chk = check_brep(&mut k, &mut cut, CheckLevel::Level2).unwrap();
            assert!(
                chk.lines().is_empty(),
                "Level2 failed for ease_out={ease_out} lh={left_hand}: {:?}",
                chk.lines()
            );
            let vol = volume(&k, &mut cut);
            let area: f64 = p1::faces(&cut, None)
                .unwrap()
                .iter()
                .map(|&f| face_area(&k, &mut cut, f, 1e-6).unwrap())
                .sum();
            if let Some(want_v) = expected_vol {
                assert!(
                    (vol - want_v).abs() <= 1e-5,
                    "ease_out={ease_out} lh={left_hand}: vol={vol:.12} vs {want_v:.12}"
                );
            } else {
                assert!(
                    (300.0..370.6).contains(&vol),
                    "ease_out={ease_out} lh={left_hand}: unexpected vol={vol:.12}"
                );
            }
            if let Some(want_a) = expected_area {
                assert!(
                    (area - want_a).abs() <= 1e-4,
                    "ease_out={ease_out} lh={left_hand}: area={area:.12} vs {want_a:.12}"
                );
            }
            if let Some((rh_v, rh_a)) = rh_measure {
                assert!(
                    (vol - rh_v).abs() <= 1e-5,
                    "ease_out={ease_out}: LH vol={vol:.12} vs RH vol={rh_v:.12}"
                );
                assert!(
                    (area - rh_a).abs() <= 1e-4,
                    "ease_out={ease_out}: LH area={area:.12} vs RH area={rh_a:.12}"
                );
            } else {
                rh_measure = Some((vol, area));
            }
        }
    }
}

#[test]
fn m6_external_shaft_cut_preserves_attributes_and_history() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::attribute::{ids, Attribute, Behavior};
    use solidcore::EntityRef;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut shaft, mut tool) = build_m6_16mm_operands(&mut k, 2.0, false);

    let shaft_faces = p1::faces(&shaft, None).unwrap();
    for (i, &f) in shaft_faces.iter().enumerate() {
        shaft
            .add_attribute(
                EntityRef::Face(f),
                Attribute::long(ids::USER_1, 100 + i as i64, Behavior::Copy),
            )
            .unwrap();
    }
    let shaft_edges = p1::edges(&shaft, None).unwrap();
    for (i, &e) in shaft_edges.iter().enumerate() {
        shaft
            .add_attribute(
                EntityRef::Edge(e),
                Attribute::long(ids::USER_1, 1000 + i as i64, Behavior::Copy),
            )
            .unwrap();
    }
    let tool_faces = p1::faces(&tool, None).unwrap();
    for (i, &f) in tool_faces.iter().enumerate() {
        tool.add_attribute(
            EntityRef::Face(f),
            Attribute::long(ids::USER_1, 200 + i as i64, Behavior::Copy),
        )
        .unwrap();
    }
    let tool_edges = p1::edges(&tool, None).unwrap();
    for (i, &e) in tool_edges.iter().enumerate() {
        tool.add_attribute(
            EntityRef::Edge(e),
            Attribute::long(ids::USER_1, 2000 + i as i64, Behavior::Copy),
        )
        .unwrap();
    }

    let before_isects = k.work_counters.face_intersections();
    let cut = boolean_difference(&mut k, shaft, tool).unwrap();
    assert_eq!(k.work_counters.face_intersections(), before_isects);

    let mut from_shaft_faces = 0usize;
    let mut from_tool_faces = 0usize;
    for f in p1::faces(&cut, None).unwrap() {
        let tag = cut
            .entity_attributes(EntityRef::Face(f))
            .into_iter()
            .find(|(_, a)| a.attribute_id() == ids::USER_1)
            .and_then(|(_, a)| a.long_value());
        let val = tag.expect("every result face must preserve its operand attribute");
        if (100..200).contains(&val) {
            from_shaft_faces += 1;
        } else if val >= 200 {
            from_tool_faces += 1;
        } else {
            panic!("unexpected face attribute value {val}");
        }
    }
    assert!(from_shaft_faces >= 3, "expected shaft crest + cap faces");
    assert!(from_tool_faces >= 30, "expected tool root + flank faces");

    let mut from_shaft_edges = 0usize;
    let mut from_tool_edges = 0usize;
    for e in p1::edges(&cut, None).unwrap() {
        let tag = cut
            .entity_attributes(EntityRef::Edge(e))
            .into_iter()
            .find(|(_, a)| a.attribute_id() == ids::USER_1)
            .and_then(|(_, a)| a.long_value());
        if let Some(val) = tag {
            if (1000..2000).contains(&val) {
                from_shaft_edges += 1;
            } else if val >= 2000 {
                from_tool_edges += 1;
            } else {
                panic!("unexpected edge attribute value {val}");
            }
        }
    }
    assert!(
        from_shaft_edges > 0,
        "expected carried shaft seam/cap edges"
    );
    assert!(
        from_tool_edges > 0,
        "expected carried tool root/profile edges"
    );
}

#[test]
fn m6_external_shaft_cut_respects_cancellation() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::kernel::CancelToken;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (shaft, tool) = build_m6_16mm_operands(&mut k, 2.0, false);
    let token = CancelToken::new();
    token.cancel();
    k.cancel = Some(token);
    let err = boolean_difference(&mut k, shaft, tool).unwrap_err();
    assert!(
        matches!(err, SolidError::Cancelled { .. }),
        "expected Cancelled, got {err:?}"
    );
}

#[test]
fn m6_external_shaft_cut_falls_back_on_unsupported_shaft() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::create_box;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (shaft, tool) = build_m6_16mm_operands(&mut k, 2.0, false);
    // Notch a flat onto the top end of the shaft so it is no longer a 3-face analytic cylinder.
    let notch = create_box(&mut k, Point3::new(2.5, -4.0, 14.5), 2.0, 8.0, 3.0).unwrap();
    let stepped_shaft = boolean_difference(&mut k, shaft, notch).unwrap();
    assert!(p1::faces(&stepped_shaft, None).unwrap().len() > 3);

    let before_isects = k.work_counters.face_intersections();
    let mut cut = boolean_difference(&mut k, stepped_shaft, tool).unwrap();
    assert!(
        k.work_counters.face_intersections() > before_isects,
        "non-cylindrical shaft should fall back to general boolean"
    );
    assert!(p2::is_manifold_solid(&cut).unwrap());
    let chk = check_brep(&mut k, &mut cut, CheckLevel::Level2).unwrap();
    assert!(chk.lines().is_empty(), "{:?}", chk.lines());
}

/// A joined M10 groove's two flanks, live (their definitions read, not labels), and the turns.
fn m10_joined_flanks(k: &mut Kernel, turns: f64) -> Vec<Surface> {
    let p = 1.5;
    let b = screw_sweep_with(
        k,
        &m10_groove(p).curves(),
        O,
        Z,
        p,
        turns,
        None,
        p * 1e-4,
        Walls::Joined,
    )
    .unwrap();
    let flanks = walls(&b);
    assert_eq!(flanks.len(), 2, "expected two joined flank walls");
    for wall in &flanks {
        assert!(!wall.kept_sweep().unwrap().is_label());
    }
    flanks
}

/// A cylinder of `radius` from `base` along `x × y`, its seam along `x`.
fn cylinder_along(base: Point3, x: Vec3, y: Vec3, radius: f64, height: f64) -> Surface {
    Surface::from(solidcore::surface::cone::Cone::new_cylinder_bounded(
        base, x, y, radius, 0.0, 360.0, height, false, false, false,
    ))
}

/// A live joined flank is read as its definition S, while the closed-form section's rail is the
/// net's iso curve: every rail point lies within the reported deviation of S at the wall line's
/// parameters (the net's lift error, up to the sweep's tolerance, is part of the deviation).
#[test]
fn a_screw_sections_deviation_covers_the_walls_definition() {
    let mut k = Kernel::default();
    let flanks = m10_joined_flanks(&mut k, 3.0);
    let cyl = cylinder_along(O + Z * -2.0, Vec3::X, Vec3::Y, 4.5, 10.0);
    let cyl_dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();
    let mut rails = 0;
    let mut widest: f64 = 0.0;
    for wall in &flanks {
        let sweep = wall.kept_sweep().unwrap();
        let wall_dom = wall.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let (out, status) = wall.global_surface_intersect_with_partial(
            &k,
            &wall_dom,
            &cyl,
            &cyl_dom,
            [true, true],
            None,
            None,
        );
        assert!(status.is_ok(), "{status:?}");
        assert_eq!(k.work_counters.ssi_starts_solved(), 0, "the closed form");
        for (i, curve) in out.curves_3d.iter().enumerate() {
            let deviation = out.deviations[i];
            let on_wall = out.surface1_uv_curves[i].as_ref().unwrap();
            let ivl = curve.natural_interval();
            for j in 0..=512 {
                let t = ivl.min() + ivl.length() * f64::from(j) / 512.0;
                let at = curve.evaluate_point(&k, t).unwrap();
                let uv = on_wall.evaluate_point(&k, t).unwrap();
                let s = sweep
                    .evaluate_definition_point(Point2::new(uv.x, uv.y))
                    .unwrap();
                let gap = at.distance(s);
                widest = widest.max(gap);
                assert!(
                    gap <= deviation,
                    "rail {i}: {gap} from S, deviation {deviation}"
                );
            }
            rails += 1;
        }
    }
    assert!(rails >= 6, "{rails} rails");
    // the wall's lift error is real at this sweep tolerance: the test measures something
    assert!(widest > 1e-6, "{widest}");
}

/// A joined flank (no radial law, a live wall read as its definition) cut by a coaxial cylinder
/// at a tolerance under the closed form's own error (its arc slack alone, `2e-11` times the
/// radius) is left to the general intersection: the closed form is taken only within the
/// tolerance asked for, on any wall (review F9).
#[test]
fn a_screw_section_past_the_tolerance_asked_for_is_left_to_the_general_intersection() {
    let mut k = Kernel::default();
    let flanks = m10_joined_flanks(&mut k, 1.0);
    let cyl = cylinder_along(O + Z * -2.0, Vec3::X, Vec3::Y, 4.5, 10.0);
    let cyl_dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();
    let tight = 5e-11;
    for wall in &flanks {
        let wall_dom = wall.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let (_, status) = wall.global_surface_intersect_with_partial(
            &k,
            &wall_dom,
            &cyl,
            &cyl_dom,
            [true, true],
            None,
            None,
        );
        assert!(status.is_ok(), "{status:?}");
        assert_eq!(
            k.work_counters.ssi_starts_solved(),
            0,
            "the closed form at the default tolerance"
        );
        k.work_counters.reset();
        let (out, status) = wall.global_surface_intersect_with_partial(
            &k,
            &wall_dom,
            &cyl,
            &cyl_dom,
            [true, true],
            Some(tight),
            None,
        );
        assert!(
            status.is_err() || k.work_counters.ssi_starts_solved() > 0,
            "the closed form past the tolerance asked for: {:?}",
            out.deviations
        );
    }
}

/// Where the cylinder's seam cut falls within a knot's snap of the rail's knot, the space curve
/// is trimmed to the knot; the wall's line runs over the same turn, so the two meet at their
/// ends (the wall's net at the line's ends is the rail's ends).
#[test]
fn a_screw_sections_wall_line_ends_where_its_rail_does() {
    let mut k = Kernel::default();
    let flanks = m10_joined_flanks(&mut k, 3.0);
    // the seam turned a hair off the profile's half-plane: the cuts fall just past the knots at
    // the whole turns
    let d = 3e-9;
    let (s, c) = (det::sin(d), det::cos(d));
    let cyl = cylinder_along(
        O + Z * -2.0,
        Vec3::new(c, s, 0.0),
        Vec3::new(-s, c, 0.0),
        4.5,
        10.0,
    );
    let cyl_dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();
    let mut ends = 0;
    for wall in &flanks {
        let wall_dom = wall.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let (out, status) = wall.global_surface_intersect_with_partial(
            &k,
            &wall_dom,
            &cyl,
            &cyl_dom,
            [true, true],
            None,
            None,
        );
        assert!(status.is_ok(), "{status:?}");
        assert_eq!(k.work_counters.ssi_starts_solved(), 0, "the closed form");
        assert_eq!(out.curves_3d.len(), 3, "one rail piece per turn");
        for (i, curve) in out.curves_3d.iter().enumerate() {
            let on_wall = out.surface1_uv_curves[i].as_ref().unwrap();
            let ivl = curve.natural_interval();
            for t in [ivl.min(), ivl.max()] {
                let rail = curve.evaluate_point(&k, t).unwrap();
                let uv = on_wall.evaluate_point(&k, t).unwrap();
                let net =
                    NetScope::with_net(&k, || wall.evaluate_point(&k, Point2::new(uv.x, uv.y)))
                        .unwrap();
                let gap = rail.distance(net);
                assert!(gap <= 1e-12, "rail {i} at {t}: line end {gap} off");
                ends += 1;
            }
        }
    }
    assert_eq!(ends, 12);
}

/// A cylinder tilted off the screw's axis within a thousandth of the tolerance over the wall's
/// reach, but not over the heights its face covers: the closed form either declines or reports
/// a deviation that holds every rail point's distance from the tilted cylinder. A coaxial one
/// still takes the closed form, its deviation holding the rail.
#[test]
fn a_tilted_cylinders_screw_section_counts_the_tilt_over_its_height() {
    let mut k = Kernel::default();
    let flanks = m10_joined_flanks(&mut k, 6.0);
    let base = O + Z * -3.0;
    for (tilt, coaxial) in [(1.3e-9, false), (0.0, true)] {
        let x = Vec3::new(det::cos(tilt), 0.0, -det::sin(tilt));
        let y = Vec3::Y;
        let axis = x.cross(y);
        let radius = 4.5;
        let cyl = cylinder_along(base, x, y, radius, 15.0);
        let cyl_dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();
        for wall in &flanks {
            let wall_dom = wall.natural_uv_domain_with_nurb(&k).unwrap();
            k.work_counters.reset();
            let (out, status) = wall.global_surface_intersect_with_partial(
                &k,
                &wall_dom,
                &cyl,
                &cyl_dom,
                [true, true],
                None,
                None,
            );
            let closed_form = k.work_counters.ssi_starts_solved() == 0;
            if coaxial {
                assert!(status.is_ok(), "{status:?}");
                assert!(closed_form, "a coaxial cylinder takes the closed form");
            }
            if !closed_form {
                continue;
            }
            assert!(status.is_ok(), "{status:?}");
            assert!(!out.curves_3d.is_empty());
            for (i, curve) in out.curves_3d.iter().enumerate() {
                let deviation = out.deviations[i];
                let ivl = curve.natural_interval();
                for j in 0..=256 {
                    let t = ivl.min() + ivl.length() * f64::from(j) / 256.0;
                    let q = curve.evaluate_point(&k, t).unwrap() - base;
                    let off = (q - axis * q.dot(axis)).length() - radius;
                    assert!(
                        off.abs() <= deviation,
                        "tilt {tilt}, rail {i}: {off} off the cylinder, deviation {deviation}"
                    );
                }
            }
        }
    }
}

/// The direct thread cut keeps each vertex's tolerance at least that of every edge it bounds
/// (`τ_v ≥ τ_e`) and of the operand vertex it keeps. A root edge of the tool kept whole, with a
/// local tolerance above both bodies' (its ends raised with it, as `edge::set_tolerance`
/// cascades), keeps that tolerance in the result, and so do its end vertices; a tool vertex
/// raised on its own keeps its tolerance too.
#[test]
fn m6_external_shaft_cut_vertices_cover_their_edges_tolerances() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::topology::{edge, vertex};

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (shaft, mut tool) = build_m6_16mm_operands(&mut k, 2.0, false);
    let zone = shaft.tolerance().max(tool.tolerance());
    let ends = |k: &Kernel, b: &Brep, e| {
        let rec = b.edge(e).unwrap();
        let c = rec.curve.as_ref().unwrap();
        [rec.interval.min(), rec.interval.max()].map(|t| c.evaluate_point(k, t).unwrap())
    };
    // (a root helix edge of the tool well inside the shaft's length: the cut keeps it whole)
    let inside = |p: &Point3| det::hypot(p.x, p.y) < 2.9 && (4.0..12.0).contains(&p.z);
    let mut root_edges = p1::edges(&tool, None)
        .unwrap()
        .into_iter()
        .filter(|&e| ends(&k, &tool, e).iter().all(inside));
    let (raised_edge, other_edge) = (root_edges.next().unwrap(), root_edges.next().unwrap());
    let edge_tol = 4.0 * zone;
    edge::set_tolerance(&mut tool, raised_edge, edge_tol, true, true).unwrap();
    let raised_ends = ends(&k, &tool, raised_edge);
    let (Some(lone), _) = edge::start_end_vertices(&tool, other_edge).unwrap() else {
        panic!("a root edge without its start vertex");
    };
    let vertex_tol = 6.0 * zone;
    vertex::set_tolerance(&mut tool, lone, vertex_tol, true, true).unwrap();
    let lone_at = tool.vertex(lone).unwrap().point;

    let before = k.work_counters.face_intersections();
    let cut = boolean_difference(&mut k, shaft, tool).unwrap();
    assert_eq!(
        k.work_counters.face_intersections(),
        before,
        "the direct shaft cut runs"
    );
    let mut carried = false;
    for e in p1::edges(&cut, None).unwrap() {
        let tolerance = cut.edge(e).unwrap().tolerance;
        let (Some(v0), Some(v1)) = edge::start_end_vertices(&cut, e).unwrap() else {
            panic!("edge {e:?} without both vertices");
        };
        for v in [v0, v1] {
            let tv = cut.vertex(v).unwrap().tolerance;
            assert!(
                tv >= tolerance,
                "edge {e:?}: tolerance {tolerance:e} above its vertex {v:?}'s {tv:e}"
            );
        }
        let at = ends(&k, &cut, e);
        if at
            .iter()
            .zip(&raised_ends)
            .all(|(a, b)| a.distance(*b) <= 1e-12)
        {
            assert!(tolerance >= edge_tol, "the kept root edge: {tolerance:e}");
            carried = true;
        }
    }
    assert!(carried, "the kept root edge is in the result");
    let lone_now = p1::vertices(&cut, None)
        .unwrap()
        .into_iter()
        .find(|&v| cut.vertex(v).unwrap().point.distance(lone_at) <= 1e-12)
        .expect("the kept tool vertex is in the result");
    assert!(cut.vertex(lone_now).unwrap().tolerance >= vertex_tol);
}

/// An application attribute that the direct thread cut's pieces carry only through its split
/// rule: its copy rule places nothing, and its split rule adds one marker to each piece other
/// than the split object.
#[derive(Debug, Clone, PartialEq)]
struct SplitOnly;

const SPLIT_ONLY_ID: u64 = solidcore::geom::attribute::ids::USER_1 + 20_779;

impl solidcore::geom::attribute::AttributeHandlers for SplitOnly {
    fn copy(
        &self,
        _view: &solidcore::geom::attribute::AttributeView<'_>,
        _from: ObjectKey,
        _to: ObjectKey,
    ) -> solidcore::Result<Vec<solidcore::geom::attribute::Placement>> {
        Ok(Vec::new())
    }

    fn split(
        &self,
        _view: &solidcore::geom::attribute::AttributeView<'_>,
        split: ObjectKey,
        a: ObjectKey,
        b: ObjectKey,
    ) -> solidcore::Result<Vec<solidcore::geom::attribute::Placement>> {
        use solidcore::geom::attribute::{Attribute, Behavior, Placement};
        Ok([a, b]
            .into_iter()
            .filter(|&x| x != split)
            .map(|on| Placement::Add {
                on,
                attribute: Attribute::application(SPLIT_ONLY_ID, Behavior::Copy, Self),
            })
            .collect())
    }
}

/// The direct thread cut hands a face or edge it cuts into pieces to each piece through the
/// attribute's split rule, once per piece and from the cut entity itself, as the general
/// merge's splits do, and an entity it only copies through the copy rule. The shaft's wall
/// becomes the crest faces and its seam the seam pieces: with a [`SplitOnly`] attribute each
/// of them carries exactly one marker, and the end caps, copied, carry none.
#[test]
fn m6_external_shaft_cut_hands_split_pieces_the_split_rule() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::curve::curve::CurveKind;
    use solidcore::geom::attribute::{Attribute, Behavior};
    use solidcore::EntityRef;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut shaft, tool) = build_m6_16mm_operands(&mut k, 2.0, false);
    let marker = || Attribute::application(SPLIT_ONLY_ID, Behavior::Copy, SplitOnly);
    for f in p1::faces(&shaft, None).unwrap() {
        shaft.add_attribute(EntityRef::Face(f), marker()).unwrap();
    }
    for e in p1::edges(&shaft, None).unwrap() {
        shaft.add_attribute(EntityRef::Edge(e), marker()).unwrap();
    }
    let before = k.work_counters.face_intersections();
    let cut = boolean_difference(&mut k, shaft, tool).unwrap();
    assert_eq!(
        k.work_counters.face_intersections(),
        before,
        "the direct shaft cut runs"
    );
    let markers = |e: EntityRef| {
        cut.entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == SPLIT_ONLY_ID)
            .count()
    };
    let (mut crests, mut caps) = (0, 0);
    for f in p1::faces(&cut, None).unwrap() {
        let s = face::p2::surface(&cut, f).unwrap().unwrap();
        match s.kind() {
            SurfaceKind::Cone(c) if (c.canonical().radius - 3.0).abs() <= 1e-9 => {
                assert_eq!(markers(EntityRef::Face(f)), 1, "crest face {f:?}");
                crests += 1;
            }
            SurfaceKind::Plane(_) => {
                assert_eq!(markers(EntityRef::Face(f)), 0, "end cap {f:?}");
                caps += 1;
            }
            _ => {}
        }
    }
    assert!(
        crests > 1,
        "the shaft's wall is cut into {crests} crest faces"
    );
    assert_eq!(caps, 2);
    let mut seams = 0;
    for e in p1::edges(&cut, None).unwrap() {
        let rec = cut.edge(e).unwrap();
        if matches!(rec.curve.as_ref().unwrap().kind(), CurveKind::Line(_)) {
            let c = rec.curve.as_ref().unwrap();
            let [p, q] =
                [rec.interval.min(), rec.interval.max()].map(|t| c.evaluate_point(&k, t).unwrap());
            // (a piece of the seam: along the axis on the shaft's radius)
            if (det::hypot(p.x, p.y) - 3.0).abs() <= 1e-6
                && det::hypot(p.x - q.x, p.y - q.y) <= 1e-9
            {
                assert_eq!(markers(EntityRef::Edge(e)), 1, "seam piece {e:?}");
                seams += 1;
            }
        }
    }
    assert!(seams > 1, "the shaft's seam is cut into {seams} pieces");
}

/// Every trim the direct thread cut makes is proved within its edge's tolerance over the whole
/// edge, at equal parameters, and on a screw-swept wall against the wall itself, its definition:
/// the net's proved distance plus the net's certified bound from the definition (as
/// `topology::brep::p2`'s trim cover counts it). The edges taken are those the cut makes, each
/// with a use on one of the shaft's faces (its wall or an end cap): the crest's helices, seam
/// pieces and runout exit, and the end caps' spirals, root arcs and kept arcs.
#[test]
fn m6_external_shaft_cut_trims_are_proved_against_the_walls_definitions() {
    use solidcore::boolean::api_brep::boolean_difference;

    for ease_out in [2.0, 0.0] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (shaft, tool) = build_m6_16mm_operands(&mut k, ease_out, false);
        let before = k.work_counters.face_intersections();
        let cut = boolean_difference(&mut k, shaft, tool).unwrap();
        assert_eq!(
            k.work_counters.face_intersections(),
            before,
            "ease_out={ease_out}: the direct shaft cut runs"
        );
        let on_shaft = |s: &Surface| match s.kind() {
            SurfaceKind::Cone(c) => (c.canonical().radius - 3.0).abs() <= 1e-9,
            SurfaceKind::Plane(_) => true,
            _ => false,
        };
        let (mut proved, mut on_walls) = (0, 0);
        for e in p1::edges(&cut, None).unwrap() {
            let rec = cut.edge(e).unwrap();
            let curve = rec.curve.as_ref().unwrap();
            let surfaces: Vec<_> = rec
                .edgeuses
                .iter()
                .map(|&eu| {
                    let f = edgeuse::p1::face(&cut, eu).unwrap().unwrap();
                    face::p2::surface(&cut, f).unwrap().unwrap()
                })
                .collect();
            if !surfaces.iter().any(|s| on_shaft(s)) {
                continue;
            }
            let range = [rec.interval.min(), rec.interval.max()];
            for (&eu, s) in rec.edgeuses.iter().zip(&surfaces) {
                let (Some(trim), _) = edgeuse::p1::uv_trim_curve(&cut, eu).unwrap() else {
                    continue;
                };
                let (chart, net_bound) = match s.procedural_sweep() {
                    Some(sweep) => {
                        on_walls += 1;
                        (Surface::from(sweep.net().copy()), sweep.bound())
                    }
                    None => (s.copy(&k).unwrap(), 0.0),
                };
                // (what the edge's tolerance leaves for the trim's distance from the net)
                let budget = rec.tolerance - net_bound;
                assert!(
                    budget > 0.0,
                    "ease_out={ease_out} edge {e:?}: net bound {net_bound:e} not below the \
                     edge tolerance {:e}",
                    rec.tolerance
                );
                let gap = trim_same_parameter_gap_bound_within(
                    &k,
                    &chart,
                    curve,
                    trim,
                    range,
                    1e-3 * budget,
                    [budget, budget],
                    None,
                )
                .unwrap()
                .unwrap_or(f64::INFINITY);
                assert!(
                    gap <= budget,
                    "ease_out={ease_out} edge {e:?}: trim {gap:e} off the net, net bound \
                     {net_bound:e}, edge tolerance {:e}",
                    rec.tolerance
                );
                proved += 1;
            }
        }
        assert!(
            on_walls > 0,
            "ease_out={ease_out}: no trim on a thread wall"
        );
        assert!(proved > on_walls, "ease_out={ease_out}: {proved} trims");
    }
}
