//! The history tests of a raised band and an emboss that came from the kernel adapter's record tests, with the helpers they use.

use solidcraft_math::det::DetMath;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::body::Body;
use solidcraft_kernel::history::BodyHistory as _;
use solidcraft_kernel::history::{Change, FaceOrigin};
use solidcraft_math::prelude::*;

const END: FaceOrigin = FaceOrigin::Cap { end: true };

/// Mesh vertices of each face.
fn points(b: &Body) -> Vec<Vec<Vec3>> {
    mesh_points(b).0
}

/// Mesh vertices of each face, and its triangles' centres (off a curved face by up to the
/// mesh's tolerance).
fn mesh_points(b: &Body) -> (Vec<Vec<Vec3>>, Vec<Vec<Vec3>>) {
    let m = b.mesh(&solidcraft_kernel::MeshTolerance::chord(b.size() * 1e-3)).unwrap();
    let (mut corners, mut centres) = (vec![Vec::new(); b.face_count()], vec![Vec::new(); b.face_count()]);
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let c = t.map(|i| m.positions[i as usize]);
        corners[*f as usize].extend(c);
        centres[*f as usize].push((c[0] + c[1] + c[2]) * (1.0 / 3.0));
    }
    (corners, centres)
}

/// The segments (of all `loops`, numbered in order) every point lies on.
fn under(loops: &[&Loop2], pts: &[Vec2], tol: f64) -> Vec<usize> {
    let segs: Vec<Seg2> = loops.iter().flat_map(|l| l.segs.iter().copied()).collect();
    (0..segs.len()).filter(|k| !pts.is_empty() && pts.iter().all(|q| segs[*k].point_at(segs[*k].closest_param(*q)).dist(*q) < tol)).collect()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
}

fn rotated(l: &Loop2, k: usize) -> Loop2 {
    let mut segs = l.segs.clone();
    segs.rotate_left(k);
    Loop2 { segs }
}

/// Kept faces are their origins, unchanged; each edge an operand still owns is that edge (a new
/// edge, where two faces meet, has a Meet origin instead).
fn check_kept(result: &Body, input: &Body) {
    let h = result.history().unwrap();
    h.check(result, &[input]).unwrap();
    let (rf, inf) = (result.faces(1e-3).unwrap(), input.faces(1e-3).unwrap());
    for (f, p) in rf.iter().zip(&h.faces) {
        if let (Change::Kept, [FaceOrigin::Face { operand: 0, face }]) = (p.change, p.origins.as_slice()) {
            assert!(f.centroid.dist(inf[*face].centroid) < 1e-6, "face {}", f.index);
        }
    }
    let (re, ie) = (result.edges(1e-3).unwrap(), input.edges(1e-3).unwrap());
    let mut owned = 0;
    for (e, p) in re.iter().zip(&h.edges) {
        for o in &p.origins {
            let edge = match o {
                solidcraft_kernel::history::EdgeOrigin::Edge { operand: 0, edge } => edge,
                solidcraft_kernel::history::EdgeOrigin::Meet { .. } => continue,
                _ => panic!("{o:?}"),
            };
            assert!(e.mid.dist(ie[*edge].mid) < 1e-6, "edge {}", e.index);
            owned += 1;
        }
    }
    assert!(owned > 0);
}

/// The input edge (among `edges`) nearest the face: the edge a wall stands on.
fn nearest_edge(result: &Body, face: usize, input: &Body, edges: &[usize]) -> usize {
    let c = result.faces(1e-3).unwrap()[face].centroid;
    let mids = input.edges(1e-3).unwrap();
    *edges.iter().min_by(|a, b| c.dist(mids[**a].mid).total_cmp(&c.dist(mids[**b].mid))).unwrap()
}

#[test]
fn raised_band_reports_kept_trimmed_and_new_faces() {
    let b = solidcraft_kernel::box_solid(Vec3::new(-40.0, -30.0, 0.0), Vec3::new(40.0, 30.0, 30.0)).unwrap();
    let sh = solidcraft_kernel::shell(&b, &[Vec3::new(0.0, 0.0, 30.0)], 2.0).unwrap();
    let lip = crate::lip::raise_band(&sh, Vec3::new(0.0, 29.0, 30.0), 0.5, 1.5, false).unwrap();
    check_kept(&lip, &sh);
    let h = lip.history().unwrap();
    let rim = h.faces.iter().find(|f| f.change == Change::Modified).unwrap();
    let [FaceOrigin::Face { operand: 0, face: rim }] = rim.origins.as_slice() else { panic!() };
    // The rim's inner loop: the edges the walls stand on.
    let loop_edges: Vec<usize> =
        solidcraft_kernel::history::edge_faces(sh.record()).iter().enumerate().filter(|(_, fs)| fs.contains(rim)).map(|(i, _)| i).collect();
    let mut walls = 0;
    for (i, f) in h.faces.iter().enumerate() {
        if let [FaceOrigin::Edge { operand: 0, edge }] = f.origins.as_slice() {
            assert_eq!(*edge, nearest_edge(&lip, i, &sh, &loop_edges));
            walls += 1;
        }
    }
    // Two walls per inner edge (the face's and the band's), and the band's top.
    assert_eq!(walls, 8);
    assert_eq!(h.faces.iter().filter(|f| f.origins == [FaceOrigin::Offset { operand: 0, face: *rim }]).count(), 1);
    assert_eq!(h.faces.iter().filter(|f| f.change == Change::Kept).count(), sh.face_count() - 1);
}

#[test]
fn emboss_reports_kept_trimmed_and_profile_faces() {
    let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let plane = Plane::new(Vec3::Y * 10.0, -Vec3::X, Vec3::Z).unwrap();
    let profile = Region2 { outer: rotated(&rect(-2.0, 5.0, 2.0, 10.0), 1), holes: vec![] };
    for depth in [1.0, -1.0] {
        let e = crate::emboss::emboss_cylinder(&body, &plane, std::slice::from_ref(&profile), depth).unwrap();
        check_kept(&e, &body);
        let h = e.history().unwrap();
        assert_eq!(h.faces.iter().filter(|f| f.change == Change::Kept).count(), body.face_count() - 1);
        assert_eq!(h.faces.iter().filter(|f| f.change == Change::Modified).count(), 1);
        assert_eq!(h.faces.iter().filter(|f| f.origins == [END]).count(), 1);
        // Each wall over its segment: the sketch's y is the cylinder's z, its x the arc length.
        for (pts, f) in points(&e).iter().zip(&h.faces) {
            let [FaceOrigin::Profile { segment }] = f.origins.as_slice() else { continue };
            let back: Vec<Vec2> = pts.iter().map(|p| Vec2::new(10.0 * (-p.x).det_atan2(p.y), p.z)).collect();
            assert_eq!(under(&[&profile.outer], &back, 1e-6), [*segment]);
        }
    }
}

/// #25861: a dome replaces only the picked face, so every other face of the body is reported as
/// kept from its original face index and the new cap face is generated.
#[test]
fn dome_reports_kept_and_generated_faces() {
    let cyl = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 13.0, 14.0).unwrap();
    let bottom = cyl.faces(1e-3).unwrap().iter().find(|f| f.centroid.z.abs() < 1e-6).unwrap().index;
    let domed_cyl = solidcraft_kernel::dome(&cyl, bottom, 3.0, solidcraft_kernel::DomeShape::Elliptical, false).unwrap();
    check_kept(&domed_cyl, &cyl);
    let h = domed_cyl.history().unwrap();
    assert_eq!(h.faces.iter().filter(|f| f.change == Change::Kept).count(), cyl.face_count() - 1);
    assert_eq!(h.faces.iter().filter(|f| f.change == Change::Generated && f.origins.is_empty()).count(), 1);
    let cyl_sources = cyl.face_sources().unwrap();
    let domed_cyl_sources = domed_cyl.face_sources().unwrap();
    for (prov, src) in h.faces.iter().zip(domed_cyl_sources) {
        match (prov.change, prov.origins.as_slice()) {
            (Change::Kept, [FaceOrigin::Face { operand: 0, face }]) => assert_eq!(src, &cyl_sources[*face]),
            (Change::Generated, []) => assert!(src.is_none()),
            other => panic!("unexpected dome face provenance: {other:?}"),
        }
    }

    let bx = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let box_bottom = bx.faces(1e-3).unwrap().iter().find(|f| f.centroid.z.abs() < 1e-6).unwrap().index;
    let domed_box = solidcraft_kernel::dome(&bx, box_bottom, 4.0, solidcraft_kernel::DomeShape::Elliptical, false).unwrap();
    check_kept(&domed_box, &bx);
    let hb = domed_box.history().unwrap();
    assert_eq!(hb.faces.iter().filter(|f| f.change == Change::Kept).count(), bx.face_count() - 1);
    assert!(hb.faces.iter().any(|f| f.change == Change::Generated && f.origins.is_empty()));
    let box_sources = bx.face_sources().unwrap();
    let domed_box_sources = domed_box.face_sources().unwrap();
    for (prov, src) in hb.faces.iter().zip(domed_box_sources) {
        match (prov.change, prov.origins.as_slice()) {
            (Change::Kept, [FaceOrigin::Face { operand: 0, face }]) => assert_eq!(src, &box_sources[*face]),
            (Change::Generated, []) => assert!(src.is_none()),
            other => panic!("unexpected dome face provenance: {other:?}"),
        }
    }
}

/// tangency-labs/solidcore#3409: a wrap across a complete wall's seam turns the body about its
/// axis, which moves only the seam. A wall a split cut into pieces has edges of the design's own
/// between them: no wrap moves those or the other pieces, which stay kept as they were. A Ø20
/// cylinder 20 long, its wall split by the plane through its axis (three pieces with the seam),
/// embossed by a 6 wide outline clear of the pieces' edges (kept) and across one (refused, as
/// across any face's edge).
#[test]
fn emboss_on_a_split_wall_keeps_the_other_pieces_in_place() {
    let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let wall = body.faces(1e-3).unwrap().iter().find(|f| (f.centroid.z - 10.0).abs() < 1e-6).unwrap().index;
    let (split, _) = solidcraft_kernel::split_faces_with_map(&body, &[wall], &solidcraft_kernel::SplitTool::Plane(Plane::XZ)).unwrap();
    assert_eq!(split.face_count(), 5);
    // The edges between the pieces: lines along the axis, at the sketch's x (arc length from the
    // line x = 0 the sketch touches, towards -X).
    let lines: Vec<Vec3> = split.edges(1e-3).unwrap().iter().map(|e| e.mid).filter(|m| (m.z - 10.0).abs() < 1e-6).collect();
    assert_eq!(lines.len(), 3);
    let plane = Plane::new(Vec3::Y * 10.0, -Vec3::X, Vec3::Z).unwrap();
    let mut wrapped = 0;
    for offset in [0.0, 4.0, -4.0, 8.0, -8.0, 13.0, -13.0, 15.0, -15.0] {
        let profile = Region2 { outer: rect(offset - 3.0, 5.0, offset + 3.0, 10.0), holes: vec![] };
        let crosses = lines.iter().any(|m| (10.0 * (-m.x).det_atan2(m.y) - offset).abs() < 3.0);
        match crate::emboss::emboss_cylinder(&split, &plane, std::slice::from_ref(&profile), 1.0) {
            Ok(e) => {
                let h = e.history().unwrap();
                h.check(&e, &[&split]).unwrap();
                let (rf, inf) = (e.faces(1e-3).unwrap(), split.faces(1e-3).unwrap());
                for (f, p) in rf.iter().zip(&h.faces) {
                    if let (Change::Kept, [FaceOrigin::Face { operand: 0, face }]) = (p.change, p.origins.as_slice()) {
                        assert!(f.centroid.dist(inf[*face].centroid) < 1e-6, "offset {offset}: kept face {} moved", f.index);
                    }
                }
                let mids: Vec<Vec3> = e.edges(1e-3).unwrap().iter().map(|x| x.mid).collect();
                for p in &lines {
                    assert!(mids.iter().any(|m| m.dist(*p) < 1e-6), "offset {offset}: the edge at {p:?} moved");
                }
                assert!(!crosses, "offset {offset}: a profile across a piece's edge is wrapped");
                wrapped += 1;
            }
            Err(err) => assert!(crosses, "offset {offset}: {err}"),
        }
    }
    assert!(wrapped > 0);
}
