//! The check of a rounded box still refuses a bad corner. A corner patch's surface has a pole,
//! which a vertex must mark; the check takes a pole at one of the face's own vertices as marked
//! without classifying it, and classifies every other. Each case here damages one corner of a
//! box with all twelve edges rounded, checks it with a fresh kernel, and prints what the check
//! says (`CHECK ...`), so a run on another commit can be compared line for line.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::error::EntityRef;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::math::{det, Point3, Vec3};
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::get_edges;
use solidcore::surface::sphere::Sphere;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::p1;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::face::p1::set_surface;
use solidcore::topology::face::p4::vertices;
use solidcore::topology::trimming_tools::clear_uv_trim_curves;
use solidcore::topology::{edge, loopuse, FaceId, VertexId};
use solidcore::{Brep, Kernel};

/// The rounds' radius, and the distance of a corner's ball centre from the box's three faces.
const R: f64 = 1.0;

/// A box from the origin, 10 a side, every edge rounded [`R`].
fn rounded_box(k: &mut Kernel) -> Brep {
    let mut b = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let edges = get_edges(&b).unwrap();
    assert_eq!(edges.len(), 12);
    fillet_edges(k, &mut b, &edges, R, 1, 1, 0.0).unwrap();
    b
}

/// The faces of `b` with a surface pole at one of their own vertices, with that vertex: the
/// eight corner patches of a rounded box.
fn corners(k: &Kernel, b: &Brep) -> Vec<(FaceId, VertexId)> {
    let mut out = Vec::new();
    for f in p1::faces(b, None).unwrap() {
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        let poles = surface
            .get_singularities(k, true, false)
            .unwrap()
            .pole_points;
        for pole in poles.into_iter().flatten().filter(|p| !p.is_undef()) {
            let at = vertices(b, f, None, false, None)
                .unwrap()
                .into_iter()
                .find(|&v| b.vertex(v).unwrap().point.closer_than(1e-9, pole));
            out.extend(at.map(|v| (f, v)));
        }
    }
    out
}

/// The full check's failure lines of `b`, asked of a fresh kernel (no memo of an earlier check),
/// printed with the number of edge uses that hold a UV trim once it is done.
fn check(case: &str, b: &mut Brep) -> Vec<String> {
    let lines = check_brep(&mut Kernel::default(), b, CheckLevel::Level2)
        .unwrap()
        .lines();
    let mut trims = 0;
    for e in p1::edges(b, None).unwrap() {
        for eu in edge::edgeuses(b, e, None, None).unwrap() {
            trims += usize::from(b.edgeuse(eu).unwrap().uv_trim_curve.is_some());
        }
    }
    println!("CHECK {case} | trims {trims} | {lines:?}");
    lines
}

/// The rounded box as built: eight corner patches with their pole at a vertex, and a clean check.
#[test]
fn a_rounded_box_passes() {
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    assert_eq!(corners(&k, &b).len(), 8);
    assert!(check("sound", &mut b).is_empty());
}

/// A corner patch on the same ball, turned so its pole is in the middle of the patch: the same
/// points, but no vertex marks the pole, and the patch is refused.
#[test]
fn a_corner_whose_pole_is_inside_the_patch_is_refused() {
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    let (f, v) = corners(&k, &b)[0];
    // The ball's centre is R inside the three faces of the corner; the patch's middle is on
    // the diagonal from it to the corner.
    let p = b.vertex(v).unwrap().point;
    let side = |x: f64| if x < 5.0 { R } else { 10.0 - R };
    let centre = Point3::new(side(p.x), side(p.y), side(p.z));
    let out = |x: f64| if x < 5.0 { -1.0 } else { 1.0 };
    let middle = Vec3::new(out(p.x), out(p.y), out(p.z)).unitize().unwrap();
    let across = middle.cross(Vec3::X).unitize().unwrap();
    // (the sphere's poles are on its frame's z axis, x × y)
    let frame = Axis2Placement::new(centre, across, middle.cross(across));
    let ball = Surface::from(Sphere::create_canonical(&k, &frame, R).unwrap());
    set_surface(
        &k,
        &mut b,
        f,
        loopuse::notify_ref(EntityRef::Face(f)),
        ball,
        true,
    )
    .unwrap();
    clear_uv_trim_curves(&mut b, f).unwrap();
    let lines = check("pole inside", &mut b);
    assert!(!lines.is_empty());
}

/// A corner patch moved off its edges by 0.05 is refused.
#[test]
fn a_corner_moved_off_its_edges_is_refused() {
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    let (f, _) = corners(&k, &b)[0];
    let shift = Axis2Placement::new(Point3::new(0.05, 0.0, 0.0), Vec3::X, Vec3::Y);
    let face = b.face_mut(f).unwrap();
    let surface = face.surface.as_mut().unwrap();
    surface.transform(&k, &shift, None).unwrap();
    assert!(!check("patch moved", &mut b).is_empty());
}

/// A corner's pole vertex moved off the pole by 0.05 is refused.
#[test]
fn a_corner_whose_vertex_left_its_pole_is_refused() {
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    let (_, v) = corners(&k, &b)[0];
    b.vertex_mut(v).unwrap().point += Vec3::new(0.05, 0.0, 0.0);
    assert!(!check("vertex moved", &mut b).is_empty());
}

/// A pole vertex moved by a tenth of its tolerance or less is still sound, on both sides of the
/// hundredth where the check stops taking it as marking the pole and classifies the pole instead.
#[test]
fn a_vertex_well_within_its_tolerance_of_the_pole_passes() {
    for share in [0.001, 0.005, 0.02, 0.1] {
        let mut k = Kernel::default();
        let mut b = rounded_box(&mut k);
        let (_, v) = corners(&k, &b)[0];
        let vertex = b.vertex_mut(v).unwrap();
        vertex.point += Vec3::new(share * vertex.tolerance, 0.0, 0.0);
        assert!(check(&format!("vertex moved {share} of its tolerance"), &mut b).is_empty());
    }
}

/// A corner patch turned on its own ball by a small angle, towards the patch's middle and away
/// from it: its pole leaves the vertex by the arc. Within the vertex's tolerance the box is sound;
/// at five times the tolerance and more it is refused.
#[test]
fn a_corner_turned_past_its_tolerance_is_refused() {
    for arc in [1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 0.1] {
        for way in [1.0, -1.0] {
            let mut k = Kernel::default();
            let mut b = rounded_box(&mut k);
            let (f, v) = corners(&k, &b)[0];
            let p = b.vertex(v).unwrap().point;
            let side = |x: f64| if x < 5.0 { R } else { 10.0 - R };
            let centre = Point3::new(side(p.x), side(p.y), side(p.z));
            let out = |x: f64| if x < 5.0 { -1.0 } else { 1.0 };
            let middle = Vec3::new(out(p.x), out(p.y), out(p.z)).unitize().unwrap();
            let axis = (p - centre).cross(middle).unitize().unwrap();
            let angle = way * arc / R;
            // Rodrigues' turn about `axis` through the ball's centre
            let turn = |d: Vec3| {
                d * det::cos(angle)
                    + axis.cross(d) * det::sin(angle)
                    + axis * (axis.dot(d) * (1.0 - det::cos(angle)))
            };
            let from = centre - Point3::ZERO;
            let place = Axis2Placement::new(
                Point3::ZERO + (from - turn(from)),
                turn(Vec3::X),
                turn(Vec3::Y),
            );
            let surface = b.face_mut(f).unwrap().surface.as_mut().unwrap();
            surface.transform(&k, &place, None).unwrap();
            let lines = check(&format!("patch turned {}", way * arc), &mut b);
            assert_eq!(lines.is_empty(), arc < 5e-5, "{}: {lines:?}", way * arc);
        }
    }
}
