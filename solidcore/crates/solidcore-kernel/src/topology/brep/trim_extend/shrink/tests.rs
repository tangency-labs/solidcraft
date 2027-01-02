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
    // a loop of two edges, the diameter cut by the smaller arc at both its ends: the half disc
    // of radius 6, 18 pi
    let mut out = shrink_trim(&mut k, &b, f, &[e], 4.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 18.0 * PI).abs() < 1e-6, "{a}");
    assert!(
        near(bounds(&out.brep), [-6.0, 0.0, 6.0, 0.0]),
        "{:?}",
        bounds(&out.brep)
    );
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
        all_runs(&mut k, &b, f, &[vec![top]], 15.0, Way::IntoFace, Proof::Now),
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
    match all_runs(&mut k, &b, f, &[vec![e]], 12.0, Way::IntoFace, Proof::Now) {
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
    match all_runs(&mut k, &b, f, &[vec![e]], 1.5, Way::IntoFace, Proof::Now) {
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
    let made = all_runs(&mut k, &b, f, &[vec![e]], 2.0, Way::IntoFace, Proof::Now);
    assert!(
        matches!(made, Ok(Err((ExtendRefusal::Folds, Some(_))))),
        "{:?}",
        made.map(|r| r.map(|_| ()))
    );
}

/// The rectangle from (x0, y0) to (x1, y1)'s sides.
fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Curve> {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// The sides of the polygon through `p`.
fn polygon(p: &[[f64; 2]]) -> Vec<Curve> {
    p.iter()
        .zip(p.iter().cycle().skip(1))
        .map(|(&a, &z)| flat(a, z))
        .collect()
}

/// The arc about (x, y) of radius `r` from `from` to `to` degrees.
fn arc(x: f64, y: f64, r: f64, from: f64, to: f64) -> Curve {
    Curve::from(create_arc(Point3::new(x, y, 0.0), r, from, to).unwrap())
}

/// The planar face bounded by `outline` with the holes `holes` cut from it.
fn holed(k: &mut Kernel, outline: Vec<Curve>, holes: Vec<Vec<Curve>>) -> (Brep, FaceId) {
    let all: Vec<Curve> = outline
        .into_iter()
        .chain(holes.into_iter().flatten())
        .collect();
    let b = create_planar_faces(k, &all).unwrap();
    let f = *b.face_list().first().unwrap();
    (b, f)
}

/// The edges of `b` through the points `at` of z = 0.
fn edges_at(k: &Kernel, b: &Brep, at: &[[f64; 2]]) -> Vec<EdgeId> {
    at.iter()
        .map(|p| edge_at(k, b, [p[0], p[1], 0.0]))
        .collect()
}

/// The area of the face once its edges through `at` moved `d`: into the hole they bound for a
/// positive `d`, into the face for a negative one; and how many edges were added.
fn moved(k: &mut Kernel, (b, f): &(Brep, FaceId), at: &[[f64; 2]], d: f64) -> (f64, usize) {
    let e = edges_at(k, b, at);
    let mut out = if d > 0.0 {
        extend_hole_trim(k, b, *f, &e, d)
    } else {
        shrink_trim(k, b, *f, &e, -d)
    }
    .unwrap_or_else(|e| panic!("{at:?} by {d}: {e:?}"));
    for e in &e {
        assert!(out.edges.iter().any(|(old, _)| old == e), "{at:?} by {d}");
    }
    (area(k, &mut out.brep, out.face), out.added.len())
}

/// The refusal of the same move: its kind and the longest distance that builds.
fn refused(
    k: &mut Kernel,
    (b, f): &(Brep, FaceId),
    at: &[[f64; 2]],
    d: f64,
) -> (ExtendRefusal, Option<f64>) {
    let e = edges_at(k, b, at);
    let out = if d > 0.0 {
        extend_hole_trim(k, b, *f, &e, d)
    } else {
        shrink_trim(k, b, *f, &e, -d)
    };
    match out {
        Err(SolidError::ExtendRefused {
            refusal, distance, ..
        }) => (refusal, distance),
        other => panic!("{at:?} by {d}: {other:?}"),
    }
}

/// `l` is the limit `want` less at most [`short_of`] for a request of `d` on a body [`holed`]
/// makes, whose tolerance is the kernel's own for its default model size, 1e-5 ([`TOL`] is that of
/// the bodies [`face_on`] makes).
fn just_short(l: Option<f64>, want: f64, d: f64) -> bool {
    l.is_some_and(|l| l < want + 1e-9 && want - l <= short_of(1e-5, d.abs()))
}

/// #34038's sheet: 20 by 20 with a hole of radius 5 about (10, 10), one closed edge. Moved 2 into
/// the hole its radius is 3, 400 - 9 pi; moved 2 into the face it is 7, 400 - 49 pi. The moved
/// edge is the circle itself: it passes through (13, 10), (17, 10).
#[test]
fn a_round_hole_is_shrunk_and_grown() {
    let mut k = Kernel::default();
    let hole = vec![arc(10.0, 10.0, 5.0, 0.0, 360.0)];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    for (d, r) in [(2.0, 3.0), (-2.0, 7.0)] {
        let (a, added) = moved(&mut k, &s, &[[15.0, 10.0]], d);
        assert!((a - (400.0 - r * r * PI)).abs() < 1e-6, "{d}: {a}");
        assert_eq!(added, 0);
        let e = edges_at(&k, &s.0, &[[15.0, 10.0]]);
        let out = if d > 0.0 {
            extend_hole_trim(&mut k, &s.0, s.1, &e, d)
        } else {
            shrink_trim(&mut k, &s.0, s.1, &e, -d)
        }
        .unwrap();
        edge_at(&k, &out.brep, [10.0 + r, 10.0, 0.0]);
    }
}

/// The same hole in two arcs, as an import has it: both picked, they move as one circle (the
/// corners smooth, end to end). The upper one alone, 2 in or out, would leave the lower one where
/// it was: refused, saying to pick it too.
#[test]
fn a_round_hole_of_two_arcs_moves_whole() {
    let mut k = Kernel::default();
    let hole = vec![
        arc(10.0, 10.0, 5.0, 0.0, 180.0),
        arc(10.0, 10.0, 5.0, 180.0, 360.0),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let both = [[10.0, 15.0], [10.0, 5.0]];
    for (d, r) in [(2.0, 3.0), (-2.0, 7.0)] {
        let (a, added) = moved(&mut k, &s, &both, d);
        assert!((a - (400.0 - r * r * PI)).abs() < 1e-6, "{d}: {a}");
        assert_eq!(added, 0);
    }
    let one = edges_at(&k, &s.0, &both[..1]);
    for out in [
        shrink_trim(&mut k, &s.0, s.1, &one, 2.0),
        extend_hole_trim(&mut k, &s.0, s.1, &one, 2.0),
    ] {
        match out {
            Err(SolidError::Unsupported { reason, .. }) => {
                assert!(reason.contains("pick the others too"), "{reason}");
            }
            Err(e) => panic!("{e:?}"),
            Ok(_) => panic!("half a circle moved"),
        }
    }
}

/// A square hole of side 10 in the 20 square (100 of 400 cut out). Its side x = 15 moved 2 into
/// it, the sides next to it cut: 8 by 10, 320 left; moved 2 into the face, they are carried on
/// (lengthened, no edge added): 12 by 10, 280. The whole loop: 6 by 6, 364, and 14 by 14, its
/// corners sharp, 204.
#[test]
fn a_square_hole_moves_by_a_side_or_whole() {
    let mut k = Kernel::default();
    let s = holed(
        &mut k,
        rectangle(0.0, 0.0, 20.0, 20.0),
        vec![rectangle(5.0, 5.0, 15.0, 15.0)],
    );
    let side = [[15.0, 10.0]];
    let whole = [[15.0, 10.0], [10.0, 5.0], [5.0, 10.0], [10.0, 15.0]];
    for (at, d, want) in [
        (&side[..], 2.0, 320.0),
        (&side[..], -2.0, 280.0),
        (&whole[..], 2.0, 364.0),
        (&whole[..], -2.0, 204.0),
    ] {
        let (a, added) = moved(&mut k, &s, at, d);
        assert!((a - want).abs() < 1e-8, "{at:?} by {d}: {a}");
        assert_eq!(added, 0, "{at:?} by {d}");
    }
    // closed: the side reaches the one across it at 10, the whole loop its middle at 5
    let (why, l) = refused(&mut k, &s, &side, 11.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(just_short(l, 10.0, 11.0), "{l:?}");
    let (why, l) = refused(&mut k, &s, &whole, 7.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(just_short(l, 5.0, 7.0), "{l:?}");
    // grown to the outline, 5 away
    let (why, l) = refused(&mut k, &s, &whole, -6.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(just_short(l, 5.0, 6.0), "{l:?}");
}

/// A round hole moved its radius, 5, or more into itself closes: its offset folds, the longest
/// named 5.
#[test]
fn a_round_hole_closed_is_refused() {
    let mut k = Kernel::default();
    let hole = vec![arc(10.0, 10.0, 5.0, 0.0, 360.0)];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    for d in [5.0, 8.0] {
        let (why, l) = refused(&mut k, &s, &[[15.0, 10.0]], d);
        assert_eq!(why, ExtendRefusal::Folds, "{d}");
        assert!(l.is_some_and(|l| l < 5.0 && 5.0 - l < 1e-4), "{d}: {l:?}");
    }
}

/// A hole of two edges, the upper half of the circle of radius 5 about (10, 10) and its diameter
/// y = 10 (12.5 pi). The diameter moved 2 into it is cut by the arc at both ends: the circle's
/// segment above y = 12, 25 acos(2/5) - 2 sqrt 21. Moved 2 into the face, the arc is carried on
/// down its tangents x = 5 and x = 15, two edges added: 12.5 pi + 20. Both edges 2 in: the
/// segment of the circle of radius 3 above y = 12, 9 acos(2/3) - 2 sqrt 5; 2 out: the half
/// circle of radius 7 carried down 2, 24.5 pi + 28.
#[test]
fn a_hole_of_an_arc_and_its_chord() {
    let mut k = Kernel::default();
    let hole = vec![
        arc(10.0, 10.0, 5.0, 0.0, 180.0),
        flat([5.0, 10.0], [15.0, 10.0]),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let chord = [[10.0, 10.0]];
    let both = [[10.0, 10.0], [10.0, 15.0]];
    let segment = |r: f64, h: f64| r * r * det::acos(h / r) - h * (r * r - h * h).sqrt();
    for (at, d, want, more) in [
        (&chord[..], 2.0, segment(5.0, 2.0), 0),
        (&chord[..], -2.0, 12.5 * PI + 20.0, 2),
        (&both[..], 2.0, segment(3.0, 2.0), 0),
        (&both[..], -2.0, 24.5 * PI + 28.0, 2),
    ] {
        let (a, added) = moved(&mut k, &s, at, d);
        assert!((a - (400.0 - want)).abs() < 1e-6, "{at:?} by {d}: {a}");
        assert_eq!(added, more, "{at:?} by {d}");
    }
    // the two edges added carry the arc on, not the diameter that moved
    let e = edges_at(&k, &s.0, &chord);
    let out = shrink_trim(&mut k, &s.0, s.1, &e, 2.0).unwrap();
    assert_eq!((out.added.len(), out.run_on.len()), (2, 0));
}

/// The same half disc, both edges moved 3 in: the arc (radius 2) tops out at y = 12, below the
/// diameter at y = 13, so they have passed one another. They do from 2.5, where the diameter
/// touches the arc's top.
#[test]
fn a_hole_whose_moved_edges_pass_one_another_is_refused() {
    let mut k = Kernel::default();
    let hole = vec![
        arc(10.0, 10.0, 5.0, 0.0, 180.0),
        flat([5.0, 10.0], [15.0, 10.0]),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let (why, l) = refused(&mut k, &s, &[[10.0, 10.0], [10.0, 15.0]], 3.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(l.is_some_and(|l| l < 2.5 && 2.5 - l < 1e-4), "{l:?}");
}

/// Corners the moved edge meets far from where it was. A round hole of radius 5 with a flat 0.6
/// long, the flat moved 1 in: the circle is met 3 either side, ten times the flat's length: the
/// circle less its cap past h = sqrt(25 - 0.09) - 1. And the hole (0, 0), (10, 0), (20, 0.4),
/// (10, 10), whose side y = 0 moved 0.3 out runs from (-0.3, -0.3) to (2.5, -0.3), the next side
/// carried back 7.5 along at 1 in 25: 101.92. The two sides beside it cross at y = -5/12, the
/// farthest it moves.
#[test]
fn a_corner_met_far_from_the_edge() {
    let mut k = Kernel::default();
    let half = det::asin(0.06) * 180.0 / PI;
    let x = 24.91_f64.sqrt();
    let hole = vec![
        arc(10.0, 10.0, 5.0, half, 360.0 - half),
        flat([10.0 + x, 9.7], [10.0 + x, 10.3]),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let (a, _) = moved(&mut k, &s, &[[10.0 + x, 10.0]], 1.0);
    let h = x - 1.0;
    let cap = 25.0 * det::acos(h / 5.0) - h * (25.0 - h * h).sqrt();
    assert!((a - (400.0 - 25.0 * PI + cap)).abs() < 1e-6, "{a}");

    let hole = polygon(&[[0.0, 0.0], [10.0, 0.0], [20.0, 0.4], [10.0, 10.0]]);
    let s = holed(&mut k, rectangle(-10.0, -10.0, 30.0, 30.0), vec![hole]);
    let side = [[5.0, 0.0]];
    let (a, added) = moved(&mut k, &s, &side, -0.3);
    assert!((a - (1600.0 - 101.92)).abs() < 1e-6, "{a}");
    assert_eq!(added, 0);
    let (why, l) = refused(&mut k, &s, &side, -3.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(
        l.is_some_and(|l| l < 5.0 / 12.0 && 5.0 / 12.0 - l < 1e-4),
        "{l:?}"
    );
}

/// A hole between the parabola y = x^2 / 2 (radius of curvature 1 at its vertex, its tightest)
/// and the chord y = 8. The parabola moved 2 into it folds round its vertex: refused, the longest
/// short of 1, where the fold starts. Moved out it never folds.
#[test]
fn a_spline_edge_moved_past_its_tightest_bend_folds() {
    let mut k = Kernel::default();
    let p = [
        [-4.0, 8.0],
        [-4.0 / 3.0, -8.0 / 3.0],
        [4.0 / 3.0, -8.0 / 3.0],
        [4.0, 8.0],
    ]
    .map(|q| Point3::new(q[0], q[1], 0.0));
    let hole = vec![
        Curve::from(crate::primitive::api_curves::create_curve(&p).unwrap()),
        flat([4.0, 8.0], [-4.0, 8.0]),
    ];
    let s = holed(&mut k, rectangle(-15.0, -10.0, 15.0, 20.0), vec![hole]);
    let vertex = [[0.0, 0.0]];
    let (why, l) = refused(&mut k, &s, &vertex, 2.0);
    assert_eq!(why, ExtendRefusal::Folds);
    assert!(l.is_some_and(|l| l < 1.0 && l > 0.9), "{l:?}");
    moved(&mut k, &s, &vertex, -2.0);
}

/// A slot of radius 3 between (8, 10) and (12, 10), 9 pi + 24, its corners smooth. Whole, 1 in
/// and out: radius 2, 4 pi + 16, and 4, 16 pi + 32. Its side y = 13 alone 1 in: less what lies
/// above y = 12, 4 and the circle's segment there, 9 acos(2/3) - 2 sqrt 5. 1 out: its ends bend
/// away and never meet it, refused.
#[test]
fn a_slot_moves_whole_and_its_side_only_inward() {
    let mut k = Kernel::default();
    let hole = vec![
        flat([8.0, 7.0], [12.0, 7.0]),
        arc(12.0, 10.0, 3.0, -90.0, 90.0),
        flat([12.0, 13.0], [8.0, 13.0]),
        arc(8.0, 10.0, 3.0, 90.0, 270.0),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let whole = [[10.0, 7.0], [15.0, 10.0], [10.0, 13.0], [5.0, 10.0]];
    let above = 4.0 + 9.0 * det::acos(2.0 / 3.0) - 2.0 * 5.0_f64.sqrt();
    for (at, d, want) in [
        (&whole[..], 1.0, 4.0 * PI + 16.0),
        (&whole[..], -1.0, 16.0 * PI + 32.0),
        (&whole[2..3], 1.0, 9.0 * PI + 24.0 - above),
    ] {
        let (a, added) = moved(&mut k, &s, at, d);
        assert!((a - (400.0 - want)).abs() < 1e-6, "{at:?} by {d}: {a}");
        assert_eq!(added, 0, "{at:?} by {d}");
    }
    let side = edges_at(&k, &s.0, &whole[2..3]);
    assert!(matches!(
        shrink_trim(&mut k, &s.0, s.1, &side, 1.0),
        Err(SolidError::Unsupported { .. })
    ));
}

/// The square hole with its corners at x = 15 rounded by 1, that side moved 2 into it: past the
/// rounds, which go, to 8 by 10 = 80.
#[test]
fn a_hole_s_side_moved_past_its_rounds() {
    let mut k = Kernel::default();
    let hole = vec![
        flat([5.0, 5.0], [14.0, 5.0]),
        arc(14.0, 6.0, 1.0, -90.0, 0.0),
        flat([15.0, 6.0], [15.0, 14.0]),
        arc(14.0, 14.0, 1.0, 0.0, 90.0),
        flat([14.0, 15.0], [5.0, 15.0]),
        flat([5.0, 15.0], [5.0, 5.0]),
    ];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let (a, added) = moved(&mut k, &s, &[[15.0, 10.0]], 2.0);
    assert!((a - 320.0).abs() < 1e-6, "{a}");
    assert_eq!(added, 0);
}

/// Two holes of radius 2, 8 apart, in a 100 square about the first, 4 between them. The first
/// grown 3 (radius 5): 10^4 - 29 pi. Grown 4.5 it runs into the second, 12 (radius 14) passes it
/// whole without meeting it, 75 (radius 77, past the corners at 50 sqrt 2) holds the outline too:
/// each refused, the longest 4. Both grown at once meet at 2.
#[test]
fn a_hole_grown_into_another_or_round_it_is_refused() {
    let mut k = Kernel::default();
    let round = |x: f64| vec![arc(x, 0.0, 2.0, 0.0, 360.0)];
    let outline = || rectangle(-50.0, -50.0, 50.0, 50.0);
    let s = holed(&mut k, outline(), vec![round(0.0), round(8.0)]);
    let (a, _) = moved(&mut k, &s, &[[-2.0, 0.0]], -3.0);
    assert!((a - (1.0e4 - 29.0 * PI)).abs() < 1e-6, "{a}");
    for d in [4.5, 12.0, 75.0] {
        let (why, l) = refused(&mut k, &s, &[[-2.0, 0.0]], -d);
        assert_eq!(why, ExtendRefusal::PastFarSide, "{d}");
        assert!(just_short(l, 4.0, d), "{d}: {l:?}");
    }
    let (why, l) = refused(&mut k, &s, &[[-2.0, 0.0], [10.0, 0.0]], -2.5);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(just_short(l, 2.0, 2.5), "{l:?}");
    // alone: it reaches the outline at 48, and holds it whole at 75
    let s = holed(&mut k, outline(), vec![round(0.0)]);
    for d in [49.0, 75.0] {
        let (why, l) = refused(&mut k, &s, &[[-2.0, 0.0]], -d);
        assert_eq!(why, ExtendRefusal::PastFarSide, "{d}");
        assert!(just_short(l, 48.0, d), "{d}: {l:?}");
    }
}

/// A hole of two 6 squares joined by a neck 4 long and 1 wide, the whole loop moved 1 into it:
/// the neck's sides pass each other, the loop crosses itself. Refused, the longest half the
/// neck's width.
#[test]
fn a_hole_whose_neck_closes_is_refused() {
    let mut k = Kernel::default();
    let p = [
        [-8.0, -3.0],
        [-2.0, -3.0],
        [-2.0, -0.5],
        [2.0, -0.5],
        [2.0, -3.0],
        [8.0, -3.0],
        [8.0, 3.0],
        [2.0, 3.0],
        [2.0, 0.5],
        [-2.0, 0.5],
        [-2.0, 3.0],
        [-8.0, 3.0],
    ];
    let s = holed(
        &mut k,
        rectangle(-20.0, -20.0, 20.0, 20.0),
        vec![polygon(&p)],
    );
    let sides: Vec<[f64; 2]> = p
        .iter()
        .zip(p.iter().cycle().skip(1))
        .map(|(a, b)| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])])
        .collect();
    let (why, l) = refused(&mut k, &s, &sides, 1.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    assert!(just_short(l, 0.5, 1.0), "{l:?}");
    // 0.25: the squares 5.5, the neck 4.5 long and 0.5 wide
    let (a, _) = moved(&mut k, &s, &sides, 0.25);
    let want = 1600.0 - 2.0 * 5.5 * 5.5 - 4.5 * 0.5;
    assert!((a - want).abs() < 1e-8, "{a}");
}

/// The 20 square's side x = 20 and its round hole's edge pulled back 2 together: 18 by 20 less
/// radius 7, 360 - 49 pi. An edge of the outline is no hole's to extend into: invalid.
#[test]
fn a_hole_and_the_outline_pulled_back_together() {
    let mut k = Kernel::default();
    let hole = vec![arc(10.0, 10.0, 5.0, 0.0, 360.0)];
    let s = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let (a, _) = moved(&mut k, &s, &[[20.0, 10.0], [15.0, 10.0]], -2.0);
    assert!((a - (360.0 - 49.0 * PI)).abs() < 1e-6, "{a}");
    let side = edges_at(&k, &s.0, &[[20.0, 10.0]]);
    assert!(matches!(
        extend_hole_trim(&mut k, &s.0, s.1, &side, 2.0),
        Err(SolidError::InvalidInput { .. })
    ));
}

/// The L of the 20 square less its corner past (10, 10), 300. Its edge y = 10 (x 10 to 20) pulled
/// back 2 to y = 8: at the re-entrant corner the side x = 10 is carried on down to it, and the
/// rest of the L stays: 300 - 20 = 280; by 0.5, 295. The side x = 10 pulled back 2 the same way, y = 10
/// carried on to it: 280. The sides between outer corners: x = 20 by 2, 280, y = 0 by 2, 260.
#[test]
fn a_re_entrant_corner_s_neighbour_is_carried_on() {
    let mut k = Kernel::default();
    let s = l_sheet(&mut k, 10.0, vec![], 10.0, 10.0);
    for (at, d, want) in [
        ([15.0, 10.0], 2.0, 280.0),
        ([15.0, 10.0], 0.5, 295.0),
        ([10.0, 15.0], 2.0, 280.0),
        ([20.0, 5.0], 2.0, 280.0),
        ([5.0, 0.0], 2.0, 260.0),
    ] {
        let (a, added) = moved(&mut k, &s, &[at], -d);
        assert!((a - want).abs() < 1e-8, "{at:?} by {d}: {a}");
        assert_eq!(added, 0, "{at:?} by {d}");
    }
}

/// A side that ends on its neighbour, both ways round. The L's edge y = 10 grown 3 slides up the
/// column's side x = 10, which gets shorter: 300 + 30 = 330; pulled back 3 the side is as long as
/// it was, 300. Pulled back 2 first, 280, and grown 2, the same. Six edges each time.
#[test]
fn an_edge_that_ends_on_a_side_moves_out_and_back() {
    let mut k = Kernel::default();
    let s = l_sheet(&mut k, 10.0, vec![], 10.0, 10.0);
    let e = edge_at(&k, &s.0, [15.0, 10.0, 0.0]);
    for d in [3.0, -2.0] {
        let mut by = |b: &Brep, f: FaceId, e: EdgeId, d: f64| {
            if d > 0.0 {
                extend_trim(&mut k, b, f, e, d)
            } else {
                shrink_trim(&mut k, b, f, &[e], -d)
            }
            .unwrap_or_else(|e| panic!("by {d}: {e:?}"))
        };
        let mut out = by(&s.0, s.1, e, d);
        let new = out.edges.iter().find(|(old, _)| *old == e).unwrap().1;
        let mut back = by(&out.brep, out.face, new, -d);
        for (made, want) in [(&mut out, 300.0 + 10.0 * d), (&mut back, 300.0)] {
            let a = area(&k, &mut made.brep, made.face);
            assert!((a - want).abs() < 1e-8, "{d}: {a} not {want}");
            assert_eq!(made.brep.edge_list().len(), 6, "{d}");
        }
    }
}

/// A side that curves into the face: the arc of radius 42.5 about (20, -37.5) from (0, 0) over
/// (20, 5) to (40, 0), under y = 25. With a = asin(8/17), half its turn, 1000 is less the segment
/// a 42.5^2 - 750. Grown d it is the arc of radius 42.5 - d, short of the sides x = 0 and x = 40,
/// and runs on along its end tangents, 8 d / 15 long, to (0, -17 d / 15): a (85 d - d^2) +
/// 8 d^2 / 15 more. Those two edges are the arc's, and the three grown 3 and pulled back 2
/// together are the arc grown 1.
#[test]
fn a_side_that_curves_in_grown_then_pulled_back_is_grown_by_the_rest() {
    let mut k = Kernel::default();
    let (r, turn) = (42.5, det::asin(8.0 / 17.0));
    let half = turn * 180.0 / PI;
    let outline = vec![
        arc(20.0, -37.5, r, 90.0 - half, 90.0 + half),
        flat([40.0, 0.0], [40.0, 25.0]),
        flat([40.0, 25.0], [0.0, 25.0]),
        flat([0.0, 25.0], [0.0, 0.0]),
    ];
    let (b, f) = holed(&mut k, outline, vec![]);
    let grown_by =
        |d: f64| 1750.0 - turn * r * r + turn * (2.0 * r * d - d * d) + 8.0 * d * d / 15.0;
    let e = edge_at(&k, &b, [20.0, 5.0, 0.0]);
    let mut out = extend_trim(&mut k, &b, f, e, 3.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - grown_by(3.0)).abs() < 1e-6, "{a}");
    assert_eq!(out.run_on.len(), 2);
    // the moved arc ends at (24/17, -45/17), its run-on at (0, -3.4)
    let (x, y) = (12.0 / 17.0, -0.5 * (3.4 + 45.0 / 17.0));
    let s = (out.brep, out.face);
    let (a, added) = moved(&mut k, &s, &[[20.0, 2.0], [x, y], [40.0 - x, y]], -2.0);
    assert!((a - grown_by(1.0)).abs() < 1e-6, "{a}");
    assert_eq!(added, 0);
}

/// The L's edge y = 10 pulled back 10 reaches the far side y = 0 of its foot, 25 passes it: the side
/// x = 10 carried on down to it would leave the face there. Refused, the longest 10, not a
/// column 10 wide down to y = -15. The same with the L's left side bowed out to (-1, 0) below
/// (0, 10), where that side too leaves its corner against the move; and with a leg 10 wide on the
/// left down to y = -30, whose side x = 0 the moved edge meets, past the foot.
#[test]
fn an_edge_pulled_back_out_of_the_face_beside_a_column_is_refused() {
    let mut k = Kernel::default();
    let above = [[20.0, 0.0], [20.0, 10.0], [10.0, 10.0], [10.0, 20.0]];
    let sheets = [
        vec![[0.0, 20.0], [0.0, 0.0]],
        vec![[0.0, 20.0], [0.0, 10.0], [-1.0, 0.0]],
        vec![[-10.0, 20.0], [-10.0, -30.0], [0.0, -30.0], [0.0, 0.0]],
    ];
    for rest in sheets {
        let outline: Vec<[f64; 2]> = above.iter().chain(&rest).copied().collect();
        let s = holed(&mut k, polygon(&outline), vec![]);
        for d in [10.0, 25.0] {
            let (why, l) = refused(&mut k, &s, &[[15.0, 10.0]], -d);
            assert_eq!(why, ExtendRefusal::PastFarSide, "{rest:?} by {d}");
            assert!(just_short(l, 10.0, d), "{rest:?} by {d}: {l:?}");
        }
    }
}

/// An edge pulled back onto a side that runs back beside it, or on past it. The L's side y = 0
/// (20 long) by 10 lies on its edge y = 10 from (20, 10) to the re-entrant corner (10, 10): that
/// edge goes with the foot, and the column above is left, 10 by 10, 100; by 9, 20 by 1 and 10 by
/// 10, 120; by 12 the column's 10 by 8, 80. The side x = 20 by 10 lies in line with the side x = 10
/// above it: 10 by 20, 200.
#[test]
fn an_edge_pulled_back_onto_another_side_drops_or_keeps_it() {
    let mut k = Kernel::default();
    let s = l_sheet(&mut k, 10.0, vec![], 10.0, 10.0);
    for (at, d, want) in [
        ([5.0, 0.0], 9.0, 120.0),
        ([5.0, 0.0], 10.0, 100.0),
        ([5.0, 0.0], 12.0, 80.0),
        ([20.0, 5.0], 10.0, 200.0),
    ] {
        let (a, added) = moved(&mut k, &s, &[at], -d);
        assert!((a - want).abs() < 1e-8, "{at:?} by {d}: {a}");
        assert_eq!(added, 0, "{at:?} by {d}");
    }
}

/// Where a loop turning left (its region to the left) leaves a corner along x and came to it
/// along -y (from above), the region is the quarter between x and y: the way (1, 1) lies in it,
/// (-1, 0) and (0, -1) do not, nor do its own two edges. Turning right there instead, the region
/// is the other three quarters.
#[test]
fn a_corner_opens_to_the_ways_between_its_edges() {
    let way = |x: f64, y: f64| Vec3::new(x, y, 0.0).unitize().unwrap();
    let opens = |left: bool, dir: Vec3| opens_to(Vec3::Z, left, way(0.0, -1.0), Vec3::X, dir);
    for (dir, inside) in [
        (way(1.0, 1.0), true),
        (way(-1.0, 0.0), false),
        (way(0.0, -1.0), false),
    ] {
        assert_eq!(opens(true, dir), inside, "{dir:?}");
        assert_eq!(opens(false, dir), !inside, "{dir:?}");
    }
    for left in [true, false] {
        assert!(!opens(left, way(1.0, 0.0)) && !opens(left, way(0.0, 1.0)));
    }
}

/// The same L with a groove 1 wide and 1 deep at its re-entrant corner, 20 by 10 less 1 and 9 by
/// 10: 289. The edge y = 10 moved 0.5 is cut by the groove, 284; moved 1 it lies on the groove's
/// bottom and meets it at its corner (10, 9), the bottom kept: 279; moved 2 it passes the groove,
/// and the column's side x = 9 past it is carried on down: 20 by 8 and 9 by 12, 268. A round groove
/// (radius 0.5) has no side to carry on: it is met up to its bottom, 0.5 down, and refused past
/// it. Curves within the body's tolerance meet, so the bottom still is met up to that much past
/// it.
#[test]
fn a_groove_at_a_re_entrant_corner_keeps_the_column_past_it() {
    let mut k = Kernel::default();
    let outline = |groove: Vec<Curve>, x: f64, y: f64| {
        let mut o = vec![
            flat([0.0, 0.0], [20.0, 0.0]),
            flat([20.0, 0.0], [20.0, 10.0]),
            flat([20.0, 10.0], [10.0, 10.0]),
        ];
        o.extend(groove);
        o.extend([
            flat([x, y], [9.0, 20.0]),
            flat([9.0, 20.0], [0.0, 20.0]),
            flat([0.0, 20.0], [0.0, 0.0]),
        ]);
        o
    };
    let square = vec![
        flat([10.0, 10.0], [10.0, 9.0]),
        flat([10.0, 9.0], [9.0, 9.0]),
    ];
    let edge = [[15.0, 10.0]];
    let s = holed(&mut k, outline(square, 9.0, 9.0), vec![]);
    for (d, want) in [(0.5, 284.0), (1.0, 279.0), (2.0, 268.0)] {
        let (a, added) = moved(&mut k, &s, &edge, -d);
        assert!((a - want).abs() < 1e-8, "{d}: {a}");
        assert_eq!(added, 0, "{d}");
    }
    let round = vec![arc(9.5, 10.0, 0.5, 180.0, 360.0)];
    let s = holed(&mut k, outline(round, 9.0, 10.0), vec![]);
    let (why, l) = refused(&mut k, &s, &edge, -2.0);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    let tol = s.0.tolerance();
    assert!(
        l.is_some_and(|l| l <= 0.5 + tol && 0.5 - l <= short_of(tol, 2.0)),
        "{l:?} (tol {tol})"
    );
}

/// The sheet with the round hole turned over (facing -z): its hole moves the same ways.
#[test]
fn a_face_turned_over_moves_its_hole_the_same() {
    let mut k = Kernel::default();
    let hole = vec![arc(10.0, 10.0, 5.0, 0.0, 360.0)];
    let (mut b, f) = holed(&mut k, rectangle(0.0, 0.0, 20.0, 20.0), vec![hole]);
    let was = facing_z(&k, &mut b, f, [1.0, 1.0, 0.0]);
    face_p1::turn_over(&k, &mut b, f).unwrap();
    b.refresh_cached_topology();
    let turned = facing_z(&k, &mut b, f, [1.0, 1.0, 0.0]);
    assert!(was * turned < 0.0);
    let s = (b, f);
    for (d, r) in [(2.0, 3.0), (-2.0, 7.0)] {
        let (a, _) = moved(&mut k, &s, &[[15.0, 10.0]], d);
        assert!((a - (400.0 - r * r * PI)).abs() < 1e-6, "{d}: {a}");
    }
    let e = edges_at(&k, &s.0, &[[15.0, 10.0]]);
    let mut out = extend_hole_trim(&mut k, &s.0, s.1, &e, 2.0).unwrap();
    let now = facing_z(&k, &mut out.brep, out.face, [1.0, 1.0, 0.0]);
    assert!(now * turned > 0.0);
}

/// The half cylinder (R 10, 15 high) with a hole from 60 to 120 degrees round, z 4 to 10: a
/// = 10 pi / 3 along the arcs by 6, unrolled. Rulings and arcs are geodesics, so it moves as a
/// rectangle does: whole 1 in, (a - 2) 4, and out, (a + 2) 8, each arc carried on round at both
/// its ends (four edges added) and the rulings lengthened; its ruling at 60 degrees 1 out,
/// (a + 1) 6, the arcs carried on round (two edges added: an arc is not lengthened); its arc
/// z = 10 1 out, 7 a, the rulings lengthened.
#[test]
fn a_hole_in_a_cylinder_moves_along_it() {
    let mut k = Kernel::default();
    let (mut b, f, all) = half_cylinder_holed(&mut k);
    let a = 10.0 * PI / 3.0;
    let whole = 150.0 * PI;
    let was = area(&k, &mut b, f);
    assert!((was - (whole - 6.0 * a)).abs() < 1e-5 * whole, "{was}");
    for (e, d, want, more) in [
        (&all[..], 1.0, (a - 2.0) * 4.0, 0),
        (&all[..], -1.0, (a + 2.0) * 8.0, 4),
        (&all[..1], -1.0, (a + 1.0) * 6.0, 2),
        (&all[1..2], -1.0, 7.0 * a, 0),
        (&all[..1], 1.0, (a - 1.0) * 6.0, 0),
    ] {
        let mut out = if d > 0.0 {
            extend_hole_trim(&mut k, &b, f, e, d)
        } else {
            shrink_trim(&mut k, &b, f, e, -d)
        }
        .unwrap_or_else(|x| panic!("{} edges by {d}: {x:?}", e.len()));
        let got = area(&k, &mut out.brep, out.face);
        assert!(
            (got - (whole - want)).abs() < 1e-5 * whole,
            "{} edges by {d}: {got}",
            e.len()
        );
        assert_eq!(out.added.len(), more, "{} edges by {d}", e.len());
    }
}

/// The half cylinder of [`half_cylinder_face`] with the hole of
/// [`a_hole_in_a_cylinder_moves_along_it`], and the hole's edges as its loop runs: the ruling at 60
/// degrees, the arc z = 10, the ruling at 120, the arc z = 4.
fn half_cylinder_holed(k: &mut Kernel) -> (Brep, FaceId, [EdgeId; 4]) {
    let at = |deg: f64, z: f64| {
        let t = deg * PI / 180.0;
        [10.0 * det::cos(t), 10.0 * det::sin(t), z]
    };
    let round =
        |z: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, z), 10.0, 60.0, 120.0).unwrap());
    let surface = half_cylinder(k);
    let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
    let loops = vec![
        (arc_at(0.0, 10.0), OrientType::Same),
        (
            line([-10.0, 0.0, 0.0], [-10.0, 0.0, 15.0]),
            OrientType::Same,
        ),
        (arc_at(15.0, 10.0), OrientType::Opposite),
        (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
        // the hole, the other way round
        (line(at(60.0, 4.0), at(60.0, 10.0)), OrientType::Same),
        (round(10.0), OrientType::Same),
        (line(at(120.0, 10.0), at(120.0, 4.0)), OrientType::Same),
        (round(4.0), OrientType::Opposite),
    ];
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    b.set_tolerance(TOL);
    let g = Grown {
        surface,
        domain,
        counts: vec![4, 4],
        curves: loops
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
    let f = build_into(k, &mut b, g).unwrap().face;
    let right = edge_at(k, &b, at(60.0, 7.0));
    let left = edge_at(k, &b, at(120.0, 7.0));
    let top = edge_at(k, &b, at(90.0, 10.0));
    let bottom = edge_at(k, &b, at(90.0, 4.0));
    (b, f, [right, top, left, bottom])
}

/// A hole's move refused: the face, the picked edges, the distance (into the hole; negative, into
/// the face) and the longest that builds.
struct TooFarMove {
    name: &'static str,
    b: Brep,
    f: FaceId,
    edges: Vec<EdgeId>,
    d: f64,
    longest: f64,
}

/// Six of them. In a plane: a round hole of radius 5 closed (a fold, its limit known); a square one
/// of 10 closed; a round one grown over another 4 off, and past the outline 48 off. On the half
/// cylinder ([`half_cylinder_holed`]): its hole, 6 high, closed at 3; and grown over the rim 4
/// below it.
fn moves_too_far(k: &mut Kernel) -> Vec<TooFarMove> {
    let mut out = Vec::new();
    let round = |x: f64, r: f64| vec![arc(x, 0.0, r, 0.0, 360.0)];
    let square = rectangle(-5.0, -5.0, 5.0, 5.0);
    let sides = [[5.0, 0.0], [0.0, 5.0], [-5.0, 0.0], [0.0, -5.0]];
    for (name, holes, at, d, longest) in [
        (
            "round closed",
            vec![round(0.0, 5.0)],
            vec![[5.0, 0.0]],
            8.0,
            5.0,
        ),
        ("square closed", vec![square], sides.to_vec(), 8.0, 5.0),
        (
            "round over another",
            vec![round(0.0, 2.0), round(8.0, 2.0)],
            vec![[-2.0, 0.0]],
            -4.5,
            4.0,
        ),
        (
            "round past the outline",
            vec![round(0.0, 2.0)],
            vec![[-2.0, 0.0]],
            -75.0,
            48.0,
        ),
    ] {
        let (b, f) = holed(k, rectangle(-50.0, -50.0, 50.0, 50.0), holes);
        let edges = edges_at(k, &b, &at);
        out.push(TooFarMove {
            name,
            b,
            f,
            edges,
            d,
            longest,
        });
    }
    for (name, d, longest) in [
        ("on a cylinder, closed", 4.0, 3.0),
        ("on a cylinder, over its rim", -6.0, 4.0),
    ] {
        let (b, f, edges) = half_cylinder_holed(k);
        out.push(TooFarMove {
            name,
            b,
            f,
            edges: edges.to_vec(),
            d,
            longest,
        });
    }
    out
}

/// The distance the refusal of `m` names.
fn named(k: &mut Kernel, m: &TooFarMove) -> Option<f64> {
    let out = if m.d > 0.0 {
        extend_hole_trim(k, &m.b, m.f, &m.edges, m.d)
    } else {
        shrink_trim(k, &m.b, m.f, &m.edges, -m.d)
    };
    match out {
        Err(SolidError::ExtendRefused { distance, .. }) => distance,
        other => panic!("{}: {:?}", m.name, other.map(|_| ())),
    }
}

/// What a refusal costs, counted: one try for each halving of the distance asked down to where the
/// search stops (the body's tolerance, or a millionth of the distance named) and one with its
/// proof, 22 at most here. The round hole closed knows its limit: the three just short of
/// it, five halvings between two of them and the proof, 9.
#[test]
fn a_refused_hole_move_takes_a_bounded_number_of_tries() {
    let mut k = Kernel::default();
    for m in moves_too_far(&mut k) {
        let name = m.name;
        let (d, tol) = (m.d.abs(), m.b.tolerance());
        let way = if m.d > 0.0 {
            Way::OutOfFace
        } else {
            Way::IntoFace
        };
        let runs = runs_of(&loops_of(&k, &m.b, m.f).unwrap(), &m.edges).unwrap();
        let bound = match all_runs(&mut k, &m.b, m.f, &runs, d, way, Proof::Now) {
            Ok(Err((_, bound))) => bound,
            other => panic!("{name}: {:?}", other.map(|r| r.map(|_| ()))),
        };
        assert_eq!(bound.is_some(), name == "round closed", "{name}");
        let mut tries = 0;
        let l = longest_that_builds(&mut k, tol, d, bound, |k, at, proof| {
            tries += 1;
            fails_from(k, &m.b, m.f, &runs, at, way, proof)
        })
        .unwrap();
        assert!(just_short(l, m.longest, d), "{name}: {l:?}");
        assert_eq!(l, named(&mut k, &m), "{name}");
        // the distance named builds, its moved edges proved
        let longest = l.unwrap();
        match all_runs(&mut k, &m.b, m.f, &runs, longest, way, Proof::Now) {
            Ok(Ok(made)) => assert_eq!(made.brep.face_list().len(), 1, "{name}"),
            other => panic!("{name} by {longest}: {:?}", other.map(|r| r.map(|_| ()))),
        }
        let mut most = 9;
        if bound.is_none() {
            let stop = tol.max(SEARCH_STEP * longest);
            let mut width = d;
            most = 1;
            while width > stop {
                width *= 0.5;
                most += 1;
            }
            assert!(most <= 22, "{name}: {most}");
        }
        assert!(tries <= most, "{name}: {tries} tries, {most} at most");
    }
}

/// How long each of [`moves_too_far`] takes to be refused, the longest distance found and named.
/// Printed, for a release build; not run with the others.
#[test]
#[ignore = "prints times: run it alone in a release build"]
fn refused_hole_moves_times() {
    let mut k = Kernel::default();
    for m in moves_too_far(&mut k) {
        let mut took = Vec::new();
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let l = named(&mut k, &m);
            took.push(start.elapsed());
            assert!(just_short(l, m.longest, m.d), "{}: {l:?}", m.name);
        }
        took.sort();
        println!("TIME hole refused, {}: {took:?}", m.name);
    }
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
    holed(k, outline, vec![])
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

/// The L with its inner corner chamfered from (11, 10) to (10, 11), 300.5: the edge y = 10 pulled
/// back 2 is met by the chamfer carried on down to (13, 8): the strip between is 9 long above and
/// 7 below, 16, and 284.5 is left.
#[test]
fn a_chamfer_at_an_inner_corner_is_carried_on() {
    let mut k = Kernel::default();
    let chamfer = vec![flat([11.0, 10.0], [10.0, 11.0])];
    let s = l_sheet(&mut k, 11.0, chamfer, 10.0, 11.0);
    let (a, added) = moved(&mut k, &s, &[[15.0, 10.0]], -2.0);
    assert!((a - 284.5).abs() < 1e-8, "{a}");
    assert_eq!(added, 0);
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
    let s = holed(&mut k, halves.into(), vec![]);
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
    let s = holed(&mut k, outline.into(), vec![]);
    let a = moved(&mut k, &s, &[[20.0, 9.0]], -1.0).0;
    let want = 396.0 + PI - (18.0 + 2.0 * PI / 3.0 - 0.5 * 3.0_f64.sqrt());
    assert!((a - want).abs() < 1e-8, "{a} not {want}");
    let a = moved(&mut k, &s, &[[20.0, 9.0]], -5.0).0;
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
        let s = holed(&mut k, outline.into(), vec![]);
        assert_eq!(s.0.edge_list().len(), 6, "split at {at}");
        let a = moved(&mut k, &s, &[[20.0, 9.0]], -1.0).0;
        let want = 396.0 + PI - (18.0 + 2.0 * PI / 3.0 - 0.5 * 3.0_f64.sqrt());
        assert!((a - want).abs() < 1e-7, "split at {at}: {a} not {want}");
        let a = moved(&mut k, &s, &[[20.0, 9.0]], -5.0).0;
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
    let (b, f) = holed(&mut k, outline.to_vec(), vec![]);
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
    let s = holed(&mut k, outline.into(), vec![]);
    let a = moved(&mut k, &s, &[[15.0, 10.0]], -0.01).0;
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
/// missing toward (10, 0), an L round it: 70 pi below and 40 pi above. Its arc z = 7 ends at the
/// inner corner (0, 10, 7); pulled back 2 down the cylinder it is 5 pi long at z = 5, the ruling
/// above the corner carried on down to it: 110 pi less 10 pi.
#[test]
fn an_arc_at_an_inner_corner_of_a_cylinder_is_pulled_back() {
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
    let mut out = shrink_trim(&mut k, &b, f, &[e], 2.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - 100.0 * PI).abs() < 1e-5 * 100.0 * PI, "{a}");
    assert!(out.added.is_empty());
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

/// What a corner that nothing meets is refused as, on the half cylinder (R 10, 20 high) and at 1/100
/// and 100 times its size, for curves carried on from (0, 10, 10) by 3, 12, 48 and at last 60 times
/// the distance: up the ruling by a distance of 0.1, one ends inside the surface, 6 long, and the
/// edges have passed one another; by a distance of 1, it stops at the top, 10 long, at the second
/// length already, and the surface is left. Shorter ones that meet nothing are no reason: the next
/// is made.
#[test]
fn a_corner_missed_is_named_by_the_curves_that_missed_it() {
    let k = Kernel::default();
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    for s in [1.0, 0.01, 100.0] {
        let mut c =
            Cone::create_canonical(&k, &pl, 10.0 * s, 10.0 * s, 20.0 * s, false, false).unwrap();
        c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0 * s))
            .unwrap();
        let surf = Surface::from(c);
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        for (distance, asked, ran, why) in [
            (
                0.1,
                vec![0.3, 1.2, 4.8, 6.0],
                6.0,
                ExtendRefusal::PastFarSide,
            ),
            (1.0, vec![3.0, 12.0], 10.0, ExtendRefusal::LeavesSurface),
        ] {
            let g = Ground {
                surf: surf.clone(),
                dom,
                on: surf.clone(),
                on_dom: dom,
                plane: false,
                left: true,
                way: Way::IntoFace,
                distance: distance * s,
                size: 60.0 * distance * s,
                tol: TOL,
                proof: Proof::Now,
            };
            let lengths = std::cell::RefCell::new(Vec::new());
            let from = Point3::new(0.0, 10.0 * s, 10.0 * s);
            let missed = g.carried_until(0.0, |reach| -> Found<()> {
                let on = g.carry(&k, from, Vec3::Z, reach)?;
                lengths
                    .borrow_mut()
                    .push((reach / s, on.natural_interval().length() / s));
                Ok((None, vec![on]))
            });
            match missed {
                Err(SolidError::ExtendRefused { refusal, .. }) => assert_eq!(refusal, why, "{s}"),
                other => panic!("{s} {distance}: {other:?}"),
            }
            let lengths = lengths.into_inner();
            assert_eq!(lengths.len(), asked.len(), "{s} {distance}: {lengths:?}");
            for ((reach, _), want) in lengths.iter().zip(&asked) {
                assert!((reach - want).abs() < 1e-9, "{s} {distance}: {lengths:?}");
            }
            let last = lengths.last().unwrap().1;
            assert!((last - ran).abs() < 1e-3, "{s} {distance}: {last}");
        }
    }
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
    holed(k, outline, vec![])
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
            let a = moved(&mut k, &s, &[at], -0.1).0;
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
    let s = holed(&mut k, outline, vec![]);
    let a = moved(&mut k, &s, &[[20.072, 9.0]], -5.0).0;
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
