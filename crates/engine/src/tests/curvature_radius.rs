//! `inspect.curvature_map` with no radius sizes it to the largest body. A pattern copy is drawn
//! from its source's triangles, moved; reading its box made and kept the copy's own mesh, its
//! source's every triangle moved.

use serde_json::json;
use solidcraft_geom::MeshGeom as _;

use crate::{Session, SurfaceAnalysis};

/// The default radius reads each body's kept box: no pattern copy's own mesh is made for it, and
/// the radius has the same bits as from the meshes' boxes.
#[test]
fn default_curvature_radius_makes_no_moved_mesh() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
    s.execute("solid.pattern.rectangular", &json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40})).unwrap();
    let before = s.model.state();
    let copies: Vec<&solidcraft_doc::ModelBody> = before.bodies.iter().filter(|b| b.placed_definition().is_some()).collect();
    assert_eq!(copies.len(), 2, "the copies are their source moved");
    assert!(copies.iter().all(|b| b.cached_mesh().is_none()), "no copy is meshed yet");
    s.execute("inspect.curvature_map", &json!({})).unwrap();
    let st = s.model.state();
    let copies: Vec<&solidcraft_doc::ModelBody> = st.bodies.iter().filter(|b| b.placed_definition().is_some()).collect();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|b| b.cached_mesh().is_none()), "no moved copy of a mesh is made");
    let Some(SurfaceAnalysis::Curvature { radius }) = s.analysis else { panic!("{:?}", s.analysis) };
    // The same bits as the moved meshes' boxes (made now, after the check above).
    for b in &st.bodies {
        assert_eq!(format!("{:?}", b.mesh_bounds()), format!("{:?}", b.mesh().bounds()), "{}", b.name);
    }
    let size = st.bodies.iter().map(|b| b.mesh().bounds().diagonal()).fold(0.0_f64, f64::max);
    assert_eq!(radius.to_bits(), (size / 10.0).to_bits());
}

/// The memory the curvature map's default radius keeps for a pattern of 400 curved copies:
/// the moved meshes it made and the process's resident growth. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore = "manual memory measurement"]
fn curvature_radius_memory() {
    let resident_mb = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok());
        kb.unwrap_or(0.0) / 1024.0
    };
    let mut s = Session::default();
    s.execute("solid.torus", &json!({"center": [0, 0, 0], "major": 40, "minor": 6, "body_name": "Wheel"})).unwrap();
    s.execute(
        "solid.pattern.rectangular",
        &json!({"bodies": ["Wheel"], "dir1": [1, 0, 0], "count1": 20, "spacing1": 100, "dir2": [0, 1, 0], "count2": 20, "spacing2": 100}),
    )
    .unwrap();
    // The source's own mesh, shared by its copies, is made before measuring.
    let _ = s.model.state().body("Wheel").map(|b| b.mesh());
    let held = resident_mb();
    let start = std::time::Instant::now();
    s.execute("inspect.curvature_map", &json!({})).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let grown = resident_mb() - held;
    let st = s.model.state();
    let moved: Vec<_> = st.bodies.iter().filter(|b| b.placed_definition().is_some()).filter_map(|b| b.cached_mesh()).collect();
    let bytes: usize = moved
        .iter()
        .map(|m| {
            std::mem::size_of_val(&m.positions[..])
                + std::mem::size_of_val(&m.normals[..])
                + std::mem::size_of_val(&m.triangles[..])
                + std::mem::size_of_val(&m.tri_face[..])
                + m.edges.iter().map(|e| std::mem::size_of_val(&e[..])).sum::<usize>()
        })
        .sum();
    println!(
        "CURVATURE_RADIUS_MEMORY bodies={} moved_meshes={} moved_mesh_bytes={bytes} resident_growth_mb={grown:.1} ms={ms:.1}",
        st.bodies.len(),
        moved.len()
    );
}
