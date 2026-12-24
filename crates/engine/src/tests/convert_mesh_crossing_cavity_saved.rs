use super::*;

/// The one body's number of faces, volume and number of shells, and what measured it.
#[track_caller]
fn block(s: &mut Session) -> (u64, f64, u64, String) {
    let m = run(s, "inspect.measure", json!({}));
    assert!(m["body_count"] == 1 && m["bodies"][0]["name"] == "notched-block", "{m}");
    let b = &m["bodies"][0];
    let shells = b["kernel"]["shells"].as_u64().unwrap();
    (b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap(), shells, b["measured_by"].as_str().unwrap().to_string())
}

/// Convert Mesh's error, if its step failed.
fn convert_error(s: &Session) -> String {
    s.model.results.iter().find(|r| r.name == "ConvertMesh1").and_then(|r| r.error.clone()).unwrap_or_default()
}

/// #27351: `convert-mesh-crossing-cavity-0.69.0.sc`, saved by SolidCraft 0.69.0, holds the issue's mesh
/// in its first triangle order (order 0), inserted and made a solid by Convert Mesh with Repair. The
/// mesh is an L-shaped block, 10 x 10 x 10 mm less a notch of 6 x 6 mm, and a box from (1, 1, 4) to
/// (7, 7, 6) facing inwards, which runs out of the block into the notch. 0.69.0 took the box for a
/// cavity and made a solid of 2 shells, the inner one crossing the outer one: `1000 - 360 - 72 = 568`
/// mm3, 14 faces.
///
/// The design is first shown as saved. The rebuild then refuses Convert Mesh, as the two shells cross;
/// the note says notched-block came out differently, and the body as saved is kept in front of it.
/// Undo shows what is rebuilt: Convert Mesh still fails, and the body is the mesh as inserted, 32
/// triangles of the same volume.
#[test]
fn a_mesh_0_69_0_converted_with_a_cavity_crossing_its_outside_now_fails_to_convert() {
    let volume = 1000.0 - 6.0 * 6.0 * 10.0 - 6.0 * 6.0 * 2.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/convert-mesh-crossing-cavity-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (faces, v, shells, _) = block(&mut s);
    assert!(faces == 14 && shells == 2 && rel(v, volume) < 1e-9, "shown as saved: {faces} faces, {v} mm3, {shells} shells");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("notched-block came out differently"), "{said}");
    assert!(convert_error(&s).contains("the two shells cross"), "{:?}", s.model.results);
    let (faces, v, shells, _) = block(&mut s);
    assert!(faces == 14 && shells == 2 && rel(v, volume) < 1e-9, "kept as saved: {faces} faces, {v} mm3, {shells} shells");
    run(&mut s, "edit.undo", json!({}));
    assert!(convert_error(&s).contains("the two shells cross"), "{:?}", s.model.results);
    let (faces, v, _, by) = block(&mut s);
    assert!(faces == 32 && by == "mesh" && rel(v, volume) < 1e-9, "the mesh as inserted: {faces} faces, {v} mm3, measured by {by}");
}
