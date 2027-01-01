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
    assert!(convert_error(&s).contains("cross"), "{:?}", s.model.results);
    let (faces, v, shells, _) = block(&mut s);
    assert!(faces == 14 && shells == 2 && rel(v, volume) < 1e-9, "kept as saved: {faces} faces, {v} mm3, {shells} shells");
    run(&mut s, "edit.undo", json!({}));
    assert!(convert_error(&s).contains("cross"), "{:?}", s.model.results);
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

/// Whether a step says that parts an older version kept apart are united now, and the volume is another.
fn says_parts_are_united_since(s: &Session) -> bool {
    s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("An older version kept them apart"))
}

/// `mesh-parts-on-an-edge-0.71.0.sc`, saved by SolidCraft 0.71.0: a mesh of a 20 x 20 x 2 mm plate and
/// two 6 x 6 mm boxes sunk into it, 5 and 4.5 high, standing corner to corner, made a solid by Convert
/// Mesh. 0.71.0 left the three as overlapping shells and counted what they share twice:
/// `800 + 180 + 162 = 1142` mm3. United they are `800 + 36 * 4 + 36 * 3 = 1052` mm3.
///
/// The design opens as saved, the note says the body came out differently, and Undo shows it united,
/// with Convert Mesh saying why its volume is lower. The same mesh converted anew has nothing to say.
#[test]
fn mesh_parts_on_an_edge_0_71_0_left_overlapping_are_united() {
    let (mut s, said) = opened("mesh-parts-on-an-edge-0.71.0.sc");
    assert!(said.contains("parts came out differently"), "{said}");
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let kept = volume(&mut s);
    assert!(rel(kept, 1142.0) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(convert_error(&s), "", "{:?}", s.model.results);
    let united = volume(&mut s);
    assert!(rel(united, 1052.0) < 1e-9, "united: {united}");
    assert!(says_parts_are_united_since(&s), "{:?}", s.model.results);
    let feature = s.doc.features.iter().find(|f| f.name == "ConvertMesh1").unwrap();
    let solidcraft_doc::FeatureKind::MeshConvert { body, .. } = &feature.kind else { panic!("{feature:?}") };
    let (id, body) = (feature.id, body.to_string());
    run(&mut s, "timeline.delete", json!({"features": [id]}));
    run(&mut s, "mesh.convert", json!({"body": body}));
    let anew = volume(&mut s);
    assert!(rel(anew, 1052.0) < 1e-9, "converted anew: {anew}");
    assert!(!says_parts_are_united_since(&s), "{:?}", s.model.results);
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
/// 0.71.0 left plate and post as overlapping shells: `800 + 8 * 108.00098888` mm3, and its sketches name
/// the mesh's facets. 0.72.0 united them, less the 2 mm of post inside the plate, and its design names
/// the faces of that body. This build makes the united body of both, `800 + 6 * 108.00098888` mm3, and
/// says so for the older one, whose volume that changes. In each, the blocks stay where they were and
/// follow an edit.
#[test]
fn blocks_on_a_converted_mesh_of_two_parts_stay_on_their_faces() {
    let volume = 800.0 + 6.0 * 108.000_988_88;
    let near = |got: [f64; 6], want: [f64; 6]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    for (name, was_apart) in [("convert-mesh-post-through-plate-0.71.0.sc", true), ("convert-mesh-post-through-plate-0.72.0.sc", false)] {
        let (mut s, said) = opened(name);
        assert_eq!(said.contains("came out differently"), was_apart, "{name}: {said}");
        if was_apart {
            // Shown as saved until then.
            run(&mut s, "edit.undo", json!({}));
        }
        let saved_again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for (what, mut s) in [("opened", s), ("saved again", saved_again)] {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, {what}: {:?}", s.model.results);
            assert_eq!(says_parts_are_united_since(&s), was_apart, "{name}, {what}: {:?}", s.model.results);
            let (got, _) = body_of(&mut s, "Mesh");
            assert!(rel(got, volume) < 1e-9, "{name}, {what}: {got}");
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

/// `convert-mesh-touching-boxes-plain-0.72.0.sc` and `convert-mesh-touching-boxes-0.72.0.sc`, saved by the 0.72.0
/// release CLI: a 20 x 20 x 2 mm plate with two 6 x 6 mm boxes from z = 1 to 5 and to 4.5, corner to corner, and in
/// the second also a pyramid with a folded base (60 mm3). As the boxes meet along an edge alone, 0.72.0 left the parts
/// as shells, `800 + 144 + 126 = 1070` mm3 and 60 more, and named their faces by the mesh's facets. United, the first
/// is `800 + 36 * 3 + 36 * 2.5 = 998` mm3. A 1 mm block stands on the plate's side x = 10, or on the lower box: it
/// stays there, and Convert Mesh says why the volume is lower.
#[test]
fn blocks_on_parts_0_72_0_left_apart_for_a_shared_edge_stay_on_their_faces() {
    for (name, volume, block) in [
        ("convert-mesh-touching-boxes-plain-0.72.0.sc", Some(998.0), [10.0, 0.0, 0.0, 11.0, 1.0, 1.0]),
        ("convert-mesh-touching-boxes-0.72.0.sc", None, [0.0, 0.0, 4.5, 1.0, 1.0, 5.5]),
    ] {
        let (mut s, said) = opened(name);
        assert!(said.contains("came out differently"), "{name}: {said}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}: {:?}", s.model.results);
        assert!(says_parts_are_united_since(&s), "{name}: {:?}", s.model.results);
        let (united, _) = body_of(&mut s, "Mesh");
        assert!(volume.map_or(united < 1130.0, |v| rel(united, v) < 1e-9), "{name}: {united}");
        let (size, at) = body_of(&mut s, "Peg");
        assert!(rel(size, 1.0) < 1e-9 && at.iter().zip(block).all(|(a, b)| (a - b).abs() < 1e-6), "{name}: {size}, {at:?}");
    }
}

/// `convert-mesh-unstitched-post-0.71.0.sc`, saved by the 0.71.0 release CLI: a mesh of a 40 x 30 x 10 mm
/// plate and an 8 x 8 mm post through it from z = -5 to 20, made a solid by Convert Mesh, every face of it
/// taken apart by Unstitch and the fourth piece, a side of 40 x 10 mm, thickened by 1 mm. 0.71.0 left
/// plate and post as two shells of 6 faces, so there are 12 pieces. United, the post's four walls and
/// the plate's top and bottom are cut where they meet: 16 pieces, and Body4 is another one.
///
/// Later steps use the pieces by their names, so the parts stay apart. The design opens as it was saved,
/// with nothing to say, and an edit of the conversion to 0.04 mm leaves the pieces as they are. (At 0.06 mm
/// the 640 mm3 the two share are within what the fitted solid may differ by, so 0.71.0 united them there too.)
#[test]
fn a_mesh_of_two_parts_taken_apart_by_unstitch_keeps_its_pieces() {
    let (mut s, said) = opened("convert-mesh-unstitched-post-0.71.0.sc");
    assert_eq!(said, "", "it opens as saved");
    let saved_again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (what, mut s) in [("opened", s), ("saved again", saved_again)] {
        for edited in [false, true] {
            if edited {
                run(&mut s, "timeline.edit", json!({"feature": "ConvertMesh1", "set": {"tolerance": "0.04 mm"}}));
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}, edited {edited}: {:?}", s.model.results);
            assert!(!says_parts_are_united_since(&s), "{what}, edited {edited}: {:?}", s.model.results);
            assert!(s.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "{what}: every step is live");
            let (thick, _) = body_of(&mut s, "T");
            assert!(rel(thick, 40.0 * 10.0) < 1e-9, "{what}, edited {edited}: {thick}");
            let m = run(&mut s, "inspect.measure", json!({}));
            let bodies = m["bodies"].as_array().unwrap();
            let pieces: Vec<f64> = bodies.iter().filter(|b| b["name"] != "T").map(|b| b["area_mm2"].as_f64().unwrap()).collect();
            let all = 2.0 * (40.0 * 30.0 + 40.0 * 10.0 + 30.0 * 10.0) + 2.0 * 8.0 * 8.0 + 4.0 * 8.0 * 25.0;
            assert!(pieces.len() == 12 && rel(pieces.iter().sum(), all) < 1e-9, "{what}, edited {edited}: {pieces:?}");
        }
    }
}

/// A design of the tests' fixtures without the model it was saved with, in `dir`.
fn without_its_model(name: &str, dir: &std::path::Path) -> std::path::PathBuf {
    use std::io::{Read as _, Write as _};
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let path = dir.join(name);
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let mut left_out = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let inside = entry.name().unwrap().to_string();
        if inside.starts_with("cache/") {
            left_out += 1;
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        out.start_file(inside, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    assert!(left_out > 0, "{name} has no saved model");
    out.finish().unwrap();
    path
}

/// Two of the designs above and below, evaluated as they open, with no saved model to show first: from a file
/// without one, in a window and as a script opens it, and by a script from the file as saved, whose body is then
/// kept in front of the rebuilt one. The parts are united in the first, 998 mm3, and stay apart in the second,
/// whose block needs a facet, as where a window rebuilds them. Opened again, they are the same, taken from the
/// model kept for the design and not rebuilt.
#[test]
fn parts_an_older_version_left_apart_are_settled_where_the_open_evaluates_them() {
    let dir = tempfile::tempdir().unwrap();
    let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    for (name, volume, united) in
        [("convert-mesh-touching-boxes-plain-0.72.0.sc", 998.0, true), ("convert-mesh-block-on-a-flat-strip-0.71.0.sc", 1113.273756136578, false)]
    {
        let path = without_its_model(name, dir.path());
        for (what, mut s) in
            [("window", windowed()), ("script", Session::default()), ("window again", windowed()), ("script again", Session::default())]
        {
            run(&mut s, "doc.open", json!({"path": path}));
            assert!(!s.rechecking(), "{name}, {what}: evaluated as it opened");
            assert_eq!(s.model.recomputed > 0, what == "window", "{name}, {what}: only the first open evaluates");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, {what}: {:?}", s.model.results);
            assert_eq!(says_parts_are_united_since(&s), united, "{name}, {what}: {:?}", s.model.results);
            let (got, _) = body_of(&mut s, "Mesh");
            assert!(rel(got, volume) < 1e-9, "{name}, {what}: {got}");
            assert!(!s.doc.to_json().contains("parts_unsettled") && !s.document_differs(), "{name}, {what}: settled, with nothing to save");
            crate::wait_for_kept_designs();
        }
        let saved = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": saved}));
        if united {
            let (got, _) = body_of(&mut s, "Mesh");
            assert!(rel(got, 1070.0) < 1e-9, "{name}: kept as saved: {got}");
            run(&mut s, "edit.undo", json!({}));
        }
        let (got, _) = body_of(&mut s, "Mesh");
        assert!(rel(got, volume) < 1e-9, "{name}: {got}");
    }
}

/// `convert-mesh-block-on-a-flat-strip-0.71.0.sc` and `convert-mesh-offset-post-wall-0.69.0.sc`, saved by the release
/// CLIs: a mesh of a prism and a post through it. In the first, a 0.3 mm block (0.027 mm3) is sketched on one of the 24
/// flat strips the post's wall has as facets; united, the wall is one cylinder with no flat to sketch on. In the second,
/// one wall of a four-sided post is moved by Offset Face; united, the prism cuts that wall in two. So the parts stay as
/// they were saved, with nothing coming out differently, Convert Mesh says so, and a save keeps it that way.
#[test]
fn parts_stay_apart_where_a_face_the_design_uses_is_lost_on_the_united_solid() {
    for (name, volume, peg) in [
        ("convert-mesh-block-on-a-flat-strip-0.71.0.sc", 1113.273756136578, Some(0.027)),
        ("convert-mesh-offset-post-wall-0.69.0.sc", 757335.8318771241, None),
    ] {
        let (s, said) = opened(name);
        assert!(!said.contains("came out differently"), "{name}: {said}");
        let saved = s.doc.to_json();
        assert!(saved.contains(r#""united_faces": "apart""#) && !saved.contains("parts_unsettled"), "{name}");
        assert!(!s.document_differs(), "{name}: opening it changes nothing to save");
        let again = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        for (what, mut s) in [("opened", s), ("saved again", again)] {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, {what}: {:?}", s.model.results);
            let says = s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("kept as an older version made it"));
            assert!(says && !says_parts_are_united_since(&s), "{name}, {what}: {:?}", s.model.results);
            let (got, _) = body_of(&mut s, "Mesh");
            assert!(rel(got, volume) < 1e-9, "{name}, {what}: {got}");
            if let Some(peg) = peg {
                let (got, _) = body_of(&mut s, "Peg");
                assert!(rel(got, peg) < 1e-9, "{name}, {what}: {got}");
            }
        }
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
