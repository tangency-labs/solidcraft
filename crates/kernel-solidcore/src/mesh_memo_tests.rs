use super::*;
use crate::services::tess::EvaluateMesh as _;
use crate::{BoolOp, boolean, box_solid, cylinder, measure};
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

/// The welded mesh with a size field: fine where the field asks (near the top of a box), the
/// body's own size elsewhere, closed (every side run by exactly two triangles, once each way),
/// each triangle on its B-rep face, each edge's nodes given, and the box's volume exactly
/// (planar faces: the facets are the faces, so the volume is 30 × 20 × 10 to rounding).
#[test]
fn a_welded_mesh_is_fine_where_its_size_field_asks_and_closed() {
    let part = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
    let fine = |p: Vec3| if p.z > 9.0 { 0.5 } else { f64::NAN };
    let (mesh, _) = part.welded_mesh(&MeshSpec::chord(0.01), Some(&fine)).unwrap();
    assert_eq!(mesh.tri_face.len(), mesh.triangles.len());
    assert_eq!(mesh.edges.len(), 12, "a box has twelve edges");
    let mut sides = std::collections::HashMap::new();
    for t in &mesh.triangles {
        for k in 0..3 {
            *sides.entry((t[k], t[(k + 1) % 3])).or_insert(0u32) += 1;
        }
    }
    assert!(sides.iter().all(|(&(a, b), &n)| n == 1 && sides.get(&(b, a)) == Some(&1)), "closed and oriented");
    let p = |i: u32| mesh.positions[i as usize];
    let volume: f64 = mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
    assert!((volume - 6000.0).abs() < 1e-6, "{volume}");
    let longest = |t: &[u32; 3]| (0..3).map(|k| (p(t[k]) - p(t[(k + 1) % 3])).length()).fold(0.0, f64::max);
    let top: Vec<&[u32; 3]> = mesh.triangles.iter().filter(|t| t.iter().all(|&i| p(i).z > 9.999)).collect();
    // The top is 600 mm²; triangles no longer than 1.5 × 0.5 mm a side are at most 0.24 mm² each.
    assert!(top.len() > 2000, "{} triangles on top", top.len());
    assert!(top.iter().all(|t| longest(t) <= 0.75 + 1e-9), "the top keeps to the asked size");
    let low = mesh.triangles.iter().filter(|t| t.iter().all(|&i| p(i).z < 1e-9)).count();
    assert!(low < 200, "the bottom keeps the body's own size: {low} triangles");
    let tri = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
    assert!(tri.welded_mesh(&MeshSpec::chord(0.01), None).is_err(), "a mesh body has no faces");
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
