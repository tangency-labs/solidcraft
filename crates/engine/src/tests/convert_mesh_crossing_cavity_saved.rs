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

/// #36372: `convert-mesh-reconstruct-bulged-shaft-0.72.0.sc`, saved by SolidCraft 0.72.0: the mesh of a
/// straight shaft with a rounded top edge, 64 steps round and 17.271 high (the one of
/// `reconstruct_leaves_a_shaft_running_into_a_round_without_two_cones`, its corners written to 4 decimals),
/// made a solid by Reconstruct within 0.05 mm. 0.72.0 read the shaft as part of a torus and saved a body of
/// 3 faces and 19,796.748 mm3, which bulges 0.65 mm where the mesh is straight.
///
/// The shaft is read as it is now (#39745). The design still opens with the body it was saved
/// with, and the note says it came out differently. What is rebuilt is the straight shaft, its round and
/// two flat ends, of the 19,262.58 mm3 worked out in that test.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_shaft_0_72_0_reconstructed_with_a_bulge_opens_as_saved_and_is_rebuilt_straight() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/convert-mesh-reconstruct-bulged-shaft-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let body = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert!(m["body_count"] == 1 && m["bodies"][0]["name"] == "Mesh", "{m}");
        let b = &m["bodies"][0];
        (b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["measured_by"] == "mesh")
    };
    let saved = |(faces, volume, by_mesh): (u64, f64, bool)| faces == 3 && !by_mesh && rel(volume, 19_796.748_090) < 1e-6;
    let shown = body(&mut s);
    assert!(saved(shown), "shown as saved: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Mesh came out differently"), "{said}");
    if said.contains("Undo shows the rebuilt one") {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(convert_error(&s), "");
    let (faces, volume, by_mesh) = body(&mut s);
    assert!(faces == 4 && !by_mesh && (volume - 19_262.58).abs() < 0.5, "rebuilt: {faces} faces, {volume} mm3");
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

/// A design of the tests' fixtures opened in a window, its rebuild settled, and what that said.
fn opened(name: &str) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// Whether a step warns that the mesh's parts are kept apart, as an older version made them.
fn warns_of_parts_kept_apart(s: &Session) -> bool {
    s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("a new Convert Mesh tries to unite the parts"))
}

/// `mesh-parts-on-an-edge-0.71.0.sc`, saved by SolidCraft 0.71.0: a mesh of a 20 x 20 x 2 mm plate and
/// two 6 x 6 mm boxes sunk into it, 5 and 4.5 high, standing corner to corner, made a solid by Convert
/// Mesh. 0.71.0 left the three as overlapping shells and counted what they share twice:
/// `800 + 180 + 162 = 1142` mm3.
///
/// The design keeps the body it was saved with, whose faces its features may name (#40036), and Convert
/// Mesh warns of the volume. The same mesh converted anew gives the same shells, as the two boxes meet
/// along an edge alone, and warns that they could not be united.
#[test]
fn mesh_parts_on_an_edge_0_71_0_left_overlapping_stay_so() {
    let (mut s, said) = opened("mesh-parts-on-an-edge-0.71.0.sc");
    assert!(!said.contains("came out differently") && s.kept_as_saved().is_empty(), "{said}");
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let kept = volume(&mut s);
    assert!(rel(kept, 1142.0) < 1e-9, "as saved: {kept}");
    assert!(warns_of_parts_kept_apart(&s), "{:?}", s.model.results);
    let feature = s.doc.features.iter().find(|f| f.name == "ConvertMesh1").unwrap();
    let solidcraft_doc::FeatureKind::MeshConvert { body, .. } = &feature.kind else { panic!("{feature:?}") };
    let (id, body) = (feature.id, body.to_string());
    run(&mut s, "timeline.delete", json!({"features": [id]}));
    run(&mut s, "mesh.convert", json!({"body": body}));
    let anew = volume(&mut s);
    assert!(rel(anew, 1142.0) < 1e-9, "converted anew: {anew}");
    let warned = s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("couldn't be united"));
    assert!(warned, "{:?}", s.model.results);
}

/// The volume and the box of the body `name`.
#[track_caller]
fn body_of(s: &mut Session, name: &str) -> (f64, [f64; 6]) {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name}: {m}"));
    let at = |end: &str, i: usize| b["bbox"][end][i].as_f64().unwrap();
    (b["volume_mm3"].as_f64().unwrap(), [at("min", 0), at("min", 1), at("min", 2), at("max", 0), at("max", 1), at("max", 2)])
}

/// #40036: the issue's mesh, a 20 x 20 x 2 mm plate with a 12-sided post through it from z = -1 to 7,
/// made a solid by Convert Mesh, with a 1 x 1 x 2 mm block on the plate's side x = 10 and one on top
/// of the post, each extruded from a sketch on that face. The post's corners are written to 4 decimals,
/// so its section is 108.00098888 mm2.
///
/// 0.71.0 left plate and post as overlapping shells: `800 + 8 * 108.00098888`. Its design opens and
/// rebuilds with that body, as the sketches name its faces; before the fix both sketches were lost.
/// 0.72.0 united them, less the 2 mm of post inside the plate, and its design names the faces of that
/// body. In each, the blocks stay where they were and follow an edit.
#[test]
fn blocks_on_a_converted_mesh_of_two_parts_stay_on_their_faces() {
    let section = 108.000_988_88;
    let near = |got: [f64; 6], want: [f64; 6]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    for (name, height, apart) in [("convert-mesh-post-through-plate-0.71.0.sc", 8.0, true), ("convert-mesh-post-through-plate-0.72.0.sc", 6.0, false)]
    {
        let (s, said) = opened(name);
        assert!(!said.contains("came out differently") && s.kept_as_saved().is_empty(), "{name}: {said}");
        let saved_again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for (what, mut s) in [("opened", s), ("saved again", saved_again)] {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, {what}: {:?}", s.model.results);
            assert_eq!(warns_of_parts_kept_apart(&s), apart, "{name}, {what}: {:?}", s.model.results);
            let (volume, _) = body_of(&mut s, "Mesh");
            assert!(rel(volume, 800.0 + height * section) < 1e-9, "{name}, {what}: {volume}");
            for depth in [3.0, 2.0] {
                for feature in ["Extrude1", "Extrude2"] {
                    run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"extent.distance": format!("{depth} mm")}}));
                }
                let (side, post) = (body_of(&mut s, "Side"), body_of(&mut s, "Post"));
                assert!(near(side.1, [10.0, 0.0, 0.0, 10.0 + depth, 1.0, 1.0]), "{name}, {what}: {side:?}");
                assert!(near(post.1, [0.0, 0.0, 7.0, 1.0, 1.0, 7.0 + depth]), "{name}, {what}: {post:?}");
            }
        }
    }
}

/// `convert-mesh-touching-boxes-0.72.0.sc`, saved by the 0.72.0 release CLI: a 20 x 20 x 2 mm plate (800 mm3), two
/// 6 x 6 mm boxes from z = 1 to 5 (144 mm3) and to 4.5 (126 mm3), corner to corner, and a pyramid with a folded base
/// (30 * 6 / 3 = 60 mm3), made a solid by Convert Mesh, with a 1 mm block on top of the lower box. As the boxes meet
/// along an edge alone, 0.72.0 left the parts as shells, 1130 mm3, and the sketch names a facet of the mesh. United,
/// the faces have other numbers, and the block jumped to another face without a word.
#[test]
fn a_block_on_parts_0_72_0_left_apart_for_a_shared_edge_stays_on_its_face() {
    let (s, said) = opened("convert-mesh-touching-boxes-0.72.0.sc");
    assert!(!said.contains("came out differently") && s.kept_as_saved().is_empty(), "{said}");
    let rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (what, mut s) in [("opened", s), ("rebuilt", rebuilt)] {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
        let (volume, _) = body_of(&mut s, "Mesh");
        assert!(rel(volume, 1130.0) < 1e-9, "{what}: {volume}");
        let (volume, at) = body_of(&mut s, "Peg");
        let want = [0.0, 0.0, 4.5, 1.0, 1.0, 5.5];
        assert!(rel(volume, 1.0) < 1e-9 && at.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {volume}, {at:?}");
    }
}

/// The same design of 0.71.0 opened and saved over in 0.72.0, which kept the three bodies as they were
/// saved, each in a step of its own ("Mesh Saved Model"). It opens as 0.72.0 left it: the same steps
/// and bodies, and nothing new comes out differently.
#[test]
fn an_older_converted_mesh_saved_over_in_0_72_0_opens_as_it_was_left() {
    let (mut s, said) = opened("convert-mesh-post-through-plate-0.71.0-saved-in-0.72.0.sc");
    assert!(!said.contains("came out differently"), "{said}");
    let kept: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).filter(|name| name.ends_with("Saved Model")).collect();
    assert_eq!(kept.len(), 3, "{kept:?}");
    let (mesh, _) = body_of(&mut s, "Mesh");
    assert!(rel(mesh, 800.0 + 8.0 * 108.000_988_88) < 1e-9, "{mesh}");
    for (name, want) in [("Side", [10.0, 0.0, 0.0, 12.0, 1.0, 1.0]), ("Post", [0.0, 0.0, 7.0, 1.0, 1.0, 9.0])] {
        let (volume, at) = body_of(&mut s, name);
        assert!(rel(volume, 2.0) < 1e-9 && at.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{name}: {volume}, {at:?}");
    }
}
