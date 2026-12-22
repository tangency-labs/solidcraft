//! STEP geometry, one entity at a time: reading (values, units, evaluation in STEP's own
//! parameterisation), writing, and read → write → read round trips. Expected values are
//! analytic.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::Arc;

use crate::geom::{Associated, Curve, CurveForm, KnotSpec, Logical, P3, PreferredRep, Surface, SurfaceCurveKind, Trim};
use crate::p21::{self, Exchange};
use crate::read::{Reader, Units};
use crate::write::{GeomWriter, Writer, real, string};
use solidcore::math::det;

const MM: Units = Units { len: 1.0, ang: 1.0 };

/// Stored vertex balls can reach a candidate pole even when its incident curve tube clears it.
#[test]
fn sphere_frame_excludes_incident_vertex_zones() {
    use solidcore_record::brep::{Brep, Curve, Edge, EdgeUseRef, Frame, Vertex};
    let support = Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let tilted = Frame { x_axis: [0.8, 0.0, -0.6], ..support.clone() };
    let tolerance = 0.1;
    let mut record =
        Brep { version: solidcore_record::brep::VERSION, tolerance, regions: vec![], shells: vec![], faces: vec![], edges: vec![], vertices: vec![] };
    for (v, z) in [(0, -4.0), (1, 4.0)] {
        record.vertices.push(Vertex { point: [3.0, 0.0, z], tolerance });
        record.edges.push(Edge {
            curve: Curve::Circle { frame: Frame { origin: [0.0, 0.0, z], ..support.clone() }, radius: 3.0 },
            nurbs: None,
            interval: [0.0, 2.0 * PI],
            vertices: [v, v],
            tolerance,
            uses: vec![EdgeUseRef { face: 1, r#loop: 0, position: v, upper: true }],
        });
    }
    let candidates = [(1, support.clone(), 3.0)];
    let edges: Vec<_> = record.edges.iter().collect();
    assert_eq!(crate::kernel::sphere_frame(&tilted, 5.0, &candidates, &edges, &record), support);
    let full_ball = (0.25_f64, 0.075_f64);
    assert!(full_ball.0 > 2.0 * tolerance);
    let native_gap = (0.12_f64, 0.075_f64);
    assert!((native_gap.0 - native_gap.1).abs() < tolerance / 2.0);
    let mut cases = vec![(0.15_f64, 0.0_f64, false), (full_ball.0, full_ball.1, false), (native_gap.0, native_gap.1, false)];
    assert!(cases.iter().all(|(_, vertex_x, _)| vertex_x.abs() < tolerance));
    let rounding = solidcore::nurbs::math::gamma(64) * 5.0;
    let guarded = tolerance + rounding;
    for vertex_x in [
        f64::from_bits(tolerance.to_bits() - 1),
        tolerance,
        f64::from_bits(tolerance.to_bits() + 1),
        f64::from_bits(guarded.to_bits() - 1),
        guarded,
        f64::from_bits(guarded.to_bits() + 1),
    ] {
        cases.push((native_gap.0, vertex_x, false));
    }
    cases.push((native_gap.0, tolerance + 32.0 * rounding, true));
    for sign in [-1.0, 1.0] {
        for &(curve_x, vertex_x, clear) in &cases {
            assert!((curve_x - vertex_x).abs() <= 2.0 * tolerance);
            assert!(curve_x > tolerance);
            let mut blocked = record.clone();
            let z = sign * 5.0;
            blocked.vertices.extend([Vertex { point: [vertex_x, 0.0, z], tolerance }, Vertex { point: [curve_x, 1.0, z], tolerance }]);
            blocked.edges.push(Edge {
                curve: Curve::Line { start: [curve_x, 0.0, z], end: [curve_x, 1.0, z] },
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [2, 3],
                tolerance,
                uses: vec![],
            });
            let before = blocked.clone();
            let edges: Vec<_> = blocked.edges.iter().collect();
            let selected = crate::kernel::sphere_frame(&tilted, 5.0, &candidates, &edges, &blocked);
            assert_eq!(selected, if clear { support.clone() } else { tilted.clone() }, "pole {sign}, vertex {vertex_x}");
            assert_eq!(blocked, before);
        }
    }
}

fn file(data: &str) -> Exchange {
    let t = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n");
    match p21::parse(&t) {
        Ok(ex) => ex,
        Err(e) => panic!("{e}\n{t}"),
    }
}

/// Common entities: #1 origin, #2 +Z, #3 +X, #4 the world placement, #5 +Y.
const BASE: &str = "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));\
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);#5=DIRECTION('',(0.,1.,0.));";

fn curve(data: &str, id: u64, units: Units) -> Arc<Curve> {
    let ex = file(&format!("{BASE}{data}"));
    match Reader::new(&ex, units).curve(id) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

fn surface(data: &str, id: u64, units: Units) -> Arc<Surface> {
    let ex = file(&format!("{BASE}{data}"));
    match Reader::new(&ex, units).surface(id) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    }
}

fn close(a: P3, b: P3) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9 * (1.0 + y.abs()))
}

#[track_caller]
fn at_curve(c: &Curve, t: f64, want: P3) {
    let got = c.point(t);
    assert!(got.is_some_and(|g| close(g, want)), "at {t}: got {got:?}, want {want:?}");
}

#[track_caller]
fn at_surface(s: &Surface, u: f64, v: f64, want: P3) {
    let got = s.point(u, v);
    assert!(got.is_some_and(|g| close(g, want)), "at ({u}, {v}): got {got:?}, want {want:?}");
}

/// Writes a curve or surface, reads it back, writes it again: the second file must equal the
/// first, and the geometry read back must evaluate like the original.
fn round_trip_curve(c: &Curve, params: &[f64]) {
    let mut w = Writer::new();
    let id = GeomWriter::new(&mut w).curve(c);
    let text = w.file("t", "AUTOMOTIVE_DESIGN");
    let ex = p21::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let back = Reader::new(&ex, MM).curve(id).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(std::mem::discriminant(c), std::mem::discriminant(&*back), "{text}");
    for &t in params {
        let (a, b) = (c.point(t), back.point(t));
        assert!(matches!((a, b), (Some(a), Some(b)) if close(a, b)) || (a.is_none() && b.is_none()), "at {t}: {a:?} vs {b:?}\n{text}");
    }
    let mut w2 = Writer::new();
    GeomWriter::new(&mut w2).curve(&back);
    assert_eq!(w2.data(), w.data(), "a second write differs");
}

fn round_trip_surface(s: &Surface, params: &[(f64, f64)]) {
    let mut w = Writer::new();
    let id = GeomWriter::new(&mut w).surface(s);
    let text = w.file("t", "AUTOMOTIVE_DESIGN");
    let ex = p21::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let back = Reader::new(&ex, MM).surface(id).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(std::mem::discriminant(s), std::mem::discriminant(&*back), "{text}");
    for &(u, v) in params {
        let (a, b) = (s.point(u, v), back.point(u, v));
        assert!(matches!((a, b), (Some(a), Some(b)) if close(a, b)), "at ({u}, {v}): {a:?} vs {b:?}\n{text}");
    }
    let mut w2 = Writer::new();
    GeomWriter::new(&mut w2).surface(&back);
    assert_eq!(w2.data(), w.data(), "a second write differs");
}

/// ISO 10303-21 `\X2\` is UCS-2: a character outside the BMP is one `\X4\` code point, never a
/// surrogate pair (#9089).
#[test]
fn string_writes_characters_outside_the_bmp_as_x4() {
    assert_eq!(string("it's"), "'it''s'");
    assert_eq!(string("é"), "'\\X2\\00E9\\X0\\'");
    assert_eq!(string("\u{FFFF}"), "'\\X2\\FFFF\\X0\\'");
    assert_eq!(string("\u{10000}"), "'\\X4\\00010000\\X0\\'");
    assert_eq!(string("🚀"), "'\\X4\\0001F680\\X0\\'");
    assert_eq!(string("\u{10FFFF}"), "'\\X4\\0010FFFF\\X0\\'");
    assert_eq!(string("é🚀中"), "'\\X2\\00E9\\X0\\\\X4\\0001F680\\X0\\\\X2\\4E2D\\X0\\'");
    for name in ["🚀", "Ünïcødé 🚀 中文", "a'b\\🚀", "\u{10000}\u{10FFFF}"] {
        let ex = file(&format!("#1=A({});", string(name)));
        assert_eq!(ex.get(1).and_then(|e| e.params().first()).and_then(|p| p.as_str()), Some(name));
    }
}

const TS: [f64; 5] = [0.0, 0.3, 1.0, FRAC_PI_2, 2.5];
const UVS: [(f64, f64); 4] = [(0.0, 0.0), (0.4, 0.2), (FRAC_PI_2, 1.0), (2.0, -0.5)];

#[test]
fn line() {
    let c = curve("#10=CARTESIAN_POINT('',(1.,2.,3.));#11=VECTOR('',#3,5.);#12=LINE('',#10,#11);", 12, MM);
    assert!(matches!(*c, Curve::Line { magnitude, .. } if magnitude == 5.0));
    at_curve(&c, 2.0, [11.0, 2.0, 3.0]);
    round_trip_curve(&c, &TS);
}

#[test]
fn circle_and_ellipse() {
    let c = curve("#10=CIRCLE('',#4,10.);", 10, MM);
    at_curve(&c, 0.0, [10.0, 0.0, 0.0]);
    at_curve(&c, FRAC_PI_2, [0.0, 10.0, 0.0]);
    round_trip_curve(&c, &TS);
    let e = curve("#10=ELLIPSE('',#4,10.,4.);", 10, MM);
    at_curve(&e, FRAC_PI_2, [0.0, 4.0, 0.0]);
    at_curve(&e, PI, [-10.0, 0.0, 0.0]);
    round_trip_curve(&e, &TS);
}

#[test]
fn hyperbola_and_parabola() {
    let h = curve("#10=HYPERBOLA('',#4,2.,3.);", 10, MM);
    at_curve(&h, 1.0, [2.0 * det::cosh(1f64), 3.0 * det::sinh(1f64), 0.0]);
    round_trip_curve(&h, &TS);
    let p = curve("#10=PARABOLA('',#4,0.5);", 10, MM);
    at_curve(&p, 2.0, [2.0, 2.0, 0.0]);
    round_trip_curve(&p, &TS);
}

#[test]
fn bspline_curve_with_knots() {
    // A quadratic Bézier from (0,0) through control (1,2) to (2,0): its middle is (1, 1).
    let c = curve(
        "#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(1.,2.,0.));#12=CARTESIAN_POINT('',(2.,0.,0.));\
         #13=B_SPLINE_CURVE_WITH_KNOTS('',2,(#10,#11,#12),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);",
        13,
        MM,
    );
    let Curve::BSpline(b) = &*c else { panic!("{c:?}") };
    assert_eq!((b.degree, b.multiplicities.clone(), b.knot_spec), (2, vec![3, 3], KnotSpec::PiecewiseBezierKnots));
    assert_eq!(b.domain(), Some((0.0, 1.0)));
    at_curve(&c, 0.5, [1.0, 1.0, 0.0]);
    round_trip_curve(&c, &[0.0, 0.25, 0.5, 1.0]);
}

#[test]
fn rational_bspline_curve_is_an_exact_quarter_circle() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let c = curve(
        &format!(
            "#10=CARTESIAN_POINT('',(1.,0.,0.));#11=CARTESIAN_POINT('',(1.,1.,0.));#12=CARTESIAN_POINT('',(0.,1.,0.));\
             #13=(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#10,#11,#12),.CIRCULAR_ARC.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)\
             CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE((1.,{},1.))REPRESENTATION_ITEM(''));",
            real(w)
        ),
        13,
        MM,
    );
    let Curve::BSpline(b) = &*c else { panic!("{c:?}") };
    assert_eq!(b.form, CurveForm::CircularArc);
    assert!(b.weights.is_some());
    for t in [0.1, 0.5, 0.9] {
        let p = c.point(t).unwrap_or_default();
        assert!((det::hypot(p[0], p[1]) - 1.0).abs() < 1e-12, "{p:?}");
    }
    round_trip_curve(&c, &[0.0, 0.3, 0.7, 1.0]);
}

#[test]
fn implied_knots_and_repeated_knots() {
    let pts = "#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(1.,1.,0.));#12=CARTESIAN_POINT('',(2.,0.,0.));#13=CARTESIAN_POINT('',(3.,1.,0.));";
    let q = curve(&format!("{pts}#14=QUASI_UNIFORM_CURVE('',2,(#10,#11,#12,#13),.UNSPECIFIED.,.F.,.F.);"), 14, MM);
    let Curve::BSpline(b) = &*q else { panic!("{q:?}") };
    assert_eq!((b.knots.clone(), b.multiplicities.clone()), (vec![0.0, 1.0, 2.0], vec![3, 1, 3]));
    at_curve(&q, 0.0, [0.0, 0.0, 0.0]);
    at_curve(&q, 2.0, [3.0, 1.0, 0.0]);
    let bez = curve(&format!("{pts}#14=BEZIER_CURVE('',3,(#10,#11,#12,#13),.UNSPECIFIED.,.F.,.F.);"), 14, MM);
    let Curve::BSpline(b) = &*bez else { panic!("{bez:?}") };
    assert_eq!((b.knots.clone(), b.multiplicities.clone()), (vec![0.0, 1.0], vec![4, 4]));
    // A knot written twice is one knot.
    let rep = curve(
        &format!("{pts}#14=B_SPLINE_CURVE_WITH_KNOTS('',2,(#10,#11,#12,#13),.UNSPECIFIED.,.F.,.F.,(3,1,1,2),(0.,1.,1.,2.),.UNSPECIFIED.);"),
        14,
        MM,
    );
    let Curve::BSpline(b) = &*rep else { panic!("{rep:?}") };
    assert_eq!((b.knots.clone(), b.multiplicities.clone()), (vec![0.0, 1.0, 2.0], vec![3, 2, 2]));
    assert_eq!(b.domain(), Some((0.0, 1.0)));
    round_trip_curve(&rep, &[0.0, 0.5, 1.0]);
}

#[test]
fn polyline_and_trimmed_curve() {
    let pl = curve(
        "#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(4.,0.,0.));#12=CARTESIAN_POINT('',(4.,2.,0.));#13=POLYLINE('',(#10,#11,#12));",
        13,
        MM,
    );
    at_curve(&pl, 0.5, [2.0, 0.0, 0.0]);
    at_curve(&pl, 1.5, [4.0, 1.0, 0.0]);
    round_trip_curve(&pl, &[0.0, 0.5, 1.0, 1.5, 2.0]);
    // A circle trimmed in degrees: the parameters become radians.
    let deg = Units { len: 1.0, ang: PI / 180.0 };
    let t = curve(
        "#10=CIRCLE('',#4,10.);#11=CARTESIAN_POINT('',(10.,0.,0.));#12=TRIMMED_CURVE('',#10,(#11,PARAMETER_VALUE(0.)),(PARAMETER_VALUE(90.)),.T.,.PARAMETER.);",
        12,
        deg,
    );
    let Curve::Trimmed { trim_1, trim_2, sense, .. } = &*t else { panic!("{t:?}") };
    assert_eq!(trim_1.first(), Some(&Trim::Point([10.0, 0.0, 0.0])));
    assert!(matches!(trim_2.first(), Some(Trim::Parameter(a)) if (a - FRAC_PI_2).abs() < 1e-15));
    assert!(*sense);
    round_trip_curve(&t, &TS);
}

#[test]
fn surface_curve_with_pcurves_shares_its_surface() {
    // A seam on a cylinder of radius 5: the line x = 5 with pcurves u = 0 on both sides.
    let c = curve(
        "#10=CYLINDRICAL_SURFACE('',#4,5.);#11=CARTESIAN_POINT('',(5.,0.,0.));#12=VECTOR('',#2,1.);#13=LINE('',#11,#12);\
         #20=CARTESIAN_POINT('',(0.,0.));#21=DIRECTION('',(0.,1.));#22=VECTOR('',#21,1.);#23=LINE('',#20,#22);\
         #24=(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''));\
         #25=DEFINITIONAL_REPRESENTATION('',(#23),#24);#26=PCURVE('',#10,#25);\
         #27=CARTESIAN_POINT('',(6.28318530717959,0.));#28=LINE('',#27,#22);#29=DEFINITIONAL_REPRESENTATION('',(#28),#24);#30=PCURVE('',#10,#29);\
         #31=SEAM_CURVE('',#13,(#26,#30),.PCURVE_S1.);",
        31,
        MM,
    );
    let Curve::SurfaceCurve { kind, associated, master, curve_3d } = &*c else { panic!("{c:?}") };
    assert_eq!((*kind, *master), (SurfaceCurveKind::Seam, PreferredRep::PcurveS1));
    at_curve(curve_3d, 3.0, [5.0, 0.0, 3.0]);
    let [Associated::Pcurve(a), Associated::Pcurve(b)] = associated.as_slice() else { panic!("{associated:?}") };
    assert!(Arc::ptr_eq(&a.surface, &b.surface), "one surface entity, read once");
    // Each pcurve, lifted onto the surface, is the 3D curve.
    for t in [0.0, 2.0] {
        for pc in [a, b] {
            let uv = pc.curve.point(t).unwrap_or_default();
            let p = pc.surface.point(uv[0], uv[1]).unwrap_or_default();
            assert!(close(p, curve_3d.point(t).unwrap_or_default()), "{p:?}");
        }
    }
    round_trip_curve(&c, &[0.0, 1.0, 4.0]);
}

#[test]
fn pcurves_scale_with_the_surface_parameters() {
    // Inches and degrees: a cylinder pcurve's u is an angle, v a length.
    let units = Units { len: 25.4, ang: PI / 180.0 };
    let c = curve(
        "#10=CYLINDRICAL_SURFACE('',#4,1.);#11=CARTESIAN_POINT('',(1.,0.,0.));#12=VECTOR('',#2,1.);#13=LINE('',#11,#12);\
         #20=CARTESIAN_POINT('',(90.,0.));#21=DIRECTION('',(0.,1.));#22=VECTOR('',#21,1.);#23=LINE('',#20,#22);\
         #24=(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''));\
         #25=DEFINITIONAL_REPRESENTATION('',(#23),#24);#26=PCURVE('',#10,#25);#27=SURFACE_CURVE('',#13,(#26),.CURVE_3D.);",
        27,
        units,
    );
    let Curve::SurfaceCurve { associated, .. } = &*c else { panic!("{c:?}") };
    let Some(Associated::Pcurve(pc)) = associated.first() else { panic!("{associated:?}") };
    let uv = pc.curve.point(2.0).unwrap_or_default();
    assert!((uv[0] - FRAC_PI_2).abs() < 1e-12 && (uv[1] - 2.0 * 25.4).abs() < 1e-9, "{uv:?}");
    at_surface(&pc.surface, uv[0], uv[1], [0.0, 25.4, 50.8]);
}

#[test]
fn analytic_surfaces() {
    let p = surface("#10=PLANE('',#4);", 10, MM);
    at_surface(&p, 2.0, 3.0, [2.0, 3.0, 0.0]);
    round_trip_surface(&p, &UVS);
    let c = surface("#10=CYLINDRICAL_SURFACE('',#4,5.);", 10, MM);
    at_surface(&c, FRAC_PI_2, 7.0, [0.0, 5.0, 7.0]);
    round_trip_surface(&c, &UVS);
    let k = surface("#10=CONICAL_SURFACE('',#4,5.,0.785398163397448);", 10, MM);
    at_surface(&k, 0.0, 2.0, [7.0, 0.0, 2.0]);
    round_trip_surface(&k, &UVS);
    let s = surface("#10=SPHERICAL_SURFACE('',#4,3.);", 10, MM);
    at_surface(&s, 0.0, FRAC_PI_2, [0.0, 0.0, 3.0]);
    at_surface(&s, PI, 0.0, [-3.0, 0.0, 0.0]);
    round_trip_surface(&s, &UVS);
    let t = surface("#10=TOROIDAL_SURFACE('',#4,10.,2.);", 10, MM);
    at_surface(&t, FRAC_PI_2, PI, [0.0, 8.0, 0.0]);
    round_trip_surface(&t, &UVS);
    let d = surface("#10=DEGENERATE_TOROIDAL_SURFACE('',#4,1.,2.,.T.);", 10, MM);
    assert!(matches!(*d, Surface::DegenerateTorus { select_outer: true, .. }));
    round_trip_surface(&d, &UVS);
}

#[test]
fn a_cone_of_zero_or_tiny_semi_angle_reads_as_written() {
    // ISO 10303-42 rules only a cone's radius (>= 0), not its semi-angle: a zero semi-angle is
    // the cylinder the same formula gives, and a rounding error from zero is a cone the
    // topology layer may read as its cylinder (#33823). Both are read as written.
    let z = surface("#10=CONICAL_SURFACE('',#4,5.,0.);", 10, MM);
    assert!(matches!(*z, Surface::Cone { radius, semi_angle, .. } if radius == 5.0 && semi_angle == 0.0));
    at_surface(&z, FRAC_PI_2, 7.0, [0.0, 5.0, 7.0]);
    let t = surface("#10=CONICAL_SURFACE('',#4,5.,3.49e-14);", 10, MM);
    assert!(matches!(*t, Surface::Cone { radius: 5.0, .. }));
    at_surface(&t, FRAC_PI_2, 7.0, [0.0, 5.0, 7.0]);
    // Still refused: a negative radius, and a semi-angle at or past 90° either way.
    for c in [
        "#10=CONICAL_SURFACE('',#4,-1.,0.5);",
        "#10=CONICAL_SURFACE('',#4,1.,2.);",
        "#10=CONICAL_SURFACE('',#4,1.,-2.);",
        "#10=CONICAL_SURFACE('',#4,1.,1.5707963267948966);",
    ] {
        let ex = file(&format!("{BASE}{c}"));
        assert!(Reader::new(&ex, MM).surface(10).is_err(), "{c}");
    }
}

#[test]
fn units_scale_lengths_and_angles() {
    let units = Units { len: 25.4, ang: PI / 180.0 };
    let k = surface("#10=CONICAL_SURFACE('',#4,1.,45.);", 10, units);
    let Surface::Cone { radius, semi_angle, .. } = *k else { panic!("{k:?}") };
    assert!((radius - 25.4).abs() < 1e-12 && (semi_angle - FRAC_PI_4).abs() < 1e-15);
    let c = curve("#10=CARTESIAN_POINT('',(1.,0.,0.));#11=VECTOR('',#3,2.);#12=LINE('',#10,#11);", 12, units);
    at_curve(&c, 1.0, [76.2, 0.0, 0.0]);
}

#[test]
fn placement_axes_are_made_orthonormal() {
    // A reference direction not perpendicular to the axis is projected; the axis is unit.
    let s = surface("#10=DIRECTION('',(0.,0.,2.));#11=DIRECTION('',(1.,0.,1.));#12=AXIS2_PLACEMENT_3D('',#1,#10,#11);#13=PLANE('',#12);", 13, MM);
    let Surface::Plane { position } = *s else { panic!("{s:?}") };
    assert_eq!((position.axis, position.ref_direction), ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
}

#[test]
fn bspline_surfaces() {
    // A bilinear patch over the unit square, then the same as a rational complex entity.
    let pts = "#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(0.,1.,0.));#12=CARTESIAN_POINT('',(1.,0.,0.));#13=CARTESIAN_POINT('',(1.,1.,1.));";
    let s = surface(
        &format!(
            "{pts}#14=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#10,#11),(#12,#13)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);"
        ),
        14,
        MM,
    );
    at_surface(&s, 0.5, 0.5, [0.5, 0.5, 0.25]);
    at_surface(&s, 1.0, 0.0, [1.0, 0.0, 0.0]);
    round_trip_surface(&s, &[(0.0, 0.0), (0.3, 0.7), (1.0, 1.0)]);
    let r = surface(
        &format!(
            "{pts}#14=(BOUNDED_SURFACE()B_SPLINE_SURFACE(1,1,((#10,#11),(#12,#13)),.UNSPECIFIED.,.F.,.F.,.F.)\
             B_SPLINE_SURFACE_WITH_KNOTS((2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()\
             RATIONAL_B_SPLINE_SURFACE(((1.,1.),(1.,1.)))REPRESENTATION_ITEM('')SURFACE());"
        ),
        14,
        MM,
    );
    let Surface::BSpline(b) = &*r else { panic!("{r:?}") };
    assert!(b.weights.is_some());
    at_surface(&r, 0.5, 0.5, [0.5, 0.5, 0.25]);
    round_trip_surface(&r, &[(0.0, 0.0), (0.3, 0.7), (1.0, 1.0)]);
}

#[test]
fn swept_surfaces() {
    // A circle of radius 2 about the Z axis, centred at x = 10: revolved, a torus.
    let rev = surface(
        "#10=CARTESIAN_POINT('',(10.,0.,0.));#11=AXIS2_PLACEMENT_3D('',#10,#5,#3);#12=CIRCLE('',#11,2.);\
         #13=AXIS1_PLACEMENT('',#1,#2);#14=SURFACE_OF_REVOLUTION('',#12,#13);",
        14,
        MM,
    );
    at_surface(&rev, 0.0, 0.0, [12.0, 0.0, 0.0]);
    at_surface(&rev, FRAC_PI_2, 0.0, [0.0, 12.0, 0.0]);
    round_trip_surface(&rev, &UVS);
    let ext = surface("#10=CIRCLE('',#4,3.);#11=VECTOR('',#2,4.);#12=SURFACE_OF_LINEAR_EXTRUSION('',#10,#11);", 12, MM);
    at_surface(&ext, FRAC_PI_2, 0.5, [0.0, 3.0, 2.0]);
    round_trip_surface(&ext, &UVS);
}

#[test]
fn offset_and_trimmed_surfaces() {
    let o = surface("#10=CYLINDRICAL_SURFACE('',#4,5.);#11=OFFSET_SURFACE('',#10,1.5,.F.);", 11, MM);
    at_surface(&o, 0.0, 1.0, [6.5, 0.0, 1.0]);
    round_trip_surface(&o, &UVS);
    let deg = Units { len: 1.0, ang: PI / 180.0 };
    let t = surface("#10=CYLINDRICAL_SURFACE('',#4,5.);#11=RECTANGULAR_TRIMMED_SURFACE('',#10,0.,90.,0.,10.,.T.,.T.);", 11, deg);
    let Surface::RectangularTrimmed { u2, v2, .. } = *t else { panic!("{t:?}") };
    assert!((u2 - FRAC_PI_2).abs() < 1e-15 && v2 == 10.0, "{u2} {v2}");
    round_trip_surface(&t, &UVS);
}

#[test]
fn offset_curve_reads_and_round_trips() {
    let c = curve("#10=CIRCLE('',#4,10.);#11=OFFSET_CURVE_3D('',#10,1.,.F.,#2);", 11, MM);
    assert!(matches!(*c, Curve::OffsetCurve3d { distance, self_intersect: Logical::False, .. } if distance == 1.0));
    round_trip_curve(&c, &[]);
}

/// The `closed_curve` and `self_intersect` a record spline is written with (the last two logicals
/// of its B_SPLINE_CURVE_WITH_KNOTS).
fn written_flags(c: &solidcore_record::brep::Curve) -> String {
    written_flags_at(c, 0.0)
}

/// [`written_flags`] with the model tolerance `tolerance`.
fn written_flags_at(c: &solidcore_record::brep::Curve, tolerance: f64) -> String {
    let mut w = Writer::new();
    let curve = crate::write::topology::curve(c, tolerance).unwrap_or_else(|e| panic!("{e}"));
    GeomWriter::new(&mut w).curve(&curve);
    let text = w.data();
    // The two logicals after the form (`.UNSPECIFIED.` for every curve written here).
    let after = text.split(".UNSPECIFIED.,").nth(1).unwrap_or_else(|| panic!("{text}"));
    after.get(..7).unwrap_or_else(|| panic!("{text}")).to_string()
}

#[test]
fn exported_spline_curves_say_when_they_are_closed() {
    use solidcore_record::brep::Curve as B;
    // A straight pcurve (a degree-1 spline of two points) is open and does not cross itself.
    assert_eq!(written_flags(&B::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0, 0.0], [3.0, 4.0, 0.0]] }), ".F.,.F.");
    // A full circle (rational, quadratic): its first and last control points are one point.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let homogeneous = vec![
        [1.0, 0.0, 0.0, 1.0],
        [s, s, 0.0, s],
        [0.0, 1.0, 0.0, 1.0],
        [-s, s, 0.0, s],
        [-1.0, 0.0, 0.0, 1.0],
        [-s, -s, 0.0, s],
        [0.0, -1.0, 0.0, 1.0],
        [s, -s, 0.0, s],
        [1.0, 0.0, 0.0, 1.0],
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    assert_eq!(written_flags(&B::RationalSpline { knots, homogeneous }), ".T.,.U.");
    // An open curve of three points: its ends are apart; whether it crosses itself is not known.
    let open = B::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]] };
    assert_eq!(written_flags(&open), ".F.,.U.");
}

/// The full unit circle about z as a quadratic rational B-spline: its knots and its nine
/// homogeneous control points `[x w, y w, z w, w]` (the corners `(±1, ±1)` weigh `1/√2`).
fn unit_circle() -> (Vec<f64>, Vec<[f64; 4]>) {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let homogeneous = vec![
        [1.0, 0.0, 0.0, 1.0],
        [s, s, 0.0, s],
        [0.0, 1.0, 0.0, 1.0],
        [-s, s, 0.0, s],
        [-1.0, 0.0, 0.0, 1.0],
        [-s, -s, 0.0, s],
        [0.0, -1.0, 0.0, 1.0],
        [s, -s, 0.0, s],
        [1.0, 0.0, 0.0, 1.0],
    ];
    (vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0], homogeneous)
}

/// The profile control points `(ρ_j, z_j)` with weights `w_j`, turned about z by [`unit_circle`]:
/// the surface of revolution's net, `H_ij = (ρ_j x_i, ρ_j y_i, z_j, 1) · w_i w_j` (the circle's
/// points `(x_i, y_i)` and weights `w_i`), the angle along u.
fn turned(profile: &[([f64; 2], f64)]) -> Vec<Vec<[f64; 4]>> {
    let (_, circle) = unit_circle();
    circle
        .iter()
        .map(|c| {
            let (x, y, w) = (c[0] / c[3], c[1] / c[3], c[3]);
            profile.iter().map(|([rho, z], v)| [rho * x * w * v, rho * y * w * v, z * w * v, w * v]).collect()
        })
        .collect()
}

/// `[u, v]` transposed: `points[i][j]` as `points[j][i]`.
fn transposed<T: Copy>(rows: &[Vec<T>]) -> Vec<Vec<T>> {
    let n = rows.first().map_or(0, Vec::len);
    (0..n).map(|j| rows.iter().map(|r| r[j]).collect()).collect()
}

/// The `u_closed`, `v_closed` and `self_intersect` a record surface is written with at the model
/// tolerance `tolerance` (the three logicals after its `.UNSPECIFIED.` form).
fn surface_flags(s: &solidcore_record::brep::Surface, tolerance: f64) -> String {
    let mut w = Writer::new();
    let (surface, _) = crate::write::topology::surface(s, tolerance).unwrap_or_else(|e| panic!("{e}"));
    GeomWriter::new(&mut w).surface(&surface);
    let text = w.data();
    let after = text.split(".UNSPECIFIED.,").nth(1).unwrap_or_else(|| panic!("{text}"));
    after.get(..11).unwrap_or_else(|| panic!("{text}")).to_string()
}

/// ISO 10303-42: a surface is closed in u when `S(u_lo, v) = S(u_hi, v)` for every v (likewise in
/// v). Every case's verdict follows from its net (#34070):
#[test]
fn exported_spline_surfaces_say_where_they_are_closed() {
    use solidcore_record::brep::Surface as S;
    let (circle_knots, _) = unit_circle();
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let quadratic = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    fn rational(u_knots: &[f64], v_knots: &[f64], homogeneous: Vec<Vec<[f64; 4]>>) -> solidcore_record::brep::Surface {
        solidcore_record::brep::Surface::RationalSpline { u_knots: u_knots.to_vec(), v_knots: v_knots.to_vec(), homogeneous }
    }

    // A cylinder band of radius 3 and height 5 (#34070's revolve): the circle's first and last
    // rows are one row, so u closes; along v the rims z = 0 and z = 5 are 5 apart.
    let band = turned(&[([3.0, 0.0], 1.0), ([3.0, 5.0], 1.0)]);
    assert_eq!(surface_flags(&rational(&circle_knots, &line, band.clone()), 0.0), ".T.,.F.,.U.");
    // The same net with u and v swapped closes in v only.
    assert_eq!(surface_flags(&rational(&line, &circle_knots, transposed(&band)), 0.0), ".F.,.T.,.U.");

    // A torus (major radius 4, tube radius 1): the tube's circle turned about z closes both ways.
    let (_, tube) = unit_circle();
    let profile: Vec<([f64; 2], f64)> = tube.iter().map(|h| ([4.0 + h[0] / h[3], h[1] / h[3]], h[3])).collect();
    assert_eq!(surface_flags(&rational(&circle_knots, &circle_knots, turned(&profile)), 0.0), ".T.,.T.,.U.");

    // A pole: the profile runs from the axis point (0, 0, 5) to the rim of radius 3 at z = 0. The
    // boundary at v = 0 is the pole, at v = 1 the rim: closed around (u), open along (v).
    let cone = turned(&[([0.0, 5.0], 1.0), ([3.0, 0.0], 1.0)]);
    assert_eq!(surface_flags(&rational(&circle_knots, &line, cone), 0.0), ".T.,.F.,.U.");
    // A profile from the origin out to (1, 1) and back to the origin: both v boundaries are the
    // one point, so it closes in v as well as around.
    let lens = turned(&[([0.0, 0.0], 1.0), ([1.0, 1.0], 1.0), ([0.0, 0.0], 1.0)]);
    assert_eq!(surface_flags(&rational(&circle_knots, &quadratic, lens), 0.0), ".T.,.T.,.U.");

    // An open bilinear patch: its opposite boundaries are 1 apart in each direction.
    let patch = S::Spline {
        u_knots: line.clone(),
        v_knots: line.clone(),
        points: vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 1.0]]],
    };
    assert_eq!(surface_flags(&patch, 0.0), ".F.,.F.,.U.");

    // Proportional weights: the last row is the first with every weight doubled, the same points
    // `Σ N_j 2 w_j P_j / Σ N_j 2 w_j`, so u closes: the bound `max |p − q| + (ρ − 1) R` is 0 but
    // for the rounding of the weights' ratios (about 1e-15 here), within a tolerance of 1e-9.
    let doubled = vec![
        vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
        vec![[0.0, 1.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]],
        vec![[0.0, 0.0, 0.0, 2.0], [2.0, 0.0, 0.0, 2.0]],
    ];
    assert_eq!(surface_flags(&rational(&[0.0, 0.0, 0.5, 1.0, 1.0], &line, doubled), 1e-9), ".T.,.F.,.U.");

    // The weight term of the bound: the last row's first weight 2 (1 + δ), δ = 1e-3, so the ratios
    // are 1 / (2 (1 + δ)) and 1/2, ρ = 1 + δ, R = |(1, 0, 0) − (0, 0, 0)| = 1 and the bound is δ.
    // The boundary curves are x = v and x = 2v / (2 (1 + δ)(1 − v) + 2v); at the sample v = 1/2
    // they are 1/2 and 1 / (2 + δ), 2.4988e-4 apart (and equal at v = 0 and 1). So u is `.T.` at a
    // tolerance of 1.1e-3 (above the bound), `.U.` at 5e-4 (the bound is above it, no sample is),
    // and `.F.` at 2e-4 (the sample at v = 1/2 is above it).
    let delta = 1e-3;
    let skewed = |tolerance| {
        let net = vec![
            vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
            vec![[0.0, 1.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]],
            vec![[0.0, 0.0, 0.0, 2.0 * (1.0 + delta)], [2.0, 0.0, 0.0, 2.0]],
        ];
        surface_flags(&rational(&[0.0, 0.0, 0.5, 1.0, 1.0], &line, net), tolerance)
    };
    assert_eq!(skewed(1.1e-3), ".T.,.F.,.U.");
    assert_eq!(skewed(5e-4), ".U.,.F.,.U.");
    assert_eq!(skewed(2e-4), ".F.,.F.,.U.");

    // Periodic (unclamped, uniform) cubic knots 0..=10 over seven rows, the domain [3, 7]: wrapped
    // (rows 4, 5, 6 repeat rows 0, 1, 2) the ends are both `(Q0 + 4 Q1 + Q2) / 6`; with rows 4, 5,
    // 6 at (2, 0), (0, 2), (−2, 0) instead, `S(7) = (0, 4/3)` is not `S(3) = (0, 2/3)`. Neither is
    // decided: u is not clamped exactly, so its end rows are not its boundary curves, and the
    // kernel's bound certifies nothing in either direction. v (clamped, its rims z = 0 and z = 1)
    // is shown open by its samples, taken across the periodic u.
    let periodic: Vec<f64> = (0..=10).map(f64::from).collect();
    fn loop_of(q: &[[f64; 2]]) -> Vec<Vec<[f64; 3]>> {
        q.iter().map(|[x, y]| vec![[*x, *y, 0.0], [*x, *y, 1.0]]).collect()
    }
    let wrapped = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
    let unwrapped = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [2.0, 0.0], [0.0, 2.0], [-2.0, 0.0]];
    let spline = |points: Vec<Vec<[f64; 3]>>| S::Spline { u_knots: periodic.clone(), v_knots: line.clone(), points };
    assert_eq!(surface_flags(&spline(loop_of(&wrapped)), 0.0), ".U.,.F.,.U.");
    assert_eq!(surface_flags(&spline(loop_of(&unwrapped)), 0.0), ".U.,.F.,.U.");

    // Large coordinates: rows 1e-4 apart at x = 1e9. The samples' rounding there is about 1e-5
    // (γ_17 of 1e9, twice over, × √3), so the gap of 1e-4 still shows u open at a tolerance of
    // 1e-7, and the certified bound (1e-4 and its rounding) closes it at 1e-3.
    let far = |x: f64| S::Spline {
        u_knots: line.clone(),
        v_knots: line.clone(),
        points: vec![vec![[x, 0.0, 0.0], [x, 0.0, 1.0]], vec![[x, 1e-4, 0.0], [x, 1e-4, 1.0]]],
    };
    assert_eq!(surface_flags(&far(1e9), 1e-7), ".F.,.F.,.U.");
    assert_eq!(surface_flags(&far(1e9), 1e-3), ".T.,.F.,.U.");
    assert_eq!(surface_flags(&far(0.0), 1e-7), ".F.,.F.,.U.");

    // The model's tolerance: the last row 1e-7 off the first (in x). The boundary curves are 1e-7
    // apart everywhere: closed at a tolerance of 1e-6, open at none (the float floor, 1e-12).
    let near = S::Spline {
        u_knots: quadratic.clone(),
        v_knots: line.clone(),
        points: vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]], vec![[1.0, 1.0, 0.0], [1.0, 1.0, 1.0]], vec![[1e-7, 0.0, 0.0], [1e-7, 0.0, 1.0]]],
    };
    assert_eq!(surface_flags(&near, 1e-6), ".T.,.F.,.U.");
    assert_eq!(surface_flags(&near, 0.0), ".F.,.F.,.U.");

    // Unknown when the net cannot tell: both u rows trace the segment (0, 0, 0)–(4, 0, 0) as x = 4v,
    // one as (0, 2, 4) with weights (1, 1, 1), the other as (0, 1, 4) with weights (1, 2, 3)
    // (`x = (4v (1 − v) + 12 v²) / (1 + 2v) = 4v`): the rows differ, no sampled point does.
    let same_line = vec![
        vec![[0.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0], [4.0, 0.0, 0.0, 1.0]],
        vec![[0.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 2.0], [12.0, 0.0, 0.0, 3.0]],
    ];
    assert_eq!(surface_flags(&rational(&line, &quadratic, same_line), 0.0), ".U.,.F.,.U.");
}

/// A curve's `closed_curve`: its ends, the first and last control points where its knots are
/// clamped exactly, against the model tolerance; unclamped (periodic) knots are not decided.
#[test]
fn exported_spline_curves_close_at_the_model_tolerance() {
    use solidcore_record::brep::Curve as B;
    // Uniform cubic knots 0..=10 over seven points, the domain [3, 7] (see the surface test): its
    // ends are not its first and last control points, so neither curve is decided.
    let knots: Vec<f64> = (0..=10).map(f64::from).collect();
    let wrapped = vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]];
    assert_eq!(written_flags(&B::Spline { knots: knots.clone(), points: wrapped }), ".U.,.U.");
    let unwrapped = vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [-2.0, 0.0, 0.0]];
    assert_eq!(written_flags(&B::Spline { knots, points: unwrapped }), ".U.,.U.");
    // Ends 1e-7 apart: closed at a model tolerance of 1e-6, not at none.
    let near = B::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1e-7, 0.0, 0.0]] };
    assert_eq!(written_flags_at(&near, 1e-6), ".T.,.U.");
    assert_eq!(written_flags_at(&near, 0.0), ".F.,.U.");
}

/// The `closed_curve` and `self_intersect` a record pcurve is written with, its (u, v) unchanged.
fn pcurve_flags(c: &solidcore_record::brep::Curve2) -> String {
    let mut w = Writer::new();
    let curve = crate::write::topology::pcurve(c, crate::write::topology::Map::IDENTITY).unwrap_or_else(|e| panic!("{e}"));
    GeomWriter::new(&mut w).curve(&curve);
    let text = w.data();
    let after = text.split(".UNSPECIFIED.,").nth(1).unwrap_or_else(|| panic!("{text}"));
    after.get(..7).unwrap_or_else(|| panic!("{text}")).to_string()
}

/// The arc of `turn` radians on the circle of `radius` about `centre` as a quadratic rational
/// pcurve: `spans` equal arcs, each `cos(half its angle)` in its middle weight, its middle point at
/// `radius / cos(half its angle)`. Every point is computed from its angle, so a full turn's last
/// point misses its first by the rounding of `sin 2π`.
fn arc_pcurve(centre: [f64; 2], radius: f64, turn: f64) -> solidcore_record::brep::Curve2 {
    let spans = 4;
    let half = turn / f64::from(2 * spans);
    let homogeneous = (0..=2 * spans)
        .map(|i| {
            let (a, w) = (half * f64::from(i), if i % 2 == 1 { det::cos(half) } else { 1.0 });
            let r = radius / w;
            [(centre[0] + r * det::cos(a)) * w, (centre[1] + r * det::sin(a)) * w, w]
        })
        .collect();
    let mut knots = vec![0.0; 3];
    for i in 1..spans {
        knots.extend([f64::from(i) / f64::from(spans); 2]);
    }
    knots.extend([1.0; 3]);
    solidcore_record::brep::Curve2::RationalSpline { knots, homogeneous }
}

/// #36250: a full circle's pcurve is closed although its ends differ by the rounding of the points
/// themselves, at any size and place; an arc short of a full turn by far more than that is open.
#[test]
fn a_full_circle_s_pcurve_is_written_closed_and_an_arc_open() {
    use solidcore_record::brep::Curve2;
    // The rim of `tests/step-conformance/cylinder.step`: from (10, 0) to (10, -2.449e-15).
    let Curve2::RationalSpline { homogeneous, .. } = arc_pcurve([0.0; 2], 10.0, 2.0 * PI) else { panic!("rational") };
    let (first, last) = (homogeneous[0], homogeneous[8]);
    assert!(first != last && (first[1] - last[1]).abs() < 1e-14, "{first:?} {last:?}");
    for (centre, radius) in [([0.0, 0.0], 10.0), ([0.0, 0.0], 1e-3), ([0.0, 0.0], 1e4), ([1e3, -2e3], 1e-2), ([1e3, -2e3], 50.0)] {
        assert_eq!(pcurve_flags(&arc_pcurve(centre, radius, 2.0 * PI)), ".T.,.U.", "full circle {centre:?} {radius}");
        // Short by 1e-5 rad: the ends are 1e-5 of the radius apart.
        assert_eq!(pcurve_flags(&arc_pcurve(centre, radius, 2.0 * PI - 1e-5)), ".F.,.U.", "open arc {centre:?} {radius}");
    }
}

/// A pcurve that goes somewhere is open however short it is beside its distance from the origin:
/// its ends are its own range apart. The seam-to-seam line of a full turn is open too.
#[test]
fn a_short_pcurve_far_from_the_origin_is_written_open() {
    use solidcore_record::brep::Curve2;
    let line = |a: [f64; 2], b: [f64; 2]| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] };
    // 1e-10 long at 1000: within 1e-12 of its coordinates, but all of its own range.
    assert_eq!(pcurve_flags(&line([1000.0, 0.0], [1000.0 + 1e-10, 0.0])), ".F.,.F.");
    assert_eq!(pcurve_flags(&line([0.0, 0.0], [1e-13, 0.0])), ".F.,.F.");
    assert_eq!(pcurve_flags(&line([0.0, 5.0], [2.0 * PI, 5.0])), ".F.,.F.");
}

#[test]
fn topology_curve_normalizes_minor_major_ellipse() {
    use solidcore_record::brep::{Curve as BCurve, Frame, Surface as BSurface};
    let frame = Frame { origin: [1.0, 2.0, 3.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
    let record = BCurve::Ellipse { frame, radii: [5.0, 8.0] };
    let step_curve = crate::write::topology::curve(&record, 0.0).unwrap_or_else(|e| panic!("{e}"));
    let Curve::Ellipse { position, semi_axis_1, semi_axis_2 } = step_curve else { panic!("{step_curve:?}") };
    assert_eq!((semi_axis_1, semi_axis_2), (8.0, 5.0));
    assert!(close(position.origin, [1.0, 2.0, 3.0]));
    assert!(close(position.axis, [1.0, 0.0, 0.0]));
    assert!(close(position.ref_direction, [0.0, 0.0, 1.0]));
    for t in [0.0, 0.4, FRAC_PI_2, 2.1, PI] {
        let want = [1.0, 2.0 + 5.0 * det::cos(t), 3.0 + 8.0 * det::sin(t)];
        let got = step_curve.point(t - FRAC_PI_2).unwrap_or_else(|| panic!("no point at {t}"));
        assert!(close(got, want), "t={t}: got {got:?}, want {want:?}");
    }
    // PlacedRevolution with a minor-first ellipse shifts v in its parameter map so pcurves stay exact.
    let pf = Frame { origin: [10.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
    let profile = BCurve::Ellipse { frame: pf, radii: [2.0, 4.0] };
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let rev = BSurface::PlacedRevolution { profile: Box::new(profile), origin: [0.0; 3], axis: [0.0, 0.0, 1.0], matrix: identity, forward: true };
    let (step_surf, map) = crate::write::topology::surface(&rev, 0.0).unwrap_or_else(|e| panic!("{e}"));
    let Surface::Revolution { profile: rev_profile, .. } = &step_surf else { panic!("{step_surf:?}") };
    assert!(matches!(**rev_profile, Curve::Ellipse { semi_axis_1, semi_axis_2, .. } if semi_axis_1 == 4.0 && semi_axis_2 == 2.0));
    for (t, ang) in [(0.0_f64, 0.3_f64), (FRAC_PI_4, 1.1), (FRAC_PI_2, 2.0)] {
        let r = 10.0 + 2.0 * det::cos(t);
        let want = [r * det::cos(ang), r * det::sin(ang), 4.0 * det::sin(t)];
        let [u, v] = map.apply([t, ang]);
        let got = step_surf.point(u, v).unwrap_or_else(|| panic!("no point at ({u}, {v})"));
        assert!(close(got, want), "t={t}, ang={ang}: got {got:?}, want {want:?}");
    }
}

/// A CURVE_REPLICA's operator: x' = +Y, z' = +Z (so y' = z' x x' = -X), origin (5, 0, 0), scale 2.
const TURNED: &str = "#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',#5,$,#20,2.,#2);";

#[test]
fn curve_replica_is_its_parent_moved_and_scaled() {
    let c = curve(&format!("{TURNED}#10=CIRCLE('',#4,10.);#11=CURVE_REPLICA('',#10,#21);"), 11, MM);
    // The parent's point at t is origin + 2 (cos t · 10 · x' + sin t · 10 · y').
    at_curve(&c, 0.0, [5.0, 20.0, 0.0]);
    at_curve(&c, FRAC_PI_2, [-15.0, 0.0, 0.0]);
    at_curve(&c, PI, [5.0, -20.0, 0.0]);
    // A line keeps its parameter: its point at t is the parent's, moved.
    let l = curve(&format!("{TURNED}#10=LINE('',#1,#12);#12=VECTOR('',#3,3.);#11=CURVE_REPLICA('',#10,#21);"), 11, MM);
    at_curve(&l, 1.0, [5.0, 6.0, 0.0]);
}

/// Some writers leave the operator's description out, writing `('',axis1,axis2,local_origin,
/// scale,axis3)` (#2340): TURNED written that way is the same replica, and an operator with no
/// axes, or with the global ones, moves the parent by its origin, whichever way it is written.
#[test]
fn curve_replica_reads_an_operator_written_without_its_description() {
    let short = "#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',#5,$,#20,2.,#2);";
    let c = curve(&format!("{short}#10=CIRCLE('',#4,10.);#11=CURVE_REPLICA('',#10,#21);"), 11, MM);
    at_curve(&c, 0.0, [5.0, 20.0, 0.0]);
    at_curve(&c, FRAC_PI_2, [-15.0, 0.0, 0.0]);
    for op in ["('','',$,$,#20,$,$)", "('',$,$,#20,$,$)", "('','',#3,#5,#20,1.,#2)", "('',#3,#5,#20,1.,#2)"] {
        let l = curve(
            &format!(
                "#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D{op};#10=LINE('',#1,#12);#12=VECTOR('',#3,3.);#11=CURVE_REPLICA('',#10,#21);"
            ),
            11,
            MM,
        );
        at_curve(&l, 1.0, [8.0, 0.0, 0.0]);
    }
}

#[test]
fn curve_replica_scales_its_placement_with_the_file_units() {
    let inches = Units { len: 25.4, ang: 1.0 };
    let c = curve(
        "#20=CARTESIAN_POINT('',(1.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',$,$,#20,$,$);#10=LINE('',#1,#12);#12=VECTOR('',#3,1.);#11=CURVE_REPLICA('',#10,#21);",
        11,
        inches,
    );
    at_curve(&c, 1.0, [50.8, 0.0, 0.0]);
}

#[test]
fn curve_replica_round_trips() {
    let c = curve(&format!("{TURNED}#10=CIRCLE('',#4,10.);#11=CURVE_REPLICA('',#10,#21);"), 11, MM);
    round_trip_curve(&c, &[0.0, 1.0, FRAC_PI_2, PI]);
}

/// A SURFACE_REPLICA (#2340) is its parent moved, as the same kind of surface with the parent's
/// parameters, whether the operator is written with both its names and its description, with
/// its description or without it. The operator turns x' = +Y, z' = +Z (so y' = -X) about the
/// origin (5, 0, 0).
#[test]
fn surface_replica_is_its_parent_moved() {
    for op in ["('','','',#5,$,#20,1.,#2)", "('','',#5,$,#20,1.,#2)", "('',#5,$,#20,1.,#2)"] {
        let moved = format!("#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D{op};");
        let p = surface(&format!("{moved}#10=PLANE('',#4);#11=SURFACE_REPLICA('',#10,#21);"), 11, MM);
        assert!(matches!(*p, Surface::Plane { .. }), "{p:?}");
        at_surface(&p, 1.0, 2.0, [3.0, 1.0, 0.0]);
        let c = surface(&format!("{moved}#10=CYLINDRICAL_SURFACE('',#4,10.);#11=SURFACE_REPLICA('',#10,#21);"), 11, MM);
        assert!(matches!(*c, Surface::Cylinder { radius: 10.0, .. }), "{c:?}");
        at_surface(&c, 0.0, 3.0, [5.0, 10.0, 3.0]);
        at_surface(&c, FRAC_PI_2, 3.0, [-5.0, 0.0, 3.0]);
    }
    // A sphere's parameters are angles, so it carries a scale: its radius grows with it.
    let s = surface(
        "#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',$,$,#20,2.,$);#10=SPHERICAL_SURFACE('',#4,10.);#11=SURFACE_REPLICA('',#10,#21);",
        11,
        MM,
    );
    at_surface(&s, 0.0, 0.0, [25.0, 0.0, 0.0]);
}

/// A SURFACE_REPLICA of a swept surface is the sweep of its profile moved as a CURVE_REPLICA
/// moves it, about the moved axis or along the turned direction, with the parent's parameters:
/// the torus and the extruded circle of `swept_surfaces`, turned x' = +Y about (5, 0, 0), then
/// also scaled by 2.
#[test]
fn surface_replica_of_a_swept_surface_moves_its_profile() {
    let rev = "#10=CARTESIAN_POINT('',(10.,0.,0.));#11=AXIS2_PLACEMENT_3D('',#10,#5,#3);#12=CIRCLE('',#11,2.);\
               #13=AXIS1_PLACEMENT('',#1,#2);#14=SURFACE_OF_REVOLUTION('',#12,#13);";
    let ext = "#15=CIRCLE('',#4,3.);#16=VECTOR('',#2,4.);#17=SURFACE_OF_LINEAR_EXTRUSION('',#15,#16);";
    let turned = "#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','','',#5,$,#20,1.,#2);";
    let r = surface(&format!("{turned}{rev}#30=SURFACE_REPLICA('',#14,#21);"), 30, MM);
    assert!(matches!(*r, Surface::Revolution { .. }), "{r:?}");
    at_surface(&r, 0.0, 0.0, [5.0, 12.0, 0.0]);
    at_surface(&r, FRAC_PI_2, 0.0, [-7.0, 0.0, 0.0]);
    let e = surface(&format!("{turned}{ext}#30=SURFACE_REPLICA('',#17,#21);"), 30, MM);
    assert!(matches!(*e, Surface::Extrusion { .. }), "{e:?}");
    at_surface(&e, FRAC_PI_2, 0.5, [2.0, 0.0, 2.0]);
    let r = surface(&format!("{TURNED}{rev}#30=SURFACE_REPLICA('',#14,#21);"), 30, MM);
    at_surface(&r, 0.0, 0.0, [5.0, 24.0, 0.0]);
    at_surface(&r, FRAC_PI_2, 0.0, [-19.0, 0.0, 0.0]);
    let e = surface(&format!("{TURNED}{ext}#30=SURFACE_REPLICA('',#17,#21);"), 30, MM);
    at_surface(&e, FRAC_PI_2, 0.5, [-1.0, 0.0, 4.0]);
}

/// An operator that leaves `axis1` out takes +X for it (+Y when `axis3` is along X), as
/// ISO 10303-42 `first_proj_axis` does, so `axis3` = -Z and `axis2` = -Y with no `axis1` turn
/// the parent half a turn about X (x' = +X, y' = -Y, z' = -Z) instead of failing, and `axis3` = +Z
/// with no `axis2` still keeps it. `axis3` = -Z with no `axis2` takes +Y for it
/// (`second_proj_axis`), a mirror, which a replica refuses.
#[test]
fn surface_replica_without_axis1_takes_the_standard_x_whichever_way_z_points() {
    let moved = |y: &str, z: &str| {
        format!(
            "#7=DIRECTION('',(0.,0.,-1.));#8=DIRECTION('',(0.,-1.,0.));#20=CARTESIAN_POINT('',(5.,0.,0.));#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',$,{y},#20,1.,{z});"
        )
    };
    for (y, z, sign) in [("$", "#2", 1.0), ("#8", "#7", -1.0)] {
        let p = surface(&format!("{}#10=PLANE('',#4);#11=SURFACE_REPLICA('',#10,#21);", moved(y, z)), 11, MM);
        at_surface(&p, 1.0, 2.0, [6.0, 2.0 * sign, 0.0]);
        let c = surface(&format!("{}#10=CYLINDRICAL_SURFACE('',#4,10.);#11=SURFACE_REPLICA('',#10,#21);", moved(y, z)), 11, MM);
        at_surface(&c, 0.0, 3.0, [15.0, 0.0, 3.0 * sign]);
        at_surface(&c, FRAC_PI_2, 3.0, [5.0, 10.0 * sign, 3.0 * sign]);
    }
    let ex = file(&format!("{BASE}{}#10=PLANE('',#4);#11=SURFACE_REPLICA('',#10,#21);", moved("$", "#7")));
    let e = Reader::new(&ex, MM).surface(11).map(|_| ()).unwrap_err();
    assert_eq!(e, "not supported yet: a SURFACE_REPLICA that mirrors");
}

/// ISO 10303-42 `second_proj_axis`: an operator's Y is `axis2`, or +Y when `axis2` is left out,
/// made orthogonal to Z and then to X. It need not be Z x X: `axis1` = -X with no `axis2` keeps
/// +Y (a mirror). An explicit `axis2` keeps the Y it has always had, skew or not. Where nothing
/// is left of it (+Y along `axis1`, or `axis2` in the plane of `axis1` and `axis3`) the standard
/// derives no Y, and Y stays `Z` x `X` as before (`axis1` = +Y alone is a quarter turn).
#[test]
fn operator_y_is_axis2_or_the_global_y_made_orthogonal_to_z_and_x() {
    use crate::read::operator_axes;
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let neg = |v: P3| v.map(|c: f64| -c);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let frames = [
        ((Some(neg(x)), None, Some(z)), [neg(x), y, z]),
        ((None, None, Some(neg(z))), [x, y, neg(z)]),
        ((Some(x), None, Some(z)), [x, y, z]),
        ((Some(y), Some(neg(x)), Some(z)), [y, neg(x), z]),
        ((Some(x), Some(neg(y)), Some(z)), [x, neg(y), z]),
        ((Some([1.0, 0.0, 1.0]), Some([1.0, 1.0, 0.0]), Some(z)), [x, y, z]),
        ((Some([1.0, 1.0, 0.0]), Some([0.0, 1.0, 5.0]), Some(z)), [[s, s, 0.0], [-s, s, 0.0], z]),
        ((Some(y), None, Some(z)), [y, neg(x), z]),
        ((Some(x), Some(x), Some(z)), [x, y, z]),
        ((Some(x), Some([1.0, 0.0, 1.0]), Some(z)), [x, y, z]),
    ];
    for ((a1, a2, a3), want) in frames {
        let got = operator_axes(a1, a2, a3, "op").unwrap_or_else(|e| panic!("{a1:?} {a2:?} {a3:?}: {e}"));
        assert!(got.iter().zip(want).all(|(g, w)| close(*g, w)), "{a1:?} {a2:?} {a3:?}: got {got:?}, want {want:?}");
    }
}

/// A scale stretches a plane's or a cylinder's length parameters, so the pcurves on it would no
/// longer fit, and a mirror turns a surface over: both are refused, never read as a wrong surface.
#[test]
fn surface_replica_refuses_a_scale_its_surface_cannot_carry_and_a_mirror() {
    let read = |data: &str| {
        let ex = file(&format!("{BASE}#20=CARTESIAN_POINT('',(5.,0.,0.));#6=DIRECTION('',(0.,-1.,0.));{data}#11=SURFACE_REPLICA('',#10,#21);"));
        Reader::new(&ex, MM).surface(11).map(|_| ()).unwrap_err()
    };
    let scaled = "#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',$,$,#20,2.,$);";
    let mirrored = "#21=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',#3,#6,#20,1.,#2);";
    for parent in ["#10=PLANE('',#4);", "#10=CYLINDRICAL_SURFACE('',#4,10.);"] {
        let e = read(&format!("{scaled}{parent}"));
        assert!(e.starts_with("not supported yet: a SURFACE_REPLICA that scales"), "{e}");
        let e = read(&format!("{mirrored}{parent}"));
        assert_eq!(e, "not supported yet: a SURFACE_REPLICA that mirrors");
    }
}

#[test]
fn shared_entities_are_written_once() {
    let c = Arc::new(Curve::Circle {
        position: crate::geom::Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] },
        radius: 1.0,
    });
    let mut w = Writer::new();
    let mut g = GeomWriter::new(&mut w);
    let a = g.curve(&c);
    let b = g.curve(&c);
    assert_eq!(a, b);
    // Point, two directions, placement, circle.
    assert_eq!(w.len(), 5);
}

#[test]
fn hostile_geometry_is_an_error_never_a_panic() {
    let cases = [
        "#10=CIRCLE('',#4,-1.);",
        "#10=CIRCLE('',#99,1.);",
        "#10=CIRCLE('',#4,1.E300);",
        "#10=LINE('',#1,#1);",
        "#10=DIRECTION('',(0.,0.,0.));#11=VECTOR('',#10,1.);#12=LINE('',#1,#11);",
        "#10=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#1),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);",
        "#10=B_SPLINE_CURVE_WITH_KNOTS('',99,(#1,#1),.UNSPECIFIED.,.F.,.F.,(1,1),(0.,1.),.UNSPECIFIED.);",
        "#10=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#1),.UNSPECIFIED.,.F.,.F.,(4000000000000,1),(0.,1.),.UNSPECIFIED.);",
        "#10=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#1),.UNSPECIFIED.,.F.,.F.,(2,2),(1.,0.),.UNSPECIFIED.);",
        "#10=(B_SPLINE_CURVE(1,(#1,#1),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((2,2),(0.,1.),.UNSPECIFIED.)RATIONAL_B_SPLINE_CURVE((1.,-1.)));",
        "#10=TRIMMED_CURVE('',#10,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);",
        "#10=SURFACE_CURVE('',#10,(),.CURVE_3D.);",
        "#10=POLYLINE('',(#1));",
        "#10=UNKNOWN_CURVE('');",
    ];
    for c in cases {
        let ex = file(&format!("{BASE}{c}"));
        assert!(Reader::new(&ex, MM).curve(10).is_err(), "{c}");
    }
    let surfaces = [
        "#10=CYLINDRICAL_SURFACE('',#4,0.);",
        "#10=CONICAL_SURFACE('',#4,1.,2.);",
        "#10=TOROIDAL_SURFACE('',#4,1.,-2.);",
        "#10=OFFSET_SURFACE('',#10,1.,.F.);",
        "#10=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#1),(#1)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);",
        "#10=SURFACE_OF_REVOLUTION('',#10,#4);",
        "#10=PLANE('',#3);",
    ];
    for s in surfaces {
        let ex = file(&format!("{BASE}{s}"));
        assert!(Reader::new(&ex, MM).surface(10).is_err(), "{s}");
    }
}

/// A curve whose definition leads back to itself, directly or through another curve, is refused
/// with an error that names a curve of the loop. A 2D trimmed curve in a pcurve used to follow
/// its basis without the depth check of the other readers, until the stack overflowed and the
/// app closed; here it is reached both as a surface curve and as the profile of a face's surface.
#[test]
fn a_curve_that_refers_to_itself_is_an_error_never_a_crash() {
    let trimmed = |id: u64, basis: u64| format!("#{id}=TRIMMED_CURVE('',#{basis},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);");
    for curves in [trimmed(20, 20), trimmed(20, 21) + &trimmed(21, 20)] {
        let ex = file(&format!(
            "{BASE}#10=PLANE('',#4);#11=VECTOR('',#3,1.);#12=LINE('',#1,#11);\
             #13=(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''));\
             {curves}#14=DEFINITIONAL_REPRESENTATION('',(#20),#13);#15=PCURVE('',#10,#14);#16=SURFACE_CURVE('',#12,(#15),.CURVE_3D.);\
             #17=SURFACE_OF_LINEAR_EXTRUSION('',#16,#11);"
        ));
        let read = [Reader::new(&ex, MM).curve(16).map(|_| ()), Reader::new(&ex, MM).surface(17).map(|_| ())];
        for got in read {
            let Err(e) = got else { panic!("read although it refers to itself: {curves}") };
            assert!(e.contains("curve #20") || e.contains("curve #21"), "{e}");
        }
    }
    // A 3D curve and a surface that refer to themselves name themselves too.
    let ex = file(&format!("{BASE}{}", trimmed(10, 10)));
    let e = Reader::new(&ex, MM).curve(10).err().unwrap_or_default();
    assert!(e.contains("curve #10"), "{e}");
    let ex = file(&format!("{BASE}#10=OFFSET_SURFACE('',#10,1.,.F.);"));
    let e = Reader::new(&ex, MM).surface(10).err().unwrap_or_default();
    assert!(e.contains("surface #10"), "{e}");
}

/// Every edge curve and face surface of every STEP file in `SOLIDCRAFT_STEP_CORPUS` (the
/// tangency-labs/models files): read, written, read back. Run with `--ignored`.
#[test]
#[ignore = "needs SOLIDCRAFT_STEP_CORPUS"]
fn corpus_geometry_reads_and_round_trips() {
    let Ok(dir) = std::env::var("SOLIDCRAFT_STEP_CORPUS") else { return };
    let mut paths: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut failed = 0;
    for path in paths.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let t0 = std::time::Instant::now();
        let ex = p21::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut reader = Reader::new(&ex, MM);
        let (mut curves, mut surfaces) = (Vec::new(), Vec::new());
        let mut errors: std::collections::BTreeMap<String, usize> = Default::default();
        let mut ids: Vec<u64> = ex.entities.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(e) = ex.get(id) else { continue };
            let (r, is_curve) = match e.name() {
                "EDGE_CURVE" => (e.params().get(3).and_then(p21::Param::as_ref_id), true),
                "ADVANCED_FACE" | "FACE_SURFACE" => (e.params().get(2).and_then(p21::Param::as_ref_id), false),
                _ => continue,
            };
            let Some(r) = r else { continue };
            let got = if is_curve { reader.curve(r).map(|c| curves.push(c)) } else { reader.surface(r).map(|s| surfaces.push(s)) };
            if let Err(e) = got {
                *errors.entry(e).or_default() += 1;
            }
        }
        let read = t0.elapsed();
        let mut w = Writer::new();
        let mut g = GeomWriter::new(&mut w);
        let cids: Vec<u64> = curves.iter().map(|c| g.curve(c)).collect();
        let sids: Vec<u64> = surfaces.iter().map(|s| g.surface(s)).collect();
        let out = w.file("corpus", "AUTOMOTIVE_DESIGN");
        let back = p21::parse(&out).unwrap_or_else(|e| panic!("{}: written file: {e}", path.display()));
        let mut again = Reader::new(&back, MM);
        let mut mismatched = 0;
        for (c, id) in curves.iter().zip(&cids) {
            match again.curve(*id) {
                Ok(b)
                    if (0..=4).map(|i| i as f64 * 0.25).all(|t| match (c.point(t), b.point(t)) {
                        (Some(x), Some(y)) => close(x, y),
                        (x, y) => x.is_none() && y.is_none(),
                    }) => {}
                _ => mismatched += 1,
            }
        }
        for (s, id) in surfaces.iter().zip(&sids) {
            match again.surface(*id) {
                Ok(b)
                    if [(0.0, 0.0), (0.3, 0.6)].iter().all(|&(u, v)| match (s.point(u, v), b.point(u, v)) {
                        (Some(x), Some(y)) => close(x, y),
                        (x, y) => x.is_none() && y.is_none(),
                    }) => {}
                _ => mismatched += 1,
            }
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        println!(
            "{name}: {} edge curves, {} face surfaces read in {:.0} ms; {} unread; {mismatched} differ after a round trip",
            curves.len(),
            surfaces.len(),
            read.as_secs_f64() * 1e3,
            errors.values().sum::<usize>()
        );
        for (e, n) in &errors {
            println!("    {n} × {e}");
        }
        failed += mismatched + errors.values().sum::<usize>();
    }
    assert_eq!(failed, 0);
}

#[test]
fn zero_support_endpoint_controls_are_removed_exactly() {
    // A bilinear unit square. The off-plane row has zero-width basis support;
    // split equal knots describe exactly the same expanded vector.
    for (net, mults, knots) in [
        ("(#9,#9),(#10,#11),(#12,#13)", "3,2", "0.,1."),
        ("(#10,#11),(#12,#13),(#9,#9)", "2,3", "0.,1."),
        ("(#9,#9),(#10,#11),(#12,#13)", "1,2,2", "0.,0.,1."),
    ] {
        let data = format!(
            "#9=CARTESIAN_POINT('',(99.,99.,99.));
#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(0.,1.,0.));
#12=CARTESIAN_POINT('',(1.,0.,0.));#13=CARTESIAN_POINT('',(1.,1.,0.));
#20=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,({net}),.UNSPECIFIED.,.F.,.F.,.F.,({mults}),(2,2),({knots}),(0.,1.),.UNSPECIFIED.);"
        );
        let s = surface(&data, 20, MM);
        let Surface::BSpline(b) = &*s else { panic!("spline") };
        assert_eq!(b.u_knots, vec![0.0, 1.0]);
        assert_eq!(b.u_multiplicities, vec![2, 2]);
        assert_eq!(b.points.len(), 2);
        for (u, v) in [(0., 0.), (0.25, 0.5), (0.5, 0.75), (1., 1.)] {
            // Tensor product of (1-u,u) and (1-v,v): S=(u,v,0).
            assert_eq!(s.point(u, v), Some([u, v, 0.]));
        }
    }
    // Quadratic rational curve: unit weights on the active Bezier controls,
    // arbitrary weight on the unused control. B(t)=(2t,t^2,0).
    let c = curve(
        "#9=CARTESIAN_POINT('',(99.,99.,99.));
#10=CARTESIAN_POINT('',(0.,0.,0.));#11=CARTESIAN_POINT('',(1.,0.,0.));#12=CARTESIAN_POINT('',(2.,1.,0.));
#20=(BOUNDED_CURVE() B_SPLINE_CURVE(2,(#9,#10,#11,#12),.UNSPECIFIED.,.F.,.F.)
B_SPLINE_CURVE_WITH_KNOTS((4,3),(0.,1.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM()
RATIONAL_B_SPLINE_CURVE((7.,1.,1.,1.)) REPRESENTATION_ITEM(''));
",
        20,
        MM,
    );
    let Curve::BSpline(b) = &*c else { panic!("spline") };
    assert_eq!(b.multiplicities, vec![3, 3]);
    assert_eq!(b.weights, Some(vec![1., 1., 1.]));
    for t in [0., 0.25, 0.5, 0.75, 1.] {
        assert_eq!(c.point(t), Some([2. * t, t * t, 0.]));
    }
}

#[test]
fn zero_support_normalization_keeps_invalid_knots_refused() {
    for (mults, knots, reason) in [
        ("0,4", "0.,1.", "bad knot multiplicity"),
        ("2,2", "1.,0.", "must not decrease"),
        ("3,2", "0.,1.", "do not match"),
        ("1,3,1", "0.,0.5,1.", "interior exceeds"),
        // More knots than two control points of degree 1 can have (#32001).
        ("1,1,1,1,1", "0.,1.,2.,3.,4.", "too many knots"),
        ("2,2", "0.,1.,2.,3.,4.", "too many knots"),
        ("4294967298,2", "0.,1.", "bad knot multiplicity"),
    ] {
        let ex = file(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(1.,0.,0.));
#3=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.);"
        ));
        let error = Reader::new(&ex, MM).curve(3).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}
