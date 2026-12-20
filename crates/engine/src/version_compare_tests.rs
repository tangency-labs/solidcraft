use super::*;
use crate::Session;
use serde_json::json;

/// Long enough for every design here: a test that hits it has a real problem.
const LIMIT: Duration = Duration::from_secs(300);

/// A session with one block, `height` tall on a 10 × 20 mm base at the origin, named `Block`.
fn block(height: f64) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": height, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    s
}

/// The design file a save writes when it has no preview to keep (no meshes ready, a design too
/// big for one): the timeline only.
fn file(s: &Session) -> Vec<u8> {
    crate::io::write_design_container(&s.doc).unwrap()
}

/// A mesh from polygons (corners counter-clockwise seen from outside), fanned, corners unshared.
fn mesh(name: &str, polys: &[Vec<[f64; 3]>]) -> MeshData {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    for p in polys {
        let base = (positions.len() / 3) as u32;
        p.iter().for_each(|v| positions.extend_from_slice(v));
        for k in 1..p.len() as u32 - 1 {
            triangles.extend([base, base + k, base + k + 1]);
        }
    }
    MeshData {
        name: name.into(),
        positions: positions.into(),
        triangles: triangles.into(),
        corner_normals: Arc::from(Vec::new()),
        fan_diagonals: Arc::from(Vec::new()),
        color: None,
    }
}

/// An axis-aligned box from `o` with size `s`.
fn cube(name: &str, o: [f64; 3], s: [f64; 3]) -> MeshData {
    let v = |i: usize| [o[0] + s[0] * (i & 1) as f64, o[1] + s[1] * ((i >> 1) & 1) as f64, o[2] + s[2] * ((i >> 2) & 1) as f64];
    let f = |q: [usize; 4]| q.iter().map(|&i| v(i)).collect::<Vec<_>>();
    mesh(name, &[f([0, 2, 3, 1]), f([4, 5, 7, 6]), f([0, 1, 5, 4]), f([2, 6, 7, 3]), f([0, 4, 6, 2]), f([1, 3, 7, 5])])
}

/// A 10 mm cube with the edge along x at y = 0, z = 10 chamfered 1 mm.
fn chamfered(name: &str) -> MeshData {
    let (p0, p1, p2, p3) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]);
    let (t0, t1, t2, t3) = ([0.0, 10.0, 10.0], [10.0, 10.0, 10.0], [0.0, 1.0, 10.0], [10.0, 1.0, 10.0]);
    let (f0, f1) = ([0.0, 0.0, 9.0], [10.0, 0.0, 9.0]);
    mesh(
        name,
        &[
            vec![p0, p3, p2, p1],     // bottom
            vec![p3, t0, t1, p2],     // back y = 10
            vec![t2, t3, t1, t0],     // top
            vec![f0, f1, t3, t2],     // chamfer
            vec![p0, p1, f1, f0],     // front y = 0
            vec![p0, f0, t2, t0, p3], // x = 0
            vec![p1, p2, t1, t3, f1], // x = 10
        ],
    )
}

fn area(m: &MeshData) -> f64 {
    let p = |i: u32| Vec3::new(m.positions[i as usize * 3], m.positions[i as usize * 3 + 1], m.positions[i as usize * 3 + 2]);
    m.triangles.chunks(3).map(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).len() * 0.5).sum()
}

#[test]
fn version_compare_identical_is_unchanged() {
    let a = [cube("Body 1", [0.0; 3], [10.0; 3]), cube("Body 2", [20.0, 0.0, 0.0], [5.0, 6.0, 7.0])];
    let r = compare_versions(&a, &a, None).unwrap();
    assert!(!r.limited);
    assert_eq!(r.bodies.len(), 2);
    assert!(r.bodies.iter().all(|b| b.change == Change::Unchanged));
    assert!(r.pieces.iter().all(|p| p.change == Change::Unchanged));
    assert!((r.bodies[0].volume_a.unwrap() - 1000.0).abs() < 1e-9);
    assert!((0.001..=1.0).contains(&r.tolerance));
}

#[test]
fn version_compare_chamfer_is_a_thin_change() {
    let a = [cube("Body 1", [0.0; 3], [10.0; 3])];
    let b = [chamfered("Body 1")];
    let r = compare_versions(&a, &b, None).unwrap();
    assert_eq!(r.bodies[0].change, Change::Changed);
    assert!((r.bodies[0].volume_b.unwrap() - 995.0).abs() < 1e-9, "{:?}", r.bodies[0]);
    for side in [Side::A, Side::B] {
        let changed: f64 = r.pieces.iter().filter(|p| p.side == side && p.change == Change::Changed).map(|p| area(&p.mesh)).sum();
        let total: f64 = r.pieces.iter().filter(|p| p.side == side).map(|p| area(&p.mesh)).sum();
        // A loses a 1 mm strip on two faces (~20 mm²); B gains the 14 mm² chamfer: not the 600 mm² box.
        assert!(changed > 5.0 && changed < 40.0, "{side:?}: changed {changed} of {total}");
        assert!((total - 600.0).abs() < 10.0, "{side:?}: {total}");
    }
    // Split triangles meet corner to corner: no piece keeps a corner on another's edge, which
    // the viewport would draw as triangles of the wrong colour across a flat face.
    for p in &r.pieces {
        let point = |i: &u32| {
            let k = *i as usize * 3;
            Vec3::new(p.mesh.positions[k], p.mesh.positions[k + 1], p.mesh.positions[k + 2])
        };
        let at: HashSet<[u64; 3]> = p.mesh.triangles.iter().map(|i| key(point(i))).collect();
        for t in p.mesh.triangles.as_chunks::<3>().0 {
            for e in 0..3 {
                let mut inside = Vec::new();
                edge_points(point(&t[e]), point(&t[(e + 1) % 3]), &at, 0, &mut inside);
                assert!(inside.is_empty(), "{:?} {:?}: a T-junction", p.side, p.change);
            }
        }
    }
}

#[test]
fn version_compare_added_and_removed() {
    let one = cube("Body 1", [0.0; 3], [10.0; 3]);
    let other = cube("Body 2", [50.0, 0.0, 0.0], [2.0, 30.0, 1.0]);
    let r = compare_versions(std::slice::from_ref(&one), &[one.clone(), other.clone()], None).unwrap();
    assert_eq!(r.bodies[0].body, "Body 2");
    assert_eq!(r.bodies[0].change, Change::Added);
    assert_eq!(r.bodies[0].volume_a, None);
    assert!(r.pieces.iter().any(|p| p.side == Side::B && p.change == Change::Added && p.body == "Body 2"));
    let r = compare_versions(&[one.clone(), other], &[one], None).unwrap();
    assert_eq!(r.bodies[0].change, Change::Removed);
    assert_eq!(r.bodies[1].change, Change::Unchanged);
    assert!(r.pieces.iter().any(|p| p.side == Side::A && p.change == Change::Removed));
}

#[test]
fn version_compare_matches_a_renamed_body() {
    let a = [cube("Bracket", [0.0; 3], [10.0; 3])];
    let b = [cube("Body 7", [0.0; 3], [10.0; 3])];
    let r = compare_versions(&a, &b, None).unwrap();
    assert_eq!(r.bodies.len(), 1);
    assert_eq!(r.bodies[0].change, Change::Unchanged);
    assert_eq!(r.bodies[0].body, "Bracket → Body 7");
}

#[test]
fn version_compare_merges_meshes_of_one_body() {
    let a = [cube("Body 1", [0.0; 3], [10.0; 3]), cube("Body 1", [20.0, 0.0, 0.0], [10.0; 3])];
    let r = compare_versions(&a, &a, Some(0.01)).unwrap();
    assert_eq!(r.bodies.len(), 1);
    assert!((r.bodies[0].volume_a.unwrap() - 2000.0).abs() < 1e-9);
    assert_eq!(r.tolerance, 0.01);
}

#[test]
fn version_compare_hostile_input_never_panics() {
    let good = cube("Body 1", [0.0; 3], [10.0; 3]);
    let mut nan = good.clone();
    let mut p = nan.positions.to_vec();
    p[4] = f64::NAN;
    nan.positions = p.into();
    assert!(compare_versions(&[nan.clone()], std::slice::from_ref(&good), None).is_err());
    assert!(compare_versions(std::slice::from_ref(&good), &[nan], None).is_err());

    let mut bad = good.clone();
    let mut t = bad.triangles.to_vec();
    t[2] = u32::MAX;
    bad.triangles = t.into();
    assert!(compare_versions(&[bad], std::slice::from_ref(&good), None).is_err());

    let mut ragged = good.clone();
    ragged.positions = ragged.positions[..ragged.positions.len() - 1].to_vec().into();
    assert!(compare_versions(&[ragged], std::slice::from_ref(&good), None).is_err());

    for t in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert!(compare_versions(std::slice::from_ref(&good), std::slice::from_ref(&good), Some(t)).is_err());
    }

    // More triangles than a side may hold: the body is left out, not compared.
    let huge = MeshData { name: "Huge".into(), triangles: [0u32, 1, 2].repeat(MAX_INPUT + 1).into(), ..good.clone() };
    let r = compare_versions(&[good.clone(), huge], std::slice::from_ref(&good), None).unwrap();
    assert!(r.limited);
    assert_eq!(r.bodies.len(), 1);

    // Empty meshes and empty versions.
    let empty = MeshData { triangles: Arc::from(Vec::new()), ..good.clone() };
    let r = compare_versions(&[empty], &[], None).unwrap();
    assert!(r.bodies.is_empty() && r.pieces.is_empty());
    assert!(compare_design_bytes(b"not a design", b"", None, LIMIT).is_err());
}

#[test]
fn version_compare_round_trips_through_json() {
    let r = compare_versions(&[cube("Body 1", [0.0; 3], [10.0; 3])], &[chamfered("Body 1")], None).unwrap();
    let json = serde_json::to_string(&r).unwrap();
    assert!(json.contains("\"changed\""));
    let back: VersionCompare = serde_json::from_str(&json).unwrap();
    assert_eq!(back.pieces.len(), r.pieces.len());
    assert_eq!(back.bodies[0].change, r.bodies[0].change);
    assert_eq!(back.tolerance, r.tolerance);
    assert_eq!(back.pieces[0].mesh, r.pieces[0].mesh);
}

#[test]
fn version_compare_evaluates_designs_saved_without_a_preview() {
    let (low, tall) = (file(&block(5.0)), file(&block(8.0)));
    assert!(crate::io::read_design_preview(&low).is_none(), "no preview stored");
    let same = compare_design_bytes(&low, &low, None, LIMIT).unwrap();
    assert_eq!(same.bodies.len(), 1);
    assert_eq!(same.bodies[0].change, Change::Unchanged);
    assert!(same.warnings.is_empty(), "{:?}", same.warnings);
    let grew = compare_design_bytes(&low, &tall, None, LIMIT).unwrap();
    assert_eq!(grew.bodies[0].change, Change::Changed);
    assert!((grew.bodies[0].volume_a.unwrap() - 1000.0).abs() < 1e-6, "{:?}", grew.bodies[0]);
    assert!((grew.bodies[0].volume_b.unwrap() - 1600.0).abs() < 1e-6, "{:?}", grew.bodies[0]);
    // A plain JSON design compares with a container of the same design.
    let json = crate::io::write_design(&block(5.0).doc).unwrap();
    assert!(!crate::io::is_design_container(&json));
    assert_eq!(compare_design_bytes(&json, &low, None, LIMIT).unwrap().bodies[0].change, Change::Unchanged);
    // Bytes that aren't a design say which side they are.
    let err = compare_design_bytes(&low, b"not a design", None, LIMIT).unwrap_err();
    assert!(err.starts_with("version B"), "{err}");
}

#[test]
fn version_compare_uses_a_stored_preview_without_evaluating() {
    // The file's timeline is empty and its preview shows a 10 × 20 × 5 block: only the preview
    // can say the two match.
    let empty = solidcraft_doc::Document::new("Preview only");
    let preview = crate::io::DesignPreview { meshes: vec![cube("Block", [0.0; 3], [10.0, 20.0, 5.0])], instances: Vec::new() };
    let bytes = crate::io::write_design_container_with_preview(&empty, crate::io::DesignCompression::Fast, Some(&preview)).unwrap();
    assert!(crate::io::read_design_preview(&bytes).is_some());
    let r = compare_design_bytes(&bytes, &file(&block(5.0)), None, LIMIT).unwrap();
    assert_eq!((r.bodies.len(), r.bodies[0].change), (1, Change::Unchanged), "{:?}", r.bodies);
}

#[test]
fn version_compare_a_design_with_more_than_a_hundred_bodies() {
    // 121 blocks: past what a design file keeps a preview for, so both sides are evaluated.
    let grid = || {
        let mut s = block(5.0);
        let p = json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 11, "spacing1": 30, "dir2": [0, 1, 0], "count2": 11, "spacing2": 30});
        s.execute("solid.pattern.rectangular", &p).unwrap();
        s
    };
    let a = grid();
    assert_eq!(a.world_state().unwrap().bodies.len(), 121);
    let mut b = grid();
    b.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [500, 0, 0], "body_name": "Extra"})).unwrap();
    let r = compare_design_bytes(&file(&a), &file(&b), None, LIMIT).unwrap();
    assert!(!r.limited);
    assert_eq!(r.bodies.len(), 122, "{:?}", r.bodies);
    assert_eq!((r.bodies[0].body.as_str(), r.bodies[0].change), ("Extra", Change::Added));
    assert!(r.bodies[1..].iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
}

#[test]
fn version_compare_reads_a_design_saved_in_an_older_format() {
    // Saved by SolidCraft 0.56.0, an older format this build converts as it reads it. Nothing is
    // opened for editing, so the conversion needs no save and leaves nothing read-only.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-auto-0.56.0.sc");
    let old = std::fs::read(path).unwrap();
    let r = compare_design_bytes(&old, &old, None, LIMIT).unwrap();
    assert!(!r.bodies.is_empty() && r.bodies.iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // The same design with a block added, saved in this build's format.
    let mut s = Session::new(crate::io::read_design(&old).unwrap());
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [300, 0, 0], "body_name": "Extra"})).unwrap();
    let r = compare_design_bytes(&old, &file(&s), None, LIMIT).unwrap();
    assert_eq!((r.bodies[0].body.as_str(), r.bodies[0].change), ("Extra", Change::Added), "{:?}", r.bodies);
    assert!(r.bodies[1..].iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
}

#[test]
fn version_compare_stops_at_its_time_limit() {
    let low = file(&block(5.0));
    let err = compare_design_bytes(&low, &low, None, Duration::ZERO).unwrap_err();
    assert!(err.contains("time limit"), "{err}");
}
