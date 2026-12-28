use super::*;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::math::det;
use crate::nurbs::math::CPoint;
use crate::primitive::api_curves::create_arc;
use crate::primitive::api_primitives::create_plane;
use crate::primitive::api_trim_ops::create_planar_faces;
use crate::surface::cone::Cone;
use crate::surface::extend::Continuity;
use crate::topology::brep::side_extend::on_edge;
use crate::topology::brep::trim_extend::curved::extend_trim_on_surface;
use crate::topology::brep::trim_extend::extend_trim;

mod narrow;
mod one_curve;
mod seam;

const TOL: f64 = 1e-6;
const PI: f64 = std::f64::consts::PI;
/// How many of the body's tolerances short of the far side the longest pull-back that builds may
/// stop: the bracket's width (one) plus the narrowest strip the kernel's check takes as a face
/// (a few: its cut sides must be longer than its smallest edge). Measured: 2.9 on the square,
/// 2.7 on the half cylinder.
const SLIVER: f64 = 10.0;

/// How far short of the true limit the longest pull-back named for a request of `d` may be, on a
/// body of tolerance `tol`: [`SLIVER`] tolerances, plus [`SEARCH_STEP`] of the distance asked (the
/// search stops nearer: at that fraction of the limit itself).
fn short_of(tol: f64, d: f64) -> f64 {
    SLIVER * tol + SEARCH_STEP * d
}

fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
    Curve::from(
        create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2])).unwrap(),
    )
}

fn flat(a: [f64; 2], b: [f64; 2]) -> Curve {
    line([a[0], a[1], 0.0], [b[0], b[1], 0.0])
}

/// The edge of `b` through `p`.
fn edge_at(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let p = Point3::new(p[0], p[1], p[2]);
    *b.edge_list()
        .iter()
        .find(|&&e| on_edge(k, b, e, p, 1e-6))
        .expect("an edge through the point")
}

fn area(k: &Kernel, b: &mut Brep, f: FaceId) -> f64 {
    crate::mass::integrator::properties::face_area(k, b, f, 1e-10).unwrap()
}

/// The box of the body's vertices, `[x0, y0, x1, y1]`.
fn bounds(b: &Brep) -> [f64; 4] {
    let mut r = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &v in b.vertex_list() {
        let p = b.vertex(v).unwrap().point;
        r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
    }
    r
}

fn near(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// The z of face `f`'s unit normal at `p` on it, in the sense of its upward use: the side the
/// face faces in the world. Turning a face over changes it (its surface's normal and its uses
/// both swap, so the upward use's orientation alone does not).
fn facing_z(k: &Kernel, b: &mut Brep, f: FaceId, p: [f64; 3]) -> f64 {
    let fu = fp2::upward_faceuse(b, f).unwrap().unwrap();
    let at = Point3::new(p[0], p[1], p[2]);
    crate::query::api_queries::face_normal_at_point(k, b, f, at, 1e-6, fu)
        .unwrap()
        .expect("the point on the face")
        .value
        .z
}

/// The 20 by 20 square sheet on z = 0 from the origin (#34042's sheet).
fn square(k: &mut Kernel) -> (Brep, FaceId) {
    let b = create_plane(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0).unwrap();
    let f = *b.face_list().first().unwrap();
    (b, f)
}

/// The square's edge x = 20 pulled back 5: x = 15 exactly, the sides y = 0 and y = 20 cut there,
/// 15 by 20 = 300 (#34042). Every old edge has its new edge, none added; still a plane, facing
/// +z as the square does.
#[test]
fn a_square_s_side_pulled_back_5_is_15_by_20() {
    let mut k = Kernel::default();
    let (mut b, f) = square(&mut k);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 5.0).unwrap();
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 15.0, 20.0]),
        "{:?}",
        bounds(&out.brep)
    );
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 300.0).abs() < 1e-9, "{a}");
    assert_eq!(out.edges.len(), 4);
    assert!(out.added.is_empty());
    let moved = out
        .edges
        .iter()
        .find(|(o, _)| *o == e)
        .map(|(_, n)| *n)
        .unwrap();
    assert_eq!(moved, edge_at(&k, &out.brep, [15.0, 10.0, 0.0]));
    // the face faces the way it did: +z
    assert_eq!(facing_z(&k, &mut b, f, [10.0, 10.0, 0.0]), 1.0);
    assert_eq!(facing_z(&k, &mut out.brep, out.face, [7.5, 10.0, 0.0]), 1.0);
}

/// Pulled back 5 then grown 5 again by the positive extension, the square is 20 by 20 again: its
/// sides are lines, which the growth carries on along themselves.
#[test]
fn pulled_back_then_grown_is_the_square_again() {
    let mut k = Kernel::default();
    let (b, f) = square(&mut k);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let out = shrink_trim(&mut k, &b, f, &[e], 5.0).unwrap();
    let moved = edge_at(&k, &out.brep, [15.0, 10.0, 0.0]);
    let mut back = extend_trim(&mut k, &out.brep, out.face, moved, 5.0).unwrap();
    assert!(
        near(bounds(&back.brep), [0.0, 0.0, 20.0, 20.0]),
        "{:?}",
        bounds(&back.brep)
    );
    let a = area(&k, &mut back.brep, back.face);
    assert!((a - 400.0).abs() < 1e-9, "{a}");
}

/// Two adjacent sides, x = 20 and y = 20, each pulled back 5: the corner is (15, 15), 15 by 15 =
/// 225; in either order.
#[test]
fn two_adjacent_sides_meet_at_their_moved_corner() {
    let mut k = Kernel::default();
    let (b, f) = square(&mut k);
    let x = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let y = edge_at(&k, &b, [10.0, 20.0, 0.0]);
    for edges in [[x, y], [y, x]] {
        let mut out = shrink_trim(&mut k, &b, f, &edges, 5.0).unwrap();
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 15.0, 15.0]),
            "{:?}",
            bounds(&out.brep)
        );
        let a = area(&k, &mut out.brep, out.face);
        assert!((a - 225.0).abs() < 1e-9, "{a}");
        assert_eq!(out.edges.len(), 4, "every old edge with its new one");
        let corner = out.brep.vertex_list().iter().any(|&v| {
            let p = out.brep.vertex(v).unwrap().point;
            (p.x - 15.0).abs() < 1e-9 && (p.y - 15.0).abs() < 1e-9
        });
        assert!(corner);
    }
}

/// Pulled back 20 the side reaches the far side x = 0 (no face left), and 25 passes it: refused as
/// too far, naming the longest that builds, below 20 by at most [`short_of`] (the
/// bisection's bracket closes to its step and its low end built; a strip narrower than a few
/// tolerances is no valid face: its cut sides are no longer than the kernel's shortest edge).
#[test]
fn pulled_back_to_the_far_side_is_refused_naming_the_longest() {
    let mut k = Kernel::default();
    let (b, f) = square(&mut k);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let tol = b.tolerance();
    for d in [20.0, 25.0] {
        match shrink_trim(&mut k, &b, f, &[e], d) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::PastFarSide,
                distance: Some(l),
                ..
            }) => assert!(
                l < 20.0 && 20.0 - l <= short_of(tol, d),
                "{d}: {l} (tol {tol})"
            ),
            other => panic!("{d}: {other:?}"),
        }
    }
    // two opposite sides 12 each: the second reaches the first's moved edge (20 - 12 = 8 < 12);
    // the longest for both is 10
    let w = edge_at(&k, &b, [0.0, 10.0, 0.0]);
    match shrink_trim(&mut k, &b, f, &[e, w], 12.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance: Some(l),
            ..
        }) => assert!(
            l < 10.0 && 10.0 - l <= short_of(tol, 12.0),
            "{l} (tol {tol})"
        ),
        other => panic!("{other:?}"),
    }
}

/// The edge must be the face's, given once, by a distance finite and positive.
#[test]
fn bad_input_is_refused() {
    let mut k = Kernel::default();
    let (b, f) = square(&mut k);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    for d in [0.0, -1.0, f64::NAN] {
        assert!(matches!(
            shrink_trim(&mut k, &b, f, &[e], d),
            Err(SolidError::InvalidInput { .. })
        ));
    }
    assert!(matches!(
        shrink_trim(&mut k, &b, f, &[], 1.0),
        Err(SolidError::InvalidInput { .. })
    ));
    assert!(matches!(
        shrink_trim(&mut k, &b, f, &[e, e], 1.0),
        Err(SolidError::InvalidInput { .. })
    ));
}

/// An edge of another face, given before or after one that would build, is a wrong edge in either
/// order, not a distance too far.
#[test]
fn an_edge_of_another_face_is_bad_input_in_either_order() {
    let mut k = Kernel::default();
    let sides = |x: f64| {
        let p = [[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]];
        [
            flat(p[0], p[1]),
            flat(p[1], p[2]),
            flat(p[2], p[3]),
            flat(p[3], p[0]),
        ]
    };
    let outline: Vec<Curve> = sides(0.0).into_iter().chain(sides(20.0)).collect();
    let b = create_planar_faces(&mut k, &outline).unwrap();
    let own = edge_at(&k, &b, [5.0, 0.0, 0.0]);
    let other = edge_at(&k, &b, [25.0, 0.0, 0.0]);
    let f = *b
        .face_list()
        .iter()
        .find(|&&f| {
            let loops = loops_of(&k, &b, f).unwrap();
            loops.iter().flatten().any(|u| u.edge == own)
        })
        .unwrap();
    assert!(shrink_trim(&mut k, &b, f, &[own], 1.0).is_ok());
    for edges in [[own, other], [other, own]] {
        let made = shrink_trim(&mut k, &b, f, &edges, 1.0);
        assert!(
            matches!(made, Err(SolidError::InvalidInput { .. })),
            "{:?}",
            made.map(|_| ())
        );
    }
}

/// The trapezoid (0, 0), (10, 0), (7, 6), (2, 6) (its left side x = y / 3, its right side
/// x = 10 - y / 2), its base pulled back 3: the sides narrow upward, so the moved base (y = 3) is
/// cut by them, at x = 1 and 8.5. Area (7.5 + 5) / 2 * 3 = 18.75. Its top pulled back 3 instead:
/// below the top the sides widen, so the moved top (y = 3, over x 2 to 7 where it is moved) is
/// lengthened along its line to meet them at x = 1 and 8.5: area (10 + 7.5) / 2 * 3 = 26.25.
#[test]
fn a_trapezoid_s_base_is_cut_by_its_sides_and_its_top_lengthened() {
    let mut k = Kernel::default();
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [10.0, 0.0]),
            flat([10.0, 0.0], [7.0, 6.0]),
            flat([7.0, 6.0], [2.0, 6.0]),
            flat([2.0, 6.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let base = edge_at(&k, &b, [5.0, 0.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[base], 3.0).unwrap();
    assert!(
        near(bounds(&out.brep), [1.0, 3.0, 8.5, 6.0]),
        "{:?}",
        bounds(&out.brep)
    );
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 18.75).abs() < 1e-9, "{a}");
    assert!(out.added.is_empty());
    let top = edge_at(&k, &b, [4.5, 6.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[top], 3.0).unwrap();
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 10.0, 3.0]),
        "{:?}",
        bounds(&out.brep)
    );
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 26.25).abs() < 1e-9, "{a}");
    assert_eq!(out.edges.len(), 4);
}

/// The triangle (0, 0), (10, 0), (5, 5): its base pulled back 5 reaches the apex (the sides meet
/// there), refused; the longest is 5, the apex's height.
#[test]
fn a_triangle_s_base_pulled_back_to_its_apex_is_refused() {
    let mut k = Kernel::default();
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [10.0, 0.0]),
            flat([10.0, 0.0], [5.0, 5.0]),
            flat([5.0, 5.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let base = edge_at(&k, &b, [5.0, 0.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[base], 2.0).unwrap();
    // the triangle above y = 2: base 6, height 3
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 9.0).abs() < 1e-9, "{a}");
    match shrink_trim(&mut k, &b, f, &[base], 6.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance: Some(l),
            ..
        }) => assert!(l < 5.0 && 5.0 - l <= short_of(b.tolerance(), 6.0), "{l}"),
        other => panic!("{other:?}"),
    }
}

/// The half disc of radius 10 about the origin (y >= 0), its arc pulled back 4: the arc of radius
/// 6, the diameter cut to [-6, 6]: area pi 36 / 2 = 18 pi. Pulled back 10 the arc closes to the
/// centre: refused.
#[test]
fn a_half_disc_s_arc_is_pulled_back_to_a_smaller_arc() {
    let mut k = Kernel::default();
    let arc = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 180.0).unwrap());
    let b = create_planar_faces(&mut k, &[arc, flat([-10.0, 0.0], [10.0, 0.0])]).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [0.0, 10.0, 0.0]);
    // a loop of two edges: as the growth, refused
    assert!(matches!(
        shrink_trim(&mut k, &b, f, &[e], 4.0),
        Err(SolidError::Unsupported { .. })
    ));
    // the quarter-and-sides sheet: the arc from (10, 0) to (0, 10) and the two radii
    let arc = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 90.0).unwrap());
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [10.0, 0.0]),
            arc,
            flat([0.0, 10.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(
        &k,
        &b,
        [10.0 * det::cos(PI / 4.0), 10.0 * det::sin(PI / 4.0), 0.0],
    );
    let mut out = shrink_trim(&mut k, &b, f, &[e], 4.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 9.0 * PI).abs() < 1e-6, "{a}");
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 6.0, 6.0]),
        "{:?}",
        bounds(&out.brep)
    );
    // pulled back 10 the arc's offset closes to the centre, a point: the fold reached, refused
    // as folding, naming the longest as past it ([`an_arc_pulled_back_past_its_radius_folds`])
    match shrink_trim(&mut k, &b, f, &[e], 10.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::Folds,
            distance: Some(l),
            ..
        }) => assert!(l < 10.0 && 10.0 - l <= 1.0e-4, "{l}"),
        other => panic!("{other:?}"),
    }
}

/// The surface of the half cylinder of radius 10 about z, from (10, 0) over (0, 10) to (-10, 0)
/// (u 0 to 180 degrees), 20 high.
fn half_cylinder(k: &Kernel) -> Surface {
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
    c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
        .unwrap();
    Surface::from(c)
}

/// The face on `surface` bounded by `curves` (one loop, each with its orientation), built and
/// checked valid as the growth's tests build theirs.
fn face_on(k: &mut Kernel, surface: Surface, curves: Vec<(Curve, OrientType)>) -> (Brep, FaceId) {
    let (mut b, f) = face_unchecked(k, surface, curves);
    assert!(
        check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref)
            .unwrap()
            .is_valid()
    );
    (b, f)
}

/// [`face_on`] not checked: for an edge with a corner within it, which the check does not pass.
fn face_unchecked(
    k: &mut Kernel,
    surface: Surface,
    curves: Vec<(Curve, OrientType)>,
) -> (Brep, FaceId) {
    let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
    let g = Grown {
        surface,
        domain,
        counts: vec![curves.len()],
        curves: curves
            .into_iter()
            .map(|(curve, orientation)| NewCurve {
                from: None,
                curve,
                orientation,
            })
            .collect(),
        run_on: Vec::new(),
        tol: TOL,
    };
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    b.set_tolerance(TOL);
    let built = build_into(k, &mut b, g).unwrap();
    (b, built.face)
}

fn arc_at(h: f64, r: f64) -> Curve {
    Curve::from(create_arc(Point3::new(0.0, 0.0, h), r, 0.0, 180.0).unwrap())
}

/// The half cylinder's face below z = 15: the bottom half circle, the ruling up x = -10, the
/// half circle at z = 15 back, the ruling down x = 10 (as the growth's tests build it).
fn half_cylinder_face(k: &mut Kernel) -> (Brep, FaceId) {
    let surface = half_cylinder(k);
    face_on(
        k,
        surface,
        vec![
            (arc_at(0.0, 10.0), OrientType::Same),
            (
                line([-10.0, 0.0, 0.0], [-10.0, 0.0, 15.0]),
                OrientType::Same,
            ),
            (arc_at(15.0, 10.0), OrientType::Opposite),
            (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
        ],
    )
}

/// The half cylinder (R 10, 15 high) pulled back 5 from its ruling x = 10 along its arcs: the
/// geodesic square to a ruling is the circle round the cylinder, so the moved edge is the ruling
/// 5 / 10 radian round, and each arc is 5 shorter: 10 pi - 5. Area (10 pi - 5) 15. Pulled back 5
/// from its top instead (down its rulings): 10 high, 100 pi. And grown back 5 up its rulings by
/// the positive extension: 15 high again, 150 pi.
#[test]
fn a_half_cylinder_pulled_back_along_its_arc_and_down_its_rulings() {
    let mut k = Kernel::default();
    let (b, f) = half_cylinder_face(&mut k);
    let side = edge_at(&k, &b, [10.0, 0.0, 7.5]);
    let mut out = shrink_trim(&mut k, &b, f, &[side], 5.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = (10.0 * PI - 5.0) * 15.0;
    assert!((a - want).abs() < 1e-5 * want, "{a} against {want}");
    // the moved side is the ruling at 0.5 radian round
    let (c, s) = (10.0 * det::cos(0.5), 10.0 * det::sin(0.5));
    edge_at(&k, &out.brep, [c, s, 7.5]);
    assert!(out.added.is_empty());

    let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[top], 5.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 100.0 * PI).abs() < 1e-6 * 100.0 * PI, "{a}");
    let moved = edge_at(&k, &out.brep, [0.0, 10.0, 10.0]);
    let mut back =
        extend_trim_on_surface(&mut k, &out.brep, out.face, moved, 5.0, Continuity::Natural)
            .unwrap();
    let a = area(&k, &mut back.brep, back.face);
    assert!((a - 150.0 * PI).abs() < 1e-6 * 150.0 * PI, "{a}");
    // pulled back its whole height, refused naming the longest (15, less at most `short_of`)
    match shrink_trim(&mut k, &b, f, &[top], 15.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance: Some(l),
            ..
        }) => assert!(l < 15.0 && 15.0 - l <= short_of(TOL, 15.0), "{l}"),
        other => panic!("{other:?}"),
    }
}

/// `∫0^d sqrt(a² - y²) dy`: the area of the circle of radius `a` about the origin's strip
/// 0 <= y <= d, x >= 0.
fn strip(a: f64, d: f64) -> f64 {
    0.5 * (d * (a * a - d * d).sqrt() + a * a * det::asin(d / a))
}

/// The quarter disc of radius 10 (the radii along x and y, the arc between), its radius y = 0
/// pulled back 3: the moved radius y = 3 runs from the other radius, cut at (0, 3), to the arc,
/// cut on its circle at x = sqrt 91. Area: the quarter, 25 pi, less the strip below y = 3,
/// (3 sqrt 91 + 100 asin 0.3) / 2.
#[test]
fn a_quarter_disc_s_radius_is_cut_by_its_arc_on_its_circle() {
    let mut k = Kernel::default();
    let arc = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 90.0).unwrap());
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [10.0, 0.0]),
            arc,
            flat([0.0, 10.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [5.0, 0.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 3.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = 25.0 * PI - strip(10.0, 3.0);
    assert!((a - want).abs() < 1e-6, "{a} against {want}");
    assert!(
        near(bounds(&out.brep), [0.0, 3.0, 91.0_f64.sqrt(), 10.0]),
        "{:?}",
        bounds(&out.brep)
    );
    assert!(out.added.is_empty());
}

/// The quarter disc's arc pulled back 12, past its radius 10: the offset arc turns over, refused
/// as folding, naming the longest that builds: 10, the centre, less the smallest quarter disc the
/// kernel keeps as a face (measured: 2.7e-5 short) and the search's step: within a ten-thousandth.
#[test]
fn an_arc_pulled_back_past_its_radius_folds() {
    let mut k = Kernel::default();
    let arc = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 90.0).unwrap());
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [10.0, 0.0]),
            arc,
            flat([0.0, 10.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(
        &k,
        &b,
        [10.0 * det::cos(PI / 4.0), 10.0 * det::sin(PI / 4.0), 0.0],
    );
    match shrink_trim(&mut k, &b, f, &[e], 12.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::Folds,
            distance: Some(l),
            ..
        }) => assert!(
            l < 10.0 && 10.0 - l <= 1.0e-4,
            "{l} (tol {})",
            b.tolerance()
        ),
        other => panic!("{other:?}"),
    }
}

/// The disc of radius 10 (one closed edge) pulled back 4: the disc of radius 6, 36 pi, the moved
/// circle alone. Pulled back 12 it folds.
#[test]
fn a_disc_pulled_back_is_a_smaller_disc() {
    let mut k = Kernel::default();
    let circle = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 360.0).unwrap());
    let b = create_planar_faces(&mut k, &[circle]).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [0.0, 10.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 4.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 36.0 * PI).abs() < 1e-6, "{a}");
    assert_eq!(out.edges.len(), 1);
    edge_at(&k, &out.brep, [0.0, 6.0, 0.0]);
    assert!(matches!(
        shrink_trim(&mut k, &b, f, &[e], 12.0),
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::Folds,
            ..
        })
    ));
    // pulled back 10, its radius, the circle closes to its centre: folds too, naming the longest
    // that builds: 10, less at most [`short_of`] (measured: 9.5e-6 short, the search's step)
    match shrink_trim(&mut k, &b, f, &[e], 10.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::Folds,
            distance: Some(l),
            ..
        }) => assert!(
            l < 10.0 && 10.0 - l <= short_of(b.tolerance(), 10.0),
            "{l} (tol {})",
            b.tolerance()
        ),
        other => panic!("{other:?}"),
    }
}

/// The square with its corner (20, 20) chamfered 2 (the chamfer from (20, 18) to (18, 20)), its
/// side x = 20 pulled back 5: x = 15 passes the chamfer (x 18 to 20) by, and is cut by the top
/// at (15, 20); the chamfer is cut away whole. 15 by 20 = 300, the four edges left each with
/// their new edge.
#[test]
fn a_side_pulled_back_past_a_chamfer_cuts_the_edge_beyond() {
    let mut k = Kernel::default();
    let b = create_planar_faces(
        &mut k,
        &[
            flat([0.0, 0.0], [20.0, 0.0]),
            flat([20.0, 0.0], [20.0, 18.0]),
            flat([20.0, 18.0], [18.0, 20.0]),
            flat([18.0, 20.0], [0.0, 20.0]),
            flat([0.0, 20.0], [0.0, 0.0]),
        ],
    )
    .unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [20.0, 9.0, 0.0]);
    let chamfer = edge_at(&k, &b, [19.0, 19.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 5.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 300.0).abs() < 1e-9, "{a}");
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 15.0, 20.0]),
        "{:?}",
        bounds(&out.brep)
    );
    assert_eq!(out.edges.len(), 4);
    assert!(out.edges.iter().all(|(o, _)| *o != chamfer));
    edge_at(&k, &out.brep, [15.0, 10.0, 0.0]);
    edge_at(&k, &out.brep, [7.5, 20.0, 0.0]);
}

/// The square with a hole of radius 2: about (5, 10), its side x = 20 pulled back 5 keeps the
/// hole: 300 - 4 pi. About (15, 10) (x 13 to 17), x = 15 crosses it, and x = 10 passes it whole
/// (the hole left outside the face): each refused as past the far side there, naming the
/// longest: 3 (x = 17, the hole's side), less at most [`short_of`].
#[test]
fn a_hole_is_kept_and_one_crossed_is_refused() {
    let mut k = Kernel::default();
    let sheet = |k: &mut Kernel, cx: f64| {
        let hole = Curve::from(create_arc(Point3::new(cx, 10.0, 0.0), 2.0, 0.0, 360.0).unwrap());
        let b = create_planar_faces(
            k,
            &[
                flat([0.0, 0.0], [20.0, 0.0]),
                flat([20.0, 0.0], [20.0, 20.0]),
                flat([20.0, 20.0], [0.0, 20.0]),
                flat([0.0, 20.0], [0.0, 0.0]),
                hole,
            ],
        )
        .unwrap();
        let f = *b.face_list().first().unwrap();
        (b, f)
    };
    let (b, f) = sheet(&mut k, 5.0);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 5.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - (300.0 - 4.0 * PI)).abs() < 1e-6, "{a}");
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 15.0, 20.0]),
        "{:?}",
        bounds(&out.brep)
    );
    let (b, f) = sheet(&mut k, 15.0);
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    for d in [5.0, 10.0] {
        match shrink_trim(&mut k, &b, f, &[e], d) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::PastFarSide,
                distance: Some(l),
                ..
            }) => assert!(
                l < 3.0 && 3.0 - l <= short_of(b.tolerance(), d),
                "{d}: {l} (tol {})",
                b.tolerance()
            ),
            other => panic!("{d}: {other:?}"),
        }
    }
}

/// The disc of radius 10 (one closed edge) with a hole of radius 2 about (5, 0) (x 3 to 7): its
/// circle pulled back 4 (radius 6) crosses the hole, pulled back 8 (radius 2) passes it whole.
/// Each refused as past the far side there, naming the longest: 3 (radius 7, the hole's far
/// side), less at most [`short_of`]. Pulled back 2 (radius 8) the hole is kept: 64 pi - 4 pi.
#[test]
fn a_disc_s_hole_crossed_or_passed_is_refused() {
    let mut k = Kernel::default();
    let circle = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 360.0).unwrap());
    let hole = Curve::from(create_arc(Point3::new(5.0, 0.0, 0.0), 2.0, 0.0, 360.0).unwrap());
    let b = create_planar_faces(&mut k, &[circle, hole]).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [0.0, 10.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 2.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 60.0 * PI).abs() < 1e-6, "{a}");
    for d in [4.0, 8.0] {
        match shrink_trim(&mut k, &b, f, &[e], d) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::PastFarSide,
                distance: Some(l),
                ..
            }) => assert!(
                l < 3.0 && 3.0 - l <= short_of(b.tolerance(), d),
                "{d}: {l} (tol {})",
                b.tolerance()
            ),
            other => panic!("{d}: {other:?}"),
        }
    }
}

/// The square turned over (its face facing -z, its loop clockwise about its normal), its side
/// x = 20 pulled back 5: the same 15 by 20 = 300, still facing -z.
#[test]
fn a_face_turned_over_is_pulled_back_the_same() {
    let mut k = Kernel::default();
    let (mut b, f) = square(&mut k);
    face_p1::turn_over(&k, &mut b, f).unwrap();
    b.refresh_cached_topology();
    let e = edge_at(&k, &b, [20.0, 10.0, 0.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 5.0).unwrap();
    assert!(
        near(bounds(&out.brep), [0.0, 0.0, 15.0, 20.0]),
        "{:?}",
        bounds(&out.brep)
    );
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 300.0).abs() < 1e-9, "{a}");
    assert_eq!(facing_z(&k, &mut b, f, [10.0, 10.0, 0.0]), -1.0);
    assert_eq!(
        facing_z(&k, &mut out.brep, out.face, [7.5, 10.0, 0.0]),
        -1.0
    );
}

/// Half the cone of radius 10 at z = 0 narrowing to 5 at z = 10, the whole of its box (u 0 to
/// 180 degrees, v 0 to 10), its ruling from (10, 0, 0) to (5, 0, 10) pulled back 3 round it.
/// Unrolled, the face is the annular sector between the radii `s_b` = 2 sqrt 125 (the apex to the
/// bottom: the generator is sqrt 125 long and the apex 10 above the top) and `s_t` = sqrt 125,
/// its ruling a radius of it; geodesics are straight lines there, so the moved ruling is the
/// line 3 from it. It crosses the bottom circle (the face narrowing inward from the bottom
/// corner: the geodesic square to the ruling there leaves the surface's box at once, found on
/// the surface continued) and misses the top one (the face widening inward from the top corner:
/// carried on along its geodesic to it, a new edge). Area: the half frustum, pi 15 sqrt 125 / 2,
/// less the strip 0 <= y <= 3 of the annulus, `strip(s_b, 3) - strip(s_t, 3)`.
#[test]
fn a_narrowing_half_cone_s_ruling_is_pulled_back_round_it() {
    let mut k = Kernel::default();
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(&k, &pl, 10.0, 5.0, 10.0, false, false).unwrap();
    c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 10.0))
        .unwrap();
    let (mut b, f) = face_on(
        &mut k,
        Surface::from(c),
        vec![
            (arc_at(0.0, 10.0), OrientType::Same),
            (line([-10.0, 0.0, 0.0], [-5.0, 0.0, 10.0]), OrientType::Same),
            (arc_at(10.0, 5.0), OrientType::Opposite),
            (line([5.0, 0.0, 10.0], [10.0, 0.0, 0.0]), OrientType::Same),
        ],
    );
    let whole = PI * 15.0 * 125.0_f64.sqrt() / 2.0;
    let a = area(&k, &mut b, f);
    assert!((a - whole).abs() < 1e-6 * whole, "{a} against {whole}");
    let e = edge_at(&k, &b, [7.5, 0.0, 5.0]);
    let (sb, st) = (2.0 * 125.0_f64.sqrt(), 125.0_f64.sqrt());
    let d = 3.0;
    let mut out = shrink_trim(&mut k, &b, f, &[e], d).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = whole - (strip(sb, d) - strip(st, d));
    assert!((a - want).abs() < 1e-5 * want, "{a} against {want}");
    // carried on to the top circle by one new edge; the bottom one crossed
    assert_eq!(out.added.len(), 1, "{:?}", out.added);
    // that edge is the moved ruling's, not a neighbour's
    let carried: Vec<_> = out.added.iter().map(|a| (e, *a)).collect();
    assert_eq!(out.run_on, carried);
}

/// A stop during the search for the longest (the kernel's fuel run out after the first
/// construction, the one that tells the refusal) is passed on as that stop, not taken as a
/// distance that does not build: the half cylinder's top pulled back its whole height, whose
/// geodesics poll the kernel's token.
#[test]
fn a_stop_in_the_search_is_passed_on() {
    use crate::kernel::CancelToken;
    let mut k = Kernel::default();
    let (b, f) = half_cylinder_face(&mut k);
    let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
    let count = CancelToken::after_polls(u64::MAX);
    k.set_cancel_token(count.clone());
    assert!(matches!(
        all_edges(&mut k, &b, f, &[top], 15.0, Proof::Now),
        Ok(Err((ExtendRefusal::PastFarSide, None)))
    ));
    let first = count.polls().unwrap();
    assert!(first > 0, "the construction polls the kernel's token");
    k.set_cancel_token(CancelToken::with_fuel(first + 1));
    match shrink_trim(&mut k, &b, f, &[top], 15.0) {
        Err(e) => assert!(e.is_out_of_fuel(), "{e:?}"),
        Ok(_) => panic!("built past the far side"),
    }
}

/// A fold in a plane knows its limit from the edge: the disc of radius 10 pulled back 12 folds from
/// 10 on, the radius of its rim, told by the step that refuses it to a 10^-7th part.
#[test]
fn a_fold_tells_the_distance_it_starts_at() {
    let mut k = Kernel::default();
    let circle = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 360.0).unwrap());
    let b = create_planar_faces(&mut k, &[circle]).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [0.0, 10.0, 0.0]);
    match all_edges(&mut k, &b, f, &[e], 12.0, Proof::Now) {
        Ok(Err((ExtendRefusal::Folds, Some(from)))) => {
            assert!((from - 10.0).abs() <= 2e-6, "{from}");
        }
        other => panic!("{:?}", other.map(|r| r.map(|_| ()))),
    }
}

/// So does a spline's. The parabola y = x^2 / 2 from (-4, 8) to (4, 8) (tightest at its vertex, on
/// a radius of 1), closed by the lines up to y = 10 and across: moved 1.5 into the face its bottom
/// folds, from 1 on. The longest pull-back named is just short of that.
#[test]
fn a_spline_s_fold_tells_the_radius_of_its_tightest_bend() {
    let mut k = Kernel::default();
    let points = [[-4.0, 8.0], [0.0, -8.0], [4.0, 8.0]].map(|[x, y]| CPoint::new(x, y, 0.0, 1.0));
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let bottom = BSplineCurve::from_data(3, 2, 5, 2, &points, &knots).unwrap();
    let outline = [
        Curve::from(bottom),
        flat([4.0, 8.0], [4.0, 10.0]),
        flat([4.0, 10.0], [-4.0, 10.0]),
        flat([-4.0, 10.0], [-4.0, 8.0]),
    ];
    let b = create_planar_faces(&mut k, &outline).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [0.0, 0.0, 0.0]);
    match all_edges(&mut k, &b, f, &[e], 1.5, Proof::Now) {
        Ok(Err((ExtendRefusal::Folds, Some(from)))) => {
            assert!((from - 1.0).abs() <= 2e-7, "{from}");
        }
        other => panic!("{:?}", other.map(|r| r.map(|_| ()))),
    }
}

/// The 10 by 10 square whose bottom and right side are one spline, its corner at the origin rounded
/// within 4e-10, far under the tolerance. Moved 2 into the face it folds round that corner, where
/// the two sides' offsets cross: refused as that. To its other side it folds nowhere.
#[test]
fn a_corner_rounded_far_under_the_tolerance_folds() {
    let mut k = Kernel::default();
    let l = 1e-10;
    // degree 4: along the bottom, round the corner, and up the side
    let long = 10.0 - 2.0 * l;
    let bottom = (0..4).map(|i| [-10.0 + long * f64::from(i) / 4.0, 0.0]);
    let corner = [[-2.0 * l, 0.0], [-l, 0.0], [0.0, 0.0], [0.0, l]];
    let side = (0..5).map(|i| [0.0, 2.0 * l + long * f64::from(i) / 4.0]);
    let points: Vec<CPoint> = bottom
        .chain(corner)
        .chain(side)
        .map(|[x, y]| CPoint::new(x, y, 0.0, 1.0))
        .collect();
    let knots = [vec![0.0; 5], vec![1.0; 4], vec![2.0; 4], vec![3.0; 5]].concat();
    let edge = Curve::from(BSplineCurve::from_data(3, 12, 17, 4, &points, &knots).unwrap());
    let ivl = edge.natural_interval();
    let from = |left: bool| folds_from(&k, &edge, &ivl, Vec3::Z, left, 2.0, TOL).unwrap();
    assert!(from(true).is_some_and(|d| d < 1e-5), "{:?}", from(true));
    assert_eq!(from(false), None);

    let outline = [
        edge.copy(&k).unwrap(),
        flat([0.0, 10.0], [-10.0, 10.0]),
        flat([-10.0, 10.0], [-10.0, 0.0]),
    ];
    let b = create_planar_faces(&mut k, &outline).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(&k, &b, [-5.0, 0.0, 0.0]);
    let made = all_edges(&mut k, &b, f, &[e], 2.0, Proof::Now);
    assert!(
        matches!(made, Ok(Err((ExtendRefusal::Folds, Some(_))))),
        "{:?}",
        made.map(|r| r.map(|_| ()))
    );
}

fn arc(x: f64, y: f64, r: f64, from: f64, to: f64) -> Curve {
    Curve::from(create_arc(Point3::new(x, y, 0.0), r, from, to).unwrap())
}

fn sheet_of(k: &mut Kernel, outline: &[Curve]) -> (Brep, FaceId) {
    let b = create_planar_faces(k, outline).unwrap();
    let f = *b.face_list().first().unwrap();
    (b, f)
}

/// The 20 by 20 square less its corner past (10, 10), its inner corner's two sides joined by
/// `corner` from (`x`, 10) to (`cx`, `y`), the column's side then x = `cx`: the edge y = 10 runs
/// from x = 20 to `x`.
fn l_sheet(k: &mut Kernel, x: f64, corner: Vec<Curve>, cx: f64, y: f64) -> (Brep, FaceId) {
    let mut outline = vec![
        flat([0.0, 0.0], [20.0, 0.0]),
        flat([20.0, 0.0], [20.0, 10.0]),
        flat([20.0, 10.0], [x, 10.0]),
    ];
    outline.extend(corner);
    outline.extend([
        flat([cx, y], [cx, 20.0]),
        flat([cx, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 0.0]),
    ]);
    sheet_of(k, &outline)
}

/// The area left when the edge through `at` is pulled back `d`.
fn left_by(k: &mut Kernel, (b, f): &(Brep, FaceId), at: [f64; 2], d: f64) -> f64 {
    let e = edge_at(k, b, [at[0], at[1], 0.0]);
    let mut out = shrink_trim(k, b, *f, &[e], d).unwrap();
    area(k, &mut out.brep, out.face)
}

/// Why pulling the edge through `at` back `d` is not supported; one that builds fails with its
/// area.
fn unsupported_at(k: &mut Kernel, (b, f): &(Brep, FaceId), at: [f64; 2], d: f64) -> &'static str {
    let e = edge_at(k, b, [at[0], at[1], 0.0]);
    match shrink_trim(k, b, *f, &[e], d) {
        Err(SolidError::Unsupported { reason, .. }) => reason,
        Err(e) => panic!("{at:?} by {d}: {e:?}"),
        Ok(mut out) => panic!("{at:?} by {d} built: {}", area(k, &mut out.brep, out.face)),
    }
}

/// The L, 300. Its edge y = 10 (x 10 to 20) pulled back 2 should leave 300 - 20 = 280, the column's
/// side x = 10 carried on down to y = 8. Cutting the next edge the moved one meets instead takes
/// the column above y = 8 away, 20 by 8 = 160: refused, at any distance; so is the column's side
/// x = 10, whose other neighbour y = 10 leaves the same corner away from it. The sides with only
/// outer corners still build: x = 20 by 2, 300 - 20 = 280, and y = 0 by 2, 300 - 40 = 260.
#[test]
fn an_edge_at_an_inner_corner_is_refused() {
    let mut k = Kernel::default();
    let s = l_sheet(&mut k, 10.0, vec![], 10.0, 10.0);
    for (at, d) in [
        ([15.0, 10.0], 2.0),
        ([15.0, 10.0], 0.5),
        ([15.0, 10.0], 25.0),
        ([10.0, 15.0], 2.0),
    ] {
        let why = unsupported_at(&mut k, &s, at, d);
        assert!(why.contains("inner corner"), "{at:?} by {d}: {why}");
    }
    for (at, want) in [([20.0, 5.0], 280.0), ([5.0, 0.0], 260.0)] {
        let a = left_by(&mut k, &s, at, 2.0);
        assert!((a - want).abs() < 1e-8, "{at:?}: {a}");
    }
}

/// The L with a short edge at its inner corner. A chamfer from (11, 10) to (10, 11) leaves the
/// corner away from the move: refused. A groove 1 wide and 1 deep (down x = 10 to y = 9, across to
/// x = 9, the column's side; 200 - 1 + 90 = 289) is cut by the edge pulled back 0.5, 289 - 5 = 284;
/// pulled back 2 the edge passes it, and the column's side past it leaves away from the move:
/// refused.
#[test]
fn an_inner_corner_past_a_short_edge_is_refused() {
    let mut k = Kernel::default();
    let edge = [15.0, 10.0];
    let chamfer = vec![flat([11.0, 10.0], [10.0, 11.0])];
    let s = l_sheet(&mut k, 11.0, chamfer, 10.0, 11.0);
    let why = unsupported_at(&mut k, &s, edge, 2.0);
    assert!(why.contains("inner corner"), "{why}");
    let groove = vec![
        flat([10.0, 10.0], [10.0, 9.0]),
        flat([10.0, 9.0], [9.0, 9.0]),
    ];
    let s = l_sheet(&mut k, 10.0, groove, 9.0, 9.0);
    let a = left_by(&mut k, &s, edge, 0.5);
    assert!((a - 284.0).abs() < 1e-8, "{a}");
    let why = unsupported_at(&mut k, &s, edge, 2.0);
    assert!(why.contains("inner corner"), "{why}");
}

/// The L with a round groove of radius 0.5 at its inner corner (from (10, 10) round to (9, 10)): the
/// edge is cut by it down to its bottom, 0.5, and past that it is refused as past the far side
/// there, naming the longest: the groove turns back up on its way, and would go with the column
/// past it.
#[test]
fn a_round_groove_at_an_inner_corner_is_met_up_to_its_bottom() {
    let mut k = Kernel::default();
    let groove = vec![arc(9.5, 10.0, 0.5, 180.0, 360.0)];
    let (b, f) = l_sheet(&mut k, 10.0, groove, 9.0, 10.0);
    let e = edge_at(&k, &b, [15.0, 10.0, 0.0]);
    match shrink_trim(&mut k, &b, f, &[e], 2.0) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance: Some(l),
            ..
        }) => assert!((l - 0.5).abs() < 1e-4, "{l}"),
        other => panic!("{other:?}"),
    }
}

/// An edge that runs on smoothly into the next one, which never meets the moved edge: the L's
/// inner corner rounded by a fillet of radius 1 (from (11, 10) up to (10, 11)), and the square's
/// side x = 20 in two halves, one picked. Taking the next edge along would take a column, or the
/// half not picked: refused.
#[test]
fn an_edge_that_runs_on_smoothly_past_the_move_is_refused() {
    let mut k = Kernel::default();
    let round = vec![arc(11.0, 11.0, 1.0, 180.0, 270.0)];
    let s = l_sheet(&mut k, 11.0, round, 10.0, 11.0);
    let why = unsupported_at(&mut k, &s, [15.0, 10.0], 2.0);
    assert!(why.contains("smoothly"), "{why}");
    let halves = [
        flat([0.0, 0.0], [20.0, 0.0]),
        flat([20.0, 0.0], [20.0, 10.0]),
        flat([20.0, 10.0], [20.0, 20.0]),
        flat([20.0, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 0.0]),
    ];
    let s = sheet_of(&mut k, &halves);
    let why = unsupported_at(&mut k, &s, [20.0, 5.0], 5.0);
    assert!(why.contains("smoothly"), "{why}");
}

/// The square with its corner (20, 20) rounded by radius 2 about (18, 18), 396 + pi: the side
/// x = 20 runs smoothly into a round that bends the way it moves, so it is cut. By 1, x = 19 cuts
/// the round: the strip goes, the integral of 18 + sqrt(4 - s^2) for s from 1 to 2, which is
/// 18 + 2 pi / 3 - sqrt(3) / 2. By 5 the round goes whole: 15 by 20 = 300.
#[test]
fn a_side_pulled_back_into_and_past_a_round_is_cut() {
    let mut k = Kernel::default();
    let outline = [
        flat([0.0, 0.0], [20.0, 0.0]),
        flat([20.0, 0.0], [20.0, 18.0]),
        arc(18.0, 18.0, 2.0, 0.0, 90.0),
        flat([18.0, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 0.0]),
    ];
    let s = sheet_of(&mut k, &outline);
    let a = left_by(&mut k, &s, [20.0, 9.0], 1.0);
    let want = 396.0 + PI - (18.0 + 2.0 * PI / 3.0 - 0.5 * 3.0_f64.sqrt());
    assert!((a - want).abs() < 1e-8, "{a} not {want}");
    let a = left_by(&mut k, &s, [20.0, 9.0], 5.0);
    assert!((a - 300.0).abs() < 1e-8, "{a}");
}

/// That round split in two arcs, at half way and a twentieth of a degree from either end (a piece
/// that leaves the side's line by less than the tolerance): cut and passed just as the whole one.
#[test]
fn a_side_pulled_back_into_and_past_a_split_round_is_cut() {
    let mut k = Kernel::default();
    for at in [0.05, 45.0, 89.95] {
        let outline = [
            flat([0.0, 0.0], [20.0, 0.0]),
            flat([20.0, 0.0], [20.0, 18.0]),
            arc(18.0, 18.0, 2.0, 0.0, at),
            arc(18.0, 18.0, 2.0, at, 90.0),
            flat([18.0, 20.0], [0.0, 20.0]),
            flat([0.0, 20.0], [0.0, 0.0]),
        ];
        let s = sheet_of(&mut k, &outline);
        assert_eq!(s.0.edge_list().len(), 6, "split at {at}");
        let a = left_by(&mut k, &s, [20.0, 9.0], 1.0);
        let want = 396.0 + PI - (18.0 + 2.0 * PI / 3.0 - 0.5 * 3.0_f64.sqrt());
        assert!((a - want).abs() < 1e-7, "split at {at}: {a} not {want}");
        let a = left_by(&mut k, &s, [20.0, 9.0], 5.0);
        assert!((a - 300.0).abs() < 1e-7, "split at {at}: {a}");
    }
}

/// The square with its two lower corners rounded by radius 3, 400 - 18 (1 - pi/4) = 382 + 4.5 pi.
/// Its side y = 0 (x 3 to 17) grown 2 ends square to itself at the rounds, 14 by 2 = 28 more.
/// Pulled back 2 again it passes those two square sides and meets each round where it starts: the
/// sheet it was, six edges.
#[test]
fn a_side_between_rounds_grown_then_pulled_back_is_the_sheet_again() {
    let mut k = Kernel::default();
    let outline = [
        flat([3.0, 0.0], [17.0, 0.0]),
        arc(17.0, 3.0, 3.0, 270.0, 360.0),
        flat([20.0, 3.0], [20.0, 20.0]),
        flat([20.0, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 3.0]),
        arc(3.0, 3.0, 3.0, 180.0, 270.0),
    ];
    let (b, f) = sheet_of(&mut k, &outline);
    let e = edge_at(&k, &b, [10.0, 0.0, 0.0]);
    let mut out = extend_trim(&mut k, &b, f, e, 2.0).unwrap();
    let whole = 382.0 + 4.5 * PI;
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - whole - 28.0).abs() < 1e-8, "{a}");
    let moved = edge_at(&k, &out.brep, [10.0, -2.0, 0.0]);
    let mut back = shrink_trim(&mut k, &out.brep, out.face, &[moved], 2.0).unwrap();
    let a = area(&k, &mut back.brep, back.face);
    assert!((a - whole).abs() < 1e-8, "{a} not {whole}");
    let r = bounds(&back.brep);
    assert!(near(r, [0.0, 0.0, 20.0, 20.0]), "{r:?}");
    assert_eq!(back.brep.edge_list().len(), 6);
    assert!(back.added.is_empty());
}

/// The edge y = 10 (x 20 to 10) runs smoothly into (10 - 10t, 10 - 2t^2 + 10t^3), which dips to
/// 0.012 below y = 10 and then rises to (0, 18): 100 + 100 + 10 (10/4 - 2/3). Pulled back 0.01 it
/// meets the dip at t = 0.1, (9, 9.99), and takes 0.1 + 10 (0.001 + 0.001/4 - 0.002/3) away;
/// by 0.1 it passes under the dip, 0.011852 deep (at t = 2/15): too far. A longest distance named
/// may pass the dip by the sheet's tolerance, 1e-5, within which the two curves still meet; none is
/// where the search comes to distances whose first crossing is not found
/// ([`the_first_crossing_of_a_dip_is_cut_or_refused`]).
#[test]
fn a_smooth_neighbour_met_in_a_shallow_dip_is_cut_there() {
    let mut k = Kernel::default();
    let dip = [
        [10.0, 10.0],
        [20.0 / 3.0, 10.0],
        [10.0 / 3.0, 28.0 / 3.0],
        [0.0, 18.0],
    ]
    .map(|q| Point3::new(q[0], q[1], 0.0));
    let outline = [
        flat([0.0, 0.0], [20.0, 0.0]),
        flat([20.0, 0.0], [20.0, 10.0]),
        flat([20.0, 10.0], [10.0, 10.0]),
        Curve::from(crate::primitive::api_curves::create_curve(&dip).unwrap()),
        flat([0.0, 18.0], [0.0, 0.0]),
    ];
    let s = sheet_of(&mut k, &outline);
    let a = left_by(&mut k, &s, [15.0, 10.0], 0.01);
    let want = 200.0 + 55.0 / 3.0 - (0.1 + 10.0 * (0.001 + 0.001 / 4.0 - 0.002 / 3.0));
    assert!((a - want).abs() < 1e-6, "{a} not {want}");
    let e = edge_at(&k, &s.0, [15.0, 10.0, 0.0]);
    match shrink_trim(&mut k, &s.0, s.1, &[e], 0.1) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance,
            ..
        }) => assert!(
            distance.is_none_or(|l| l < 0.011_852 + 1e-5 && l > 0.0118),
            "{distance:?}"
        ),
        other => panic!("{other:?}"),
    }
}

/// The sheet of [`a_smooth_neighbour_met_in_a_shallow_dip_is_cut_there`], pulled back by
/// d = 2a^2 - 10a^3: the line y = 10 - d crosses the cubic at t = a, and, 2t^2 - 10t^3 - d being
/// -(t - a)(10t^2 + (10a - 2)t + a(10a - 2)), again on the dip's far side at the positive root of
/// that quadratic. The sheet is cut at the first: 10d and 10(da - 2a^3/3 + 10a^4/4) are taken away.
/// Where the intersection gives the second alone it is refused as that, not cut there and not as
/// too far. From a = 0.1 on both are found.
#[test]
fn the_first_crossing_of_a_dip_is_cut_or_refused() {
    let mut k = Kernel::default();
    for mirrored in [false, true] {
        let s = beside_a_cubic(&mut k, [0.0, -2.0, 10.0], mirrored);
        let at = [if mirrored { -15.0 } else { 15.0 }, 10.0];
        let e = edge_at(&k, &s.0, [at[0], at[1], 0.0]);
        let tol = s.0.tolerance();
        let loops = loops_of(&k, &s.0, s.1).unwrap();
        let cubic = loops[0]
            .iter()
            .find(|u| !is_straight(&u.curve, tol).unwrap())
            .unwrap();
        for (a, second) in [
            (0.05, (1.5 + 5.25_f64.sqrt()) / 20.0),
            (0.09, (1.1 + 5.17_f64.sqrt()) / 20.0),
            (0.1, (1.0 + 5.0_f64.sqrt()) / 20.0),
            (0.12, (0.8 + 4.48_f64.sqrt()) / 20.0),
        ] {
            let d = 2.0 * a * a - 10.0 * a * a * a;
            let line = flat([-60.0, 10.0 - d], [60.0, 10.0 - d]);
            let found = meetings(&k, &cubic.curve, &line, tol).unwrap();
            let x = |t: f64| (10.0 - 10.0 * t) * if mirrored { -1.0 } else { 1.0 };
            let has = |t: f64| found.iter().any(|m| (m.0.x - x(t)).abs() < 1e-6);
            assert!(has(second), "{a} {mirrored}: {found:?}");
            assert!(has(a) || a < 0.1, "{a} {mirrored}: {found:?}");
            let gone = 10.0 * d + 10.0 * (d * a - 2.0 * a * a * a / 3.0 + 2.5 * a * a * a * a);
            match shrink_trim(&mut k, &s.0, s.1, &[e], d) {
                Ok(mut out) => {
                    let left = area(&k, &mut out.brep, out.face);
                    let want = 200.0 + 55.0 / 3.0 - gone;
                    assert!(
                        (left - want).abs() < 1e-6,
                        "{a} {mirrored}: {left} not {want}"
                    );
                }
                Err(SolidError::Unsupported { reason, .. }) => {
                    assert!(reason == NOT_MET && !has(a), "{a} {mirrored}: {reason}");
                }
                Err(e) => panic!("{a} {mirrored}: {e:?}"),
            }
        }
    }
}

/// An inner corner on a curved face: the half cylinder with its quarter past (0, 10) above z = 7
/// missing toward (10, 0), an L round it. Its arc z = 7 ends at the inner corner (0, 10, 7), where
/// the ruling up leaves away from the move: refused.
#[test]
fn an_arc_at_an_inner_corner_of_a_cylinder_is_refused() {
    let mut k = Kernel::default();
    let surface = half_cylinder(&k);
    let part = |h: f64, from: f64, to: f64| {
        Curve::from(create_arc(Point3::new(0.0, 0.0, h), 10.0, from, to).unwrap())
    };
    let curves = vec![
        (arc_at(0.0, 10.0), OrientType::Same),
        (
            line([-10.0, 0.0, 0.0], [-10.0, 0.0, 15.0]),
            OrientType::Same,
        ),
        (part(15.0, 90.0, 180.0), OrientType::Opposite),
        (line([0.0, 10.0, 15.0], [0.0, 10.0, 7.0]), OrientType::Same),
        (part(7.0, 0.0, 90.0), OrientType::Opposite),
        (line([10.0, 0.0, 7.0], [10.0, 0.0, 0.0]), OrientType::Same),
    ];
    let (b, f) = face_on(&mut k, surface, curves);
    let c = 10.0 * det::cos(PI / 4.0);
    let e = edge_at(&k, &b, [c, c, 7.0]);
    match shrink_trim(&mut k, &b, f, &[e], 2.0) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(reason.contains("inner corner"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

/// Half a tube of radius 10, 400 high, cut at a slant by z = 400 + 0.3 y: its rim is half the
/// ellipse of semiaxes 10 and sqrt(109), unrolled z = 400 + 3 sin(s / 10), which meets both rulings
/// at the slope 0.3. Pulled back 1 the moved edge is short of either ruling and carried on to it,
/// 0.3 along its own line. With a = atan(0.3) the strip's area is the edge's length, less a for its
/// turn of 2 a, and 0.3 / 2 more at either end. A geodesic as long as the face's outline would
/// run 80 radians round: the edge is carried on only until it meets the ruling. The same at 1/100
/// and 100 times its size.
#[test]
fn a_slanted_end_of_a_tall_half_tube_is_pulled_back() {
    let mut k = Kernel::default();
    // the ellipse's half: the mean over even steps of a period is the integral's to rounding
    let long: f64 = (0..64)
        .map(|i| {
            let c = det::cos(f64::from(i) * PI / 32.0);
            (100.0 + 9.0 * c * c).sqrt()
        })
        .sum::<f64>()
        * (PI / 64.0);
    let want = long - det::atan2(0.3, 1.0) + 0.3;
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    for s in [1.0, 0.01, 100.0] {
        let (r, h) = (10.0 * s, 400.0 * s);
        let mut c = Cone::create_canonical(&k, &pl, r, r, 410.0 * s, false, false).unwrap();
        c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 410.0 * s))
            .unwrap();
        let heights = [
            400.0, 403.0, 403.0, 403.0, 400.0, 397.0, 397.0, 397.0, 400.0,
        ];
        let mut rim = seam::round_scaled(heights, s);
        // its first two quarters
        rim.trim(&k, &mut Extent1d::from_raw(0.0, 2.0), TrimMode::Silent)
            .unwrap();
        let curves = vec![
            (arc_at(0.0, r), OrientType::Same),
            (line([-r, 0.0, 0.0], [-r, 0.0, h]), OrientType::Same),
            (rim, OrientType::Opposite),
            (line([r, 0.0, h], [r, 0.0, 0.0]), OrientType::Same),
        ];
        let (mut b, f) = face_on(&mut k, Surface::from(c), curves);
        let whole = area(&k, &mut b, f);
        let e = edge_at(&k, &b, [0.0, r, 403.0 * s]);
        let mut out = shrink_trim(&mut k, &b, f, &[e], s).unwrap_or_else(|e| panic!("{s}: {e:?}"));
        assert_eq!((out.added.len(), out.run_on.len()), (2, 2), "{s}");
        let lost = (whole - area(&k, &mut out.brep, out.face)) / (s * s);
        // (0.0085 is what the two corrections come to; the edge is good to a tenth of the
        // tolerance, over the 0.3 it is long at 1/100 of the size)
        assert!((lost - want).abs() < 2e-3, "{s}: {lost} against {want}");
    }
}

/// Where a plane edge's offset is made span by span ([`breaks_at`]): where the edge runs from a line
/// into an arc, and where a line in two spans changes its pace; not between a circle's rational
/// quarters, nor in a line at one pace.
#[test]
fn an_edge_breaks_where_its_pace_or_bend_jumps() {
    let k = Kernel::default();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let two = |net: [[f64; 3]; 5]| {
        let net: Vec<CPoint> = net
            .iter()
            .map(|&[x, y, w]| CPoint {
                x: x * w,
                y: y * w,
                z: 0.0,
                w,
            })
            .collect();
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        Curve::from(BSplineCurve::from_data(3, 4, 7, 2, &net, &knots).unwrap())
    };
    // a line and a quarter of radius 5 it runs into, at one pace (10 w either side of the knot)
    let bend = |s: f64| {
        two([
            [-10.0 * w * s, 0.0, 1.0],
            [-5.0 * w * s, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            [5.0 * s, 0.0, w],
            [5.0 * s, 5.0 * s, 1.0],
        ])
    };
    let straight = |mid: f64, end: f64| {
        two([
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [2.0, 0.0, 1.0],
            [mid, 0.0, 1.0],
            [end, 0.0, 1.0],
        ])
    };
    for s in [0.01, 1.0, 100.0] {
        assert!(breaks_at(&k, &bend(s), 1.0, s).unwrap(), "{s}");
        let circle = seam::round_scaled([5.0; 9], s);
        for t in [1.0, 2.0, 3.0] {
            assert!(!breaks_at(&k, &circle, t, s).unwrap(), "{s} {t}");
        }
    }
    assert!(breaks_at(&k, &straight(4.0, 6.0), 1.0, 1.0).unwrap());
    assert!(!breaks_at(&k, &straight(3.0, 4.0), 1.0, 1.0).unwrap());
}

/// Three hundred degrees of the cylinder (R 10, 15 high), its ruling x = 10 pulled back 35 along
/// its arcs, 200.5 degrees: past half a turn, where the straight line from the corner to the moved
/// edge points back out of the face, the corner is still an outer one and the arcs are cut. Each
/// is 50 pi / 3 - 35 long: area (50 pi / 3 - 35) 15.
#[test]
fn a_ruling_pulled_back_past_half_a_turn_is_cut_by_its_arcs() {
    let mut k = Kernel::default();
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(&k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
    c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 300.0, 20.0))
        .unwrap();
    let round =
        |h: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, h), 10.0, 0.0, 300.0).unwrap());
    let (x, y) = (5.0, -10.0 * det::sin(PI / 3.0));
    let curves = vec![
        (round(0.0), OrientType::Same),
        (line([x, y, 0.0], [x, y, 15.0]), OrientType::Same),
        (round(15.0), OrientType::Opposite),
        (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
    ];
    let (b, f) = face_on(&mut k, Surface::from(c), curves);
    let e = edge_at(&k, &b, [10.0, 0.0, 7.0]);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 35.0).unwrap();
    let want = (50.0 * PI / 3.0 - 35.0) * 15.0;
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - want).abs() < 1e-5 * want, "{a} against {want}");
}

/// A sheet with the corners (0, 0), (20, 0), (20, 10) and (10, 10), the cubic x = 10 - 10t,
/// y = 10 + `y`[0] t + `y`[1] t^2 + `y`[2] t^3 on from there to x = 0, and the side x = 0; or its mirror
/// image in x = 0, where the edge y = 10 is reached from the other side.
fn beside_a_cubic(k: &mut Kernel, [a, b, c]: [f64; 3], mirrored: bool) -> (Brep, FaceId) {
    let side = if mirrored { -1.0 } else { 1.0 };
    let line = |p: [f64; 2], q: [f64; 2]| flat([side * p[0], p[1]], [side * q[0], q[1]]);
    let end = 10.0 + a + b + c;
    // its Bezier points from its coefficients
    let points = [
        [10.0, 10.0],
        [20.0 / 3.0, 10.0 + a / 3.0],
        [10.0 / 3.0, 10.0 + 2.0 * a / 3.0 + b / 3.0],
        [0.0, end],
    ]
    .map(|q| Point3::new(side * q[0], q[1], 0.0));
    let outline = vec![
        line([0.0, 0.0], [20.0, 0.0]),
        line([20.0, 0.0], [20.0, 10.0]),
        line([20.0, 10.0], [10.0, 10.0]),
        Curve::from(crate::primitive::api_curves::create_curve(&points).unwrap()),
        line([0.0, end], [0.0, 0.0]),
    ];
    sheet_of(k, &outline)
}

/// The next edge dips and comes back up, a lobe of the sheet under it past the dip: the edge
/// y = 10 can be pulled back to the dip, not past it, where the lobe would go with the strip.
/// y = 10 - 11.2t + 61t^2 - 50t^3 is least at t = (122 - sqrt(8164)) / 300 = 0.105484, 0.561367 down,
/// between two quarters of its span, where it is read nowhere below its end, 9.8. y = 10 - 5.4t +
/// 31.5t^2 - 30t^3 is 0.255 down at t = 0.1, 1.62 up at 0.6, and ends at 6.1: pulled back 1 the edge
/// meets it again beyond the lobe. Pulled back 0.1 each is cut before its dip: the area is the
/// integral's.
#[test]
fn an_edge_is_pulled_back_to_the_dip_of_the_next_one_not_past_it() {
    let mut k = Kernel::default();
    for (y, dip, left) in [
        ([-11.2, 61.0, -50.0], 0.561_367, 221.328_713_581_5),
        ([-5.4, 31.5, -30.0], 0.255, 201.989_949_125_6),
    ] {
        for mirrored in [false, true] {
            let s = beside_a_cubic(&mut k, y, mirrored);
            let at = [if mirrored { -15.0 } else { 15.0 }, 10.0];
            let a = left_by(&mut k, &s, at, 0.1);
            assert!((a - left).abs() < 1e-6, "{y:?} {mirrored}: {a} not {left}");
            let e = edge_at(&k, &s.0, [at[0], at[1], 0.0]);
            // (within the sheet's tolerance of the dip the two still meet)
            let tol = s.0.tolerance();
            match shrink_trim(&mut k, &s.0, s.1, &[e], 1.0) {
                Err(SolidError::ExtendRefused {
                    refusal: ExtendRefusal::PastFarSide,
                    distance: Some(l),
                    ..
                }) => assert!(
                    l < dip + 2.0 * tol && dip - l < 1e-6 + short_of(tol, 1.0),
                    "{y:?} {mirrored}: {l}"
                ),
                other => panic!("{y:?} {mirrored}: {:?}", other.map(|_| ())),
            }
        }
    }
}

/// The next edge starts along the edge y = 10 and swings up before it goes down: y = 10 + 0.42t^2 -
/// 8.4t^3 is 1.56e-4 up at t = 1/30, fifteen of the sheet's tolerances. Pulled back 5 the edge meets it
/// at t = 0.858, and at a sixteenth of the way there, the first point it is read at, it is down. What lies under it above y = 10 would go with the strip: refused, as an
/// edge that runs on smoothly into one that bends away is.
#[test]
fn a_smooth_neighbour_that_first_swings_away_is_refused() {
    let mut k = Kernel::default();
    for mirrored in [false, true] {
        let s = beside_a_cubic(&mut k, [0.0, 0.42, -8.4], mirrored);
        let at = [if mirrored { -15.0 } else { 15.0 }, 10.0];
        let why = unsupported_at(&mut k, &s, at, 5.0);
        assert!(why.contains("smoothly"), "{why}");
    }
}

/// A round that leans away from the side it follows by an angle of 0.008, as one drawn a little off
/// does, and so rises 6.4e-5 over the side's line before it falls: it is the corner, not a lobe. The
/// side from (20.144, 0) to (20, 18) pulled back 5 passes it: x = 20.144 - 0.008y - 5 sqrt(1.000064) for
/// y from 0 to 20 is left, 401.28 - 100 sqrt(1.000064).
#[test]
fn a_round_a_little_off_its_side_is_passed() {
    let mut k = Kernel::default();
    let outline = vec![
        flat([0.0, 0.0], [20.144, 0.0]),
        flat([20.144, 0.0], [20.0, 18.0]),
        arc(18.0, 18.0, 2.0, 0.0, 90.0),
        flat([18.0, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 0.0]),
    ];
    let s = sheet_of(&mut k, &outline);
    let a = left_by(&mut k, &s, [20.072, 9.0], 5.0);
    let want = 401.28 - 100.0 * 1.000_064_f64.sqrt();
    assert!((a - want).abs() < 1e-8, "{a} not {want}");
}

/// Heights along y of the cubic with y at 0, -11.2 / 3, 38.6 / 3, -0.2 (the dip of
/// [`an_edge_is_pulled_back_to_the_dip_of_the_next_one_not_past_it`]), least at -0.561367: told to a
/// quarter of the tolerance either side of that, and run either way.
#[test]
fn a_dip_between_the_points_read_is_told() {
    let k = Kernel::default();
    let points = [0.0, -11.2 / 3.0, 38.6 / 3.0, -0.2]
        .iter()
        .zip([0.0, 1.0, 2.0, 3.0])
        .map(|(y, x)| Point3::new(x, *y, 0.0))
        .collect::<Vec<_>>();
    let c = Curve::from(crate::primitive::api_curves::create_curve(&points).unwrap());
    let ivl = c.natural_interval();
    let down = |y: f64| (Point3::new(0.0, y, 0.0), -Vec3::Y);
    for (from, past) in [(-0.561, true), (-0.562, false), (-0.2, true)] {
        let got = rises_past(&k, &c, &ivl, down(from), 1e-5).unwrap();
        assert_eq!(got, past, "{from}");
    }
    let (lo, hi) = (ivl.min(), ivl.max());
    let at = |s: f64| lo + (hi - lo) * s;
    // to before the dip, and past it; from the far end the lobe comes first, then the dip
    for (over, from, later, back) in [
        ([lo, at(0.1)], 0.0, false, false),
        ([lo, at(0.12)], 0.0, false, true),
        ([hi, at(0.12)], -0.2, false, false),
        ([hi, lo], -0.2, false, true),
        ([at(0.3), at(0.7)], 0.0, false, false),
        ([at(0.3), at(0.7)], 0.0, true, true),
    ] {
        let got = comes_back(&k, &c, over, down(from), later, 1e-5).unwrap();
        assert_eq!(got, back, "{over:?} {later}");
    }
}
