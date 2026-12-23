use super::*;
use crate::body::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use crate::check::CheckLevel;
use crate::surface_cvs::{face_edit_net, face_surface_net, FaceNet};
use crate::sweep::{extrude, Curve as Profile, DraftCorner};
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
fn parameterised(f: &Face) -> &Surface {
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

/// A box's faces are planes, each a bilinear spline, whole, after: 10 × 20, 10 × 30 and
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

/// A plane face on its own box (a cylinder's cap: one edge, so no net Edit Face takes) whose
/// pcurves run a hair past that box (shrunk by 1e-7 on every side, as a face whose edges'
/// tolerance carries them past it): its form's net spans the box its pcurves reach (the box before
/// shrinking), so their ends are on the plane, and its edges lie on the new surface as on the old
/// (to rounding, 1e-12 of the body's size, 20), not 1e-7 off as on a net clamped to the box. The
/// face's own box is kept.
#[test]
fn a_plane_whose_pcurves_run_past_its_box_keeps_its_edges() {
    let body = make_cylinder([1.0, -2.0, 3.0], 10.0, 20.0).unwrap();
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
        (now_off - was_off).abs() <= 1e-12 * 20.0,
        "edges {was_off} off before, {now_off} after"
    );
}

/// Whether two nets are one net: the same shape, rationality and ties, and every knot, point and
/// weight within 1e-12 of the larger of 1 and the net's size (the form is written and read once
/// more on the way through a sheet).
fn one_net(a: &FaceNet, b: &FaceNet) -> bool {
    let size = a
        .net
        .points
        .iter()
        .flatten()
        .fold(1.0_f64, |m, c| m.max(c.abs()));
    let near = |x: &[f64], y: &[f64]| {
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| (p - q).abs() <= 1e-12 * size)
    };
    let (m, n) = (&a.net, &b.net);
    a.rational == b.rational
        && a.trimmed == b.trimmed
        && (m.rows, m.cols, m.degree, &m.ties) == (n.rows, n.cols, n.degree, &n.ties)
        && near(m.points.as_flattened(), n.points.as_flattened())
        && near(&m.weights, &n.weights)
        && near(&m.knots[0], &n.knots[0])
        && near(&m.knots[1], &n.knots[1])
}

/// Converts `faces` of `record` at once. Each face Edit Face reads a net of (`face_edit_net`) has
/// that net after, at the same indices and untrimmed; each other face, a plane, reads as trimmed
/// on its box. Returns how many of each, and the converted record.
fn keeps_the_edit_nets(record: &Brep, faces: &[usize], what: &str) -> ([usize; 2], Brep) {
    let (after, _) = convert_faces(record, faces).unwrap();
    let mut counts = [0, 0];
    for &f in faces {
        let now = face_surface_net(&after, f, 1 << 16).unwrap();
        if let Ok(before) = face_edit_net(record, f, 1 << 16) {
            assert!(
                one_net(&before, &now) && !now.trimmed,
                "{what} face {f}: {before:?} became {now:?}"
            );
            counts[0] += 1;
        } else {
            assert_eq!(surface_kind(&record.faces[f].surface), "plane", "{what}");
            assert!(now.trimmed, "{what} face {f}: {now:?}");
            counts[1] += 1;
        }
        let off = edges_off(&after, f, &after.faces[f].surface);
        assert!(off <= after.tolerance, "{what} face {f}: edges {off} off");
    }
    // each face faces the way it did: its uses in the shells are the ones it had
    assert_eq!(after.shells, record.shells, "{what}");
    assert_eq!(after.edges, record.edges, "{what}");
    (counts, after)
}

/// A converted face has the net Edit Face moved on it before (points, weights, knots, direction),
/// so an edit saved on that net stays on it: a box's six faces, and a cylinder's, a frustum's, a
/// cone's, a sphere's and a torus's round face. The round bodies' caps are circles, which have no
/// such net: two on the cylinder and the frustum, one on the cone.
#[test]
fn a_converted_face_has_the_net_edit_face_moves() {
    for (what, body, want) in [
        (
            "box",
            make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]),
            [6, 0],
        ),
        ("cylinder", make_cylinder([0.0; 3], 10.0, 20.0), [1, 2]),
        ("frustum", make_cone([0.0; 3], 10.0, 5.0, 10.0), [1, 2]),
        ("cone", make_cone([0.0; 3], 10.0, 0.0, 10.0), [1, 1]),
        ("sphere", make_sphere([1.0, 2.0, 3.0], 5.0), [1, 0]),
        ("torus", make_torus([0.0; 3], 10.0, 2.0), [1, 0]),
    ] {
        let (record, _) = body.unwrap().to_record().unwrap();
        let all: Vec<usize> = (0..record.faces.len()).collect();
        assert_eq!(keeps_the_edit_nets(&record, &all, what).0, want, "{what}");
    }
}

/// The closed outline `corners` (in the XY plane, counter-clockwise) 10 mm up.
fn prism(corners: &[[f64; 2]]) -> Body {
    let at = |i: usize| {
        let [x, y] = corners[i % corners.len()];
        [x, y, 0.0]
    };
    let outline: Vec<Profile> = (0..corners.len())
        .map(|i| Profile::Line {
            start: at(i),
            end: at(i + 1),
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&outline, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// The two ends of a prism (its faces square to z), by record index.
fn ends(record: &Brep) -> Vec<usize> {
    let level = |f: &Face| {
        let mut z = Vec::new();
        for l in &f.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                for v in record.edges[u.edge as usize].vertices {
                    z.push(record.vertices[v as usize].point[2]);
                }
            }
        }
        z.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-9)
    };
    (0..record.faces.len())
        .filter(|&f| level(&record.faces[f]))
        .collect()
}

/// Planar ends of three and four sides that aren't rectangles take the net Edit Face moves, whole:
/// a trapezoid of 20 and 10 by 10 (150 mm²) and a right triangle of 20 by 10 (100 mm², its fourth
/// side collapsed to a corner). An end Edit Face has no net of keeps its own box and is trimmed on
/// it: a pentagon ((0, 0), (10, 0), (12, 6), (5, 10), (-2, 6): half of 60 + 90 + 50 = 100 mm²) and
/// a dart whose Coons patch folds at its reflex corner ((0, 0), (4, 0), (1, 1), (0, 4): half of
/// 4 + 4 = 4 mm²). Their walls are rectangles. The areas stay, and each body stays a solid.
#[test]
fn a_planar_outline_of_three_or_four_sides_is_its_whole_net() {
    for (what, corners, own, area) in [
        (
            "trapezoid",
            &[[0.0, 0.0], [20.0, 0.0], [15.0, 10.0], [5.0, 10.0]][..],
            true,
            150.0,
        ),
        (
            "triangle",
            &[[0.0, 0.0], [20.0, 0.0], [0.0, 10.0]][..],
            true,
            100.0,
        ),
        (
            "pentagon",
            &[
                [0.0, 0.0],
                [10.0, 0.0],
                [12.0, 6.0],
                [5.0, 10.0],
                [-2.0, 6.0],
            ][..],
            false,
            100.0,
        ),
        (
            "dart",
            &[[0.0, 0.0], [4.0, 0.0], [1.0, 1.0], [0.0, 4.0]][..],
            false,
            4.0,
        ),
    ] {
        let (record, _) = prism(corners).to_record().unwrap();
        let all: Vec<usize> = (0..record.faces.len()).collect();
        let (counts, after) = keeps_the_edit_nets(&record, &all, what);
        let walls = corners.len();
        let want = if own { [walls + 2, 0] } else { [walls, 2] };
        assert_eq!(counts, want, "{what}");
        let (converted, order) = Body::from_record(&after, true).unwrap();
        for f in ends(&after) {
            let a = converted.face_area(&order, f, 1e-9).unwrap();
            assert!((a - area).abs() <= 1e-6 * area, "{what} face {f}: area {a}");
        }
        assert!(converted.is_manifold_solid().unwrap(), "{what}");
    }
}

/// A quarter disc's ends (r 10, two radii and an arc: π·10²/4 = 78.540 mm²) have three edges, one
/// an arc: each takes the rational net Edit Face reads, whole, its arc a side at the arc's own
/// pace.
#[test]
fn a_planar_face_with_an_arc_is_its_whole_rational_net() {
    let line = |start: [f64; 3], end: [f64; 3]| Profile::Line { start, end };
    let outline = [
        line([0.0; 3], [10.0, 0.0, 0.0]),
        Profile::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: 0.0,
            end: PI / 2.0,
        },
        line([0.0, 10.0, 0.0], [0.0; 3]),
    ];
    let up = [0.0, 0.0, 1.0];
    let body = extrude(&outline, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let (record, _) = body.to_record().unwrap();
    let flat = ends(&record);
    let (counts, after) = keeps_the_edit_nets(&record, &flat, "quarter disc");
    assert_eq!(counts, [2, 0]);
    let (converted, order) = Body::from_record(&after, true).unwrap();
    for f in flat {
        let net = face_surface_net(&after, f, 1 << 16).unwrap();
        assert!(net.rational && !net.trimmed, "{net:?}");
        let a = converted.face_area(&order, f, 1e-9).unwrap();
        assert!((a - 25.0 * PI).abs() <= 1e-6 * 25.0 * PI, "area {a}");
    }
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

/// Moves the plane of face `f` of `record` by `off` along the coordinate `axis`, its edges left where
/// they are.
fn move_plane(record: &mut Brep, f: usize, axis: usize, off: f64) {
    match &mut record.faces[f].surface {
        Surface::Plane { origin, .. } => origin[axis] += off,
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            for p in [origin, u_point, v_point] {
                p[axis] += off;
            }
        }
        s => panic!("a plane, not {}", surface_kind(s)),
    }
}

/// The normal of planar face `f` of the axis-parallel box `record`: the one coordinate the corners
/// of its net share.
fn box_face_axis(record: &Brep, f: usize) -> usize {
    let points = face_edit_net(record, f, 1 << 16).unwrap().net.points;
    (0..3)
        .find(|&c| points.iter().all(|p| (p[c] - points[0][c]).abs() < 1e-9))
        .unwrap()
}

/// A plane whose edges lie off it converts to that plane, not to the net of its edges, and still on
/// the net Edit Face moves: each face of a 10 mm cube with its plane moved along its normal by a
/// quarter of the tolerance, and by 0.6 of it (past the half the kernel holds a trim to), its edges
/// left where they are, as an importer may write it. The net Edit Face reads is the edges' own, its
/// four points at the cube's corners; the converted face has the same points at the same indices,
/// each moved by just that much along the normal, and is all of its net.
#[test]
fn a_plane_whose_edges_lie_off_it_stays_where_it_was() {
    let body = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (exact, faces) = faces_of(&body, "plane");
    assert_eq!(faces.len(), 6);
    for part in [0.25, 0.6] {
        for &f in &faces {
            let off = part * exact.tolerance;
            let before = face_edit_net(&exact, f, 1 << 16).unwrap().net.points;
            let axis = box_face_axis(&exact, f);
            let mut record = exact.clone();
            move_plane(&mut record, f, axis, off);
            let (after, _) = convert_faces(&record, &[f]).unwrap();
            let now = face_surface_net(&after, f, 1 << 16).unwrap();
            assert!(!now.trimmed, "face {f}, {part}: {now:?}");
            assert_eq!(now.net.points.len(), 4);
            for (p, mut want) in now.net.points.iter().zip(before) {
                want[axis] += off;
                for c in 0..3 {
                    assert!(
                        (p[c] - want[c]).abs() <= 1e-12,
                        "face {f}, {part}: {p:?}, not {want:?}"
                    );
                }
            }
        }
    }
}

/// Edge `edge` of `record`, a straight one, written as the rational line between its ends with weights
/// 1 and 1 + `d`, and its pcurves with it: the same points at an uneven pace. At the fraction s of
/// its interval it is L s(1 - s)d / (1 + s d) ahead of the even pace, L its length: L d / 4 at the
/// middle, to first order in d.
fn uneven(record: &mut Brep, edge: usize, d: f64) {
    let w = 1.0 + d;
    let e = &mut record.edges[edge];
    let c = {
        let curve = e.nurbs.as_ref().unwrap_or(&e.curve);
        solidcore::eval::CurveEval::new(&solidcore_convert::curve(curve).unwrap()).unwrap()
    };
    let [t0, t1] = e.interval;
    let (p, q) = (c.point(t0).unwrap(), c.point(t1).unwrap());
    e.nurbs = None;
    e.curve = Curve::RationalSpline {
        knots: vec![t0, t0, t1, t1],
        homogeneous: vec![[p.x, p.y, p.z, 1.0], [q.x * w, q.y * w, q.z * w, w]],
    };
    for l in record.faces.iter_mut().flat_map(|f| &mut f.loops) {
        let Loop::Edges { edges } = l else { continue };
        for u in edges.iter_mut().filter(|u| u.edge as usize == edge) {
            let [a, b] = pcurve_ends(&u.pcurve).unwrap();
            u.pcurve = Curve2::RationalSpline {
                knots: vec![t0, t0, t1, t1],
                homogeneous: vec![[a[0], a[1], 1.0], [b[0] * w, b[1] * w, w]],
            };
        }
    }
}

/// An edge is held to the surface its converted face gets, not only to the net the edges make: each
/// face of a 10 mm cube read at a tolerance of `body` nm, its edges and vertices at `edges` nm, its
/// plane moved `e` nm off its edges and one of them `t` nm uneven in pace ([`uneven`]). The
/// net runs every side at an even pace and is put on the plane, so on it that edge is
/// sqrt(e² + t²) from its pcurve, and the kernel holds an edge to a face within both zones, half of
/// `edges` and half of the face's tolerance (the least of its edges', its vertices' and the
/// body's).
///
/// At 1000 throughout, that is 1000: 450 uneven is taken, and 950 off, and 600 off with 450
/// uneven (750); 950 off with 450 uneven is 1051, so that face keeps its plane's own form, on
/// which the edge is the 950 off it was. With the edges at 3000 and the body at 1000 it is 2000:
/// 1900 off is taken, and with 900 uneven it is 2102, past that though not past the edge's own
/// 3000. The pace alone is held to half the edge's own tolerance: with the edges at 1000 and the
/// body at 3000, 600 uneven is past 500.
#[test]
fn an_edge_off_its_plane_and_uneven_is_held_to_the_face_it_gets() {
    let (exact, faces) = faces_of(&make_box([0.0; 3], [10.0; 3]).unwrap(), "plane");
    // a nanometre, in mm
    let nm = 1e-6;
    for (body, edges, e, t, on_net) in [
        (1000.0, 1000.0, 0.0, 450.0, true),
        (1000.0, 1000.0, 950.0, 0.0, true),
        (1000.0, 1000.0, 600.0, 450.0, true),
        (1000.0, 1000.0, 950.0, 450.0, false),
        (1000.0, 3000.0, 1900.0, 0.0, true),
        (1000.0, 3000.0, 1900.0, 900.0, false),
        (3000.0, 1000.0, 0.0, 600.0, false),
    ] {
        for &f in &faces {
            let what = format!("face {f}, {body} {edges} {e} {t}");
            let mut record = exact.clone();
            record.tolerance = body * nm;
            for x in &mut record.edges {
                x.tolerance = edges * nm;
            }
            for v in &mut record.vertices {
                v.tolerance = edges * nm;
            }
            move_plane(&mut record, f, box_face_axis(&exact, f), e * nm);
            let Loop::Edges { edges: uses } = &record.faces[f].loops[0] else {
                panic!("a cube's face has edges")
            };
            let edge = uses[0].edge as usize;
            uneven(&mut record, edge, 4.0 * t * nm / 10.0);
            let was = edges_off(&record, f, &record.faces[f].surface);
            assert!((was - e * nm).abs() <= 1e-9, "{what}: {was} before");
            let (after, _) = convert_faces(&record, &[f]).unwrap();
            let now = face_surface_net(&after, f, 1 << 16).unwrap();
            let off = edges_off(&after, f, &after.faces[f].surface);
            let want = if on_net { (e * e + t * t).sqrt() } else { e };
            // (the pace is t to first order: 3e-4 of it less at the most)
            assert!(
                (off - want * nm).abs() <= 1e-3 * t * nm + 1e-9,
                "{what}: {off}"
            );
            if t > 0.0 {
                assert_eq!(!now.trimmed, on_net, "{what}: {now:?}");
            }
            let both_zones = (edges + edges.min(body)) / 2.0 * nm;
            assert!(off <= both_zones, "{what}: {off}, past {both_zones}");
        }
    }
}

/// The bilinear patch with these corners over [0, 1]²: u from the first pair to the second, v along
/// each pair.
fn patch(points: [[[f64; 3]; 2]; 2]) -> GapFace {
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: points.iter().map(|row| row.to_vec()).collect(),
    };
    GapFace::new(&surface, [[0.0, 1.0]; 2]).unwrap().unwrap()
}

/// An edge that runs along a side of a patch takes the line between the side's corners, bit for
/// bit, whichever way it runs: on the trapezoid (0, 0), (20, 0), (15, 10), (5, 10) over [0, 1]²
/// (u along the 20 side), the side v = 1 is the edge from (5, 10) to (15, 10). `None` where the
/// line is not the edge: the side v = 0's corners (its ends 11.18 mm from the edge's), the side's
/// own turned over, and an edge on the side at another pace (a quadratic whose middle control
/// point is 2 mm off the middle, so 1 mm off the line at half way: 2·½·½·2). A malformed ask is an
/// error.
#[test]
fn a_corner_line_is_taken_only_for_the_side_at_its_own_pace() {
    let on = patch([
        [[0.0, 0.0, 0.0], [5.0, 10.0, 0.0]],
        [[20.0, 0.0, 0.0], [15.0, 10.0, 0.0]],
    ]);
    let top = Curve::Line {
        start: [5.0, 10.0, 0.0],
        end: [15.0, 10.0, 0.0],
    };
    let back = Curve::Line {
        start: [15.0, 10.0, 0.0],
        end: [5.0, 10.0, 0.0],
    };
    let uneven = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![[5.0, 10.0, 0.0], [12.0, 10.0, 0.0], [15.0, 10.0, 0.0]],
    };
    let (a, b) = ([0.0, 1.0], [1.0, 1.0]);
    let ask = |c: &Curve, ends: [[f64; 2]; 2]| on.corner_line(c, [0.0, 1.0], ends, 1e-6);
    let line = |from, to| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![from, to],
    };
    assert_eq!(ask(&top, [a, b]).unwrap(), Some(line(a, b)));
    assert_eq!(ask(&back, [b, a]).unwrap(), Some(line(b, a)));
    assert_eq!(ask(&top, [b, a]).unwrap(), None);
    assert_eq!(ask(&top, [[0.0, 0.0], [1.0, 0.0]]).unwrap(), None);
    assert_eq!(ask(&uneven, [a, b]).unwrap(), None);
    assert!(on.corner_line(&top, [1.0, 0.0], [a, b], 1e-6).is_err());
    let lost = [a, [f64::NAN, 1.0]];
    assert!(on.corner_line(&top, [0.0, 1.0], lost, 1e-6).is_err());
    assert!(on.corner_line(&top, [0.0, 1.0], [a, b], 0.0).is_err());
}

/// The line is held to its edge at every parameter, the edge's knots included. On the unit square's
/// side y = 0 an edge of degree 1 with knots 1/32 and 1/16 is (t, 0) but at t = 1/32, where it is
/// 1e-3 mm ahead: off the side's line by 1e-3 there and by nothing from 1/16 on, so evaluating at
/// every sixteenth sees no gap. A tolerance of 1e-6 (held within half of it) refuses the line; one
/// of 3e-3 takes it.
#[test]
fn a_corner_line_is_held_to_its_edge_between_samples() {
    let on = patch([
        [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
    ]);
    let kinked = Curve::Spline {
        knots: vec![0.0, 0.0, 1.0 / 32.0, 1.0 / 16.0, 1.0, 1.0],
        points: [0.0, 1.0 / 32.0 + 1e-3, 1.0 / 16.0, 1.0]
            .map(|x| [x, 0.0, 0.0])
            .to_vec(),
    };
    let side = [[0.0, 0.0], [1.0, 0.0]];
    let ask = |tolerance| {
        on.corner_line(&kinked, [0.0, 1.0], side, tolerance)
            .unwrap()
    };
    assert_eq!(ask(1e-6), None);
    assert!(ask(3e-3).is_some());
}
