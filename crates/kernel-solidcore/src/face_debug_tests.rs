use super::*;
use solidcore_record::Vec3;

fn kinds(b: &Body) -> BTreeMap<FaceKind, usize> {
    let mut out = BTreeMap::new();
    for k in face_kinds(b) {
        *out.entry(k).or_insert(0) += 1;
    }
    out
}

/// A box is six planes, each one loop of four lines round four corners, used forward.
#[test]
fn a_box_is_six_planes_of_four_edges() {
    let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 10.0)).unwrap();
    assert_eq!(face_kinds(&b), vec![FaceKind::Plane; 6]);
    for f in 0..6 {
        let d = face_debug(&b, f).unwrap();
        assert_eq!(d.kind, FaceKind::Plane);
        assert_eq!((d.loops, d.edges, d.seam_edges, d.vertices), (1, 4, 0, 4), "face {f}");
        assert_eq!(d.edge_curves, vec![(CurveKind::Line, 4)], "face {f}");
        assert!(d.forward.is_some(), "face {f} is used by the box's shell");
        assert!(d.tolerance.is_some_and(|t| t > 0.0 && t < 1e-3), "face {f}: {:?}", d.tolerance);
        assert!(d.domain.is_some());
        assert_eq!(d.blend, None);
    }
    assert_eq!(face_debug(&b, 6), None, "past the faces");
}

/// A cylinder is its two planar caps and one cylindrical wall whose loops run along circles.
#[test]
fn a_cylinder_is_two_planes_and_a_cylinder() {
    let b = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, 5.0, 12.0).unwrap();
    let k = face_kinds(&b);
    assert_eq!(k.iter().filter(|k| **k == FaceKind::Plane).count(), 2, "{k:?}");
    assert_eq!(k.iter().filter(|k| **k == FaceKind::Cylinder).count(), 1, "{k:?}");
    let wall = k.iter().position(|k| *k == FaceKind::Cylinder).unwrap();
    let d = face_debug(&b, wall).unwrap();
    assert!(d.edge_curves.iter().any(|(c, n)| *c == CurveKind::Circle && *n >= 2), "{:?}", d.edge_curves);
}

/// A sphere's and a torus's faces carry their own labels.
#[test]
fn a_sphere_and_a_torus_carry_their_labels() {
    let s = crate::sphere(Vec3::new(1.0, 2.0, 3.0), 5.0).unwrap();
    assert!(face_kinds(&s).iter().all(|k| *k == FaceKind::Sphere), "{:?}", face_kinds(&s));
    let t = crate::torus(Vec3::new(0.0, 0.0, 0.0), 10.0, 2.0).unwrap();
    assert!(face_kinds(&t).iter().all(|k| *k == FaceKind::Torus), "{:?}", face_kinds(&t));
}

/// A face kept with a NURBS form (an analytic surface as SMLib holds it) reports the form and its
/// net; a plane of a box keeps none.
#[test]
fn a_nurbs_form_is_reported_with_its_net() {
    let b = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, 5.0, 12.0).unwrap();
    for f in 0..b.face_count() {
        let d = face_debug(&b, f).unwrap();
        assert_eq!(d.nurbs_form, d.net.is_some(), "face {f}: {d:?}");
        if let Some(net) = d.net {
            assert!(net.degree.iter().all(|g| *g >= 1), "{net:?}");
            assert_eq!(net.knots[0], net.points[0] + net.degree[0] + 1);
        }
    }
    let plane = face_debug(&crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap(), 0).unwrap();
    assert!(!plane.nurbs_form && plane.net.is_none());
}

/// Rounding a box's edge adds a face that is not a plane; every kind is still one of the record's.
#[test]
fn a_rounded_edge_is_a_face_of_its_own_kind() {
    let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let r = crate::fillet(&b, &[Vec3::new(20.0, 0.0, 10.0)], 2.0).unwrap();
    let k = kinds(&r);
    assert_eq!(k.get(&FaceKind::Plane).copied().unwrap_or(0) + k.get(&FaceKind::PlaneThrough).copied().unwrap_or(0), 6, "{k:?}");
    assert_eq!(r.face_count(), 7, "{k:?}");
    let round = face_kinds(&r).into_iter().position(|k| !matches!(k, FaceKind::Plane | FaceKind::PlaneThrough)).unwrap();
    let d = face_debug(&r, round).unwrap();
    assert_eq!(d.blend.is_some(), d.kind == FaceKind::Blend, "{d:?}");
}
