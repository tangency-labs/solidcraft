use super::*;
use crate::services::tess::EvaluateMesh as _;
use crate::{BoolOp, boolean, box_solid, cylinder, measure, sphere, torus};
use cad_geom::det::DetMath;

/// A plate with a row of holes and a rounded rim along one edge (so that it is no prism the 2D
/// route would take), as a large body many small regions are cut from.
fn plate() -> Body {
    let rim = cylinder(Vec3::new(0.0, 0.0, 3.0), Vec3::X, 4.0, 300.0).unwrap();
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(300.0, 200.0, 3.0)).unwrap();
    plate = boolean(&plate, &rim, BoolOp::Union).unwrap().unwrap();
    for k in 0..12 {
        let hole = cylinder(Vec3::new(20.0 + 22.0 * k as f64, 100.0, -1.0), Vec3::Z, 2.6, 5.0).unwrap();
        plate = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    }
    plate
}

/// Regions cut from a body that keeps its meshes come out as from the body itself, to the bit.
/// SMLib's booleans read the exact record and mesh neither operand, so they leave the memo
/// empty; the body's own meshing then fills it once per tolerance and reuses it.
#[test]
fn regions_cut_from_a_body_keeping_its_meshes_are_unchanged() {
    let plate = plate();
    let kept = plate.keeping_meshes();
    for k in [0.0, 3.0, 7.0] {
        let x = 20.0 + 22.0 * k;
        let region = box_solid(Vec3::new(x - 8.0, 92.0, -2.0), Vec3::new(x + 8.0, 108.0, 5.0)).unwrap();
        let want = boolean(&plate, &region, BoolOp::Intersect).unwrap().unwrap();
        let got = boolean(&kept, &region, BoolOp::Intersect).unwrap().unwrap();
        let (w, g) = (measure(&want).unwrap(), measure(&got).unwrap());
        assert_eq!(got.face_count(), want.face_count(), "region at {x}");
        assert_eq!(g.volume.to_bits(), w.volume.to_bits(), "region at {x}");
        let cut = boolean(&kept, &region, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(
            measure(&cut).unwrap().volume.to_bits(),
            measure(&boolean(&plate, &region, BoolOp::Cut).unwrap().unwrap()).unwrap().volume.to_bits()
        );
    }
    let memo = kept.meshes.as_ref().unwrap();
    assert_eq!(memo.made.lock().unwrap().len(), 0, "a boolean meshes neither operand");
    // A mesh from the memo is the mesh made afresh.
    let (a, b) = (kept.mesh(&crate::MeshTolerance::chord(0.05)).unwrap(), plate.mesh(&crate::MeshTolerance::chord(0.05)).unwrap());
    let (a2, _) = (kept.mesh(&crate::MeshTolerance::chord(0.05)).unwrap(), ());
    assert_eq!(memo.made.lock().unwrap().len(), 1, "one tolerance, one meshing");
    for m in [&a, &a2] {
        assert_eq!(m.triangles, b.triangles);
        assert!(
            m.positions
                .iter()
                .zip(&b.positions)
                .all(|(p, q)| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits() && p.z.to_bits() == q.z.to_bits())
        );
    }
}

/// A copy whose solid was replaced does not take meshes of the solid it replaced.
#[test]
fn a_copy_with_another_solid_makes_its_own_meshes() {
    let kept = plate().keeping_meshes();
    let other = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mut swapped = kept.clone();
    swapped.record = other.record.clone();
    swapped.smlib = other.smlib.clone();
    let _ = kept.mesh(&crate::MeshTolerance::chord(0.5)).unwrap();
    let m = swapped.mesh(&crate::MeshTolerance::chord(0.5)).unwrap();
    assert_eq!(m.triangles.len(), other.mesh(&crate::MeshTolerance::chord(0.5)).unwrap().triangles.len());
}

#[test]
fn cylinder_end_at_finds_both_ends_without_tessellating() {
    let base = Vec3::new(1.0, 2.0, 3.0);
    for axis in [Vec3::Z, Vec3::new(-2.0, 3.0, 6.0) / 7.0] {
        let body = cylinder(base, axis, 2.0, 5.0).unwrap().keeping_meshes();
        // Two caps and the wall, two rim edges and the seam, one vertex per rim.
        let topology = crate::topo::merged_topology(&body).unwrap();
        assert_eq!((topology.faces, topology.edges, topology.vertices, body.record().shells.len()), (3, 3, 2, 1));
        let top = base + axis * 5.0;
        for (center, outward) in [(base, -axis), (top, axis)] {
            let hit = crate::cylinder_end_at(&body, center).unwrap();
            let start = hit.axis_point + hit.axis * hit.start;
            let end = hit.axis_point + hit.axis * hit.end;
            let (at, direction) = if start.dist(center) < end.dist(center) { (start, -hit.axis) } else { (end, hit.axis) };
            assert!(at.dist(center) < 1e-9, "{at:?} vs {center:?}");
            assert!(direction.dist(outward) < 1e-9, "{direction:?} vs {outward:?}");
            assert!((hit.radius - 2.0).abs() < 1e-9 && !hit.internal, "{hit:?}");
            assert!(((hit.end - hit.start) - 5.0).abs() < 1e-9, "{hit:?}");
        }
        assert!(crate::cylinder_end_at(&body, base + axis * 2.5).is_none());
        assert!(crate::cylinder_end_at(&body, top + Vec3::X * 0.1).is_none());
        assert!(body.meshes.as_ref().unwrap().made.lock().unwrap().is_empty());
    }
}

#[test]
fn cylinder_end_at_obeys_a_cancelled_watch() {
    struct Cancelled;
    impl crate::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }

        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    let body = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 5.0).unwrap().keeping_meshes();
    assert!(crate::watch::watching(std::sync::Arc::new(Cancelled), || crate::cylinder_end_at(&body, Vec3::ZERO)).is_none());
    let [(face, _)] = cylinder_walls(&body)[..] else { panic!("expected one cylindrical wall") };
    assert!(crate::watch::watching(std::sync::Arc::new(Cancelled), || crate::cylinder_face(&body, face)).is_none());
    assert!(body.meshes.as_ref().unwrap().made.lock().unwrap().is_empty());
}

#[test]
fn cylinder_end_at_uses_the_extreme_of_an_oblique_trim() {
    let tube = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let slant = solidcore_record::Plane { origin: Vec3::Z * 10.0, x: Vec3::X, y: Vec3::new(0.0, 2.0, -1.0).normalized().unwrap() };
    let lower = crate::split_by_plane(&tube, &slant).unwrap().into_iter().find(|body| body.exact_bounds().unwrap().min.z < 1.0).unwrap();
    // On x² + y² = 25, the cap z = 10 - y/2 reaches its maximum at y = -5.
    let hit = crate::cylinder_end_at(&lower, Vec3::Z * 12.5).unwrap();
    let end = hit.axis_point + hit.axis * hit.end;
    assert!(end.dist(Vec3::Z * 12.5) < 1e-9, "projected axial extreme: {end:?}");
}

#[test]
fn cylinder_end_at_distinguishes_a_bore_from_a_mesh_body() {
    let stock = box_solid(Vec3::new(-4.0, -4.0, 0.0), Vec3::new(4.0, 4.0, 3.0)).unwrap();
    let tool = cylinder(-Vec3::Z, Vec3::Z, 1.0, 5.0).unwrap();
    let bore = boolean(&stock, &tool, BoolOp::Cut).unwrap().unwrap().keeping_meshes();
    let hit = crate::cylinder_end_at(&bore, Vec3::Z * 3.0).unwrap();
    assert!(hit.internal, "{hit:?}");
    assert!((hit.radius - 1.0).abs() < 1e-9, "{hit:?}");
    assert!(((hit.end - hit.start) - 3.0).abs() < 1e-9, "{hit:?}");
    assert!(bore.meshes.as_ref().unwrap().made.lock().unwrap().is_empty());

    let mesh = bore.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    let triangles = crate::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    assert!(crate::cylinder_end_at(&triangles, Vec3::Z * 3.0).is_none());
}

fn cylinder_walls(body: &Body) -> Vec<(usize, f64)> {
    (0..body.face_count())
        .filter_map(|face| match crate::face_surface(body, face) {
            Some(crate::FaceSurface::Cylinder { radius, .. }) => Some((face, radius)),
            _ => None,
        })
        .collect()
}

#[test]
fn cylinder_face_preserves_the_frame_and_side_of_square_rims() {
    let base = Vec3::new(1.0, 2.0, 3.0);
    for axis in [Vec3::Z, Vec3::new(-2.0, 3.0, 6.0) / 7.0] {
        let shaft = cylinder(base, axis, 4.0, 5.0).unwrap();
        let drill = cylinder(base - axis, axis, 1.0, 7.0).unwrap();
        let tube = boolean(&shaft, &drill, BoolOp::Cut).unwrap().unwrap().keeping_meshes();
        // Two caps and two walls, each wall with two closed rims and one seam.
        let counts = crate::topo::merged_topology(&tube).unwrap();
        assert_eq!((counts.faces, counts.edges, counts.vertices, tube.record().shells.len()), (4, 6, 4, 1));
        let mut walls = cylinder_walls(&tube);
        assert_eq!(walls.len(), 2);
        walls.sort_by(|(_, a), (_, b)| a.total_cmp(b));
        for ((face, _), (radius, internal)) in walls.into_iter().zip([(1.0, true), (4.0, false)]) {
            let Some(crate::FaceSurface::Cylinder { origin, axis: native_axis, .. }) = crate::face_surface(&tube, face) else {
                panic!("face {face} must be a cylinder");
            };
            let c = crate::cylinder_face(&tube, face).unwrap();
            assert_eq!(c.axis_point, origin);
            assert_eq!(c.axis, native_axis);
            assert!((c.radius - radius).abs() < 1e-12, "{c:?}");
            assert_eq!(c.internal, internal, "{c:?}");
            let (start, end) = (c.axis_point + c.axis * c.start, c.axis_point + c.axis * c.end);
            let (bottom, top) = if c.axis.dot(axis) > 0.0 { (start, end) } else { (end, start) };
            // Both rims are square to the axis. Their axial coordinates are constant everywhere.
            assert!(bottom.dist(base) < 1e-9 && top.dist(base + axis * 5.0) < 1e-9, "{c:?}");
        }
        assert!(tube.meshes.as_ref().unwrap().made.lock().unwrap().is_empty());
    }
}

#[test]
fn cylinder_face_reaches_the_extreme_of_an_oblique_trim() {
    let shaft = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let slant = solidcore_record::Plane { origin: Vec3::Z * 10.0, x: Vec3::X, y: Vec3::new(0.0, 2.0, -1.0).normalized().unwrap() };
    let lower = crate::split_by_plane(&shaft, &slant).unwrap().into_iter().find(|body| body.exact_bounds().unwrap().min.z < 1.0).unwrap();
    let counts = crate::topo::merged_topology(&lower).unwrap();
    assert_eq!((counts.faces, counts.edges, counts.vertices, lower.record().shells.len()), (3, 3, 2, 1));
    let [(face, _)] = cylinder_walls(&lower)[..] else { panic!("expected one cylindrical wall") };
    // On x² + y² = 25, the true rim z = 10 - y/2 reaches 12.5 at y = -5.
    let c = crate::cylinder_face(&lower, face).unwrap();
    let a = (c.axis_point + c.axis * c.start).z;
    let b = (c.axis_point + c.axis * c.end).z;
    assert!(a.min(b).abs() < 1e-9, "the wall starts at z = {}, expected 0", a.min(b));
    assert!((a.max(b) - 12.5).abs() < 1e-9, "the wall reaches z = {}, expected 12.5", a.max(b));
}

#[test]
fn cylinder_face_reaches_the_peak_of_a_traced_rim() {
    let shaft = cylinder(Vec3::Z * 2.0, Vec3::Z, 5.0, 28.0).unwrap();
    let cross = cylinder(Vec3::new(-20.0, 0.0, 10.0), Vec3::X, 10.0, 40.0).unwrap();
    let cut = boolean(&shaft, &cross, BoolOp::Intersect).unwrap().unwrap();
    let walls = cylinder_walls(&cut);
    // The lower plane and the two cylinder walls enclose one shell.
    assert_eq!((crate::topo::merged_topology(&cut).unwrap().faces, walls.len(), cut.record().shells.len()), (3, 2, 1));
    let [(face, _)] = walls.iter().copied().filter(|(_, radius)| (*radius - 5.0).abs() < 1e-9).collect::<Vec<_>>()[..] else {
        panic!("expected one shaft wall: {walls:?}");
    };
    assert!(crate::face_edge_indices(&cut, face).into_iter().any(|e| {
        use solidcore_record::brep::Curve;
        matches!(cut.record().edges[e].parameters(), Curve::SurfaceIntersection { .. } | Curve::Spline { .. } | Curve::RationalSpline { .. })
    }));
    let c = crate::cylinder_face(&cut, face).unwrap();
    // On the shaft the crossing cylinder gives z = 10 + sqrt(100 - y²), with a maximum
    // of 20 at y = 0. Its lower half lies below the shaft's flat bottom at z = 2.
    let a = (c.axis_point + c.axis * c.start).z;
    let b = (c.axis_point + c.axis * c.end).z;
    assert!((a.min(b) - 2.0).abs() < 1e-9, "the wall starts at z = {}", a.min(b));
    let tol = (cut.size() * 1e-6).max(1e-6);
    assert!((a.max(b) - 20.0).abs() <= tol, "the wall reaches z = {}, expected 20", a.max(b));

    // A trace keeps the original circle pick as its reference. The point query used to
    // resolve that reference must agree with the indexed query used for its current point.
    let pick = Vec3::new(5.0, 0.0, 19.0);
    let by_point = crate::cylinder_face_at(&cut, pick).unwrap();
    let p = (by_point.axis_point + by_point.axis * by_point.start).z;
    let q = (by_point.axis_point + by_point.axis * by_point.end).z;
    assert!((a.max(b) - p.max(q)).abs() <= tol, "indexed: {}, by point: {}", a.max(b), p.max(q));
}

/// A placed copy that shows its original's display is planned as the original, moved: the same
/// triangles on every face, its points the original's placed (so within the original's chord of
/// the copy's surfaces), and the original planned once for every copy.
#[test]
fn a_placed_copy_is_planned_as_its_original_moved() {
    let part = plate();
    let share = DisplayShare::new(part.clone());
    let (angle, shift) = (0.7f64, Vec3::new(50.0, -20.0, 5.0));
    let (c, s) = (angle.det_cos(), angle.det_sin());
    let t = [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [shift.x, shift.y, shift.z, 1.]];
    let copies: Vec<Body> =
        (0..2).map(|_| crate::transform(&part, shift, Vec3::ZERO, Vec3::Z, angle).unwrap().with_display_share(&share, t)).collect();
    let tol = crate::MeshTolerance::display_of(part.size());
    let original = part.mesh_plan(&tol).unwrap().evaluate_mesh();
    for copy in &copies {
        let m = copy.mesh_of(&copy.mesh_plan(&tol).unwrap()).unwrap();
        assert_eq!(m.triangles, original.triangles);
        assert_eq!(m.tri_face, original.tri_face);
        let placed = placed_mesh(&original, &t).unwrap();
        let far = m.positions.iter().zip(&placed.positions).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
        assert!(far < 1e-9, "{far}");
    }
    assert_eq!(share.0.plans.lock().unwrap().len(), 1, "planned once for both copies");
}

/// The mesh made with a body's display plan is the one [`Body::mesh`] plans afresh, to the bit: for
/// the body (another body made the same way, so that no kept mesh answers), and for a placed copy,
/// which shows its original's mesh moved whatever plan it is given.
#[test]
fn a_mesh_made_with_the_plan_is_the_mesh_planned_afresh() {
    let (planned, afresh) = (plate(), plate());
    let t = display_tolerance(planned.size());
    let plan = planned.mesh_plan_shared(&t).unwrap();
    let mesh = planned.mesh_with_plan(&t, &plan).unwrap();
    assert!(same_mesh(&mesh, &afresh.mesh(&t).unwrap()));
    assert!(same_mesh(&mesh, &planned.mesh(&t).unwrap()), "kept by record, as Body::mesh keeps it");
    let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [50., -20., 5., 1.]];
    let placed = crate::transform(&afresh, Vec3::new(50.0, -20.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
    let copy = || placed.clone().with_display_share(&DisplayShare::new(afresh.clone()), at);
    let (a, b) = (copy(), copy());
    let plan = a.mesh_plan_shared(&t).unwrap();
    assert!(same_mesh(&a.mesh_with_plan(&t, &plan).unwrap(), &b.mesh(&t).unwrap()));
}

/// A placed copy's mesh is made of the plan its share made of the original at that tolerance:
/// the viewport asks for a copy's display plan first and its mesh next, and the original was
/// planned a second time for the mesh (every new shared part of a large assembly twice, on the
/// window thread). Here the share holds, under the display tolerance, the original's plan at a
/// coarser one, so a mesh made of that plan is told apart from one planned again.
#[test]
fn a_placed_copys_mesh_takes_the_plan_its_share_made() {
    let part = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let t = display_tolerance(part.size());
    let coarse = crate::MeshTolerance { chord: t.chord * 20.0, angle: None };
    let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [50., -20., 5., 1.]];
    let share = DisplayShare::new(part.clone());
    let copy = crate::transform(&part, Vec3::new(50.0, -20.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap().with_display_share(&share, at);
    let held = share.0.original.mesh_plan_untimed(&coarse).map(MadePlan::new).unwrap();
    share.0.plans.lock().unwrap().push((t.key(), std::sync::Arc::new(held)));
    let want = part.mesh(&coarse).unwrap();
    let afresh = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap().mesh(&t).unwrap();
    assert_ne!(want.triangles.len(), afresh.triangles.len(), "the two tolerances mesh differently");
    let mesh = copy.mesh(&t).unwrap();
    assert_eq!(mesh.triangles, want.triangles, "the copy's mesh planned the original again");
    assert_eq!(mesh.tri_face, want.tri_face);
    // Moved into the copy's place, as before.
    let placed = placed_mesh(&want, &at).unwrap();
    let far = mesh.positions.iter().zip(&placed.positions).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
    assert!(far < 1e-9, "{far}");
}

/// The mesh path is strict about its spec (an angle past the shaping's bound is refused, never
/// clamped), and a mesh body gives its own triangles with nothing to report.
#[test]
fn export_mesh_refuses_a_spec_out_of_range_and_gives_a_mesh_bodys_own_triangles() {
    let part = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
    let e = part.export_mesh(&MeshSpec { min_angle: 31.0, ..MeshSpec::chord(0.01) }).unwrap_err().to_string();
    assert!(e.contains("smallest angle"), "{e}");
    let tri = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
    let (mesh, stats) = tri.export_mesh(&MeshSpec::chord(0.01)).unwrap();
    assert_eq!(mesh.triangles.len(), 4);
    assert_eq!(stats, PlanStats::default());
}

/// Two meshes the same to the bit: points, triangles, edges and every edge flag.
fn same_mesh(a: &Mesh, b: &Mesh) -> bool {
    let bits = |p: &[Vec3]| p.iter().flat_map(|q| [q.x.to_bits(), q.y.to_bits(), q.z.to_bits()]).collect::<Vec<u64>>();
    bits(&a.positions) == bits(&b.positions)
        && bits(&a.normals) == bits(&b.normals)
        && a.triangles == b.triangles
        && a.tri_face == b.tri_face
        && a.edges.len() == b.edges.len()
        && a.edges.iter().zip(&b.edges).all(|(x, y)| bits(x) == bits(y))
        && a.seams == b.seams
        && a.smooth_edges == b.smooth_edges
        && a.sharp_edges == b.sharp_edges
        && a.edge_faces == b.edge_faces
}

/// The mesh a body's record gave lately (`mesh_cache`) is the mesh made afresh, to the bit, for
/// the body and every copy sharing its record; a copy with split lines of its own, or another
/// record, is never given it.
#[test]
fn a_mesh_kept_by_record_is_the_mesh_made_afresh() {
    let body = plate();
    let t = crate::MeshTolerance::chord((body.size() * 2e-3).max(1e-3));
    let fresh = body.mesh_of(&body.mesh_plan(&t).unwrap()).unwrap();
    let first = body.mesh(&t).unwrap();
    let again = body.clone().mesh(&t).unwrap();
    assert!(same_mesh(&first, &fresh) && same_mesh(&again, &fresh));
    // Split along one of its edges on purpose: that edge is kept sharp, so its flags differ.
    let line = fresh.edges.iter().position(|e| e.len() > 1).unwrap();
    let split = body.clone().with_split_lines(Some(std::sync::Arc::new(vec![fresh.edges[line].clone()])));
    let split_fresh = split.mesh_of(&split.mesh_plan(&t).unwrap()).unwrap();
    assert!(same_mesh(&split.mesh(&t).unwrap(), &split_fresh));
    assert!(same_mesh(&body.mesh(&t).unwrap(), &fresh), "the split copy's mesh is its own");
    let other = box_solid(Vec3::ZERO, Vec3::new(300.0, 200.0, 3.0)).unwrap();
    let ot = crate::MeshTolerance::chord((other.size() * 2e-3).max(1e-3));
    assert!(same_mesh(&other.mesh(&ot).unwrap(), &other.mesh_of(&other.mesh_plan(&ot).unwrap()).unwrap()));
}

/// `Body::mesh_face_centres` reads the triangles of `Body::mesh` at its tolerance, to the bit,
/// without the display edges' flags: its centres are the area-weighted ones saved piece numbers were
/// given by, the unflagged triangles kept by record never stand in for a mesh (the next `mesh` is the
/// flagged one made afresh), and a flagged mesh kept first is read as it is.
#[test]
fn mesh_face_centres_read_the_meshes_triangles_without_its_edge_flags() {
    let bits = |centres: &[Vec3]| -> Vec<[u64; 3]> { centres.iter().map(|c| [c.x.to_bits(), c.y.to_bits(), c.z.to_bits()]).collect() };
    let centres_of = |m: &Mesh, n: usize| -> Vec<[u64; 3]> {
        let mut acc = vec![(0.0_f64, Vec3::ZERO); n];
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let [a, b, c] = m.tri(t).unwrap();
            let ar = (b - a).cross(c - a).len() * 0.5;
            let slot = &mut acc[*f as usize];
            slot.0 += ar;
            slot.1 += (a + b + c) * (ar / 3.0);
        }
        bits(&acc.into_iter().map(|(ar, c)| if ar > 0.0 { c / ar } else { Vec3::ZERO }).collect::<Vec<_>>())
    };
    let tol = 0.01;
    let t = crate::MeshTolerance::chord(tol);
    // Unflagged first: the centres of the flagged mesh made afresh.
    let body = plate();
    let fresh = body.mesh_of(&body.mesh_plan(&t).unwrap()).unwrap();
    let centres = body.mesh_face_centres(tol).unwrap();
    assert_eq!(bits(&centres), centres_of(&fresh, body.face_count()));
    // The triangles kept for the record are not given for a mesh: that is flagged, as made afresh.
    assert!(same_mesh(&body.mesh(&t).unwrap(), &fresh));
    // Flagged first (now kept): the same centres again.
    assert_eq!(bits(&body.mesh_face_centres(tol).unwrap()), bits(&centres));
    // A body made anew, meshed before its centres are asked for.
    let other = plate();
    let mesh = other.mesh(&t).unwrap();
    assert_eq!(bits(&other.mesh_face_centres(tol).unwrap()), centres_of(&mesh, other.face_count()));
    assert!(same_mesh(&other.mesh(&t).unwrap(), &mesh));
}

/// `Body::mesh_face_centre_balls` holds the centre each face has on the mesh, on flat, round and
/// doubly curved faces, narrow ones and partial ones, from parts of a few millimetres to metres,
/// and gives none for a mesh body.
#[test]
fn a_faces_mesh_centre_lies_in_its_ball() {
    let tol = 0.01;
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let mut held = 0;
    for s in [0.3, 1.0, 10.0, 100.0] {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x * s, y * s, z * s);
        let rod = cylinder(at(-15.0, 0.0, 0.0), Vec3::X, 5.0 * s, 30.0 * s).unwrap();
        let block = box_solid(at(1.0, -9.0, -3.0), at(9.0, 2.0, 9.0)).unwrap();
        let bodies = [
            // two pieces, each rod's end shaped like a saddle
            cut(&rod, &cylinder(at(0.0, -15.0, 0.0), Vec3::Y, 5.001 * s, 30.0 * s).unwrap()),
            cut(&rod, &block),
            cut(&sphere(at(0.0, 0.0, 0.0), 7.0 * s).unwrap(), &block),
            cut(
                &crate::build::revolve_about_axis(at(0.0, 0.0, 0.0), -Vec3::Z, &[[0.0, 0.0], [8.0 * s, 0.0], [0.5 * s, 12.0 * s], [0.0, 12.0 * s]])
                    .remove(0),
                &block,
            ),
            cut(&torus(at(0.0, 0.0, 0.0), 8.0 * s, 2.0 * s).unwrap(), &block),
            // a narrow ring, wide on one side
            cut(&cylinder(at(0.0, 0.0, 0.0), Vec3::Z, 6.0 * s, s).unwrap(), &cylinder(at(0.3, 0.0, -1.0), Vec3::Z, 5.5 * s, 3.0 * s).unwrap()),
        ];
        for (k, body) in bodies.iter().enumerate() {
            let centres = body.mesh_face_centres(tol).unwrap();
            for (face, centre) in centres.iter().enumerate() {
                let Some(ball) = body.mesh_face_centre_balls(&[face], tol) else { continue };
                let (middle, reach) = ball[0];
                let off = (*centre - middle).len();
                assert!(off <= reach, "size {s}, body {k}, face {face}: {off} from its middle, past {reach}");
                held += 1;
            }
        }
    }
    assert!(held > 80, "only {held} faces had a ball");
    let facets = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap();
    assert!(facets.mesh_face_centre_balls(&[0], tol).is_none());
}

#[test]
fn face_list_measures_an_eccentric_bore_without_tessellating() {
    let stock = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 5.0).unwrap();
    let tool = cylinder(Vec3::new(3.0, 0.0, -1.0), Vec3::Z, 2.0, 7.0).unwrap();
    let body = boolean(&stock, &tool, BoolOp::Cut).unwrap().unwrap().keeping_meshes();
    let topo = crate::topo::merged_topology(&body).unwrap();
    assert_eq!((topo.faces, topo.edges, topo.vertices, body.record().shells.len()), (4, 6, 4, 1));

    for tol in [0.2, 0.001] {
        let faces = body.faces(tol).unwrap();
        assert_eq!(faces.len(), topo.faces);
        assert!(faces.iter().enumerate().all(|(index, f)| f.index == index));
        for (z, normal) in [(0.0, -Vec3::Z), (5.0, Vec3::Z)] {
            let cap = faces.iter().find(|f| f.plane_normal.is_some_and(|n| n.dist(normal) < 1e-9)).unwrap();
            // Subtract a disk of area 4π at x = 3 from one of area 100π at x = 0.
            let area = 96.0 * std::f64::consts::PI;
            let centre = Vec3::new(-0.125, 0.0, z);
            assert!((cap.area - area).abs() < area * 1e-8, "area at chord {tol}: {} vs {area}", cap.area);
            assert!(cap.centroid.dist(centre) < 1e-8, "centroid at chord {tol}: {:?} vs {centre:?}", cap.centroid);
        }
        let walls: Vec<_> = faces.iter().filter(|f| f.plane_normal.is_none()).collect();
        assert_eq!(walls.len(), 2);
        for (x, radius) in [(0.0, 10.0), (3.0, 2.0)] {
            let centre = Vec3::new(x, 0.0, 2.5);
            let area = std::f64::consts::TAU * radius * 5.0;
            assert!(walls.iter().any(|f| f.centroid.dist(centre) < 1e-8 && (f.area - area).abs() < area * 1e-8), "{walls:?}");
        }
    }
    assert!(body.meshes.as_ref().unwrap().made.lock().unwrap().is_empty());
}

/// The list measures its faces side by side: every face's area and centre are, to the bit, those
/// of the face measured alone on a body made anew, also where some faces were measured before.
#[test]
fn face_list_gives_each_face_as_measured_alone() {
    let bits = |(area, c): (f64, Vec3)| [area, c.x, c.y, c.z].map(f64::to_bits);
    let alone = plate();
    let alone: Vec<_> = (0..alone.face_count()).map(|i| bits(alone.face_centroid(i).unwrap().unwrap())).collect();
    assert!(alone.len() > 12, "a plate with twelve holes: {}", alone.len());
    for known in [0, 1, 5] {
        let body = plate();
        for i in 0..known {
            body.face_centroid(i * 2).unwrap().unwrap();
        }
        let listed: Vec<_> = body.faces(0.01).unwrap().iter().map(|f| bits((f.area, f.centroid))).collect();
        assert_eq!(listed, alone, "{known} faces measured before");
        let kept: Vec<_> = (0..body.face_count()).map(|i| bits(body.face_centroid(i).unwrap().unwrap())).collect();
        assert_eq!(kept, alone);
    }
}

#[test]
fn face_list_keeps_the_other_faces_when_one_trim_encloses_no_area() {
    let cube = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let mut record = cube.record().clone();
    let collapsed = 2;
    let face = &mut record.faces[collapsed];
    let [[u0, u1], [v0, v1]] = face.domain;
    let v = (v0 + v1) * 0.5;
    let solidcore_record::brep::Loop::Edges { edges } = &mut face.loops[0] else { panic!("a box face has an edge loop") };
    // The four trims trace the same segment back and forth. Only this face loses its area.
    assert_eq!(edges.len(), 4);
    for (i, edge) in edges.iter_mut().enumerate() {
        let [a, b] = record.edges[edge.edge as usize].interval;
        let points = if (i % 2 == 0) == edge.forward { vec![[u0, v], [u1, v]] } else { vec![[u1, v], [u0, v]] };
        edge.pcurve = solidcore_record::brep::Curve2::Spline { knots: vec![a, a, b, b], points }.into();
    }
    let body = Body::from_record(record).unwrap().keeping_meshes();
    assert!(body.face_centroid(collapsed).unwrap().is_none());

    let faces = body.faces(0.01).unwrap();
    assert_eq!((faces.len(), body.edge_count(), body.vertex_count(), body.record().shells.len()), (6, 12, 8, 1));
    let reference = cube.faces(0.01).unwrap();
    for (index, (face, original)) in faces.iter().zip(reference).enumerate() {
        assert_eq!(face.index, index);
        if index == collapsed {
            assert_eq!(face.area, 0.0);
            assert_eq!(face.centroid, Vec3::ZERO);
            assert!(face.plane_normal.is_none());
        } else {
            assert!((face.area - 4.0).abs() < 1e-8, "{face:?}");
            assert!(face.centroid.dist(original.centroid) < 1e-8, "{face:?}");
            assert_eq!(face.plane_normal, original.plane_normal);
        }
    }
    assert_eq!(body.cached_mesh_count(), 0);
}

#[test]
fn face_list_keeps_the_exterior_faces_of_a_partitioned_solid() {
    let outer = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let inner = box_solid(Vec3::new(3.0, 3.0, 3.0), Vec3::new(7.0, 7.0, 7.0)).unwrap();
    let hollow = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
    let mut record = hollow.record().clone();
    // Both bounded regions are material. The inner shell is now a partition.
    let void = record.regions.iter_mut().find(|region| region.void).unwrap();
    void.void = false;
    let body = Body::from_record(record).unwrap();
    let faces = body.faces(0.01).unwrap();
    assert_eq!((faces.len(), body.edge_count(), body.vertex_count(), body.record().shells.len()), (12, 24, 16, 2));
    for (index, face) in faces.iter().enumerate() {
        assert_eq!(face.index, index);
        if face.plane_normal.is_some() {
            assert!((face.area - 100.0).abs() < 1e-8, "{face:?}");
        } else {
            assert!((face.area - 16.0).abs() < 1e-8, "{face:?}");
        }
    }
    assert_eq!(faces.iter().filter(|face| face.plane_normal.is_some()).count(), 6);
}

#[test]
fn face_list_keeps_the_facets_of_an_imported_mesh() {
    let body = crate::mesh_body(&[Vec3::ZERO, Vec3::X * 3.0, Vec3::Y * 6.0], &[[0, 1, 2]]).unwrap();
    let faces = body.faces(0.01).unwrap();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].index, 0);
    assert_eq!(faces[0].area, 9.0);
    assert_eq!(faces[0].centroid, Vec3::new(1.0, 2.0, 0.0));
    assert_eq!(faces[0].plane_normal, Some(Vec3::Z));

    let folded = crate::mesh_body(&[Vec3::ZERO, Vec3::X * 3.0, Vec3::Y * 6.0, Vec3::Z * 6.0], &[[0, 1, 2], [0, 3, 1]]).unwrap();
    let faces = folded.faces(0.01).unwrap();
    // Two perpendicular triangles, each of area 9 and with the same x centroid.
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].area, 18.0);
    assert_eq!(faces[0].centroid, Vec3::new(1.0, 1.0, 1.0));
    assert_eq!(faces[0].plane_normal, None);
}

/// A mesh body is one face, as before #34710: `face_count` is 1 and its display mesh names face 0
/// on every triangle, so a pick or highlight that reads a face index from the mesh finds the one
/// entry of the face list, the whole surface (a 2 mm cube: area 24, centroid at its centre).
#[test]
fn a_mesh_bodys_picked_face_index_is_its_one_listed_face() {
    let corners: Vec<Vec3> = (0..8).map(|i| Vec3::new((i & 1) as f64 * 2.0, (i >> 1 & 1) as f64 * 2.0, (i >> 2 & 1) as f64 * 2.0)).collect();
    let cube = [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    let body = crate::mesh_body(&corners, &cube).unwrap();
    assert!(body.is_closed_mesh());
    let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert_eq!((body.face_count(), mesh.triangles.len()), (1, 12));
    assert!(mesh.tri_face.iter().all(|f| *f == 0), "{:?}", mesh.tri_face);
    let faces = body.faces(0.01).unwrap();
    assert_eq!(faces.len(), body.face_count());
    assert_eq!((faces[0].index, faces[0].plane_normal), (0, None));
    assert!((faces[0].area - 24.0).abs() < 1e-12 && faces[0].centroid.dist(Vec3::new(1.0, 1.0, 1.0)) < 1e-12, "{:?}", faces[0]);
}

/// #24520: the export of the issue's 20 x 10 x 5 box with its flat faces compact is the 12
/// triangles of its six rectangles; `export_mesh` is `export_mesh_with` shaped, bit for bit, and
/// gives more.
#[test]
fn a_box_exported_with_compact_planar_faces_is_twelve_triangles() {
    let part = box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let spec = MeshSpec::chord(part.size() * 2e-4);
    let (compact, _) = part.export_mesh_with(&spec, crate::PlanarFaces::Compact).unwrap();
    assert_eq!(compact.triangles.len(), 12);
    let (default, _) = part.export_mesh(&spec).unwrap();
    let (shaped, _) = part.export_mesh_with(&spec, crate::PlanarFaces::Shaped).unwrap();
    assert!(same_mesh(&default, &shaped), "export_mesh is the shaped mode");
    assert!(default.triangles.len() > 12, "{}", default.triangles.len());
}

/// #24520: a plate with a hole through it, exported with its flat faces compact: the hole's wall
/// has the same triangles as by default, the flat faces fewer, and the volume the triangles
/// enclose is the default's.
#[test]
fn compact_planar_faces_leave_a_curved_wall_as_it_was() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 6.0)).unwrap();
    let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 8.0).unwrap();
    let part = boolean(&plate, &pin, BoolOp::Cut).unwrap().expect("a body");
    let spec = MeshSpec::chord(part.size() * 2e-4);
    let (compact, _) = part.export_mesh_with(&spec, crate::PlanarFaces::Compact).unwrap();
    let (default, _) = part.export_mesh(&spec).unwrap();
    assert!(compact.triangles.len() < default.triangles.len(), "{} against {}", compact.triangles.len(), default.triangles.len());
    let per_face = |m: &Mesh| {
        let mut n = std::collections::BTreeMap::<u32, usize>::new();
        for f in &m.tri_face {
            *n.entry(*f).or_default() += 1;
        }
        n
    };
    let (nc, nd) = (per_face(&compact), per_face(&default));
    let changed: Vec<u32> = nd.keys().copied().filter(|f| nc.get(f) != nd.get(f)).collect();
    // Only flat faces change: a box minus a cylinder has 7 flat faces (6, the top and bottom holed)
    // and the hole's wall.
    assert!(changed.len() <= 6 + 1 && changed.len() < nd.len(), "{changed:?} of {nd:?}");
    let volume = |m: &Mesh| -> f64 {
        m.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| m.positions[i as usize]);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    };
    let (vc, vd) = (volume(&compact), volume(&default));
    assert!((vc - vd).abs() < 1e-6 * vd.abs(), "{vc} against {vd}");
}

/// A part, a copy of it moved by `at`'s translation that shows the part's shared display, and
/// the share.
fn copy_sharing_its_display() -> (Body, Body, DisplayShare) {
    let part = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [50., -20., 5., 1.]];
    let share = DisplayShare::new(part.clone());
    let copy = crate::transform(&part, Vec3::new(50.0, -20.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap().with_display_share(&share, at);
    (part, copy, share)
}

/// A refinement planning a part finer through one of its placed copies, on its own thread,
/// holds nothing another copy's display plan needs: the window asked for that plan meanwhile
/// and waited on the share's lock until the fine plan was made, tens of seconds on a large part
/// (#32123). The fine plan's making is held here until the display plan has come; a display
/// plan that waits for it fails the test after 20 s.
#[test]
fn a_copys_display_plan_does_not_wait_for_a_finer_plan_being_made() {
    let (part, copy, share) = copy_sharing_its_display();
    let t = display_tolerance(part.size());
    let fine = crate::MeshTolerance { chord: t.chord / 16.0, angle: t.angle };
    let (shared, copy, t, fine) = (&share.0, &copy, &t, &fine);
    let (started, making) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (answer, answered) = std::sync::mpsc::channel();
    let got = std::thread::scope(|s| {
        let maker = s.spawn(move || {
            remembered(&shared.plans, fine, || {
                let _ = started.send(());
                let _ = held.recv();
                shared.original.mesh_plan_untimed(fine).map(MadePlan::new)
            })
            .is_ok()
        });
        making.recv().unwrap();
        s.spawn(move || {
            let _ = answer.send(copy.mesh_plan_shared(t).is_ok());
        });
        let got = answered.recv_timeout(std::time::Duration::from_secs(20));
        // The fine plan goes on whatever came, so that every thread ends.
        let _ = release.send(());
        assert!(maker.join().unwrap(), "the fine plan");
        got
    });
    assert_eq!(got, Ok(true), "the copy's display plan waited for a finer plan being made");
    let kept = share.0.plans.lock().unwrap();
    assert!(kept.iter().any(|(k, _)| *k == t.key()) && kept.iter().any(|(k, _)| *k == fine.key()), "both plans kept");
}

/// Threads asking a share for the same plan at once still plan the part once: the second takes
/// the first's plan, the same allocation, whether it came while the plan was being made (and
/// waited for it) or after.
#[test]
fn threads_asking_a_share_for_the_same_plan_plan_it_once() {
    let (part, _, share) = copy_sharing_its_display();
    let t = display_tolerance(part.size());
    let fine = crate::MeshTolerance { chord: t.chord / 16.0, angle: t.angle };
    let (shared, fine) = (&share.0, &fine);
    let (started, making) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let again = std::sync::atomic::AtomicBool::new(false);
    let again = &again;
    let (first, second) = std::thread::scope(|s| {
        let first = s.spawn(move || {
            remembered(&shared.plans, fine, || {
                let _ = started.send(());
                let _ = held.recv();
                shared.original.mesh_plan_untimed(fine).map(MadePlan::new)
            })
            .unwrap()
        });
        making.recv().unwrap();
        let second = s.spawn(move || {
            remembered(&shared.plans, fine, || {
                again.store(true, std::sync::atomic::Ordering::SeqCst);
                shared.original.mesh_plan_untimed(fine).map(MadePlan::new)
            })
            .unwrap()
        });
        let _ = release.send(());
        (first.join().unwrap(), second.join().unwrap())
    });
    assert!(!again.load(std::sync::atomic::Ordering::SeqCst), "the part was planned twice");
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(share.0.plans.lock().unwrap().len(), 1);
}

/// The plan a share's copies are drawn from stays kept while refinement plans the part finer
/// step after step (the application's four steps, each halving the chord, and one more): the
/// next copy takes it rather than plan the part again on the window thread (#32123).
#[test]
fn refined_plans_leave_a_shares_display_plan_kept() {
    let (part, copy, share) = copy_sharing_its_display();
    let t = display_tolerance(part.size());
    copy.mesh_plan_shared(&t).unwrap();
    for k in 1..=5 {
        let fine = crate::MeshTolerance { chord: t.chord / f64::from(1u32 << k), angle: t.angle };
        copy.mesh_plan_shared(&fine).unwrap();
    }
    let kept = share.0.plans.lock().unwrap();
    assert!(kept.len() <= MEMO_MESHES);
    assert!(kept.iter().any(|(k, _)| *k == t.key()), "a refined plan pushed the display plan out");
}

#[test]
fn a_full_memo_keeps_the_finer_plan_it_just_made() {
    let (part, copy, share) = copy_sharing_its_display();
    let t = display_tolerance(part.size());
    let at = |k: u32| crate::MeshTolerance { chord: t.chord / f64::from(1u32 << k), angle: t.angle };
    for k in 0..MEMO_MESHES as u32 {
        copy.mesh_plan_shared(&at(k)).unwrap();
    }
    let finer = at(MEMO_MESHES as u32);
    let made = std::sync::atomic::AtomicUsize::new(0);
    for _ in 0..2 {
        remembered(&share.0.plans, &finer, || {
            made.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            share.0.original.mesh_plan_untimed(&finer).map(MadePlan::new)
        })
        .unwrap();
    }
    assert_eq!(made.load(std::sync::atomic::Ordering::SeqCst), 1, "the finer plan just made was pushed out at once");
    let kept = share.0.plans.lock().unwrap();
    assert!(kept.iter().any(|(k, _)| *k == t.key()), "the display plan was pushed out");
}

/// A 20 x 20 x 12 mm block (the hole's axis the z axis through its middle) with the void of
/// revolution `section` ((radius, z) points) cut from it.
fn block_with_void(section: &[[f64; 2]]) -> Body {
    let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 12.0)).unwrap();
    let void = crate::revolve_about_axis(Vec3::ZERO, -Vec3::Z, section).pop().unwrap();
    boolean(&block, &void, BoolOp::Cut).unwrap().unwrap()
}

/// The cone a thread's end runs out into: found for a countersink at either end of the bore, its
/// outer rim on the flat end; not found for a counterbore (no cone), for a cone that covers only
/// half the rim, and the outer rim not on a flat face where the bore goes on past the cone; a
/// flat shoulder gives how far out it stays flat; and a shaft's chamfer is found the same way.
#[test]
fn end_opening_finds_the_cone_a_threads_end_runs_out_into() {
    let at = |z: f64| Vec3::new(0.0, 0.0, z);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let top = block_with_void(&[[0.0, -1.0], [2.5, -1.0], [2.5, 9.5], [5.0, 12.0], [6.0, 13.0], [0.0, 13.0]]);
    let found = crate::topo::end_opening(&top, at(9.5), Vec3::Z, 2.5, true).unwrap();
    assert!(near(found.rise, 2.5) && near(found.rim_radius, 5.0) && near(found.slope, 1.0), "{found:?}");
    assert_eq!(found.flat_to, Some(f64::INFINITY));
    // a rim of another radius, or the wrong way out, is none
    assert!(crate::topo::end_opening(&top, at(9.5), Vec3::Z, 2.6, true).is_none());
    assert!(crate::topo::end_opening(&top, at(9.5), -Vec3::Z, 2.5, true).is_none());
    assert!(crate::topo::end_opening(&top, at(9.5), Vec3::Z, 2.5, false).is_none());
    let bottom = block_with_void(&[[0.0, -1.0], [6.0, -1.0], [2.5, 2.5], [2.5, 13.0], [0.0, 13.0]]);
    let found = crate::topo::end_opening(&bottom, at(2.5), -Vec3::Z, 2.5, true).unwrap();
    assert!(near(found.rise, 2.5) && near(found.rim_radius, 5.0), "{found:?}");
    assert_eq!(found.flat_to, Some(f64::INFINITY));
    // no cone: a counterbore
    let counterbore = block_with_void(&[[0.0, -1.0], [2.5, -1.0], [2.5, 10.0], [4.5, 10.0], [4.5, 13.0], [0.0, 13.0]]);
    assert!(crate::topo::end_opening(&counterbore, at(10.0), Vec3::Z, 2.5, true).is_none());
    // a cone over half the rim: the other half milled flat down to the cone's lower rim
    let milled = box_solid(Vec3::new(0.0, -10.0, 9.5), Vec3::new(10.0, 10.0, 14.0)).unwrap();
    let half = boolean(&top, &milled, BoolOp::Cut).unwrap().unwrap();
    assert!(crate::topo::end_opening(&half, at(9.5), Vec3::Z, 2.5, true).is_none());
    // the bore goes on past the cone's outer rim: a cylinder, a second cone; a shoulder's flat
    let cylinder_on = block_with_void(&[[0.0, -1.0], [2.5, -1.0], [2.5, 9.8], [2.7, 10.0], [2.7, 13.0], [0.0, 13.0]]);
    assert_eq!(crate::topo::end_opening(&cylinder_on, at(9.8), Vec3::Z, 2.5, true).unwrap().flat_to, None);
    let two = block_with_void(&[[0.0, -1.0], [2.5, -1.0], [2.5, 9.5], [3.0, 10.5], [5.0, 12.0], [6.0, 13.0], [0.0, 13.0]]);
    assert_eq!(crate::topo::end_opening(&two, at(9.5), Vec3::Z, 2.5, true).unwrap().flat_to, None);
    let shoulder = block_with_void(&[[0.0, -1.0], [2.5, -1.0], [2.5, 8.5], [2.8, 8.8], [4.5, 8.8], [4.5, 13.0], [0.0, 13.0]]);
    let found = crate::topo::end_opening(&shoulder, at(8.5), Vec3::Z, 2.5, true).unwrap();
    assert!(near(found.rise, 0.3) && near(found.rim_radius, 2.8), "{found:?}");
    assert!(near(found.flat_to.unwrap(), 4.5), "{found:?}");
    // a shaft's chamfer
    let shaft = crate::revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, 0.0], [5.0, 0.0], [5.0, 19.8], [4.8, 20.0], [0.0, 20.0]]).pop().unwrap();
    let found = crate::topo::end_opening(&shaft, at(19.8), Vec3::Z, 5.0, false).unwrap();
    assert!(near(found.rise, 0.2) && near(found.rim_radius, 4.8) && near(found.slope, 1.0), "{found:?}");
    assert_eq!(found.flat_to, Some(f64::INFINITY));
    assert!(crate::topo::end_opening(&shaft, at(19.8), Vec3::Z, 5.0, true).is_none());
}

/// A traced cylinder intersection has its axial maximum between display mesh samples.
#[test]
fn cylinder_face_reaches_the_peak_of_a_curved_rim_without_a_mesh() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 2.0), Vec3::Z, 5.0, 25.0).unwrap();
    let cross = cylinder(Vec3::new(-10.0, 0.0, 10.0), Vec3::X, 10.0, 20.0).unwrap();
    let body = boolean(&shaft, &cross, BoolOp::Intersect).unwrap().unwrap().keeping_meshes();
    let before = body.cached_mesh_count();
    let face = crate::cylinder_face_at(&body, Vec3::new(5.0, 0.0, 5.0)).expect("traced rim remains a usable thread face");
    // x²+y²=25 and y²+(z-10)²=100 give z=10+sqrt(100-y²).
    // Its maximum is 10+10=20 at y=0. The lower branch is at most
    // 10-sqrt(75)<2 over the shaft, so the flat cap at z=2 survives.
    let a = face.axis_point.z + face.axis.z * face.start;
    let b = face.axis_point.z + face.axis.z * face.end;
    let tolerance = body.tolerance();
    assert!((a.min(b) - 2.0).abs() <= tolerance, "{face:?}");
    assert!((a.max(b) - 20.0).abs() <= tolerance, "{face:?}");
    assert_eq!(body.cached_mesh_count(), before, "the pick and extent query do not tessellate");
}

/// The points clear of the faces' edges found ahead beside each other are, to the bit, the ones
/// found in turn on a body made anew from the record, and each is asked of the kernel once.
#[test]
fn face_points_found_ahead_are_those_found_in_turn() {
    use std::sync::atomic::Ordering::Relaxed;
    let body = plate();
    let alone = Body::from_record(body.record().clone()).unwrap();
    let reach = 4e-3 * body.size();
    // A corner of the plate: past an edge of nearly every face, so the search runs whole.
    let near = Vec3::new(300.0, 200.0, 3.0);
    let asks: Vec<(usize, Vec3)> = (0..body.face_count()).map(|face| (face, near)).collect();
    assert!(asks.len() >= 8);
    let made = |b: &Body| b.ray_kept.clear_points_made.load(Relaxed);
    let bits = |b: &Body| -> Vec<Option<[u64; 3]>> {
        let point = |&(face, near)| b.face_point_clear_of_edges(face, near, reach).unwrap();
        asks.iter().map(|ask| point(ask).map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])).collect()
    };
    // Stopped work asks the kernel for none of them.
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    stop.within(|| body.warm_face_points_clear_of_edges(&asks, reach));
    assert_eq!(made(&body), 0);
    body.warm_face_points_clear_of_edges(&asks, reach);
    if solidcore_par::threads() > 1 {
        assert_eq!(made(&body), asks.len(), "each found ahead, once");
    }
    let got = bits(&body);
    assert_eq!(got, bits(&alone));
    assert!(got.iter().flatten().count() >= 8, "{got:?}");
    // Asked again, of the body or a clone, or found ahead again: only what had no answer is searched for.
    let (before, none) = (made(&body), got.iter().filter(|p| p.is_none()).count());
    assert_eq!(bits(&body.clone()), got);
    assert_eq!(made(&body) - before, none);
    // Another reach is another question.
    let before = made(&body);
    let _ = body.face_point_clear_of_edges(0, near, 0.5 * reach).unwrap();
    assert_eq!(made(&body) - before, 1);
}

/// A local modifier heals its body once for the same split lines and validation; the moved face is
/// the one a body made anew gives, and a check left to the feature's end is left each time.
#[test]
fn a_body_offset_again_is_healed_once() {
    use crate::Validation;
    use crate::boolean_record::healed;
    let body = plate();
    let same = |a: &Body, b: &Body| std::sync::Arc::ptr_eq(a.record.arc(), b.record.arc());
    let first = healed(&body).unwrap();
    assert!(same(&healed(&body).unwrap(), &first) && same(&healed(&body.clone()).unwrap(), &first));
    let side = [Vec3::new(150.0, 200.0, 1.5)];
    for distance in [1.0, -0.5] {
        let alone = Body::from_record(body.record().clone()).unwrap();
        let (got, want) = (crate::offset_faces(&body, &side, distance).unwrap(), crate::offset_faces(&alone, &side, distance).unwrap());
        assert_eq!(got.record(), want.record(), "{distance}");
        assert_eq!(got.history(), want.history(), "{distance}");
    }
    assert!(same(&healed(&body).unwrap(), &first));
    // Under a mode that leaves the check to the feature's end the heal says so, made or kept.
    let (made, left) = crate::validating(Validation::EachFeature, || healed(&body).unwrap());
    let (kept, left_again) = crate::validating(Validation::EachFeature, || healed(&body).unwrap());
    assert!(left && left_again && same(&made, &kept) && !same(&made, &first));
    assert!(kept.unchecked.is_some() && first.unchecked.is_none());
    // Other split lines are another heal; a body that lets its forms go lets the heal go.
    let split = body.clone().with_split_lines(Some(std::sync::Arc::new(vec![vec![Vec3::ZERO, Vec3::new(300.0, 0.0, 0.0)]])));
    let split = healed(&split).unwrap();
    assert!(!same(&split, &kept) && same(&healed(&body).unwrap(), &healed(&body).unwrap()));
    let last = healed(&body).unwrap();
    body.release_kernel_form();
    let next = healed(&body).unwrap();
    assert!(!same(&next, &last));
    // So does letting them go without the body in hand, and a heal being made then is not kept.
    let forms = body.kernel_forms();
    forms.release();
    assert!(!forms.held());
    let late = crate::validation::healed_once(&body, || {
        let made = crate::heal::heal(&body, body.split_keep());
        forms.release();
        made
    });
    assert!(!same(&late.unwrap(), &next) && !forms.held());
}
