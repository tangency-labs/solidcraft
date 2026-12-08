//! A taper (draft) extrude breaks its profile at G1 discontinuities through
//! `((SmBSplineCurve *)curve)->SubdivideAtDiscontinuity(..)` (`SmPrimitiveCreation.cpp`'s
//! `CreateTaperExtrude`) and builds its profile from the pieces only. Upstream's `SmLine` and
//! `SmEllipse` are `SmBSplineCurve`s that hold their NURB, so the split of a line returns its
//! one copy. The port builds a line's and a conic's NURB lazily. The split took a copy of
//! the bare B-spline base, which had none, `make_nurb` refused it (1001), and the dropped
//! status left no pieces, so the line was left out of the profile: a profile of lines made
//! "no composite curve" (tangency-labs/solidcraft#15938). The fork returns that status
//! (c8f6a31, WR-662), the only path since #14246 batch S5.
//!
//! Each draft below builds to the frustum's closed-form volume
//! `h/3 (A1 + A2 + sqrt(A1 A2))`, the top inset (draft > 0) or outset (draft < 0) by
//! `h tan |draft|`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test

use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::line::Line;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::sweep::api_brep::{
    create_draft_sweep, create_taper_extrude_with_corner, OffsetCornerType, TaperExtrude,
};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::edge;
use solidcore::{Brep, Kernel, Vec3};

const SIDE: f64 = 4.0;
const HEIGHT: f64 = 2.0;
const RADIUS: f64 = 2.0;

fn kernel() -> Kernel {
    Kernel::default()
}

fn volume(k: &Kernel, body: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, body, 1e-9, &attributes).expect("a volume")
}

/// The square's corners, closed.
fn corners() -> [Vec3; 5] {
    [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(SIDE, 0.0, 0.0),
        Vec3::new(SIDE, SIDE, 0.0),
        Vec3::new(0.0, SIDE, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
    ]
}

/// The square's four sides: side `i` a `Line` where `lines[i]`, else a B-spline segment.
fn square(lines: [bool; 4]) -> Vec<Curve> {
    corners()
        .windows(2)
        .zip(lines)
        .map(|(w, is_line)| {
            if is_line {
                Curve::from(Line::from_points(w[0], w[1], 3))
            } else {
                Curve::from(BSplineCurve::create_line_segment(3, w[0], w[1]).unwrap())
            }
        })
        .collect()
}

/// The inset of the top per side.
fn inset(angle: f64) -> f64 {
    HEIGHT * det::tan(angle.to_radians())
}

fn square_frustum(angle: f64) -> f64 {
    let top = SIDE - 2.0 * inset(angle);
    HEIGHT / 3.0 * (SIDE * SIDE + top * top + SIDE * top)
}

fn cone_frustum(angle: f64) -> f64 {
    let top = RADIUS - inset(angle);
    std::f64::consts::PI * HEIGHT / 3.0 * (RADIUS * RADIUS + RADIUS * top + top * top)
}

/// Draft `curves` (linear corners, both caps): faces, edges, vertices and volume, printed
/// before any check.
fn draft(label: &str, curves: &[Curve], angle: f64) -> ([usize; 3], f64) {
    let mut k = kernel();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let made = create_draft_sweep(&mut k, &refs, HEIGHT, angle, false, 3);
    let mut body = match made {
        Ok(body) => body,
        Err(e) => {
            println!("MEASURE {label} angle {angle}: Err {e:?}");
            panic!("{label}, angle {angle}: {e:?}");
        }
    };
    let topology = [
        body.face_list().len(),
        body.edge_list().len(),
        body.vertex_list().len(),
    ];
    let v = volume(&k, &mut body);
    println!(
        "MEASURE {label} angle {angle}: faces {} edges {} vertices {} volume {v:?}",
        topology[0], topology[1], topology[2]
    );
    (topology, v)
}

fn assert_frustum(label: &str, angle: f64, v: f64, want: f64, rel: f64) {
    assert!(
        (v - want).abs() <= rel * want,
        "{label}, angle {angle}: volume {v}, want {want}"
    );
}

/// The frustum's faces, edges and vertices: 4 walls meeting at corner edges and 2 caps.
const FRUSTUM: [usize; 3] = [6, 12, 8];

/// The square of four lines drafts to the same frustum as the square of B-spline segments,
/// inward and outward. A B-spline segment that is a straight line is a line to the tangent
/// corner rule (WR-521), so both take it and their walls meet at corner edges. Before
/// #16639 the splines took the offset method, which drafted outward split each corner into
/// two flat triangles coplanar with the walls beside them (14 faces, 28 edges, 16
/// vertices).
#[test]
fn a_square_of_lines_drafts_like_the_square_of_splines() {
    for angle in [5.0, -5.0] {
        let want = square_frustum(angle);
        let (spline_topology, spline_v) = draft("splines", &square([false; 4]), angle);
        assert_eq!(spline_topology, FRUSTUM, "splines, angle {angle}");
        assert_frustum("splines", angle, spline_v, want, 1e-12);
        let (topology, v) = draft("lines", &square([true; 4]), angle);
        assert_eq!(topology, FRUSTUM, "lines, angle {angle}");
        assert_frustum("lines", angle, v, want, 1e-12);
    }
}

/// Three lines and a B-spline segment: no line is left out of the profile.
#[test]
fn a_square_of_lines_and_a_spline_drafts_whole() {
    for angle in [5.0, -5.0] {
        let (topology, v) = draft("mixed", &square([true, false, true, true]), angle);
        assert_frustum("mixed", angle, v, square_frustum(angle), 1e-12);
        assert_eq!(topology, FRUSTUM, "mixed, angle {angle}");
    }
}

/// A conic: the analytic circle `Ellipse::circle_from_3_points` makes drafts to a cone frustum.
#[test]
fn a_circle_drafts_to_a_cone_frustum() {
    for angle in [5.0, -5.0] {
        let k = kernel();
        let circle = Curve::from(
            Ellipse::circle_from_3_points(
                &k,
                Point3::new(RADIUS, 0.0, 0.0),
                Point3::new(0.0, RADIUS, 0.0),
                Point3::new(-RADIUS, 0.0, 0.0),
                3,
                true,
            )
            .unwrap(),
        );
        let (_, v) = draft("circle", &[circle], angle);
        assert_frustum("circle", angle, v, cone_frustum(angle), 1e-9);
    }
}

/// tangency-labs/solidcraft#26829: the ellipse of SolidCraft's sketch, centre (85.5, 0),
/// semi-axes 4.875 along x and 18 along y, as the sketch hands it over: four rational
/// quadratic quarters, one span each.
const ELLIPSE: [f64; 3] = [85.5, 4.875, 18.0];

fn ellipse_quarters() -> Vec<Curve> {
    let [cx, a, b] = ELLIPSE;
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let points = [
        (cx + a, 0.0, 1.0),
        (cx + a, b, r),
        (cx, b, 1.0),
        (cx - a, b, r),
        (cx - a, 0.0, 1.0),
        (cx - a, -b, r),
        (cx, -b, 1.0),
        (cx + a, -b, r),
        (cx + a, 0.0, 1.0),
    ];
    (0..4)
        .map(|q| {
            let quarter = &points[2 * q..2 * q + 3];
            let control: Vec<Vec3> = quarter
                .iter()
                .map(|&(x, y, _)| Vec3::new(x, y, 0.0))
                .collect();
            let weights: Vec<f64> = quarter.iter().map(|&(_, _, w)| w).collect();
            let data = CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &control,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                trim: None,
            };
            Curve::from(BSplineCurve::create_canonical(&data).unwrap())
        })
        .collect()
}

/// tangency-labs/solidcraft#26829: the issue's ellipse drafted inward by 5 degrees over 18
/// (both caps), as SolidCraft's drafted extrude asks for it (the curvature corner rule): a
/// closed manifold solid with 4 walls and 2 caps that passes the whole-body check, each wall's
/// edge on the profile plane its quarter of the ellipse as the profile has it, one rational
/// quadratic span, not that quarter refined onto the knots of the wall's far rail (120
/// rational cubic spans an edge before: a sketch on the end face projected all of them, and
/// extruding it took about 0.2 s). With the kernel's defaults and with every upstream fix on.
#[test]
fn a_drafted_ellipse_keeps_its_quarters_on_the_profile_plane() {
    // the kernel's defaults, and every upstream fix on as SolidCraft runs it (exact pcurves
    // kept among them)
    for (label, fixes) in [
        ("default", UpstreamFixes::default()),
        ("all fixes", UpstreamFixes::all()),
    ] {
        let mut k = Kernel { fixes, ..kernel() };
        let quarters = ellipse_quarters();
        let refs: Vec<Option<&Curve>> = quarters.iter().map(Some).collect();
        let made = create_taper_extrude_with_corner(
            &mut k,
            &refs,
            18.0,
            5.0,
            3,
            OffsetCornerType::CurveExtension,
        )
        .unwrap();
        let TaperExtrude::Solid(mut body) = made else {
            panic!("{label}: refused {made:?}");
        };
        let topology = [
            body.face_list().len(),
            body.edge_list().len(),
            body.vertex_list().len(),
        ];
        assert_eq!(topology, FRUSTUM, "{label}");
        let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        let fails: Vec<String> = check.failures().map(|r| format!("{r:?}")).collect();
        assert!(fails.is_empty(), "{label}: {fails:?}");
        let [cx, a, b] = ELLIPSE;
        let mut rim = 0;
        for &e in body.edge_list() {
            let interval = edge::interval(&body, e).unwrap();
            let curve = body.edge(e).unwrap().curve.clone().unwrap();
            if curve.evaluate_point(&k, interval.mid()).unwrap().z.abs() > 1e-12 {
                continue;
            }
            rim += 1;
            let CurveKind::BSpline(spline) = curve.clone().into_kind() else {
                panic!("{label}: a rim edge is not a B-spline: {curve:?}");
            };
            let (knots, _) = spline.knots(Some(&interval)).unwrap();
            println!(
                "MEASURE ellipse {label}: rim edge degree {} spans {}",
                spline.degree().unwrap(),
                knots.len() - 1
            );
            assert_eq!(spline.degree().unwrap(), 2, "{label}");
            assert_eq!(knots.len(), 2, "{label}: one span");
            // on the ellipse along the whole edge
            for i in 0..=16 {
                let p = curve
                    .evaluate_point(&k, interval.evaluate(f64::from(i) / 16.0))
                    .unwrap();
                let (u, v) = ((p.x - cx) / a, p.y / b);
                let on = u * u + v * v - 1.0;
                assert!(on.abs() < 1e-12, "{label}: {p:?} off the ellipse by {on}");
            }
        }
        assert_eq!(rim, 4, "{label}: the rim's edges");
        println!(
            "MEASURE ellipse {label}: volume {:?}",
            volume(&k, &mut body)
        );
    }
}
