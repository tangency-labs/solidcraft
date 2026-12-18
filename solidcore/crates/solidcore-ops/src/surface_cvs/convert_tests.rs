use super::*;
use crate::body::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use crate::check::CheckLevel;
use crate::surface_cvs::face_surface_net;
use solidcore_record::brep::{Curve, Loop};
use std::f64::consts::PI;

/// The record of `body` and the indices of its faces whose surface is `kind`.
fn faces_of(body: &Body, kind: &str) -> (Brep, Vec<usize>) {
    let (record, _) = body.to_record().unwrap();
    let faces = (0..record.faces.len())
        .filter(|&f| surface_kind(&record.faces[f].surface) == kind)
        .collect();
    (record, faces)
}

/// The largest distance, over nine points of each use of `face`'s edges, between the edge's
/// curve and its pcurve lifted onto `surface` (the face's surface in its (u, v)): how far the
/// edges lie off that surface along their own parameter.
fn edges_off(record: &Brep, face: usize, surface: &Surface) -> f64 {
    let f = &record.faces[face];
    let mut worst = 0.0_f64;
    for l in &f.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            let e = &record.edges[u.edge as usize];
            let curve: &Curve = e.nurbs.as_ref().unwrap_or(&e.curve);
            let c =
                solidcore::eval::CurveEval::new(&solidcore_convert::curve(curve).unwrap()).unwrap();
            let [t0, t1] = e.interval;
            let ts: Vec<f64> = (0..9)
                .map(|i| t0 + (t1 - t0) * f64::from(i) / 8.0)
                .collect();
            let uvs: Vec<[f64; 2]> = ts
                .iter()
                .map(|&t| crate::pcurve::eval(&u.pcurve, t).unwrap())
                .collect();
            let lifted = crate::pcurve::surface_points(surface, &uvs).unwrap();
            for (t, q) in ts.iter().zip(lifted) {
                let p = c.point(*t).unwrap();
                let (dx, dy, dz) = (p.x - q[0], p.y - q[1], p.z - q[2]);
                let d = (dx * dx + dy * dy + dz * dz).sqrt();
                worst = worst.max(d);
            }
        }
    }
    worst
}

/// The surface the face's (u, v) are on: its NURBS form when it carries one, else its own.
fn parameterised(f: &solidcore_record::brep::Face) -> &Surface {
    f.nurbs.as_ref().unwrap_or(&f.surface)
}

/// Converts every face of `kind` of `body` and checks the result against `area` (each such
/// face's closed-form area): each converted face is on a B-spline surface of its own (no label,
/// its control net reads), its box and pcurves are the ones it had, its edges lie on the new
/// surface exactly as far as they lay on the old one (the same map, to rounding), its area is
/// unchanged, every other face and every edge is unchanged, and the kernel's geometry check
/// finds no more failures than before.
fn converts(body: &Body, kind: &str, now: &str, area: f64) {
    let (before, faces) = faces_of(body, kind);
    assert!(!faces.is_empty(), "no {kind} face");
    let (after, report) = convert_faces(&before, &faces).unwrap();
    assert_eq!(report.len(), faces.len());
    let size = before
        .vertices
        .iter()
        .flat_map(|v| v.point)
        .fold(1.0_f64, |m, c| m.max(c.abs()));
    for r in &report {
        assert_eq!((r.was, r.now), (kind, now), "{r:?}");
        let (b, a) = (&before.faces[r.face], &after.faces[r.face]);
        assert!(a.nurbs.is_none() && surface_kind(&a.surface) == now);
        assert_eq!(
            (&a.domain, &a.loops),
            (&b.domain, &b.loops),
            "box and trims kept"
        );
        face_surface_net(&after, r.face, 1 << 16).unwrap();
        let (was_off, now_off) = (
            edges_off(&before, r.face, parameterised(b)),
            edges_off(&after, r.face, &a.surface),
        );
        assert!(
            (now_off - was_off).abs() <= 1e-12 * size,
            "{kind}: edges {was_off} off before, {now_off} after"
        );
        assert!(now_off <= after.tolerance, "{kind}: edges {now_off} off");
    }
    for f in 0..before.faces.len() {
        if !faces.contains(&f) {
            assert_eq!(before.faces[f], after.faces[f], "face {f} untouched");
        }
    }
    assert_eq!(before.edges, after.edges);
    assert_eq!(before.vertices, after.vertices);
    let (converted, order) = Body::from_record(&after, true).unwrap();
    for &f in &faces {
        let a = converted.face_area(&order, f, 1e-9).unwrap();
        assert!(
            (a - area).abs() <= 1e-6 * area,
            "{kind} face {f}: area {a}, not {area}"
        );
    }
    let (was, _) = Body::from_record(&before, true).unwrap();
    let (fail_before, fail_after) = (
        was.check(CheckLevel::Geometry).unwrap().failures,
        converted.check(CheckLevel::Geometry).unwrap().failures,
    );
    assert!(
        fail_after <= fail_before,
        "{fail_before} failures before, {fail_after} after"
    );
}

/// The issue's cylinder (R 10, 20 tall): its side is the rational quadratic circle times a line,
/// of area 2π·10·20 = 1256.637 mm²; its caps are planes of π·10² = 314.159 mm² each, which become
/// bilinear (polynomial) splines on their own boxes.
#[test]
fn a_cylinder_s_side_and_caps_convert_to_their_exact_nurbs() {
    let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    converts(&body, "cylinder", "rational_spline", 2.0 * PI * 10.0 * 20.0);
    converts(&body, "plane", "spline", PI * 100.0);
    // the side's net: degree 2 round the axis, rational
    let (record, faces) = faces_of(&body, "cylinder");
    let (after, _) = convert_faces(&record, &faces).unwrap();
    let net = face_surface_net(&after, faces[0], 1 << 16).unwrap();
    assert!(net.rational);
    assert!(net.net.degree.contains(&2), "{:?}", net.net.degree);
}

/// A sphere (R 5): its poles and seam are its form's own, area 4π·5² = 314.159 mm².
#[test]
fn a_sphere_converts_with_its_poles_and_seam() {
    converts(
        &make_sphere([1.0, 2.0, 3.0], 5.0).unwrap(),
        "sphere",
        "rational_spline",
        4.0 * PI * 25.0,
    );
}

/// A torus (R 10, r 2): area 4π²·10·2 = 789.568 mm².
#[test]
fn a_torus_converts() {
    converts(
        &make_torus([0.0; 3], 10.0, 2.0).unwrap(),
        "torus",
        "rational_spline",
        4.0 * PI * PI * 20.0,
    );
}

/// A cone frustum (r 10 to 5, 10 tall): slant √(5² + 10²), lateral area π(10 + 5)√125 =
/// 526.844 mm²; a cone to its apex (r 10, 10 tall): π·10·√200 = 444.288 mm², its apex a row of
/// one point.
#[test]
fn a_cone_converts_with_and_without_its_apex() {
    converts(
        &make_cone([0.0; 3], 10.0, 5.0, 10.0).unwrap(),
        "cone",
        "rational_spline",
        PI * 15.0 * 125.0_f64.sqrt(),
    );
    converts(
        &make_cone([0.0; 3], 10.0, 0.0, 10.0).unwrap(),
        "cone",
        "rational_spline",
        PI * 10.0 * 200.0_f64.sqrt(),
    );
}

/// A box's faces are planes, each a bilinear spline on its own box after: 10 × 20, 10 × 30 and
/// 20 × 30 mm. Converted again, nothing changes: every face is reported as already a spline.
#[test]
fn a_box_s_planes_convert_once_and_then_are_already_splines() {
    let body = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    let (record, faces) = faces_of(&body, "plane");
    assert_eq!(faces.len(), 6);
    let (once, _) = convert_faces(&record, &faces).unwrap();
    let (converted, order) = Body::from_record(&once, true).unwrap();
    let mut areas: Vec<f64> = faces
        .iter()
        .map(|&f| converted.face_area(&order, f, 1e-9).unwrap())
        .collect();
    areas.sort_by(f64::total_cmp);
    for (a, want) in areas.iter().zip([200.0, 200.0, 300.0, 300.0, 600.0, 600.0]) {
        assert!((a - want).abs() <= 1e-6 * want, "{areas:?}");
    }
    let (twice, report) = convert_faces(&once, &faces).unwrap();
    assert_eq!(twice, once);
    assert!(
        report.iter().all(|r| r.already() && r.was == "spline"),
        "{report:?}"
    );
}

/// A plane face whose pcurves run a hair past its box (its box shrunk by 1e-7 on every side, as
/// a face whose edges' tolerance carries them past it): its form's net spans the box its pcurves
/// reach (the box before shrinking), so their ends are on the plane, and its edges lie on the
/// new surface as on the old (to rounding, 1e-12 of the box's size), not 1e-7 off as on a net
/// clamped to the box. The face's own box is kept.
#[test]
fn a_plane_whose_pcurves_run_past_its_box_keeps_its_edges() {
    let body = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    let (mut record, faces) = faces_of(&body, "plane");
    let f = faces[0];
    let d = &mut record.faces[f].domain;
    *d = [
        [d[0][0] + 1e-7, d[0][1] - 1e-7],
        [d[1][0] + 1e-7, d[1][1] - 1e-7],
    ];
    let was_off = edges_off(&record, f, parameterised(&record.faces[f]));
    let (after, _) = convert_faces(&record, &[f]).unwrap();
    assert_eq!(after.faces[f].domain, record.faces[f].domain);
    let now_off = edges_off(&after, f, &after.faces[f].surface);
    assert!(
        (now_off - was_off).abs() <= 1e-12 * 50.0,
        "edges {was_off} off before, {now_off} after"
    );
}

/// A cylinder label written without its NURBS form (as another producer may: its pcurves in the
/// cylinder's own angles) is refused, not re-parameterised: `NoForm`, naming the face and kind.
#[test]
fn a_label_without_its_form_is_refused() {
    let (mut record, faces) = faces_of(&make_cylinder([0.0; 3], 1.0, 2.0).unwrap(), "cylinder");
    record.faces[faces[0]].nurbs = None;
    assert_eq!(
        convert_faces(&record, &faces),
        Err(ConvertRefusal::NoForm {
            face: faces[0],
            kind: "cylinder"
        })
    );
}

/// A round is a blend by its definition: its net is that definition's certified stand-in, not its
/// exact surface, so converting it is refused (`Definition`, naming the face and `blend`), and the
/// planes asked for with it are not converted either. The rim round of the shell test's cylinder
/// (r 20, z -20..20, bottom rim r 10.3, as `offset::tests`), which the record keeps as a blend.
#[test]
fn a_blend_face_is_refused_by_its_definition() {
    use crate::blend::{blend, Blend, Corners};
    use solidcore::geom::vector3d::Point3;
    use solidcore::kernel::Kernel;
    use solidcore::query::api_queries::edge_closest_point;
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
    let body = make_cylinder([0.0, 0.0, -20.0], 20.0, 40.0).unwrap();
    // the bottom rim, away from the cylinder's seam at x = 20, y = 0
    let rim = {
        let k = Kernel::default();
        let b = body.lock();
        let p = Point3::new(0.0, 20.0, -20.0);
        b.edge_list()
            .iter()
            .position(|&e| {
                edge_closest_point(&k, &b, e, p).is_ok_and(|c| c.closest.distance < 1e-9)
            })
            .unwrap()
    };
    blend(&body, Blend::Round, &[rim], &[10.3], &[], Corners::Filled).unwrap();
    let (record, blends) = faces_of(&body, "blend");
    assert!(!blends.is_empty(), "the round is a blend in the record");
    let (_, planes) = faces_of(&body, "plane");
    assert_eq!(
        convert_faces(&record, &[planes[0], blends[0]]),
        Err(ConvertRefusal::Definition {
            face: blends[0],
            kind: "blend"
        })
    );
}

/// No faces, a face past the list, and a face asked for twice (converted once).
#[test]
fn convert_refuses_no_faces_and_a_face_past_the_list() {
    let (record, faces) = faces_of(&make_cylinder([0.0; 3], 1.0, 2.0).unwrap(), "cylinder");
    assert_eq!(convert_faces(&record, &[]), Err(ConvertRefusal::NoFaces));
    let n = record.faces.len();
    assert_eq!(
        convert_faces(&record, &[n]),
        Err(ConvertRefusal::NoFace { face: n, faces: n })
    );
    let (_, report) = convert_faces(&record, &[faces[0], faces[0]]).unwrap();
    assert_eq!(report.len(), 1);
}
