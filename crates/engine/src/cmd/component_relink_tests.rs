use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-relink-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The real path: macOS's temporary folder is a link, and the app names files by their real path.
    dir.canonicalize().unwrap_or(dir)
}

fn part(path: &Path, height: u32) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": height, "corner": [0,0,0]}));
    run(&mut s, "file.save", json!({"path": path}));
}

fn three_hole_plate() -> Session {
    let mut plate = Session::default();
    run(&mut plate, "solid.box", json!({"length": 100, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(&mut plate, "sketch.create", json!({"name": "HolePoints", "plane": "XY", "offset": 10}));
    for x in [20, 50, 80] {
        run(&mut plate, "sketch.point", json!({"point": [x, 20]}));
    }
    run(&mut plate, "sketch.finish", json!({}));
    run(&mut plate, "solid.hole", json!({"sketch": "HolePoints", "points": ["p1", "p2", "p3"], "diameter": 8}));
    plate
}

fn remove_first_hole_point(plate: &mut Session) {
    run(plate, "sketch.edit", json!({"sketch": "HolePoints"}));
    run(plate, "sketch.delete", json!({"entities": ["p1"]}));
    run(plate, "sketch.finish", json!({}));
}

/// A component linked already is not replaced with another link: the refusal names Relink
/// Source, which changes the file a link reads. Extract to File, which takes no link, does not.
#[test]
fn replace_with_link_on_a_linked_component_names_relink() {
    let dir = folder("linked-target");
    let file = dir.join("board.sc");
    part(&file, 2);
    let mut s = Session::default();
    let first = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let second = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_ne!(first, second);
    let before = s.doc.clone();
    let err = s.execute("component.replace_with_link", &json!({"component": first, "with": second})).unwrap_err().to_string();
    assert!(err.contains("is linked to a design file already: to point it at another file, use Relink Source (component.relink)"), "{err}");
    assert_eq!(s.doc, before, "nothing changed");
    let err = s.execute("component.extract", &json!({"component": first, "path": dir.join("again.sc")})).unwrap_err().to_string();
    assert!(err.ends_with("is linked to a design file already"), "{err}");
    // Relink Source refuses the link of an imported file, so its refusal does not name it.
    let step = dir.join("block.step");
    step_block(&step, 10);
    run(&mut s, "file.insert_step", json!({"path": step}));
    let imported = *s.doc.links.iter().find(|(_, link)| !link.is_design()).expect("the STEP file is linked").0;
    let err = s.execute("component.replace_with_link", &json!({"component": imported, "with": second})).unwrap_err().to_string();
    assert!(err.ends_with("is linked to a design file already"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleting_a_hole_point_keeps_surviving_linked_joints() {
    let dir = folder("hole-point-deletion");
    let before = dir.join("plate-before.sc");
    let after = dir.join("plate-after.sc");
    let pin = dir.join("pin.sc");
    let mut plate = three_hole_plate();
    run(&mut plate, "file.save", json!({"path": before}));
    remove_first_hole_point(&mut plate);
    run(&mut plate, "file.save", json!({"path": after}));

    let mut part = Session::default();
    run(&mut part, "solid.cylinder", json!({"radius": 4, "height": 20}));
    run(&mut part, "file.save", json!({"path": pin}));
    let mut assembly = Session::default();
    let link = run(&mut assembly, "component.insert_design", json!({"path": before, "name": "Plate"}));
    let occurrence = &link["occurrence"];
    run(&mut assembly, "occurrence.ground", json!({"occurrence": occurrence}));
    for (name, x) in [("Middle", 50), ("Right", 80), ("Left", 20)] {
        let peg = run(&mut assembly, "component.insert_design", json!({"path": pin, "name": format!("{name} pin")}));
        run(
            &mut assembly,
            "joint.create",
            json!({"name": name, "type": "rigid",
                "a": {"occurrence": occurrence, "circle": [x + 4, 20, 10]},
                "b": {"occurrence": peg["occurrence"], "circle": [4, 0, 20]}}),
        );
    }
    let assert_origin = |list: &Value, name: &str, want: f64| {
        let joint = list["joints"].as_array().unwrap().iter().find(|j| j["name"] == name).unwrap();
        for side in ["frame_a", "frame_b"] {
            let x = joint[side]["origin"][0].as_f64().unwrap_or(f64::NAN);
            assert!((x - want).abs() < 1e-6, "{name} {side} should stay at x={want}, got {x}: {joint}");
        }
    };
    let original = run(&mut assembly, "joint.list", json!({}));
    assert_eq!(original["errors"], json!([]), "{original}");
    for (name, x) in [("Middle", 50.0), ("Right", 80.0), ("Left", 20.0)] {
        assert_origin(&original, name, x);
    }

    run(&mut assembly, "component.relink", json!({"component": link["component"], "path": after}));
    let updated = run(&mut assembly, "joint.list", json!({}));
    assert_origin(&updated, "Middle", 50.0);
    assert_origin(&updated, "Right", 80.0);
    let errors = updated["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{updated}");
    assert_eq!(errors[0]["name"], "Left", "{updated}");
    assert!(errors[0]["why"].as_str().unwrap().contains("no longer exists"), "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_hole_names_keep_their_numbering_until_a_point_is_lost() {
    let plate = three_hole_plate();
    let mut old: Value = serde_json::from_str(&plate.doc.to_json()).unwrap();
    // The design as the release before v67 (`hole-point-face-roles.rs`) saved it.
    old["format"] = json!(solidcraft_doc::format::format_string(66));
    old.as_object_mut().unwrap().remove("format_pending");
    let mut legacy = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let legacy_names = |s: &mut Session| {
        let result = run(s, "model.faces", json!({"body": "Body1"}));
        let mut names: Vec<_> = result["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|face| face["name"].as_str().filter(|name| name.contains(":bore:side:0")).map(str::to_string))
            .collect();
        names.sort();
        names
    };
    assert_eq!(legacy_names(&mut legacy), ["F3:bore:side:0#1", "F3:bore:side:0#2", "F3:bore:side:0#3"]);
    remove_first_hole_point(&mut legacy);
    assert_eq!(legacy_names(&mut legacy), ["F3:point:p2:bore:side:0", "F3:point:p3:bore:side:0"]);
}

fn threaded_part(path: &Path, length: Option<u32>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "body_name": "Stud"}));
    if let Some(length) = length {
        run(&mut s, "solid.thread", json!({"face": [3,0,5], "designation": "M6", "length": length, "from": [3,0,0]}));
    }
    run(&mut s, "file.save", json!({"path": path}));
    s
}

#[test]
fn linked_cosmetic_threads_keep_their_bodies_placements_and_saved_records() {
    let dir = folder("cosmetic-threads-insert");
    let file = dir.join("part.sc");
    let mut source = threaded_part(&file, Some(5));
    run(&mut source, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [20,0,0], "body_name": "Plate"}));
    run(&mut source, "solid.hole", json!({"position": [30,10,10], "direction": [0,0,-1], "thread": "M6", "depth": 8, "thread_depth": 4}));
    run(&mut source, "file.save", json!({"path": file}));
    let expected = source.world_state().unwrap().threads.clone();
    assert_eq!(expected.len(), 2);
    let mut s = Session::default();
    // A name collision must not attach the imported thread to this unrelated body.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Stud"}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "translate": [40,0,0]}));
    let feature = inserted["feature"].as_u64().unwrap();
    let component = inserted["component"].as_u64().unwrap();
    assert_eq!(s.model.state().threads.len(), 2, "Insert Design must keep cosmetic threads and threaded holes");
    run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "translate": [80,0,0]}));
    let check = |s: &Session| {
        let world = s.world_state().unwrap();
        assert_eq!(world.threads.len(), 4);
        for x in [40.0, 80.0] {
            for original in &expected {
                let placed = world
                    .threads
                    .iter()
                    .find(|t| t.internal == original.internal && (t.axis_point.x - original.axis_point.x - x).abs() < 1e-6)
                    .unwrap();
                let body = world.bodies.iter().find(|b| b.name == placed.body).unwrap();
                assert_eq!(s.doc.model_body_component(body), component);
                assert_ne!(placed.body, "Stud");
                let mut wanted = original.clone();
                wanted.feature = feature;
                wanted.body.clone_from(&placed.body);
                wanted.axis_point.x += x;
                assert_eq!(placed, &wanted);
                assert!(!crate::cosmetic_threads::segments(body, &body.mesh(), &world.threads).is_empty());
            }
        }
    };
    check(&s);
    let assembly = dir.join("assembly.sc");
    run(&mut s, "file.save", json!({"path": assembly}));
    std::fs::remove_file(&file).unwrap();
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": assembly}));
    check(&reopened);
    // A fresh evaluation must work without either the source or the saved model cache.
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    // Older STEP readers may have stored these same two bodies in the opposite order.
    let mut renumbered = (*s.doc).clone();
    let f = renumbered.feature_mut(feature).unwrap();
    assert_eq!(f.body_names.len(), 2);
    f.body_names.reverse();
    std::sync::Arc::make_mut(&mut f.link_faces).reverse();
    f.link_threads.reverse();
    fn reverse_indices(nodes: &mut [solidcraft_doc::kernel::StepNode]) {
        for node in nodes {
            for index in &mut node.bodies {
                assert!(*index < 2);
                *index = 1 - *index;
            }
            reverse_indices(&mut node.children);
        }
    }
    if let solidcraft_doc::FeatureKind::Import { components, .. } = &mut f.kind {
        assert!(!components.is_empty());
        reverse_indices(components);
    }
    check(&Session::new(renumbered));
    run(&mut reopened, "component.break_link", json!({"component": component}));
    check(&reopened);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_cosmetic_threads_follow_thread_only_updates_cached_reads_and_relink() {
    let dir = folder("cosmetic-threads-update");
    let file = dir.join("part.sc");
    threaded_part(&file, Some(5));
    let mut s = Session::default();
    let first = run(&mut s, "component.insert_design", json!({"path": file}));
    run(&mut s, "component.insert_design", json!({"path": file, "translate": [20,0,0]}));
    assert_eq!(s.model.state().threads.len(), 2);
    for length in [Some(8), None] {
        threaded_part(&file, length);
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"].as_array().unwrap().len(), 2, "{updated}");
        let threads = s.model.state().threads.clone();
        assert_eq!(threads.len(), if length.is_some() { 2 } else { 0 });
        for t in threads {
            assert!((t.end - t.start - 8.0).abs() < 1e-6);
        }
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 2);
    }
    let other = dir.join("other.sc");
    threaded_part(&other, Some(3));
    run(&mut s, "component.relink", json!({"component": first["component"], "path": other}));
    assert_eq!(s.model.state().threads.len(), 1);
    let t = &s.model.state().threads[0];
    assert!((t.end - t.start - 3.0).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().threads.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_cosmetic_threads_on_split_bodies_warn_instead_of_duplicating_records() {
    let dir = folder("cosmetic-threads-split");
    let file = dir.join("part.sc");
    let mut source = Session::default();
    run(&mut source, "solid.cylinder", json!({"radius": 3, "height": 10, "body_name": "A"}));
    run(&mut source, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [20,0,0], "body_name": "B"}));
    run(&mut source, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "touching": "one_body"}));
    run(&mut source, "solid.thread", json!({"face": [3,0,5], "designation": "M6", "length": 5, "from": [3,0,0]}));
    run(&mut source, "file.save", json!({"path": file}));
    assert_eq!(source.model.state().bodies.len(), 1);
    assert_eq!(source.model.state().threads.len(), 1);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file}));
    assert_eq!(s.model.state().bodies.len(), 2);
    assert!(s.model.state().threads.is_empty());
    let warnings = inserted["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("cosmetic threads") && w.contains("split"))), "{inserted}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_cosmetic_threads_preserve_the_source_occurrence_frame() {
    let dir = folder("cosmetic-threads-source-frame");
    let file = dir.join("part.sc");
    let mut source = Session::default();
    let component = run(&mut source, "component.create", json!({"name": "Stud", "grounded": false}));
    run(&mut source, "solid.cylinder", json!({"radius": 3, "height": 10}));
    run(&mut source, "solid.thread", json!({"face": [3,0,5], "designation": "M6", "length": 5, "from": [3,0,0]}));
    run(&mut source, "occurrence.move", json!({"occurrence": component["occurrence"], "axis": [1,0,0], "angle": "90 deg", "translate": [10,20,30]}));
    run(&mut source, "file.save", json!({"path": file}));
    let original = source.world_state().unwrap().threads[0].clone();
    assert!((original.axis.y + 1.0).abs() < 1e-6);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file, "translate": [40,0,0]}));
    let world = s.world_state().unwrap();
    assert_eq!(world.threads.len(), 1);
    let thread = &world.threads[0];
    assert!((thread.axis_point.x - original.axis_point.x - 40.0).abs() < 1e-6);
    assert!((thread.axis_point.y - original.axis_point.y).abs() < 1e-6);
    assert!((thread.axis_point.z - original.axis_point.z).abs() < 1e-6);
    for (got, wanted) in [(thread.axis.x, original.axis.x), (thread.axis.y, original.axis.y), (thread.axis.z, original.axis.z)] {
        assert!((got - wanted).abs() < 1e-6);
    }
    let body = world.body(&thread.body).unwrap();
    assert!(!crate::cosmetic_threads::segments(body, &body.mesh(), &world.threads).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_cosmetic_threads_refuse_invalid_saved_records_without_partial_state() {
    let dir = folder("cosmetic-threads-invalid");
    let file = dir.join("part.sc");
    threaded_part(&file, Some(5));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file}));
    let feature = inserted["feature"].as_u64().unwrap();
    for case in 0..3 {
        let mut doc = (*s.doc).clone();
        let record = &mut doc.feature_mut(feature).unwrap().link_threads[0][0];
        match case {
            0 => record.radius = -1.0,
            1 => record.end = record.start - 1.0,
            _ => record.starts = 9,
        }
        let opened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        let error = opened.model.result(feature).unwrap().error.as_deref().unwrap();
        assert!(error.contains("invalid cosmetic thread record"), "{error}");
        assert!(opened.model.state().threads.is_empty());
        assert!(opened.model.state().bodies.is_empty());
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A design's canvases and decals come with it through Insert Design: in the linked component,
/// where the design shows them on its bodies, so they move with its placement. One that follows
/// sketch points comes in where they put it, and a name the assembly already uses is told apart.
/// A photo stored on its side (EXIF orientation 6) comes in with the shape it shows.
#[test]
fn linked_designs_bring_their_canvases_and_decals() {
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let dir = folder("images-insert");
    let file = dir.join("panel.sc");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0,0,0]}));
    run(&mut source, "canvas.decal", json!({"path": png(20, 10), "face": [10,10,10], "width": 10, "name": "Logo"}));
    let tag = run(&mut source, "canvas.insert", json!({"path": png(10, 10), "plane": "XY", "center": [30,10], "width": 8, "name": "Tag"}))["canvas"]
        .as_u64()
        .unwrap();
    run(&mut source, "canvas.frame_sketch", json!({"canvas": tag}));
    let photo =
        run(&mut source, "canvas.insert", json!({"path": png(20, 10), "plane": "XY", "center": [10,30], "width": 8, "name": "Photo"}))["canvas"]
            .as_u64()
            .unwrap();
    source.doc_mut().canvases.iter_mut().find(|c| c.name == "Photo").unwrap().orientation = 6;
    run(&mut source, "canvas.frame_sketch", json!({"canvas": photo}));
    run(&mut source, "file.save", json!({"path": file}));
    let corners = |s: &Session, name: &str| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no image `{name}`"));
        s.doc.canvas_corners(&vals, c, &s.model.state()).unwrap()
    };
    let expected = [corners(&source, "Logo"), corners(&source, "Tag"), corners(&source, "Photo")];
    let mut s = Session::default();
    run(&mut s, "canvas.insert", json!({"path": png(10, 10), "plane": "XY", "width": 5, "name": "Logo"}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "translate": [100,0,0]}));
    // Each image keeps the shape its picture shows, the Photo turned by its EXIF orientation: none is stretched.
    assert!(!inserted["warnings"].to_string().contains("stretched"), "{inserted}");
    let component = inserted["component"].as_u64().unwrap();
    let carried: Vec<_> = s.doc.canvases.iter().filter(|c| c.component == component).cloned().collect();
    assert_eq!(carried.len(), 3, "every image comes with the design");
    let logo = carried.iter().find(|c| c.name.starts_with("Logo (")).map(|c| c.name.clone()).expect("the taken name is told apart");
    assert!(carried.iter().all(|c| c.anchor.is_none()), "the copies follow no sketch of this design");
    assert_eq!(carried.iter().find(|c| c.name == logo).unwrap().bytes(), source.doc.canvases.iter().find(|c| c.name == "Logo").unwrap().bytes());
    for (name, want) in [(logo.as_str(), expected[0]), ("Tag", expected[1]), ("Photo", expected[2])] {
        let got = corners(&s, name);
        for (g, e) in got.iter().zip(want) {
            assert!((g.x - e.x - 100.0).abs() < 1e-6 && (g.y - e.y).abs() < 1e-6 && (g.z - e.z).abs() < 1e-6, "{name}: {got:?} vs {want:?}");
        }
    }
}

/// A square image stretched to twice its width (`canvas.edit` `height`) and then anchored to a
/// frame sketch drawn round it comes in through Insert Design from the frame's bottom-left
/// corner at its picture's own shape, square, as an anchored image does (told as stretched):
/// the stretch set before the anchor gives it no other height in the assembly.
#[test]
fn a_stretched_image_anchored_to_a_frame_comes_in_at_its_own_shape() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(10u32.to_be_bytes());
    png.extend(10u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let dir = folder("stretched-anchored-insert");
    let file = dir.join("tag.sc");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0,0,0]}));
    let tag = run(
        &mut source,
        "canvas.insert",
        json!({"path": crate::tests::image_file(&png), "plane": "XY", "center": [20,20], "width": 8, "name": "Tag"}),
    )["canvas"]
        .as_u64()
        .unwrap();
    run(&mut source, "canvas.edit", json!({"canvas": tag, "height": 16}));
    run(&mut source, "canvas.frame_sketch", json!({"canvas": tag}));
    let corners = |s: &Session, name: &str| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no image `{name}`"));
        s.doc.canvas_corners(&vals, c, &s.model.state()).unwrap()
    };
    let len = |v: cad_values::Vec3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    let frame = corners(&source, "Tag");
    run(&mut source, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "translate": [100,0,0]}));
    let [bl, br, _, tl] = corners(&s, "Tag");
    let (wide, high) = (len(br - bl), len(tl - bl));
    assert!((wide - high).abs() < 1e-6, "square, as its picture: {wide} by {high}");
    assert!((bl.x - frame[0].x - 100.0).abs() < 1e-6 && (bl.y - frame[0].y).abs() < 1e-6, "{bl:?} from {:?}", frame[0]);
    if len(frame[3] - frame[0]) > len(frame[1] - frame[0]) + 1e-6 {
        assert!(inserted["warnings"].to_string().contains("stretched"), "{inserted}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// #29582: Update Links follows the linked design's canvases and decals, as Insert Design brings
/// them: one the design no longer has leaves the assembly with it, one the design gained arrives,
/// and a canvas added to the linked component by hand stays, since the link never brought it. A
/// change that is only in the design's images is reported as an update, not as nothing.
#[test]
fn update_links_follows_the_canvases_a_linked_design_brings() {
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let dir = folder("images-update");
    let file = dir.join("part.sc");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 20, "height": 5, "name": "Plate"}));
    let top =
        run(&mut source, "canvas.insert", json!({"path": png(20, 10), "plane": "XY", "width": 10, "name": "Top print"}))["canvas"].as_u64().unwrap();
    run(&mut source, "file.save", json!({"path": file}));

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file}));
    let component = inserted["component"].as_u64().unwrap();
    // A canvas of this design's own, in the linked component.
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "canvas.insert", json!({"path": png(10, 10), "plane": "XY", "width": 5, "name": "Hand print"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let names = |s: &Session| -> Vec<String> { s.doc.canvases.iter().filter(|c| c.component == component).map(|c| c.name.clone()).collect() };
    let before = names(&s);
    assert!(before.iter().any(|n| n == "Top print") && before.iter().any(|n| n == "Hand print"), "{before:?}");

    // The design is saved again without "Top print" and with a new canvas; its bodies are the same.
    run(&mut source, "canvas.delete", json!({"canvas": top}));
    run(&mut source, "canvas.insert", json!({"path": png(10, 10), "plane": "XY", "width": 8, "name": "New print"}));
    run(&mut source, "file.save", json!({"path": file}));

    let updated = run(&mut s, "component.update_links", json!({"component": component}));
    let now = names(&s);
    assert!(!now.iter().any(|n| n == "Top print"), "the canvas the design dropped goes with it: {now:?}");
    assert!(now.iter().any(|n| n == "New print"), "the design's new canvas arrives: {now:?}");
    assert!(now.iter().any(|n| n == "Hand print"), "a canvas added by hand stays: {now:?}");
    assert!(
        updated["updated"].as_array().is_some_and(|u| u.len() == 1) && updated["unchanged"].as_array().is_some_and(|u| u.is_empty()),
        "a change in the design's images is an update: {updated}"
    );
    // The link saves each pair of canvas ids as two numbers (#1017), and a text id there does not load.
    let link = &s.doc.links[&component];
    let saved = serde_json::to_value(link).unwrap();
    let pairs = saved["canvases"].as_array().unwrap();
    assert!(!pairs.is_empty() && pairs.iter().all(|p| p.as_array().is_some_and(|p| p.len() == 2 && p.iter().all(|id| id.is_u64()))), "{saved}");
    let mut text = saved.clone();
    text["canvases"][0][0] = json!("00000000000000000000000034");
    assert!(serde_json::from_value::<solidcraft_doc::DesignLink>(text).is_err(), "a text canvas id in a link is refused");
    let _ = std::fs::remove_dir_all(dir);
}

/// A decal of a linked design stays part of its body's look: it is attached to the linked body's
/// face, so it goes when the link's feature is suppressed (as a configuration does), follows the
/// face through Update Links, and stays on it when the part moves into another component. An
/// image a link brought on a fixed plane before is attached by Update Links, and a decal added
/// here on the linked body follows its face too. A canvas on a plane stays on it.
#[test]
fn a_linked_designs_decals_stay_on_their_faces() {
    let png = || {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(20u32.to_be_bytes());
        b.extend(10u32.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let dir = folder("images-on-faces");
    let file = dir.join("board.sc");
    let save_board = |thickness: f64| {
        let mut board = Session::default();
        run(&mut board, "solid.box", json!({"length": 40, "width": 20, "height": thickness, "name": "Board"}));
        run(&mut board, "canvas.decal", json!({"path": png(), "face": [20, 10, thickness], "width": 10, "name": "Top"}));
        run(&mut board, "canvas.decal", json!({"path": png(), "face": [20, 10, 0], "width": 10, "flip": true, "name": "Bottom"}));
        run(&mut board, "canvas.decal", json!({"path": png(), "face": [20, 10, thickness], "width": 10, "offset": 0.5, "name": "Lifted"}));
        run(&mut board, "canvas.insert", json!({"path": png(), "plane": "XY", "width": 10, "name": "Reference"}));
        run(&mut board, "file.save", json!({"path": file}));
        board
    };
    // Each image's corners in the world, or nothing when it has no place to be drawn at.
    let corners = |s: &Session, name: &str| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no image `{name}`"));
        s.doc.canvas_corners(&vals, c, &s.model.state()).ok()
    };
    let same = |s: &Session, board: &Session, moved: [f64; 3], when: &str| {
        for name in ["Top", "Bottom", "Lifted", "Reference"] {
            let (got, want) = (corners(s, name).unwrap_or_else(|| panic!("{when}: `{name}` is lost")), corners(board, name).unwrap());
            for (g, w) in got.iter().zip(want) {
                let off = [g.x - w.x - moved[0], g.y - w.y - moved[1], g.z - w.z - moved[2]];
                assert!(off.iter().all(|d| d.abs() < 1e-6), "{when}: {name}: {got:?} vs {want:?}");
            }
        }
    };
    let on_face = |s: &Session, name: &str| s.doc.canvases.iter().find(|c| c.name == name).unwrap().on_face();

    let board = save_board(5.0);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "translate": [100, 0, 0]}));
    let (component, feature) = (inserted["component"].as_u64().unwrap(), inserted["feature"].as_u64().unwrap());
    same(&s, &board, [100.0, 0.0, 0.0], "inserted");
    assert!(on_face(&s, "Top") && on_face(&s, "Bottom") && !on_face(&s, "Lifted") && !on_face(&s, "Reference"));
    run(&mut s, "canvas.decal", json!({"path": png(), "face": [120, 10, 5], "width": 4, "name": "By hand"}));

    // Suppressed, the board has no faces: what was on them has no place, the reference keeps its.
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    assert!(["Top", "Bottom", "Lifted", "By hand"].iter().all(|name| corners(&s, name).is_none()));
    assert!(corners(&s, "Reference").is_some());
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    same(&s, &board, [100.0, 0.0, 0.0], "unsuppressed");

    // A thicker board: its images follow its faces, and so does the decal added here.
    let board = save_board(8.0);
    run(&mut s, "component.update_links", json!({}));
    same(&s, &board, [100.0, 0.0, 0.0], "updated");
    assert!(corners(&s, "By hand").unwrap().iter().all(|p| (p.z - 8.0).abs() < 1e-6), "the decal added here follows its face");

    // Updated while a configuration leaves the board out, they are on its faces when it is back.
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    let board = save_board(7.0);
    run(&mut s, "component.update_links", json!({}));
    assert!(["Top", "Bottom", "Lifted", "By hand"].iter().all(|name| corners(&s, name).is_none()));
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    same(&s, &board, [100.0, 0.0, 0.0], "updated while suppressed");
    assert!(corners(&s, "By hand").unwrap().iter().all(|p| (p.z - 7.0).abs() < 1e-6), "the decal added here, updated while suppressed");

    // Saved and opened again, then moved into another component.
    let assembly = dir.join("assembly.sc");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": assembly}));
    same(&s, &board, [100.0, 0.0, 0.0], "opened again");
    let outer = run(&mut s, "component.create", json!({"name": "Outer", "activate": false}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == component).unwrap().id;
    run(&mut s, "occurrence.reparent", json!({"occurrence": occurrence, "parent": outer}));
    same(&s, &board, [100.0, 0.0, 0.0], "in another component");

    // Relinked to a thinner copy, they follow its faces.
    let board = save_board(3.0);
    run(&mut s, "component.relink", json!({"component": component, "path": file}));
    same(&s, &board, [100.0, 0.0, 0.0], "relinked");

    // The images as a link brought them before: each on a fixed plane.
    let mut old = Session::default();
    run(&mut old, "component.insert_design", json!({"path": file}));
    let fixed: Vec<_> = {
        let (vals, _) = old.doc.param_values();
        old.doc.canvases.iter().map(|c| old.doc.canvas_plane_local(&vals, c, &old.model.state()).unwrap()).collect()
    };
    for (c, plane) in old.doc_mut().canvases.iter_mut().zip(fixed) {
        c.plane = solidcraft_doc::PlaneRef::Custom { plane };
    }
    // The link is updated while its feature is suppressed, where the images are seen to stay.
    let board = save_board(6.0);
    let feature = old.doc.links.values().next().unwrap().feature;
    run(&mut old, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    run(&mut old, "component.update_links", json!({}));
    assert!(corners(&old, "Top").is_none() && corners(&old, "Reference").is_some());
    run(&mut old, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    same(&old, &board, [0.0; 3], "attached by Update Links");
    assert!(on_face(&old, "Top") && on_face(&old, "Bottom") && !on_face(&old, "Reference"));

    // The same with a design file that was read before and has not changed since.
    let plane = {
        let (vals, _) = old.doc.param_values();
        let top = old.doc.canvases.iter().find(|c| c.name == "Top").unwrap();
        old.doc.canvas_plane_local(&vals, top, &old.model.state()).unwrap()
    };
    old.doc_mut().canvases.iter_mut().find(|c| c.name == "Top").unwrap().plane = solidcraft_doc::PlaneRef::Custom { plane };
    run(&mut old, "component.update_links", json!({}));
    same(&old, &board, [0.0; 3], "attached without reading the design again");
    assert!(on_face(&old, "Top"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked design made again by a script gives its images the ids they had before, though they
/// show other pictures: Update Links takes the picture, its name and its place from the design,
/// also when the bodies are the same and another design read the file first.
#[test]
fn update_links_takes_another_picture_under_the_same_id() {
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let dir = folder("images-same-id");
    let file = dir.join("board.sc");
    let save_board = |picture: String, name: &str, width: f64| {
        let mut board = Session::default();
        run(&mut board, "solid.box", json!({"length": 40, "width": 20, "height": 5, "name": "Board"}));
        run(&mut board, "canvas.decal", json!({"path": picture, "face": [20, 10, 5], "width": width, "name": name}));
        run(&mut board, "file.save", json!({"path": file}));
        board.doc.canvases[0].clone()
    };
    let first = save_board(png(20, 10), "Copper", 10.0);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    let here = s.doc.canvases[0].id;
    run(&mut s, "canvas.edit", json!({"canvas": here, "visible": false}));

    let second = save_board(png(30, 10), "All layers", 30.0);
    assert_eq!(first.id, second.id, "the design made again gives its image the same id");
    // Another design reads the file first, so this one could take it as read.
    run(&mut Session::default(), "component.insert_design", json!({"path": file}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    let [image] = s.doc.canvases.as_slice() else { panic!("one image: {:?}", s.doc.canvases.len()) };
    assert_eq!((image.id, image.name.as_str(), image.width, image.pixels), (here, "All layers", 30.0, [30, 10]));
    assert!(image.data == second.data && image.on_face() && !image.visible, "the new picture, on its face, still hidden here");
    let again = run(&mut s, "component.update_links", json!({}));
    assert_eq!(again["updated"], json!([]), "{again}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A decal whose body is only suppressed in the linked design is still that design's: Update Links
/// keeps it, not shown, and it is back as it was here, hidden and locked, when the body is.
#[test]
fn update_links_keeps_a_decal_whose_body_is_suppressed_in_the_linked_design() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(20u32.to_be_bytes());
    png.extend(10u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let dir = folder("images-suppressed-between");
    let (board, middle) = (dir.join("board.sc"), dir.join("middle.sc"));
    let mut b = Session::default();
    run(&mut b, "solid.box", json!({"length": 40, "width": 20, "height": 5, "name": "Board"}));
    run(&mut b, "canvas.decal", json!({"path": crate::tests::image_file(&png), "face": [20, 10, 5], "width": 10, "name": "Top"}));
    run(&mut b, "file.save", json!({"path": board}));
    let mut m = Session::default();
    run(&mut m, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Post"}));
    let feature = run(&mut m, "component.insert_design", json!({"path": board, "translate": [100, 0, 0]}))["feature"].as_u64().unwrap();
    run(&mut m, "file.save", json!({"path": middle}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": middle}));
    let corners = |s: &Session| {
        let [image] = s.doc.canvases.as_slice() else { panic!("one image: {}", s.doc.canvases.len()) };
        let (vals, _) = s.doc.param_values();
        (image.id, image.visible, image.locked, s.doc.canvas_corners(&vals, image, &s.model.state()).ok())
    };
    let (here, _, _, placed) = corners(&s);
    let placed = placed.expect("the decal is on the board");
    run(&mut s, "canvas.edit", json!({"canvas": here, "visible": false, "locked": true}));

    run(&mut m, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    run(&mut m, "file.save", json!({"path": middle}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(corners(&s), (here, false, true, None), "kept, with no place while its board is out");
    let again = run(&mut s, "component.update_links", json!({}));
    assert_eq!(again["updated"], json!([]), "{again}");

    run(&mut m, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    run(&mut m, "file.save", json!({"path": middle}));
    run(&mut s, "component.update_links", json!({}));
    let (id, visible, locked, back) = corners(&s);
    assert_eq!((id, visible, locked), (here, false, true), "the same image, as it was here");
    let back = back.expect("the decal is back on the board");
    assert!(back.iter().zip(placed).all(|(p, q)| [p.x - q.x, p.y - q.y, p.z - q.z].iter().all(|d| d.abs() < 1e-6)), "{back:?} vs {placed:?}");
    let _ = std::fs::remove_dir_all(dir);
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// #16829: a design open in the session that has no file yet can be inserted in another
/// design. The body comes in with the names of its faces, its material and its properties,
/// and the link is recorded with no file: `component.links` reports it as a link with no
/// file, and `component.update_links` leaves it alone (it keeps its bodies).
#[test]
fn a_design_held_in_the_session_is_inserted_without_being_saved_first() {
    // The design the caller holds: a part with a material, a look and a property, never saved.
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    source.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([12, 34, 56], 0.4));
    run(&mut source, "document.metadata.set", json!({"values": {"part_number": "P-1", "revision": "A"}}));
    assert!(source.path.is_none(), "the design has no file yet");
    let faces: Vec<String> = {
        let state = source.world_state().unwrap();
        let body = state.bodies.iter().find(|b| b.name == "Cube").expect("the design has its body");
        solidcraft_doc::naming::face_names(body).as_ref().clone()
    };

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"document": source.doc.to_json()}));
    let component = inserted["component"].as_u64().unwrap();
    let feature = inserted["feature"].as_u64().unwrap();
    // The body comes in as the design has it: its name, its faces, its material and its look.
    assert_eq!(inserted["bodies"], json!(["Cube"]), "{inserted}");
    let mut carried: Vec<String> = s.doc.feature(feature).unwrap().link_faces[0].iter().filter(|n| !n.is_empty()).cloned().collect();
    let mut want: Vec<String> = faces.iter().filter(|n| !n.is_empty()).cloned().collect();
    carried.sort();
    want.sort();
    assert!(!carried.is_empty(), "the faces come in named");
    assert_eq!(carried, want, "the faces keep the names the design gives them");
    assert_link_properties(&mut s, component, "Steel", 7.85, [12, 34, 56]);
    // The design's properties come in too.
    assert_eq!(part_property(&s, component, "part_number").as_deref(), Some("P-1"));
    assert_eq!(part_property(&s, component, "revision").as_deref(), Some("A"));

    // The link names no file: there is none.
    assert_eq!(s.doc.links[&component].path, "");
    let links = run(&mut s, "component.links", json!({}));
    assert_eq!(links["links"][0]["path"], "", "{links}");
    assert_eq!(links["links"][0]["file"], "", "{links}");
    assert!(links["links"][0]["found"].is_null(), "{links}");
    // Update Links leaves it alone: it has no file to read, and keeps its bodies.
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!([]), "{updated}");
    assert_eq!(updated["unchanged"], json!([]), "{updated}");
    assert_eq!(updated["failed"], json!([]), "{updated}");
    assert_eq!(run(&mut s, "component.links", json!({}))["links"].as_array().map(Vec::len), Some(1));
}

fn properties_part(path: &Path, material: &str, density: Option<f64>, color: [u8; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    if let Some(density) = density {
        s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: material.into(),
            origin: None,
            density,
            appearance: None,
            physical_card: None,
        });
    }
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": material}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom(color, 0.4));
    run(&mut s, "file.save", json!({"path": path}));
    s
}

fn assert_link_properties(s: &mut Session, component: u64, material: &str, mass: f64, color: [u8; 3]) {
    let p = run(s, "component.properties", json!({"component": component}));
    assert_eq!(p["bodies"][0]["material"], material, "{p}");
    assert!((p["total"]["mass_g"].as_f64().unwrap() - mass).abs() < 1e-6, "{p}");
    let state = s.model.state();
    let b = state.bodies.iter().find(|b| b.component == component).unwrap();
    let look = s.doc.model_body_look(b).unwrap();
    assert_eq!(look.color, color);
    assert!((s.doc.model_body_opacity(b) - 0.4).abs() < 1e-9);
}

#[test]
fn linked_design_properties_keep_material_and_appearance_after_insert_and_reload() {
    let dir = folder("properties-insert");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    // The assembly already owns this body name; properties must follow the new name.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    assert_eq!(s.doc.body_material("Cube"), "Default");
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut cold, "component.insert_design", json!({"path": file, "reuse": true}));
    assert_eq!(cold.doc.links.len(), 1);
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_follow_source_only_edits_and_keep_local_overrides() {
    let dir = folder("properties-update");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    part.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([80, 90, 100], 0.4));
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    assert_link_properties(&mut s, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut s, "edit.undo", json!({}));
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut s, "edit.redo", json!({}));
    assert_link_properties(&mut s, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Brass"}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([1, 2, 3], 0.4));
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Brass", solidcraft_doc::material_density("Brass").unwrap(), [1, 2, 3]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_do_not_replace_conflicting_custom_materials() {
    let dir = folder("properties-custom");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let p = run(&mut s, "component.properties", json!({"component": c}));
    let assigned = p["bodies"][0]["material"].as_str().unwrap();
    assert_ne!(assigned, "Custom alloy");
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.2).abs() < 1e-6, "{p}");
    assert_eq!(s.doc.material_density("Custom alloy"), Some(9.0));
    assert_eq!(s.doc.user_materials.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// #21182: every body that brings the same conflicting custom material shares one `(linked N)`
/// copy, rather than each adding its own until the design runs out of custom materials.
#[test]
fn linked_bodies_with_one_conflicting_material_share_its_copy() {
    let dir = folder("properties-custom-shared");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let mut assigned = Vec::new();
    for _ in 0..3 {
        let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        let p = run(&mut s, "component.properties", json!({"component": c}));
        assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.2).abs() < 1e-6, "{p}");
        assigned.push(p["bodies"][0]["material"].as_str().unwrap().to_string());
    }
    assert_eq!(s.doc.user_materials.len(), 2, "{assigned:?}");
    assert!(assigned.iter().all(|m| *m == assigned[0] && m != "Custom alloy"), "{assigned:?}");
    assert_eq!(s.doc.material_density("Custom alloy"), Some(9.0));
    let _ = std::fs::remove_dir_all(dir);
}

/// #21651: an assembly already bloated up to `MAX_USER_MATERIALS` with pre-#21182 `(linked N)`
/// duplicates consolidates them when inserting another link, remapping body assignments and
/// link snapshots so future source edits still propagate.
#[test]
fn legacy_duplicate_linked_materials_consolidate_on_insert_and_keep_tracking_updates() {
    let dir = folder("properties-legacy-consolidate");
    let file_a = dir.join("part_a.solidcraft");
    let file_b = dir.join("part_b.solidcraft");
    let mut part_a = properties_part(&file_a, "Custom alloy", Some(4.2), [12, 34, 56]);
    properties_part(&file_b, "Another alloy", Some(3.1), [90, 80, 70]);

    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let c1 = run(&mut s, "component.insert_design", json!({"path": file_a}))["component"].as_u64().unwrap();
    let c2 = run(&mut s, "component.insert_design", json!({"path": file_a}))["component"].as_u64().unwrap();

    // Simulate pre-#21182 bloat: duplicate `(linked 2..=999)` copies right up to MAX_USER_MATERIALS,
    // with `c2`'s body pinned to `Custom alloy (linked 2)`.
    let canonical = s.doc.user_materials.iter().find(|m| m.name == "Custom alloy (linked 1)").unwrap().clone();
    let body2 = s.doc.links[&c2].feature;
    let body2_name = s.model.state().bodies.iter().find(|b| b.feature == body2).unwrap().name.clone();
    for i in 2..solidcraft_doc::MAX_USER_MATERIALS {
        let mut dup = canonical.clone();
        dup.name = format!("Custom alloy (linked {i})");
        s.doc_mut().user_materials.push(dup);
    }
    assert_eq!(s.doc.user_materials.len(), solidcraft_doc::MAX_USER_MATERIALS);
    let dup2 = s.doc.user_material("Custom alloy (linked 2)").unwrap().clone();
    let dup2_fp = solidcraft_doc::LinkedBodyProperties::fingerprint(&dup2).unwrap();
    s.doc_mut().materials.insert(body2_name.clone(), "Custom alloy (linked 2)".into());
    let snap2 = &mut s.doc_mut().links.get_mut(&c2).unwrap().inherited[0];
    snap2.material = "Custom alloy (linked 2)".into();
    snap2.material_fingerprint = Some(dup2_fp);

    // Inserting a new link with a brand-new custom material succeeds instead of hitting the 1000 cap.
    let c3 = run(&mut s, "component.insert_design", json!({"path": file_b}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.user_materials.len(), 3, "duplicates consolidated: {:?}", s.doc.user_materials.iter().map(|m| &m.name).collect::<Vec<_>>());
    assert_eq!(s.doc.materials.get(&body2_name).map(String::as_str), Some("Custom alloy (linked 1)"));
    assert_link_properties(&mut s, c1, "Custom alloy (linked 1)", 4.2, [12, 34, 56]);
    assert_link_properties(&mut s, c2, "Custom alloy (linked 1)", 4.2, [12, 34, 56]);
    assert_link_properties(&mut s, c3, "Another alloy", 3.1, [90, 80, 70]);

    // Because `c2`'s inherited fingerprint was remapped cleanly, a later source density edit still propagates.
    part_a.doc_mut().user_materials[0].density = 5.5;
    run(&mut part_a, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    let p1 = run(&mut s, "component.properties", json!({"component": c1}));
    let p2 = run(&mut s, "component.properties", json!({"component": c2}));
    assert!((p1["total"]["mass_g"].as_f64().unwrap() - 5.5).abs() < 1e-6, "{p1}");
    assert!((p2["total"]["mass_g"].as_f64().unwrap() - 5.5).abs() < 1e-6, "{p2}");
    // Old 4.2 `(linked 1)` copy was pruned once no body used it, leaving base + updated copy + Another alloy.
    assert_eq!(s.doc.user_materials.len(), 3, "{:?}", s.doc.user_materials.iter().map(|m| &m.name).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(dir);
}

/// #21651: `component.update_links` merges pinned `(linked N)` duplicates and remaps configuration
/// material cells pointing to the removed duplicate; a second update is unchanged.
#[test]
fn update_links_consolidates_pinned_duplicates_and_remaps_configuration_cells() {
    let dir = folder("properties-update-consolidate");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);

    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let _c1 = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let c2 = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let body2_feat = s.doc.links[&c2].feature;
    let body2_name = s.model.state().bodies.iter().find(|b| b.feature == body2_feat).unwrap().name.clone();

    let mut dup2 = s.doc.user_material("Custom alloy (linked 1)").unwrap().clone();
    dup2.name = "Custom alloy (linked 2)".into();
    let dup2_fp = solidcraft_doc::LinkedBodyProperties::fingerprint(&dup2).unwrap();
    s.doc_mut().user_materials.push(dup2);
    s.doc_mut().materials.insert(body2_name.clone(), "Custom alloy (linked 2)".into());
    s.doc_mut().links.get_mut(&c2).unwrap().inherited[0].material = "Custom alloy (linked 2)".into();
    s.doc_mut().links.get_mut(&c2).unwrap().inherited[0].material_fingerprint = Some(dup2_fp);
    s.doc_mut().configs.columns.push(solidcraft_doc::config::Column::Material(body2_name.clone()));
    s.doc_mut().add_configuration_row("Alt".into(), vec!["Custom alloy (linked 2)".into()]).unwrap();

    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.user_materials.len(), 2, "{:?}", s.doc.user_materials.iter().map(|m| &m.name).collect::<Vec<_>>());
    assert_eq!(s.doc.materials.get(&body2_name).map(String::as_str), Some("Custom alloy (linked 1)"));
    assert_eq!(s.doc.configs.rows[0].cells[0], "Custom alloy (linked 1)");
    assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// #21651: deleting a linked component or switching its source material prunes unreferenced
/// auto-generated `(linked N)` materials while leaving user-created materials untouched, and Undo
/// restores both the component and its linked material.
#[test]
fn orphaned_linked_materials_are_pruned_on_update_and_component_delete() {
    let dir = folder("properties-orphan-prune");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);

    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.user_materials.len(), 2);
    assert!(s.doc.user_material("Custom alloy (linked 1)").is_some());

    // Deleting the linked component prunes its orphaned `(linked 1)` copy while keeping user material.
    run(&mut s, "component.delete", json!({"component": c}));
    assert_eq!(s.doc.user_materials.len(), 1);
    assert_eq!(s.doc.user_materials[0].name, "Custom alloy");

    // Undo restores both the component and its `(linked 1)` material.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.user_materials.len(), 2);
    assert!(s.doc.user_material("Custom alloy (linked 1)").is_some());

    // Switching the linked part to a built-in material also prunes the orphaned `(linked 1)` copy.
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.user_materials.len(), 1);
    assert_eq!(s.doc.user_materials[0].name, "Custom alloy");
    let _ = std::fs::remove_dir_all(dir);
}

/// PR #21663 review: user-created materials whose names contain `(linked N)` — whether unreferenced
/// or assigned to a non-linked body — must never be pruned or consolidated by link inheritance or
/// component deletion.
#[test]
fn user_created_material_with_linked_suffix_is_never_pruned_or_consolidated() {
    let dir = folder("properties-user-linked-suffix");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Source alloy", Some(4.2), [12, 34, 56]);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "LocalBox"}));
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Workshop alloy".into(),
        origin: None,
        density: 4.2,
        appearance: None,
        physical_card: None,
    });
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Workshop alloy (linked 1)".into(),
        origin: None,
        density: 4.2,
        appearance: None,
        physical_card: None,
    });
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Unused authored (linked 1)".into(),
        origin: None,
        density: 2.5,
        appearance: None,
        physical_card: None,
    });
    run(&mut s, "material.assign", json!({"bodies": ["LocalBox"], "material": "Workshop alloy (linked 1)"}));

    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert!(s.doc.user_material("Workshop alloy (linked 1)").is_some());
    assert!(s.doc.user_material("Unused authored (linked 1)").is_some());
    assert_eq!(s.doc.materials.get("LocalBox").map(String::as_str), Some("Workshop alloy (linked 1)"));

    run(&mut s, "component.update_links", json!({}));
    assert!(s.doc.user_material("Workshop alloy (linked 1)").is_some());
    assert!(s.doc.user_material("Unused authored (linked 1)").is_some());
    assert_eq!(s.doc.materials.get("LocalBox").map(String::as_str), Some("Workshop alloy (linked 1)"));

    run(&mut s, "component.delete", json!({"component": c}));
    assert!(s.doc.user_material("Workshop alloy (linked 1)").is_some());
    assert!(s.doc.user_material("Unused authored (linked 1)").is_some());
    assert_eq!(s.doc.materials.get("LocalBox").map(String::as_str), Some("Workshop alloy (linked 1)"));
    let _ = std::fs::remove_dir_all(dir);
}

/// PR #21663 review: a linked material whose name exceeds 64 characters and gets truncated to
/// `P (linked 1)` must never be consolidated into an unrelated material `PA` that merely shares
/// the 64-character prefix `P`.
#[test]
fn truncated_64_char_prefix_does_not_consolidate_unrelated_long_material_names() {
    let dir = folder("properties-truncated-prefix");
    let file = dir.join("source.solidcraft");
    let prefix = "A".repeat(64);
    let name_pa = format!("{prefix}A");
    let name_pb = format!("{prefix}B");
    properties_part(&file, &name_pb, Some(4.2), [12, 34, 56]);

    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: name_pa.clone(),
        origin: None,
        density: 4.2,
        appearance: None,
        physical_card: None,
    });
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: name_pb.clone(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let p = run(&mut s, "component.properties", json!({"component": c}));
    let assigned = p["bodies"][0]["material"].as_str().unwrap().to_string();
    assert_eq!(assigned, format!("{prefix} (linked 1)"));
    assert!(s.doc.user_material(&assigned).is_some());

    // Editing unrelated `PA` must not affect the linked body.
    s.doc_mut().user_materials.iter_mut().find(|m| m.name == name_pa).unwrap().density = 7.7;
    run(&mut s, "component.update_links", json!({}));
    let p2 = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p2["bodies"][0]["material"].as_str(), Some(assigned.as_str()));
    assert!((p2["total"]["mass_g"].as_f64().unwrap() - 4.2).abs() < 1e-6, "{p2}");
    let _ = std::fs::remove_dir_all(dir);
}

/// PR #21663 review: deleting a sub-component whose body belongs to a surviving parent Import
/// feature removes that deleted body's material assignment and prunes its orphaned `(linked N)`
/// material while keeping the surviving sibling body's material assignment intact. The deleted
/// body's identification colour goes with it too, or a later body of that name would take it.
#[test]
fn deleting_subcomponent_of_surviving_import_clears_its_material_and_prunes_linked_copy() {
    let dir = folder("properties-surviving-import-delete");
    let file = dir.join("two_bodies.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "First"}));
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Second"}));
    part.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 4.2,
        appearance: None,
        physical_card: None,
    });
    run(&mut part, "material.assign", json!({"bodies": ["First"], "material": "Custom alloy"}));
    run(&mut part, "material.assign", json!({"bodies": ["Second"], "material": "Steel"}));
    run(&mut part, "file.save_as", json!({"path": file}));

    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        origin: None,
        density: 9.0,
        appearance: None,
        physical_card: None,
    });
    let parent = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert!(s.doc.user_material("Custom alloy (linked 1)").is_some());
    for (body, color) in [("First", "#ff0000"), ("Second", "#00ff00")] {
        run(&mut s, "appearance.identification_color", json!({"body": body, "color": color}));
    }

    // Place `First` under a child component inside `parent` so deleting that child keeps the
    // parent Import feature alive and adds `First`'s slot to `Import.skip`.
    let child = s.doc_mut().add_component(Some("RemovedChild"), parent).unwrap();
    s.doc_mut().body_components.insert("First".into(), child);
    s.refresh();
    assert_eq!(s.doc.materials.get("First").map(String::as_str), Some("Custom alloy (linked 1)"));
    assert_eq!(s.doc.materials.get("Second").map(String::as_str), Some("Steel"));

    run(&mut s, "component.delete", json!({"component": child}));
    assert!(!s.doc.materials.contains_key("First"), "deleted imported body material must be cleared");
    assert_eq!(s.doc.materials.get("Second").map(String::as_str), Some("Steel"), "surviving body keeps its material");
    assert!(s.doc.user_material("Custom alloy (linked 1)").is_none(), "orphaned linked material must be pruned");
    assert!(s.doc.user_material("Custom alloy").is_some(), "base user material stays");
    assert!(s.doc.identification_body("First").is_none(), "deleted imported body colour must be cleared");
    assert_eq!(s.doc.identification_body("Second").unwrap().color, [0, 255, 0], "surviving body keeps its colour");
    run(&mut s, "component.delete", json!({"component": parent}));
    assert!(s.doc.identification.bodies.is_empty(), "with the import gone, no colour is left");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_keep_distinct_names_for_equal_material_properties() {
    let dir = folder("properties-equal-density");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Source alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Different alloy".into(),
        origin: None,
        density: 4.2,
        appearance: None,
        physical_card: None,
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_link_properties(&mut s, c, "Source alloy", 4.2, [12, 34, 56]);
    let count = s.doc.user_materials.len();
    for _ in 0..2 {
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 1);
        assert_eq!(s.doc.user_materials.len(), count);
    }
    assert_eq!(s.doc.user_material("Different alloy").unwrap().density, 4.2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reused_design_insertion_is_free_even_before_a_link_exists() {
    let dir = folder("reuse-grounding");
    let file = dir.join("part.solidcraft");
    part(&file, 30);
    let mut s = Session::default();
    for count in 1..=2 {
        let inserted = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true}));
        let occurrence = inserted["occurrence"].as_u64().unwrap();
        assert!(!s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
        assert_eq!(s.doc.links.len(), 1);
        assert_eq!(s.undo.len(), count, "each paste is one undo step");
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [10, 0, 0]}));
        run(&mut s, "edit.undo", json!({}));
    }
    let mut ordinary = Session::default();
    let inserted = run(&mut ordinary, "component.insert_design", json!({"path": file}));
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    assert!(ordinary.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reused_design_insertion_uses_the_requested_position_and_survives_undo_and_reopen() {
    let dir = folder("reuse-position");
    let file = dir.join("part.sc");
    part(&file, 30);
    for first_reuses in [false, true] {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file, "translate": [20, 0, 0], "reuse": first_reuses}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let second = run(&mut s, "component.insert_design", json!({"path": file, "translate": [40, 5, 7], "reuse": true}));
        assert_eq!(first["component"], second["component"]);
        assert_eq!(s.doc.links.len(), 1);
        assert_eq!(s.doc.features.len(), 1);
        assert_eq!(s.undo.len(), undo + 1);
        let occurrence = second["occurrence"].as_u64().unwrap();
        assert_linked_bounds(&mut s, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        assert_linked_bounds(&mut s, first["occurrence"].as_u64().unwrap(), [20.0, 0.0, 0.0], [30.0, 20.0, 30.0]);
        assert!(!s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_linked_bounds(&mut s, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        let assembly = dir.join("assembly.sc");
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut cold = Session::default();
        run(&mut cold, "doc.open", json!({"path": assembly}));
        assert_linked_bounds(&mut cold, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        let at_origin = run(&mut cold, "component.insert_design", json!({"path": file, "reuse": true}))["occurrence"].as_u64().unwrap();
        assert_linked_bounds(&mut cold, at_origin, [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_linked_bounds(s: &mut Session, occurrence: u64, min: [f64; 3], max: [f64; 3]) {
    let p = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
    assert_eq!(p["body_count"], 1);
    assert!((p["total"]["volume_mm3"].as_f64().unwrap() - 6000.0).abs() < 1e-6, "{p}");
    for (key, expected) in [("min", min), ("max", max)] {
        for (axis, expected) in expected.into_iter().enumerate() {
            assert!((p["total"]["bbox"][key][axis].as_f64().unwrap() - expected).abs() < 1e-6, "{key}[{axis}] != {expected}: {p}");
        }
    }
}

#[test]
fn reused_design_insertion_ignores_existing_moves_and_uses_the_destination_parent() {
    let dir = folder("reuse-parent");
    let file = dir.join("part.sc");
    part(&file, 30);
    for capture in [false, true] {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file, "translate": [20, 0, 0]}));
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": first["occurrence"], "translate": [0, 10, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": capture, "move_grounded": true}),
        );
        let original = s.doc.occurrences.clone();
        let pending = s.pending_moves.clone();
        let parent = run(&mut s, "component.create", json!({"name": "Parent", "activate": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": parent["occurrence"], "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        for explicit_parent in [true, false] {
            let mut params = json!({"path": file, "translate": [40, 5, 7], "reuse": true});
            if explicit_parent {
                params["parent"] = json!("Parent");
            } else {
                run(&mut s, "component.activate", json!({"component": parent["component"]}));
            }
            let inserted = run(&mut s, "component.insert_design", params);
            assert_eq!(inserted["component"], first["component"]);
            assert_linked_bounds(&mut s, inserted["occurrence"].as_u64().unwrap(), [75.0, 40.0, 7.0], [95.0, 50.0, 37.0]);
            assert_eq!(s.doc.occurrences.first(), original.first());
            assert_eq!(s.pending_moves, pending);
        }
        let before = s.doc.to_json();
        for parent in [json!("missing"), first["component"].clone()] {
            assert!(s.execute("component.insert_design", &json!({"path": file, "parent": parent, "reuse": true})).is_err());
            assert_eq!(s.doc.to_json(), before);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_update_density_without_geometry_and_keep_edited_cards() {
    let dir = folder("properties-density");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    part.doc_mut().user_materials[0].density = 4.8;
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    let name = p["bodies"][0]["material"].as_str().unwrap().to_string();
    let count = s.doc.user_materials.len();
    for _ in 0..2 {
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 1);
        assert_eq!(s.doc.user_materials.len(), count, "unchanged source does not duplicate a disambiguated material");
    }
    s.doc_mut().user_materials.iter_mut().find(|m| m.name == name).unwrap().density = 6.0;
    part.doc_mut().user_materials[0].density = 5.0;
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, &name, 6.0, [12, 34, 56]);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_link_properties(&mut cold, c, &name, 6.0, [12, 34, 56]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_keep_opaque_pbr_and_face_color_after_reload() {
    use cad_values::Vec3;
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-optics");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut look = Look::custom([12, 34, 56], 1.0);
    look.pbr = Some(solidcraft_doc::pbr_appearance::PbrParameters::new(0.8, 0.23, 1.5).unwrap());
    part.doc_mut().appearances.bodies.insert("Cube".into(), look.clone());
    let top = Vec3::new(5.0, 5.0, 10.0);
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: top,
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert!(!s.doc.appearances.faces.iter().any(|face| face.body == "Cube"), "the assembly's existing body keeps its appearance");
    let check = |s: &Session| {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == c).unwrap();
        assert_eq!(s.doc.model_body_look(body), Some(look.clone()));
        let face = solidcraft_doc::appearance::face_index_at(body, top).unwrap();
        let face_looks = s.doc.face_colors(body);
        let face_look = &face_looks.iter().find(|(f, _)| *f == face).unwrap().1;
        assert_eq!(face_look.color, [190, 20, 30]);
        assert!((face_look.opacity - 0.65).abs() < 1e-6);
    };
    check(&s);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    check(&cold);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_face_overrides_update_independently_and_preserve_local_edits_and_removals() {
    use cad_values::Vec3;
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-faces");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let top = Vec3::new(5.0, 5.0, 10.0);
    let side = Vec3::new(10.0, 5.0, 5.0);
    for (point, color) in [(top, [190, 20, 30]), (side, [20, 190, 30])] {
        part.doc_mut().appearances.faces.push(FaceLook {
            body: "Cube".into(),
            point,
            look: Look::custom(color, 1.0),
            name: None,
            strict_name: false,
            certificate: None,
        });
    }
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let color = |s: &Session, point| {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == c).unwrap();
        let index = solidcraft_doc::appearance::face_index_at(body, point).unwrap();
        s.doc.face_colors(body).into_iter().find(|(face, _)| *face == index).map(|(_, look)| look.color)
    };
    assert_eq!(color(&s, top), Some([190, 20, 30]));
    assert_eq!(color(&s, side), Some([20, 190, 30]));
    part.doc_mut().appearances.faces[0].look = Look::custom([30, 40, 200], 1.0);
    part.doc_mut().appearances.faces.pop();
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(color(&s, top), Some([30, 40, 200]));
    assert_eq!(color(&s, side), None, "a removed source override reveals the body's look");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(color(&s, side), Some([20, 190, 30]));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(color(&s, side), None);
    let mut local = s.doc.appearances.faces[0].clone();
    local.look = Look::custom([200, 180, 30], 1.0);
    s.doc_mut().appearances.faces.push(local);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    part.doc_mut().appearances.faces[0].look = Look::custom([40, 50, 60], 1.0);
    run(&mut part, "file.save", json!({}));
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), Some([200, 180, 30]), "a local face edit survives a source edit after reopening");
    cold.doc_mut().appearances.faces.clear();
    part.doc_mut().appearances.faces[0].look = Look::custom([60, 70, 80], 1.0);
    run(&mut part, "file.save", json!({}));
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), None, "an explicit local removal is not restored by a source update");
    // A link saved by the earlier material-only implementation must be read again,
    // even when the file read cache already knows the current source bytes.
    cold.doc_mut().links.get_mut(&c).unwrap().inherited[0].faces = None;
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), Some([60, 70, 80]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_properties_update_every_component_and_session_sharing_a_cached_source() {
    let dir = folder("properties-shared-read");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Source alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    let a = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let b = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let mut other = Session::default();
    let c = run(&mut other, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    part.doc_mut().user_materials[0].density = 4.8;
    run(&mut part, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().unwrap().len(), 2, "{updated}");
    for component in [a, b] {
        let p = run(&mut s, "component.properties", json!({"component": component}));
        assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    }
    run(&mut other, "component.update_links", json!({}));
    let p = run(&mut other, "component.properties", json!({"component": c}));
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_face_removal_without_a_body_look_does_not_reveal_baked_source_paint() {
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-unpainted-body");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    part.doc_mut().appearances.bodies.clear();
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: cad_values::Vec3::new(5.0, 5.0, 10.0),
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    assert_eq!(s.doc.face_colors(&s.model.state().bodies[0]).len(), 1);
    assert!(s.doc.appearances.bodies.is_empty());
    s.doc_mut().appearances.faces.clear();
    assert!(s.doc.face_colors(&s.model.state().bodies[0]).is_empty(), "local removal must reveal the body's material, not duplicate STEP paint");
    part.doc_mut().appearances.faces[0].look = Look::custom([20, 190, 30], 0.8);
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!(s.doc.face_colors(&s.model.state().bodies[0]).is_empty(), "source edits must preserve the local removal");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_split_face_strips_keep_distinct_colours_through_link_reopen_update_and_local_edits() {
    use solidcraft_doc::appearance::Look;
    use solidcraft_kernel::api::record::Vec3;

    let dir = folder("split-face-strip-colours");
    let part_path = dir.join("cp.sc");
    let asm_path = dir.join("ca.sc");
    let legacy_path = dir.join("ca-legacy.sc");

    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 30, "width": 10, "height": 10, "name": "Bar", "body_name": "Bar"}));
    run(&mut part, "solid.split_face", json!({"faces": [[15, 5, 10]], "body": "Bar", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut part, "solid.split_face", json!({"faces": [[20, 5, 10]], "body": "Bar", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut part, "appearance.assign", json!({"faces": [[5, 5, 10]], "body": "Bar", "color": "#ff0000"}));
    run(&mut part, "appearance.assign", json!({"faces": [[15, 5, 10]], "body": "Bar", "color": "#00ff00"}));
    run(&mut part, "appearance.assign", json!({"faces": [[25, 5, 10]], "body": "Bar", "color": "#0000ff"}));
    run(&mut part, "file.save", json!({"path": part_path}));

    let chain_color = |s: &mut Session, pt: [f64; 3]| -> Option<String> {
        let idx = {
            let state = s.model.state();
            let b = state.body("Bar")?;
            solidcraft_doc::appearance::face_index_at(b, Vec3::new(pt[0], pt[1], pt[2]))?
        };
        let out = run(s, "appearance.chain", json!({"target": {"body": "Bar", "face": idx}}));
        out["steps"][0]["look"]["color"].as_str().map(String::from)
    };
    let rgb = |s: &Session, pt: [f64; 3]| -> Option<[u8; 3]> {
        let state = s.model.state();
        let b = state.body("Bar")?;
        let p = Vec3::new(pt[0], pt[1], pt[2]);
        let idx = solidcraft_doc::appearance::face_index_at(b, p)?;
        s.doc.face_colors(b).into_iter().find(|(i, _)| *i == idx).map(|(_, l)| l.color)
    };

    assert_eq!(chain_color(&mut part, [5.0, 5.0, 10.0]).as_deref(), Some("#ff0000"));
    assert_eq!(chain_color(&mut part, [15.0, 5.0, 10.0]).as_deref(), Some("#00ff00"));
    assert_eq!(chain_color(&mut part, [25.0, 5.0, 10.0]).as_deref(), Some("#0000ff"));

    // Linking the part into an assembly must keep each strip's own colour (#26115).
    let mut asm = Session::default();
    let comp = run(&mut asm, "component.insert_design", json!({"path": part_path}))["component"].as_u64().unwrap();
    assert_eq!(chain_color(&mut asm, [5.0, 5.0, 10.0]).as_deref(), Some("#ff0000"));
    assert_eq!(chain_color(&mut asm, [15.0, 5.0, 10.0]).as_deref(), Some("#00ff00"));
    assert_eq!(chain_color(&mut asm, [25.0, 5.0, 10.0]).as_deref(), Some("#0000ff"));
    assert!(
        asm.doc.appearances.faces.iter().all(|f| f.name.as_deref().is_some_and(solidcraft_doc::naming::names_split_piece)),
        "linked split strip face overrides should carry piece-role qualifiers: {:?}",
        asm.doc.appearances.faces
    );

    // Save and reopen preserves all three strip colours.
    run(&mut asm, "file.save", json!({"path": asm_path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": asm_path}));
    assert_eq!(chain_color(&mut reopened, [5.0, 5.0, 10.0]).as_deref(), Some("#ff0000"));
    assert_eq!(chain_color(&mut reopened, [15.0, 5.0, 10.0]).as_deref(), Some("#00ff00"));
    assert_eq!(chain_color(&mut reopened, [25.0, 5.0, 10.0]).as_deref(), Some("#0000ff"));

    // Nested link (subassembly linked into a top-level assembly) keeps all three strip colours.
    let mut top_asm = Session::default();
    run(&mut top_asm, "component.insert_design", json!({"path": asm_path}));
    assert_eq!(chain_color(&mut top_asm, [5.0, 5.0, 10.0]).as_deref(), Some("#ff0000"));
    assert_eq!(chain_color(&mut top_asm, [15.0, 5.0, 10.0]).as_deref(), Some("#00ff00"));
    assert_eq!(chain_color(&mut top_asm, [25.0, 5.0, 10.0]).as_deref(), Some("#0000ff"));

    // Legacy saved assembly (plain `F<fid>:link:…` qualifiers without `split:`) shows distinct
    // strip colours immediately upon reopening without rewriting the file.
    for face in &mut reopened.doc_mut().appearances.faces {
        if let Some(name) = &mut face.name {
            *name = name.replace(":split:link:", ":link:");
        }
    }
    if let Some(link) = reopened.doc_mut().links.get_mut(&comp) {
        for snap in &mut link.inherited {
            if let Some(faces) = &mut snap.faces {
                for face in faces {
                    if let Some(name) = &mut face.name {
                        *name = name.replace(":split:link:", ":link:");
                    }
                }
            }
        }
    }
    run(&mut reopened, "file.save", json!({"path": legacy_path}));
    let mut from_legacy = Session::default();
    run(&mut from_legacy, "doc.open", json!({"path": legacy_path}));
    assert_eq!(chain_color(&mut from_legacy, [5.0, 5.0, 10.0]).as_deref(), Some("#ff0000"));
    assert_eq!(chain_color(&mut from_legacy, [15.0, 5.0, 10.0]).as_deref(), Some("#00ff00"));
    assert_eq!(chain_color(&mut from_legacy, [25.0, 5.0, 10.0]).as_deref(), Some("#0000ff"));

    // Locally removing one strip's inherited colour must NOT block sibling strips on Update Links.
    let red_pos = asm.doc.appearances.faces.iter().position(|f| f.look.color == [255, 0, 0]).unwrap();
    asm.doc_mut().appearances.faces.remove(red_pos);
    assert_eq!(rgb(&asm, [5.0, 5.0, 10.0]), None);
    assert_eq!(rgb(&asm, [15.0, 5.0, 10.0]), Some([0, 255, 0]));
    assert_eq!(rgb(&asm, [25.0, 5.0, 10.0]), Some([0, 0, 255]));

    let green_pos = part.doc.appearances.faces.iter().position(|f| f.look.color == [0, 255, 0]).unwrap();
    part.doc_mut().appearances.faces[green_pos].look = Look::custom([255, 255, 0], 1.0);
    run(&mut part, "file.save", json!({}));
    run(&mut asm, "component.update_links", json!({}));
    assert_eq!(rgb(&asm, [5.0, 5.0, 10.0]), None, "locally removed strip must stay removed");
    assert_eq!(rgb(&asm, [15.0, 5.0, 10.0]), Some([255, 255, 0]), "sibling strip must still update from source");
    assert_eq!(rgb(&asm, [25.0, 5.0, 10.0]), Some([0, 0, 255]), "untouched sibling strip must keep its colour");

    let _ = std::fs::remove_dir_all(dir);
}

const PART_NUMBER_EXPRESSION: &str = "part_number_expression";

/// An assembly that links a design per name in `parts`, each with the part number `<name>-1`. The
/// links of `old` are as an earlier version saved them: they hold the expression of a part number,
/// which this assembly's `span` works out (UNIT-3000).
fn assembly_with_old_links(dir: &Path, parts: &[&str], old: &[&str]) -> Session {
    let mut s = Session::default();
    for name in parts {
        let file = dir.join(format!("{name}.solidcraft"));
        let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
        run(&mut part, "document.metadata.set", json!({"values": {"part_number": format!("{name}-1")}}));
        run(&mut part, "file.save", json!({}));
        run(&mut s, "component.insert_design", json!({"path": file, "name": name}));
    }
    for name in old {
        let c = component_named(&s, name);
        let doc = s.doc_mut();
        let expression = json!("'UNIT-' + number(span, 0)");
        doc.links.get_mut(&c).unwrap().inherited_metadata.0.insert(PART_NUMBER_EXPRESSION.into(), expression.clone());
        doc.components.iter_mut().find(|x| x.id == c).unwrap().metadata.0.insert(PART_NUMBER_EXPRESSION.into(), expression);
    }
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    s
}

fn component_named(s: &Session, name: &str) -> u64 {
    s.doc.components.iter().find(|c| c.name == name).unwrap().id
}

fn part_number(s: &Session, name: &str) -> Option<String> {
    part_property(s, component_named(s, name), "part_number")
}

/// An import no reader takes.
fn unreadable_import() -> solidcraft_doc::FeatureKind {
    solidcraft_doc::FeatureKind::Import {
        file: "broken.step".into(),
        step: "not a step file".into(),
        components: Vec::new(),
        skip: Vec::new(),
        records: None,
        body_index: None,
    }
}

/// Save the design `name` that `s` links with a feature that fails to build. The link counts as
/// having last read this file, so opening the assembly reads it again.
fn make_unreadable(s: &mut Session, dir: &Path, name: &str) {
    let file = dir.join(format!("{name}.solidcraft"));
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    part.doc_mut().add_feature(unreadable_import(), Some("Lost")).unwrap();
    part.refresh();
    run(&mut part, "file.save", json!({}));
    let c = component_named(s, name);
    s.doc_mut().links.get_mut(&c).unwrap().file_sha256 = super::file_sha256(&file, None, false);
}

fn open_warnings(reply: &Value) -> Vec<&str> {
    reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// Opening reads an old link again, and the update then fails for the bodies of another link: the
/// design is as it was saved, a warning names that link, and every open tries again. Update Links,
/// which reads the broken link again too, brings both up to date and can be undone.
#[test]
fn an_open_whose_old_links_cannot_be_settled_leaves_the_design_as_saved_and_names_the_link() {
    let dir = folder("old-links-restore");
    let mut s = assembly_with_old_links(&dir, &["Good", "Broken"], &["Good"]);
    let broken = s.doc.links[&component_named(&s, "Broken")].feature;
    s.doc_mut().feature_mut(broken).unwrap().kind = unreadable_import();
    s.refresh();
    let why = s.model.result(broken).unwrap().error.clone().expect("the import fails");
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    for _ in 0..2 {
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": assembly}));
        let warnings = open_warnings(&reply);
        let said: Vec<_> = warnings.iter().filter(|w| w.contains("Update Links")).collect();
        assert_eq!(said.len(), 1, "{warnings:?}");
        assert!(said[0].contains(&format!("Broken: {why}")) && !said[0].contains("Good: "), "{warnings:?}");
        assert_eq!(part_number(&opened, "Good").as_deref(), Some("UNIT-3000"), "as it was saved");
        let good = &opened.doc.links[&component_named(&opened, "Good")];
        assert!(good.inherited_metadata.get(PART_NUMBER_EXPRESSION).is_some(), "the link is still an old one");
        assert!(!opened.is_dirty() && opened.undo.is_empty());
        assert_eq!(opened.model.state().bodies.iter().filter(|b| b.feature == good.feature).count(), 1);

        run(&mut opened, "component.update_links", json!({}));
        assert_eq!(part_number(&opened, "Good").as_deref(), Some("Good-1"));
        assert_eq!(opened.model.result(broken).unwrap().error, None, "its bodies are read again");
        run(&mut opened, "edit.undo", json!({}));
        assert_eq!(part_number(&opened, "Good").as_deref(), Some("UNIT-3000"));
        assert!(!opened.is_dirty(), "undo is back at the design as opened");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Old links whose own designs can't be read are each named in one warning; the one that can be
/// read is settled, as Update Links settles it, and nothing is left to save or undo.
#[test]
fn an_open_names_every_old_link_it_cannot_read_and_settles_the_others() {
    let dir = folder("old-links-unread");
    let all = ["Good", "BadOne", "BadTwo"];
    let mut s = assembly_with_old_links(&dir, &all, &all);
    for name in ["BadOne", "BadTwo"] {
        make_unreadable(&mut s, &dir, name);
    }
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": assembly}));
    let warnings = open_warnings(&reply);
    let said: Vec<_> = warnings.iter().filter(|w| w.contains("Update Links")).collect();
    assert_eq!(said.len(), 1, "{warnings:?}");
    assert!(said[0].contains("BadOne: ") && said[0].contains("BadTwo: ") && !said[0].contains("Good: "), "{warnings:?}");
    let numbers = all.map(|name| part_number(&opened, name).unwrap());
    assert_eq!(numbers, ["Good-1", "UNIT-3000", "UNIT-3000"]);
    assert!(!opened.is_dirty() && opened.undo.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// An old link whose design can't be read and another link whose stored bodies can't be built are
/// both named, and a link that is both only once, with why its design can't be read. Update Links
/// reads the broken link's design again, and names the ones that are left.
#[test]
fn unread_links_are_named_beside_a_link_whose_bodies_cannot_be_built() {
    let dir = folder("old-links-unread-and-broken");
    let mut s = assembly_with_old_links(&dir, &["Good", "BadOne", "Both", "Broken"], &["Good", "BadOne", "Both"]);
    for name in ["BadOne", "Both"] {
        make_unreadable(&mut s, &dir, name);
    }
    for name in ["Both", "Broken"] {
        let feature = s.doc.links[&component_named(&s, name)].feature;
        s.doc_mut().feature_mut(feature).unwrap().kind = unreadable_import();
    }
    s.refresh();
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": assembly}));
    let warnings = open_warnings(&reply);
    let said = warnings.iter().find(|w| w.contains("Update Links")).expect("a warning");
    let named = |text: &str| ["Good: ", "BadOne: ", "Both: ", "Broken: "].map(|name| text.matches(name).count());
    assert_eq!(named(said), [0, 1, 1, 1], "{said}");
    assert_eq!(said.matches("fix it before linking it").count(), 2, "{said}");
    assert!(!said.contains("(+"), "{said}");
    assert_eq!(part_number(&opened, "Good").as_deref(), Some("UNIT-3000"), "as it was saved");
    assert!(!opened.is_dirty() && opened.undo.is_empty());

    let error = opened.execute("component.update_links", &json!({})).unwrap_err().to_string();
    assert_eq!(named(&error), [0, 1, 1, 0], "{error}");
    assert_eq!(part_number(&opened, "Good").as_deref(), Some("UNIT-3000"), "a refused update changes nothing");
    let _ = std::fs::remove_dir_all(dir);
}

/// When none of many old links can be read, the warning names the first five and counts the rest,
/// and the design is as it was saved.
#[test]
fn an_open_that_can_read_none_of_its_old_links_names_a_few() {
    let dir = folder("old-links-none-read");
    let all = ["P1", "P2", "P3", "P4", "P5", "P6"];
    let mut s = assembly_with_old_links(&dir, &all, &all);
    for name in all {
        make_unreadable(&mut s, &dir, name);
    }
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": assembly}));
    let warnings = open_warnings(&reply);
    let said: Vec<_> = warnings.iter().filter(|w| w.contains("Update Links")).collect();
    assert_eq!(said.len(), 1, "{warnings:?}");
    assert!(said[0].contains("P1: ") && said[0].contains("P5: ") && !said[0].contains("P6: "), "{warnings:?}");
    assert!(said[0].ends_with("(+1)"), "{warnings:?}");
    for name in all {
        assert_eq!(part_number(&opened, name).as_deref(), Some("UNIT-3000"), "{name}");
    }
    assert!(!opened.is_dirty() && opened.undo.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// Opening may leave an unsaved change of its own (a body kept as an earlier version saved it).
/// Settling the old links after that must not pass it off as saved.
#[test]
fn settling_old_links_leaves_an_unsaved_change_unsaved() {
    let dir = folder("old-links-unsaved");
    let mut s = assembly_with_old_links(&dir, &["Good"], &["Good"]);
    run(&mut s, "file.save", json!({"path": dir.join("assembly.solidcraft"), "linked_bodies": true}));
    assert!(!s.is_dirty());
    run(&mut s, "parameters.add", json!({"name": "unsaved", "expression": "5 mm"}));
    assert!(s.is_dirty());
    assert_eq!(super::settle_old_links(&mut s), None);
    assert_eq!(part_number(&s, "Good").as_deref(), Some("Good-1"), "the link is settled");
    assert!(s.is_dirty(), "the parameter is still not saved");
    let _ = std::fs::remove_dir_all(dir);
}

/// With every old link read, opening settles them and has nothing to say.
#[test]
fn an_open_that_settles_its_old_links_gives_no_warning() {
    let dir = folder("old-links-settled");
    let mut s = assembly_with_old_links(&dir, &["Good"], &["Good"]);
    assert_eq!(part_number(&s, "Good").as_deref(), Some("UNIT-3000"), "the old state");
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": assembly}));
    assert_eq!(open_warnings(&reply), Vec::<&str>::new());
    assert_eq!(part_number(&opened, "Good").as_deref(), Some("Good-1"));
    assert!(!opened.is_dirty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_linked_face_overrides_do_not_reorder_assignments_or_report_updates() {
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-face-cache");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: cad_values::Vec3::new(5.0, 5.0, 10.0),
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    for _ in 0..2 {
        run(&mut s, "component.insert_design", json!({"path": file}));
    }
    let before = s.doc.clone();
    for _ in 0..2 {
        let result = run(&mut s, "component.update_links", json!({}));
        assert!(result["updated"].as_array().unwrap().is_empty(), "{result}");
        assert_eq!(result["unchanged"].as_array().unwrap().len(), 2, "{result}");
        assert_eq!(s.doc, before, "unchanged links preserve assignment order and inherited baselines");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_survive_save_as_and_relink_with_undo() {
    let dir = folder("properties-relink");
    let first = dir.join("first.solidcraft");
    let second = dir.join("second.solidcraft");
    properties_part(&first, "Steel", None, [12, 34, 56]);
    properties_part(&second, "Aluminum", None, [80, 90, 100]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": first}))["component"].as_u64().unwrap();
    let baseline = s.doc.links[&c].inherited.clone();
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let saved_as = dir.join("saved-as.solidcraft");
    run(&mut s, "file.save", json!({"path": saved_as}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": saved_as}));
    assert_eq!(cold.doc.links[&c].inherited, baseline);
    run(&mut cold, "component.relink", json!({"component": c, "path": second}));
    assert_link_properties(&mut cold, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut cold, "edit.undo", json!({}));
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut cold, "edit.redo", json!({}));
    assert_link_properties(&mut cold, c, "Aluminum", 2.7, [80, 90, 100]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_repair_old_links_without_overwriting_assignments() {
    let dir = folder("properties-legacy");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    s.doc_mut().links.get_mut(&c).unwrap().inherited.clear();
    s.doc_mut().materials.remove("Cube");
    s.doc_mut().appearances.bodies.remove("Cube");
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    s.doc_mut().links.get_mut(&c).unwrap().inherited.clear();
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Brass"}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([1, 2, 3], 0.4));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Brass", solidcraft_doc::material_density("Brass").unwrap(), [1, 2, 3]);
    let _ = std::fs::remove_dir_all(dir);
}

/// What `component` weighs, in grams.
fn mass_g(s: &mut Session, component: u64) -> f64 {
    run(s, "component.properties", json!({"component": component}))["total"]["mass_g"].as_f64().unwrap()
}

/// A saved design with two bodies of density 1: a 1 cm³ `Cube` that counts in the mass, and a 2 cm³
/// `Cable` left out of it.
fn part_with_a_body_left_out(path: &Path) -> Session {
    let mut part = properties_part(path, "Unit", Some(1.0), [12, 34, 56]);
    run(&mut part, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 50], "body_name": "Cable", "operation": "new"}));
    run(&mut part, "material.assign", json!({"bodies": ["Cable"], "material": "Unit"}));
    run(&mut part, "body.mass", json!({"body": "Cable", "include": false}));
    run(&mut part, "file.save", json!({}));
    part
}

/// A body the linked design leaves out of the mass (`body.mass`) is left out in the assembly, for
/// both ways to link and through an assembly that is linked itself; the assembly still draws it.
#[test]
fn a_body_left_out_of_the_mass_stays_out_when_its_design_is_linked() {
    let dir = folder("mass-left-out");
    let file = dir.join("part.solidcraft");
    part_with_a_body_left_out(&file);
    for structure in [false, true] {
        let mut s = Session::default();
        // The assembly already has a body of that name, which counts here: 3 cm³ of its own.
        run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [0, 90, 0], "body_name": "Cable"}));
        let c = run(&mut s, "component.insert_design", json!({"path": file, "structure": structure}))["component"].as_u64().unwrap();
        assert!((mass_g(&mut s, c) - 1.0).abs() < 1e-6, "structure {structure}: only the cube weighs");
        assert!(s.doc.adds_mass("Cable"), "the assembly's own body still counts");
        assert_eq!(s.model.state().bodies.len(), 3, "the cable is still there");

        let path = dir.join(format!("middle-{structure}.solidcraft"));
        let mut middle = Session::default();
        run(&mut middle, "component.insert_design", json!({"path": file, "structure": structure}));
        run(&mut middle, "file.save", json!({"path": path}));

        let mut top = Session::default();
        run(&mut top, "component.insert_design", json!({"path": path, "structure": structure}));
        let r = run(&mut top, "assembly.mass_properties", json!({"every_placement": true}));
        let kg: f64 = r["occurrences"].as_array().unwrap().iter().filter_map(|o| o["mass"]["mass_kg"].as_f64()).sum();
        assert!((kg - 0.001).abs() < 1e-9, "structure {structure}: {r}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Update Links follows what the linked design says of a body's mass until `body.mass` sets the
/// body in the assembly; that choice then stays. A link saved before links took this reads it from
/// an unchanged file, and keeps a body left out by hand.
#[test]
fn update_links_follows_a_body_left_out_of_the_mass_and_keeps_the_assemblys_choice() {
    let dir = folder("mass-left-out-update");
    let file = dir.join("part.solidcraft");
    let mut part = part_with_a_body_left_out(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let weighs = |s: &mut Session, grams: f64, why: &str| {
        let got = mass_g(s, c);
        assert!((got - grams).abs() < 1e-6, "{why}: {got} g, not {grams} g");
    };
    let include = |part: &mut Session, include: bool| {
        run(part, "body.mass", json!({"body": "Cable", "include": include}));
        run(part, "file.save", json!({}));
    };
    weighs(&mut s, 1.0, "left out as inserted");
    include(&mut part, true);
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    weighs(&mut s, 3.0, "counted again in the part");
    include(&mut part, false);
    run(&mut s, "component.update_links", json!({}));
    weighs(&mut s, 1.0, "left out again in the part");
    run(&mut s, "edit.undo", json!({}));
    weighs(&mut s, 3.0, "one undo step");
    run(&mut s, "edit.redo", json!({}));

    run(&mut s, "body.mass", json!({"body": "Cable", "include": true}));
    run(&mut s, "component.update_links", json!({}));
    weighs(&mut s, 3.0, "counted by the assembly's own choice");

    // As an earlier version saved it: the body counts and the link has no record of it.
    let forget = |s: &mut Session| {
        for body in &mut s.doc_mut().links.get_mut(&c).unwrap().inherited {
            (body.massless, body.mass_set_here) = (None, false);
        }
    };
    forget(&mut s);
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    weighs(&mut s, 1.0, "an older link takes it from the same file");

    include(&mut part, true);
    forget(&mut s);
    run(&mut s, "component.update_links", json!({}));
    weighs(&mut s, 1.0, "left out by hand in an older assembly");

    // Left out by hand there while the part left it out too: still the assembly's own choice.
    include(&mut part, false);
    forget(&mut s);
    run(&mut s, "component.update_links", json!({}));
    include(&mut part, true);
    run(&mut s, "component.update_links", json!({}));
    weighs(&mut s, 1.0, "left out by hand in an older assembly and in the part");
    let _ = std::fs::remove_dir_all(dir);
}

/// `body.mass` in the assembly is a choice of its own also when it says what the linked design says
/// at that time: it stays when the design changes, in each way to name the bodies, for a body of
/// the linked component and of a component inside it, and after the assembly is saved and opened.
#[test]
fn update_links_keeps_a_mass_choice_that_was_the_same_as_the_linked_designs() {
    let dir = folder("mass-same-choice");
    let file = dir.join("part.solidcraft");
    part_with_a_body_left_out(&file);
    let path = dir.join("middle.solidcraft");
    let mut middle = Session::default();
    run(&mut middle, "component.insert_design", json!({"path": file}));
    let mut design_says = |include: bool| {
        run(&mut middle, "body.mass", json!({"body": "Cable", "include": include}));
        run(&mut middle, "file.save", json!({"path": path}));
    };
    for structure in [false, true] {
        for include in [false, true] {
            for form in ["body", "bodies", "component"] {
                design_says(include);
                let mut s = Session::default();
                let c = run(&mut s, "component.insert_design", json!({"path": path, "structure": structure}))["component"].as_u64().unwrap();
                let holder = s.model.state().bodies.iter().find(|b| b.name == "Cable").map(|b| s.doc.model_body_component(b)).unwrap();
                assert_eq!(holder != c, structure, "the cable is in a component inside the linked one");
                let choice = match form {
                    "body" => json!({"body": "Cable", "include": include}),
                    "bodies" => json!({"bodies": ["Cable"], "include": include}),
                    _ => json!({"component": holder, "include": include}),
                };
                run(&mut s, "body.mass", choice);
                let assembly = dir.join(format!("{structure}-{include}-{form}.solidcraft"));
                run(&mut s, "file.save", json!({"path": assembly}));
                let mut reopened = Session::default();
                run(&mut reopened, "doc.open", json!({"path": assembly}));
                // Twice: what the first update records must not undo the choice at the next one.
                for says in [!include, include, !include] {
                    design_says(says);
                    run(&mut reopened, "component.update_links", json!({}));
                    assert_eq!(reopened.doc.adds_mass("Cable"), include, "structure {structure}, {form}, the design says {says}");
                }
                // The 1 cm³ cube counts unless the whole component was left out; the cable is 2 cm³.
                let grams = match (include, form) {
                    (true, _) => 3.0,
                    (false, "component") => 0.0,
                    (false, _) => 1.0,
                };
                assert!((mass_g(&mut reopened, c) - grams).abs() < 1e-6, "structure {structure}, {form}, include {include}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// An undone `body.mass` is no choice, so the body follows the linked design again; one taken back
/// with a second `body.mass` is: the body was last told to count, and it does.
#[test]
fn update_links_follows_after_an_undone_mass_choice_and_not_after_one_set_back() {
    let dir = folder("mass-choice-undone");
    let file = dir.join("part.solidcraft");
    let mut part = part_with_a_body_left_out(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let inserted = s.doc.clone();
    run(&mut s, "body.mass", json!({"body": "Cable", "include": false}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.links, inserted.links, "one undo step");
    run(&mut part, "body.mass", json!({"body": "Cable", "include": true}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 3.0).abs() < 1e-6, "follows the design after the undo");

    run(&mut s, "body.mass", json!({"body": "Cable", "include": false}));
    run(&mut s, "body.mass", json!({"body": "Cable", "include": true}));
    run(&mut part, "body.mass", json!({"body": "Cable", "include": false}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 3.0).abs() < 1e-6, "still counts, as last set here");
    let _ = std::fs::remove_dir_all(dir);
}

/// Opening an older assembly reads a link that still holds a part's expressions again, with no undo
/// step: that must not change what the assembly weighs. Update Links takes it, and can be undone.
#[test]
fn opening_an_older_assembly_leaves_its_mass_to_update_links() {
    const EXPRESSION: &str = "part_number_expression";
    let dir = folder("mass-left-out-open");
    let file = dir.join("part.solidcraft");
    part_with_a_body_left_out(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    // As an earlier version saved it: both bodies count, with no record of it, and the link holds
    // the expression of the part number.
    let doc = s.doc_mut();
    doc.massless_bodies.clear();
    let link = doc.links.get_mut(&c).unwrap();
    link.inherited.iter_mut().for_each(|body| body.massless = None);
    let expression = json!("'UNIT-' + number(span, 0)");
    link.inherited_metadata.0.insert(EXPRESSION.into(), expression.clone());
    doc.components.iter_mut().find(|x| x.id == c).unwrap().metadata.0.insert(EXPRESSION.into(), expression);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": assembly}));
    assert!(opened.doc.links[&c].inherited_metadata.get(EXPRESSION).is_none(), "the link was read again");
    assert!((mass_g(&mut opened, c) - 3.0).abs() < 1e-6, "weighs what it was saved with");
    assert!(!opened.is_dirty());
    let updated = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().unwrap().len(), 1, "{updated}");
    assert!((mass_g(&mut opened, c) - 1.0).abs() < 1e-6, "Update Links takes it from the same file");
    run(&mut opened, "edit.undo", json!({}));
    assert!((mass_g(&mut opened, c) - 3.0).abs() < 1e-6, "one undo step");
    let _ = std::fs::remove_dir_all(dir);
}

/// A body a later feature of the assembly removed gets its record too, so an older link is read
/// again once and not at every Update Links; when the body is back, it follows the linked design.
#[test]
fn an_older_link_records_the_mass_of_a_body_removed_in_the_assembly() {
    let dir = folder("mass-left-out-removed");
    let file = dir.join("part.solidcraft");
    part_with_a_body_left_out(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "solid.remove", json!({"bodies": ["Cable"]}));
    assert_eq!(s.model.state().bodies.len(), 1, "the cable is removed here");
    // As an earlier version saved it: the body counts and the link has no record of it.
    let doc = s.doc_mut();
    doc.massless_bodies.clear();
    doc.links.get_mut(&c).unwrap().inherited.iter_mut().for_each(|p| p.massless = None);
    run(&mut s, "component.update_links", json!({}));
    let inherited = &s.doc.links[&c].inherited;
    assert_eq!(inherited.len(), 2);
    assert!(inherited.iter().all(solidcraft_doc::LinkedBodyProperties::is_recorded), "{inherited:?}");

    let remove = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": remove}));
    assert_eq!(s.model.state().bodies.len(), 2, "the cable is back");
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 1.0).abs() < 1e-6, "left out as in the linked design");
    let _ = std::fs::remove_dir_all(dir);
}

/// A saved design of a 1 cm³ body of density 1, given 0.25 kg with `body.mass`.
fn part_given_a_mass(path: &Path) -> Session {
    let mut part = properties_part(path, "Unit", Some(1.0), [12, 34, 56]);
    give_mass(&mut part, json!(0.25));
    part
}

fn give_mass(part: &mut Session, mass: Value) {
    run(part, "body.mass", json!({"body": "Cube", "mass": mass}));
    run(part, "file.save", json!({}));
}

/// A body given a mass (`body.mass`) in its own design weighs it in an assembly that links the
/// design, for both ways to link and through an assembly that is linked itself.
#[test]
fn a_body_given_a_mass_weighs_it_where_its_design_is_linked() {
    let dir = folder("given-mass");
    let file = dir.join("part.solidcraft");
    part_given_a_mass(&file);
    for structure in [false, true] {
        let path = dir.join(format!("middle-{structure}.solidcraft"));
        let mut middle = Session::default();
        let c = run(&mut middle, "component.insert_design", json!({"path": file, "structure": structure}))["component"].as_u64().unwrap();
        assert!((mass_g(&mut middle, c) - 250.0).abs() < 1e-6, "structure {structure}");
        run(&mut middle, "file.save", json!({"path": path}));

        let mut top = Session::default();
        run(&mut top, "component.insert_design", json!({"path": path, "structure": structure}));
        let r = run(&mut top, "assembly.mass_properties", json!({"every_placement": true}));
        let kg: f64 = r["occurrences"].as_array().unwrap().iter().filter_map(|o| o["mass"]["mass_kg"].as_f64()).sum();
        assert!((kg - 0.25).abs() < 1e-9, "structure {structure}: {r}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Update Links takes a mass the linked design changed, cleared or gave again, as one undo step,
/// until `body.mass` sets the body in the assembly, also to the mass it already has or to none.
#[test]
fn update_links_follows_a_given_mass_until_the_assembly_sets_its_own() {
    let dir = folder("given-mass-update");
    let file = dir.join("part.solidcraft");
    let mut part = part_given_a_mass(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    for (mass, grams) in [(json!(0.5), 500.0), (Value::Null, 1.0), (json!(0.25), 250.0)] {
        give_mass(&mut part, mass.clone());
        let r = run(&mut s, "component.update_links", json!({}));
        assert_eq!(r["updated"].as_array().unwrap().len(), 1, "{mass}: {r}");
        assert!((mass_g(&mut s, c) - grams).abs() < 1e-6, "{mass}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!((mass_g(&mut s, c) - 1.0).abs() < 1e-6, "one undo step");
    run(&mut s, "edit.redo", json!({}));

    // The first choice says what the design says now; undone, it is no choice.
    run(&mut s, "body.mass", json!({"body": "Cube", "mass": 0.25}));
    run(&mut s, "edit.undo", json!({}));
    give_mass(&mut part, json!(0.5));
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 500.0).abs() < 1e-6, "follows the design after the undo");

    let linked = dir.join("linked.solidcraft");
    run(&mut s, "file.save", json!({"path": linked}));
    let choices = [
        (json!({"body": "Cube", "mass": 0.5}), 500.0),
        (json!({"body": "Cube", "mass": 2.0}), 2000.0),
        (json!({"body": "Cube", "mass": null}), 1.0),
        (json!({"body": "Cube", "include": false}), 0.0),
    ];
    for (n, (choice, grams)) in choices.into_iter().enumerate() {
        give_mass(&mut part, json!(0.5));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": linked}));
        run(&mut s, "body.mass", choice.clone());
        let assembly = dir.join(format!("assembly-{n}.solidcraft"));
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": assembly}));
        // Twice: what the first update records must not undo the choice at the next one.
        for mass in [json!(0.75), Value::Null, json!(0.5)] {
            give_mass(&mut part, mass.clone());
            run(&mut reopened, "component.update_links", json!({}));
            assert!((mass_g(&mut reopened, c) - grams).abs() < 1e-6, "{choice} stays when the design says {mass}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A link saved before links took masses reads them from an unchanged file at the next Update
/// Links, once, and keeps a mass given in the assembly; a body removed there is recorded too.
#[test]
fn an_older_link_takes_a_given_mass_and_keeps_the_assemblys_own() {
    let dir = folder("given-mass-legacy");
    let file = dir.join("part.solidcraft");
    part_given_a_mass(&file);
    let recorded = |s: &Session, c: u64| {
        let inherited = &s.doc.links[&c].inherited;
        !inherited.is_empty() && inherited.iter().all(solidcraft_doc::LinkedBodyProperties::is_recorded)
    };
    for (here, grams) in [(None, 250.0), (Some(2.0), 2000.0)] {
        let mut s = Session::default();
        let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        // As an earlier version saved it.
        let doc = s.doc_mut();
        doc.links.get_mut(&c).unwrap().inherited.iter_mut().for_each(|body| body.given_mass = None);
        doc.body_masses = here.map(|kg| ("Cube".to_string(), kg)).into_iter().collect();
        for _ in 0..2 {
            run(&mut s, "component.update_links", json!({}));
            assert!((mass_g(&mut s, c) - grams).abs() < 1e-6, "{here:?}");
            assert!(recorded(&s, c), "{here:?}");
        }
        let last = run(&mut s, "component.update_links", json!({}));
        assert!(last["updated"].as_array().unwrap().is_empty(), "nothing more to take: {last}");
    }

    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "solid.remove", json!({"bodies": ["Cube"]}));
    s.doc_mut().links.get_mut(&c).unwrap().inherited.iter_mut().for_each(|body| body.given_mass = None);
    run(&mut s, "component.update_links", json!({}));
    assert!(recorded(&s, c), "a body removed in the assembly");
    let _ = std::fs::remove_dir_all(dir);
}

/// Opening an older assembly can read a link again, with no undo step (`settle_old_links`): that
/// leaves what the assembly weighs to Update Links.
#[test]
fn opening_an_older_assembly_leaves_a_given_mass_to_update_links() {
    const EXPRESSION: &str = "part_number_expression";
    let dir = folder("given-mass-open");
    let file = dir.join("part.solidcraft");
    part_given_a_mass(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    // As an earlier version saved it: no mass taken, and the part's expression still on the link.
    let expression = json!("'UNIT-' + number(span, 0)");
    let doc = s.doc_mut();
    doc.body_masses.clear();
    let link = doc.links.get_mut(&c).unwrap();
    link.inherited.iter_mut().for_each(|body| body.given_mass = None);
    link.inherited_metadata.0.insert(EXPRESSION.into(), expression.clone());
    doc.components.iter_mut().find(|x| x.id == c).unwrap().metadata.0.insert(EXPRESSION.into(), expression);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": assembly}));
    assert!(opened.doc.links[&c].inherited_metadata.get(EXPRESSION).is_none(), "the link was read again");
    assert!((mass_g(&mut opened, c) - 1.0).abs() < 1e-6, "weighs what it was saved with");
    run(&mut opened, "component.update_links", json!({}));
    assert!((mass_g(&mut opened, c) - 250.0).abs() < 1e-6, "Update Links takes it from the same file");
    let _ = std::fs::remove_dir_all(dir);
}

fn numbered_part(path: &Path, values: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "document.metadata.set", json!({"values": values}));
    run(&mut s, "file.save", json!({"path": path}));
    s
}

fn part_property(s: &Session, component: u64, key: &str) -> Option<String> {
    s.doc.components.iter().find(|c| c.id == component).and_then(|c| c.metadata.text(key)).map(str::to_string)
}

#[test]
fn linked_part_properties_follow_the_design_and_keep_values_set_in_the_assembly() {
    let dir = folder("part-properties");
    let file = dir.join("plate.sc");
    let mut part = numbered_part(&file, json!({"part_number": "P-1", "revision": "A", "description": "Plate"}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    // A second placement as its own component reads the changed file from the first one's read.
    let other = run(&mut s, "component.insert_design", json!({"path": file, "translate": [30, 0, 0]}))["component"].as_u64().unwrap();
    assert_eq!(part_property(&s, c, "revision").as_deref(), Some("A"));
    assert_eq!(s.doc.links[&c].inherited_metadata.text("part_number"), Some("P-1"));
    // A bill of materials type is the assembly's own: no update touches it.
    run(&mut s, "component.metadata.set", json!({"component": c, "bom_type": "purchased"}));

    // The design's new revision comes in, through one undo step.
    run(&mut part, "document.metadata.set", json!({"values": {"revision": "B"}}));
    run(&mut part, "file.save", json!({}));
    let r = run(&mut s, "component.update_links", json!({}));
    assert_eq!(r["updated"].as_array().unwrap().len(), 2, "{r}");
    for id in [c, other] {
        assert_eq!(part_property(&s, id, "revision").as_deref(), Some("B"));
        assert_eq!(part_property(&s, id, "part_number").as_deref(), Some("P-1"));
    }
    assert_eq!(part_property(&s, c, "bom_type").as_deref(), Some("purchased"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(part_property(&s, c, "revision").as_deref(), Some("A"));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(part_property(&s, c, "revision").as_deref(), Some("B"));

    // A property changed in the assembly stays, and the update says so when the design moved on.
    run(&mut s, "component.metadata.set", json!({"component": c, "description": "Plate, anodised"}));
    run(&mut part, "document.metadata.set", json!({"values": {"description": "Plate v2", "revision": "C"}}));
    run(&mut part, "file.save", json!({}));
    let r = run(&mut s, "component.update_links", json!({}));
    assert_eq!(part_property(&s, c, "description").as_deref(), Some("Plate, anodised"));
    assert_eq!(part_property(&s, c, "revision").as_deref(), Some("C"));
    assert_eq!(part_property(&s, other, "description").as_deref(), Some("Plate v2"));
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("keeps its part property `description`") && warnings.contains("Plate v2"), "{r}");

    // A property the design drops goes from the component too, and the record survives a save.
    run(&mut part, "document.metadata.remove", json!({"keys": ["revision"]}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(part_property(&s, c, "revision"), None);
    let assembly = dir.join("assembly.sc");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_eq!(cold.doc.links[&c].inherited_metadata, s.doc.links[&c].inherited_metadata);
    let r = run(&mut cold, "component.update_links", json!({}));
    assert_eq!(r["updated"], json!([]), "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_part_properties_of_old_links_fill_gaps_without_overwriting_and_follow_a_relink() {
    let dir = folder("part-properties-legacy");
    let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
    numbered_part(&first, json!({"part_number": "P-1", "revision": "A"}));
    numbered_part(&second, json!({"part_number": "P-2", "revision": "A", "description": "Second plate"}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": first}))["component"].as_u64().unwrap();
    // A link made before it kept the properties it took: what the component has is its own.
    s.doc_mut().links.get_mut(&c).unwrap().inherited_metadata = solidcraft_doc::Metadata::default();
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "LOCAL", "revision": null}));
    let r = run(&mut s, "component.update_links", json!({}));
    assert_eq!(part_property(&s, c, "part_number").as_deref(), Some("LOCAL"));
    assert_eq!(part_property(&s, c, "revision").as_deref(), Some("A"));
    assert!(r["warnings"].to_string().contains("keeps its part property `part_number`"), "{r}");
    // Relink Source: the new design's properties replace the ones the old design gave.
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "P-1"}));
    run(&mut s, "component.update_links", json!({}));
    run(&mut s, "component.relink", json!({"component": c, "path": second}));
    assert_eq!(part_property(&s, c, "part_number").as_deref(), Some("P-2"));
    assert_eq!(part_property(&s, c, "description").as_deref(), Some("Second plate"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(part_property(&s, c, "part_number").as_deref(), Some("P-1"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_part_with_large_float_design_metadata_saves_and_reopens_in_assembly() {
    let dir = folder("part-properties-large-floats");
    let part_path = dir.join("part.sc");
    let expected = json!({"figure": 3.1e11, "negative": -2_147_483_647.0});
    numbered_part(&part_path, json!({"com.example.test": expected}));

    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": part_path}))["component"].as_u64().unwrap();
    // Also set a large float directly on a local component via component.metadata.set.
    let local = run(&mut s, "component.create", json!({"name": "Local"}))["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": local, "values": {"com.example.local": {"resistivity": 1.0e12}}}));

    // Save both packed (.sc) and text (.json) assemblies and reopen each.
    for file in ["assembly.sc", "assembly.json"] {
        let path = dir.join(file);
        run(&mut s, "file.save", json!({"path": path}));
        let mut cold = Session::default();
        run(&mut cold, "doc.open", json!({"path": path}));
        let linked = cold.doc.components.iter().find(|comp| comp.id == c).unwrap();
        assert_eq!(linked.metadata.get("com.example.test"), Some(&expected), "{file}");
        assert_eq!(cold.doc.links[&c].inherited_metadata.get("com.example.test"), Some(&expected), "{file}");
        let local_comp = cold.doc.components.iter().find(|comp| comp.id == local).unwrap();
        assert_eq!(local_comp.metadata.get("com.example.local"), Some(&json!({"resistivity": 1.0e12})), "{file}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What a PDM keeps in a design goes with it (#35307). Its key under `document.metadata` reaches
/// the component that links the design, follows the design through Update Links, and stays
/// through Save As and through Package with and without history. Its `storage@0.1` files stay with
/// the design that holds them: an assembly's own files are kept by Save As and Package with
/// history, Package without history leaves them out and says so, and a linked design's files
/// stay in that design's file rather than reaching the assembly.
#[test]
fn pdm_keys_and_plugin_files_go_with_the_design_through_insert_save_as_and_package() {
    const KEY: &str = "com.example.pdm";
    const FILE: &str = "example-pdm/item.json";
    let dir = folder("pdm-keys");
    let part_path = dir.join("part.sc");
    let mut part = numbered_part(&part_path, json!({KEY: {"item": "P-1"}}));
    part.doc_mut().plugin_data.insert(FILE.into(), br#"{"item":"P-1"}"#.as_slice().into());
    run(&mut part, "file.save", json!({}));

    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": part_path}))["component"].as_u64().unwrap();
    let key_of = |s: &Session| s.doc.components.iter().find(|comp| comp.id == c).and_then(|comp| comp.metadata.get(KEY).cloned());
    assert_eq!(key_of(&s), Some(json!({"item": "P-1"})));
    assert!(s.doc.plugin_data.is_empty(), "the part's plugin files stay in the part's file");

    run(&mut part, "document.metadata.set", json!({"values": {KEY: {"item": "P-2"}}}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(key_of(&s), Some(json!({"item": "P-2"})), "Update Links refreshes the key");

    run(&mut s, "document.metadata.set", json!({"values": {KEY: {"item": "A-1"}}}));
    s.doc_mut().plugin_data.insert(FILE.into(), br#"{"item":"A-1"}"#.as_slice().into());
    run(&mut s, "file.save", json!({"path": dir.join("assembly.sc")}));
    let check = |path: &Path, plugin_files: bool| {
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        let name = path.display();
        assert_eq!(opened.doc.metadata.get(KEY), Some(&json!({"item": "A-1"})), "{name}");
        let parts: Vec<_> = opened.doc.components.iter().filter_map(|comp| comp.metadata.get(KEY)).collect();
        assert_eq!(parts, [&json!({"item": "P-2"})], "{name}: the component keeps the part's key");
        let stored = opened.doc.plugin_data.get(FILE).map(|bytes| bytes.as_bytes().to_vec());
        assert_eq!(stored, plugin_files.then(|| br#"{"item":"A-1"}"#.to_vec()), "{name}");
    };

    let copy = dir.join("assembly copy.sc");
    run(&mut s, "file.save_as", json!({"path": copy}));
    check(&copy, true);

    let packaged = dir.join("packaged.sc");
    run(&mut s, "file.package", json!({"path": packaged}));
    check(&packaged, true);

    let flat = dir.join("flat.sc");
    let reply = run(&mut s, "file.package", json!({"path": flat, "keep_history": false}));
    let said = reply["left_out"].to_string();
    assert!(said.contains("plugin data (example-pdm)"), "{reply}");
    check(&flat, false);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_repairs_a_moved_source_for_every_instance_in_one_undo_step() {
    let dir = folder("moved");
    let old = dir.join("old.solidcraft");
    let moved = dir.join("moved.solidcraft");
    let assembly = dir.join("assembly.solidcraft");
    part(&old, 30);
    let mut s = Session::default();
    run(&mut s, "file.save", json!({"path": assembly}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": old}));
    let component = inserted["component"].as_u64().unwrap();
    let first = inserted["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [70,30,10]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [0,12,0], "capture": false}));
    let occurrences = s.doc.occurrences.clone();
    let pending = s.pending_moves.clone();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();
    std::fs::rename(&old, &moved).unwrap();
    part(&moved, 45);
    let result = run(&mut s, "component.relink", json!({"component": component, "path": moved}));
    assert_eq!(result["previous_path"], "old.solidcraft");
    assert_eq!(result["path"], "moved.solidcraft");
    assert_eq!(result["geometry_changed"], true);
    assert_eq!(result["warnings"], json!([]));
    assert_eq!(s.doc.occurrences, occurrences);
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo + 1);
    assert!((volume(&mut s) - 18000.0).abs() < 1e-5);
    let after = serde_json::to_value(&*s.doc).unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    assert_eq!(s.pending_moves, pending);
    assert!((volume(&mut s) - 12000.0).abs() < 1e-5);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), after);
    // A move not captured stops a save (#9736).
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "file.save", json!({}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": assembly}));
    assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["path"], "moved.solidcraft");
    assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["found"], true);
    assert!((volume(&mut reopened) - 18000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_rejects_bad_sources_and_targets_without_touching_the_design_or_undo() {
    let dir = folder("failures");
    let source = dir.join("source.solidcraft");
    let assembly = dir.join("assembly.solidcraft");
    let empty = dir.join("empty.solidcraft");
    let corrupt = dir.join("corrupt.solidcraft");
    part(&source, 30);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": source}))["component"].as_u64().unwrap();
    run(&mut s, "file.save", json!({"path": assembly}));
    run(&mut Session::default(), "file.save", json!({"path": empty}));
    std::fs::write(&corrupt, b"not a design").unwrap();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();
    for params in [
        json!({}),
        json!({"component": component}),
        json!({"component": false, "path": source}),
        json!({"component": 0, "path": source}),
        json!({"component": "unknown", "path": source}),
        json!({"component": component, "path": "   "}),
        json!({"component": component, "path": false}),
        json!({"component": component, "path": dir.join("missing.solidcraft")}),
        json!({"component": component, "path": dir.join("source.step")}),
        json!({"component": component, "path": empty}),
        json!({"component": component, "path": corrupt}),
        json!({"component": component, "path": assembly}),
    ] {
        assert!(s.execute("component.relink", &params).is_err(), "{params}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{params}");
        assert_eq!(s.undo.len(), undo);
        assert!((volume(&mut s) - 6000.0).abs() < 1e-5);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Relink takes any design Insert Design takes: a plain JSON design too, and back to a container.
#[test]
fn relink_takes_a_json_design_as_insert_design_does() {
    let dir = folder("json");
    let (container, plain) = (dir.join("source.sc"), dir.join("source.json"));
    part(&container, 30);
    part(&plain, 45);
    assert!(!solidcraft_io::is_design_container(&std::fs::read(&plain).unwrap()), "file.save writes a .json design as plain JSON");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": container}))["component"].as_u64().unwrap();
    let to_json = run(&mut s, "component.relink", json!({"component": component, "path": plain}));
    assert_eq!(to_json["geometry_changed"], true);
    assert!((volume(&mut s) - 9000.0).abs() < 1e-5);
    run(&mut s, "component.relink", json!({"component": component, "path": container}));
    assert!((volume(&mut s) - 6000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_keeps_joint_definitions_and_reports_solver_diagnostics() {
    let dir = folder("joints");
    let original = dir.join("original.solidcraft");
    let replacement = dir.join("replacement.solidcraft");
    part(&original, 30);
    part(&replacement, 45);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": original}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    // Explicit points can keep solving after the source changes, even if the intended
    // connection no longer exists. The source-change warning must still be present.
    run(
        &mut s,
        "joint.create",
        json!({"name": "Seat", "type": "rigid", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": occurrence, "point": [0,0,0]}}),
    );
    let joints = s.doc.assembly.joints.clone();
    let identical = dir.join("identical.solidcraft");
    std::fs::copy(&original, &identical).unwrap();
    let result = run(&mut s, "component.relink", json!({"component": component, "path": identical}));
    assert_eq!(result["geometry_changed"], false, "renaming a source is not a geometry change");
    assert_eq!(result["warnings"], json!([]));
    assert_eq!(s.doc.assembly.joints, joints);
    let result = run(&mut s, "component.relink", json!({"component": component, "path": replacement}));
    assert_eq!(s.doc.assembly.joints, joints);
    assert!(result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("check this component's joints"))));
    // A deliberately lost named face exercises the ordinary solver diagnostics, without
    // requiring relink to guess which face of a different design was intended.
    let joint = s.doc_mut().assembly.joints.first_mut().unwrap();
    joint.b.snap = solidcraft_doc::joints::Snap::FaceCenter {
        pick: cad_values::Vec3::ZERO,
        face: Some("no-such-linked-face".to_string()),
        x: None,
        mesh_centre: false,
    };
    s.refresh();
    let result = run(&mut s, "component.relink", json!({"component": component, "path": replacement}));
    assert!(result["joint_errors"].as_array().unwrap().iter().any(|e| e["name"] == "Seat"));
    assert!(result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("joint Seat:"))));
    let _ = std::fs::remove_dir_all(dir);
}

/// #21536 / #21378: relinking one placement of several to a design whose bodies cannot be
/// unambiguously matched to the copied body still names every pattern and mirror it breaks.
#[test]
fn relink_of_one_placement_names_the_patterns_and_mirrors_it_breaks() {
    let dir = folder("placement-copies");
    let (original, split) = (dir.join("original.solidcraft"), dir.join("split.solidcraft"));
    {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,0,0], "body_name": "Block"}));
        run(&mut part, "file.save", json!({"path": original}));
    }
    {
        // Two differently named bodies: `Block` has no unambiguous 1-to-1 match.
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [0,0,0], "body_name": "Left"}));
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [30,0,0], "body_name": "Right"}));
        run(&mut part, "file.save", json!({"path": split}));
    }
    // Two placements of one design; a body pattern and a mirror copy the body at the first.
    let relink = |which: usize| -> Vec<String> {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": original, "reuse": true}));
        let second = run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "matrix": [1,0,0,100, 0,1,0,0, 0,0,1,0]}));
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1,0,0], "count1": 2, "spacing1": 20}));
        run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}));
        let occurrence = [&first, &second][which]["occurrence"].clone();
        let reply = run(&mut s, "component.relink", json!({"component": first["component"], "occurrence": occurrence, "path": split}));
        reply["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| w.contains("worked before this relink"))
            .map(str::to_string)
            .collect()
    };

    // The placement nothing copies: the pattern and the mirror keep working, and no warning.
    assert_eq!(relink(1), Vec::<String>::new());
    // The placement both copy: each one that now fails is named, with its error.
    let warned = relink(0);
    assert_eq!(warned.len(), 2, "{warned:?}");
    for name in ["RectangularPattern1", "Mirror1"] {
        let w = warned.iter().find(|w| w.starts_with(&format!("`{name}`"))).unwrap_or_else(|| panic!("{name}: {warned:?}"));
        assert!(w.contains("fails now: the placement `Block` was copied from no longer shows it"), "{w}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// #21378: relinking a single placement positions the new Import feature before downstream body
/// patterns (rectangular, circular) and mirrors and retargets them to the new part's body,
/// preserving all patterned and mirrored copies with the new geometry and zero warnings.
#[test]
fn relink_of_one_placement_preserves_rectangular_circular_and_mirror_copies() {
    let dir = folder("placement-retarget-copies");
    let original = dir.join("original.solidcraft");
    let renamed = dir.join("taller.solidcraft");
    let same_name = dir.join("taller_same_name.solidcraft");
    for (path, height, name) in [(&original, 10, "Block"), (&renamed, 20, "Tall"), (&same_name, 20, "Block")] {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [0,0,0], "body_name": name}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    for (label, replacement) in [("different body name", &renamed), ("same body name", &same_name)] {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "translate": [20, 0, 0]}));
        let orig_comp = first["component"].as_u64().unwrap();
        let orig_import = s.doc.links[&orig_comp].feature;
        let first_occ = first["occurrence"].as_u64().unwrap();
        run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "translate": [120, 0, 0]}));

        let rect = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 25}));
        let circ = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Block"], "axis": "Z", "count": 3, "angle": "360 deg"}));
        let mir = run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}));
        let rect_id = rect["feature"].as_u64().unwrap();
        let circ_id = circ["feature"].as_u64().unwrap();
        let mirror_id = mir["feature"].as_u64().unwrap();

        // 2 placements + 1 rectangular copy + 2 circular copies + 1 mirror copy = 6 bodies (6,000 mm³).
        assert_eq!(s.world_state().unwrap().bodies.len(), 6, "{label}: before relink");
        assert!((volume(&mut s) - 6000.0).abs() < 1e-3, "{label}: before volume {}", volume(&mut s));
        let before_doc = serde_json::to_value(&*s.doc).unwrap();

        let reply = run(&mut s, "component.relink", json!({"component": orig_comp, "occurrence": first_occ, "path": replacement}));
        assert_eq!(reply["warnings"], json!([]), "{label}: expected zero warnings, got {reply}");
        for r in &s.model.results {
            assert!(r.error.is_none(), "{label}: `{}` failed: {:?}", r.name, r.error);
            assert!(r.warning.is_none(), "{label}: `{}` warned: {:?}", r.name, r.warning);
        }

        // The new Import feature must sit right after the original Import and before every pattern/mirror.
        let new_import = reply["feature"].as_u64().unwrap();
        let orig_idx = s.doc.feature_index(orig_import).unwrap();
        let new_idx = s.doc.feature_index(new_import).unwrap();
        assert_eq!(new_idx, orig_idx + 1, "{label}: new import should follow original import");
        for (name, id) in [("RectangularPattern1", rect_id), ("CircularPattern1", circ_id), ("Mirror1", mirror_id)] {
            let consumer_idx = s.doc.feature_index(id).unwrap();
            assert!(new_idx < consumer_idx, "{label}: new import ({new_idx}) must precede {name} ({consumer_idx})");
        }

        // Untouched placement stays 1,000 mm³; relinked placement + 4 copies each become 2,000 mm³ -> 11,000 mm³.
        assert_eq!(s.world_state().unwrap().bodies.len(), 6, "{label}: all 6 bodies preserved");
        assert!((volume(&mut s) - 11_000.0).abs() < 1e-3, "{label}: after volume {}", volume(&mut s));

        // Undo/redo round-trip restores exact pre-relink and post-relink state.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before_doc, "{label}: undo restores doc");
        assert!((volume(&mut s) - 6000.0).abs() < 1e-3, "{label}: undo volume {}", volume(&mut s));
        run(&mut s, "edit.redo", json!({}));
        assert!((volume(&mut s) - 11_000.0).abs() < 1e-3, "{label}: redo volume {}", volume(&mut s));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{label}: redo clean");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// #21378: relinking a placement to a design that is already linked later in the timeline moves
/// that reused Import earlier without renumbering existing bodies, and multi-body relinks
/// retarget matched bodies while warning about genuinely removed ones.
#[test]
fn relink_of_one_placement_reuses_later_link_and_handles_partial_multi_body_match() {
    let dir = folder("placement-reuse-and-partial");
    let original = dir.join("original.solidcraft");
    let taller = dir.join("taller.solidcraft");
    for (path, height, name) in [(&original, 10, "Block"), (&taller, 20, "Block")] {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [0,0,0], "body_name": name}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    // Part A: `taller` is already inserted AFTER the pattern and mirror; relinking `first` reuses
    // that component and moves its Import feature ahead of the pattern and mirror.
    let mut s = Session::default();
    let first = run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "translate": [20, 0, 0]}));
    let orig_comp = first["component"].as_u64().unwrap();
    let first_occ = first["occurrence"].as_u64().unwrap();
    run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "translate": [120, 0, 0]}));
    let rect = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 25}));
    let mir = run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}));
    let existing = run(&mut s, "component.insert_design", json!({"path": taller, "reuse": true, "translate": [200, 0, 0]}));
    let reused_comp = existing["component"].as_u64().unwrap();
    let reused_import = s.doc.links[&reused_comp].feature;
    assert!(s.doc.feature_index(reused_import).unwrap() > s.doc.feature_index(mir["feature"].as_u64().unwrap()).unwrap());

    let reply = run(&mut s, "component.relink", json!({"component": orig_comp, "occurrence": first_occ, "path": taller}));
    assert_eq!(reply["component"].as_u64(), Some(reused_comp), "existing link is reused: {reply}");
    assert_eq!(reply["warnings"], json!([]), "{reply}");
    assert!(s.doc.feature_index(reused_import).unwrap() < s.doc.feature_index(rect["feature"].as_u64().unwrap()).unwrap());
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
    // second(1000) + first(2000) + rect copy(2000) + mirror copy(2000) + existing(2000) = 9,000 mm³.
    assert!((volume(&mut s) - 9000.0).abs() < 1e-3, "volume {}", volume(&mut s));

    // Part B: 2-body source (`Plate`, `Bolt`) relinked to 1-body target (`Plate`, taller).
    // The pattern of `Plate` survives; the mirror of removed `Bolt` fails and warns.
    let v1 = dir.join("multi_v1.solidcraft");
    let v2 = dir.join("multi_v2.solidcraft");
    {
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,0,0], "body_name": "Plate"}));
        run(&mut p, "solid.box", json!({"length": 5, "width": 5, "height": 10, "corner": [20,0,0], "body_name": "Bolt"}));
        run(&mut p, "file.save", json!({"path": v1}));
    }
    {
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [0,0,0], "body_name": "Plate"}));
        run(&mut p, "file.save", json!({"path": v2}));
    }
    let mut m = Session::default();
    let p_first = run(&mut m, "component.insert_design", json!({"path": v1, "reuse": true, "translate": [20, 0, 0]}));
    let p_comp = p_first["component"].as_u64().unwrap();
    let p_occ = p_first["occurrence"].as_u64().unwrap();
    run(&mut m, "component.insert_design", json!({"path": v1, "reuse": true, "translate": [120, 0, 0]}));
    let plate_pat = run(&mut m, "solid.pattern.rectangular", json!({"bodies": ["Plate"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 25}));
    let bolt_mir = run(&mut m, "solid.mirror", json!({"bodies": ["Bolt"], "plane": "YZ"}));
    let reply = run(&mut m, "component.relink", json!({"component": p_comp, "occurrence": p_occ, "path": v2}));
    assert!(m.model.result(plate_pat["feature"].as_u64().unwrap()).unwrap().error.is_none(), "Plate pattern must survive");
    assert!(m.model.result(bolt_mir["feature"].as_u64().unwrap()).unwrap().error.is_some(), "Bolt mirror must fail");
    let warned: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].starts_with("`Mirror1`") && warned[0].contains("fails now: the placement `Bolt` was copied from no longer shows it"),
        "{warned:?}"
    );
    // Surviving volume: untouched v1 (1000 + 250) + relinked v2 Plate (2000) + Plate pattern copy (2000) = 5,250 mm³.
    assert!((volume(&mut m) - 5250.0).abs() < 1e-3, "volume {}", volume(&mut m));
    let _ = std::fs::remove_dir_all(dir);
}

/// #21378: inserting the replacement Import feature before a pattern inside a timeline folder
/// keeps every timeline folder contiguous.
#[test]
fn relink_of_one_placement_keeps_timeline_groups_contiguous_and_patterns_intact() {
    let dir = folder("placement-timeline-group");
    let (original, taller) = (dir.join("original.solidcraft"), dir.join("taller.solidcraft"));
    for (path, height, name) in [(&original, 10, "Block"), (&taller, 20, "Tall")] {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [0,0,0], "body_name": name}));
        run(&mut part, "file.save", json!({"path": path}));
    }
    let mut s = Session::default();
    let first = run(&mut s, "component.insert_design", json!({"path": original, "reuse": true}));
    let orig_comp = first["component"].as_u64().unwrap();
    let orig_import = s.doc.links[&orig_comp].feature;
    let first_occ = first["occurrence"].as_u64().unwrap();
    run(&mut s, "component.insert_design", json!({"path": original, "reuse": true, "translate": [100, 0, 0]}));
    let rect = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 25}));
    let rect_id = rect["feature"].as_u64().unwrap();
    run(&mut s, "timeline.group", json!({"name": "Parts", "features": [orig_import, rect_id]}));

    let reply = run(&mut s, "component.relink", json!({"component": orig_comp, "occurrence": first_occ, "path": taller}));
    assert_eq!(reply["warnings"], json!([]), "{reply}");
    assert_eq!(solidcraft_doc::non_contiguous_timeline_group(&s.doc.features, &s.doc.timeline_groups), None);
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
    // untouched(1000) + relinked(2000) + pattern copy(2000) = 5,000 mm³.
    assert!((volume(&mut s) - 5000.0).abs() < 1e-3, "volume {}", volume(&mut s));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_of_one_placement_leaves_the_others_on_the_old_source() {
    let dir = folder("placement");
    let original = dir.join("original.solidcraft");
    let taller = dir.join("taller.solidcraft");
    part(&original, 30);
    part(&taller, 45);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": original}));
    let component = inserted["component"].as_u64().unwrap();
    let first = inserted["occurrence"].as_u64().unwrap();
    let mut copy = |x: i32| run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [x, 0, 0]}))["occurrence"].as_u64().unwrap();
    let (second, third) = (copy(50), copy(100));
    let placed = |s: &Session, o: u64| s.doc.occurrences.iter().find(|x| x.id == o).cloned().unwrap();
    let was = placed(&s, second);
    let link = s.doc.links[&component].clone();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();

    let result = run(&mut s, "component.relink", json!({"component": component, "occurrence": second, "path": taller}));
    let linked = result["component"].as_u64().unwrap();
    assert_ne!(linked, component);
    assert_eq!(result["previous_component"], component);
    assert_eq!(result["geometry_changed"], true);
    let now = placed(&s, second);
    assert_eq!((now.component, now.parent, now.transform, now.grounded), (linked, was.parent, was.transform, was.grounded));
    assert_eq!([first, third].map(|o| placed(&s, o).component), [component; 2]);
    assert_eq!(s.doc.links[&component], link);
    assert_eq!(s.doc.occurrences.len(), 3);
    assert_eq!(s.undo.len(), undo + 1);
    assert!((volume(&mut s) - (2.0 * 6000.0 + 9000.0)).abs() < 1e-5);
    let components = s.doc.components.len();

    let again = run(&mut s, "component.relink", json!({"component": component, "occurrence": third, "path": taller}));
    assert_eq!(again["component"], linked);
    assert_eq!(s.doc.components.len(), components);
    assert_ne!(placed(&s, second).name, placed(&s, third).name);
    assert!((volume(&mut s) - (6000.0 + 2.0 * 9000.0)).abs() < 1e-5);

    for (params, refusal) in [
        (json!({"component": linked, "occurrence": second, "path": taller}), "already shows this design"),
        (json!({"component": component, "occurrence": second, "path": original}), "doesn't show that component"),
        (json!({"component": component, "occurrence": "first", "path": taller}), "must be a placement id"),
    ] {
        let err = s.execute("component.relink", &params).unwrap_err().to_string();
        assert!(err.contains(refusal), "{params}: {err}");
    }
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    let _ = std::fs::remove_dir_all(dir);
}

/// A joint on the relinked placement names a face of the bodies it showed: it is moved to the
/// same face of the bodies it shows now.
#[test]
fn relink_of_one_placement_moves_its_joints_to_the_same_faces() {
    let dir = folder("placement-joints");
    let original = dir.join("original.solidcraft");
    let copy = dir.join("copy.solidcraft");
    part(&original, 30);
    std::fs::copy(&original, &copy).unwrap();
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": original}));
    let component = inserted["component"].as_u64().unwrap();
    let first = inserted["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    // Not the first face, so a mapping that always answers the first face fails.
    let (index, face) = {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == component).unwrap();
        let names = solidcraft_doc::naming::face_names(body);
        (names.len() - 1, names[names.len() - 1].clone())
    };
    run(
        &mut s,
        "joint.create",
        json!({"name": "Seat", "type": "rigid", "a": {"occurrence": first, "point": [0,0,0]}, "b": {"occurrence": second, "face": face}}),
    );

    let result = run(&mut s, "component.relink", json!({"component": component, "occurrence": second, "path": copy}));
    assert_eq!(result["geometry_changed"], false);
    assert_eq!(result["joint_errors"], json!([]), "{result}");
    let linked = result["component"].as_u64().unwrap();
    let names = {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == linked).unwrap();
        solidcraft_doc::naming::face_names(body).to_vec()
    };
    let moved = s.doc.assembly.joints[0].b.snap.face_names().into_iter().next().cloned().unwrap();
    assert_ne!(moved, face);
    // The copy is the same design, so the same face comes at the same place in the new body.
    assert_eq!(moved, names[index], "{moved} is not the face that was {face}: {names:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A saved 40 x 40 x 10 plate with the holes `holes` (`solid.hole` parameters) in its top.
fn drilled_plate(path: &Path, holes: &[Value]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    for hole in holes {
        run(&mut s, "solid.hole", hole.clone());
    }
    run(&mut s, "file.save", json!({"path": path}));
}

/// A rigid joint on the circle centred at `centre` (plate coordinates) of the second placement of
/// `from`, then only that placement relinked to `to`: the joint's side on it before and after, the
/// session, and the relink's reply.
fn relink_under_a_circle_joint(from: &Path, to: &Path, centre: [f64; 3]) -> (solidcraft_doc::joints::JointOrigin, Session, Value) {
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": from}));
    let first = inserted["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [60, 0, 0]}))["occurrence"].as_u64().unwrap();
    let circle = [centre[0] + 60.0, centre[1], centre[2]];
    run(
        &mut s,
        "joint.create",
        json!({"name": "Seat", "type": "rigid", "a": {"point": [0, 0, 0], "occurrence": first}, "b": {"circle": circle, "occurrence": second}}),
    );
    let was = s.doc.assembly.joints[0].b.clone();
    let result = run(&mut s, "component.relink", json!({"component": inserted["component"], "occurrence": second, "path": to}));
    (was, s, result)
}

/// The names of the round face a circle joint is on and of the face across its rim, each as its
/// place among the faces of the body that has it (`None`: no face has the name).
fn circle_faces(s: &Session, o: &solidcraft_doc::joints::JointOrigin) -> Vec<Option<usize>> {
    let component = s.doc.occurrences.iter().find(|x| x.id == o.occurrence).unwrap().component;
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.component == component).unwrap();
    let names = solidcraft_doc::naming::face_names(body);
    o.snap.face_names().iter().map(|n| names.iter().position(|own| own == *n)).collect()
}

/// #39269: a joint on the edge of a hole stays on that hole when only its placement is relinked
/// to a copy of the file: at each rim of a plain and of a countersunk hole, and at each of two
/// equal holes.
#[test]
fn relink_of_one_placement_keeps_a_joint_on_the_edge_of_its_hole() {
    let dir = folder("placement-hole-edge");
    let plain = |x: f64| json!({"position": [x, 20, 10], "diameter": 8});
    // The 90 degree cone from 14 mm to the 8 mm bore is 3 mm deep: the inner rim is at z = 7.
    let sunk = |x: f64| json!({"position": [x, 20, 10], "diameter": 8, "type": "countersink", "cs_diameter": 14, "cs_angle": 90});
    let cases: [(&str, Vec<Value>, Vec<[f64; 3]>); 4] = [
        ("plain", vec![plain(20.0)], vec![[20.0, 20.0, 10.0], [20.0, 20.0, 0.0]]),
        ("sunk", vec![sunk(20.0)], vec![[20.0, 20.0, 10.0], [20.0, 20.0, 7.0], [20.0, 20.0, 0.0]]),
        ("two-plain", vec![plain(12.0), plain(28.0)], vec![[12.0, 20.0, 10.0], [28.0, 20.0, 10.0]]),
        ("two-sunk", vec![sunk(12.0), sunk(28.0)], vec![[12.0, 20.0, 10.0], [28.0, 20.0, 10.0], [12.0, 20.0, 7.0], [28.0, 20.0, 7.0]]),
    ];
    let mut wrong = Vec::new();
    for (case, holes, centres) in cases {
        let (from, to) = (dir.join(format!("{case}-1.sc")), dir.join(format!("{case}-2.sc")));
        drilled_plate(&from, &holes);
        std::fs::copy(&from, &to).unwrap();
        for centre in centres {
            let (was, s, result) = relink_under_a_circle_joint(&from, &to, centre);
            assert_eq!(result["geometry_changed"], false, "{case} {centre:?}");
            let now = &s.doc.assembly.joints[0].b;
            if result["joint_errors"] != json!([]) {
                wrong.push(format!("{case} {centre:?}: {}", result["joint_errors"]));
                continue;
            }
            assert_eq!(result["moved_occurrences"], json!([]), "{case} {centre:?}");
            // The first placement still shows the old file's bodies, under the old names.
            let old_side = solidcraft_doc::joints::JointOrigin { occurrence: s.doc.assembly.joints[0].a.occurrence, ..was };
            let (a, b) = (circle_faces(&s, &old_side), circle_faces(&s, now));
            if a != b || b.contains(&None) {
                wrong.push(format!("{case} {centre:?}: on faces {b:?}, was on {a:?}"));
            }
            let place = |o: &solidcraft_doc::joints::JointOrigin| {
                format!("{:?}", solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), o).unwrap())
            };
            if place(&old_side) != place(now) {
                wrong.push(format!("{case} {centre:?}: at {}, was at {}", place(now), place(&old_side)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(dir);
}

/// #39269: a joint on a hole the new file does not have is reported as lost, and is not moved to
/// another hole, however near: at the top, and at a rim inside the plate, where the wall of the
/// next hole can be the nearest face.
#[test]
fn relink_of_one_placement_loses_a_joint_whose_hole_is_gone() {
    let dir = folder("placement-hole-gone");
    let sunk = |x: f64| json!({"position": [x, 20, 10], "diameter": 3, "type": "countersink", "cs_diameter": 4, "cs_angle": 90});
    let blind = |x: f64| json!({"position": [x, 20, 10], "diameter": 3, "depth": 5});
    let from = dir.join("from.sc");
    drilled_plate(&from, &[sunk(20.0)]);
    let from_blind = dir.join("from-blind.sc");
    drilled_plate(&from_blind, &[blind(20.0)]);
    let cases: [(&str, Vec<Value>); 4] =
        [("none", vec![]), ("far", vec![sunk(32.0)]), ("near", vec![sunk(24.5)]), ("near-other-side", vec![sunk(15.5)])];
    let mut wrong = Vec::new();
    for (case, holes) in cases {
        let to = dir.join(format!("{case}.sc"));
        drilled_plate(&to, &holes);
        for (from, z) in [(&from, 10.0), (&from, 9.5), (&from, 0.0), (&from_blind, 10.0), (&from_blind, 5.0)] {
            let (_, s, result) = relink_under_a_circle_joint(from, &to, [20.0, 20.0, z]);
            let lost = result["joint_errors"].as_array().unwrap().iter().any(|e| e["name"] == "Seat");
            if !lost {
                wrong.push(format!("{case} z={z}: {:?}", s.doc.assembly.joints[0].b.snap));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A saved design of boxes, one per name, side by side.
fn named_parts(path: &Path, names: &[&str]) {
    let mut s = Session::default();
    for (i, name) in names.iter().enumerate() {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name, "corner": [i as f64 * 30.0, 0, 0]}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

fn linked_names(s: &Session, component: u64) -> Vec<String> {
    s.model.state().bodies.iter().filter(|b| b.component == component).map(|b| b.name.clone()).collect()
}

/// #16711: a relink to a source that names its body differently keeps the names by default,
/// and takes the new source's with `names: "sync"`, with what other features and the design keep
/// under the old name.
#[test]
fn relink_keeps_body_names_by_default_and_syncs_them_on_request() {
    let dir = folder("names");
    let (a, b) = (dir.join("a.solidcraft"), dir.join("b.solidcraft"));
    named_parts(&a, &["Body_A"]);
    named_parts(&b, &["Body_B"]);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": a}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Body_A"], "material": "Steel"}));
    run(&mut s, "component.relink", json!({"component": component, "path": b}));
    assert_eq!(linked_names(&s, component), ["Body_A"], "the default keeps the names");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "component.relink", json!({"component": component, "path": b, "names": "keep"}));
    assert_eq!(linked_names(&s, component), ["Body_A"]);
    run(&mut s, "edit.undo", json!({}));
    let undo = s.undo.len();
    run(&mut s, "component.relink", json!({"component": component, "path": b, "names": "sync"}));
    assert_eq!(linked_names(&s, component), ["Body_B"]);
    assert_eq!(s.doc.body_material("Body_B"), "Steel", "what was kept under the old name follows the body");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert!(s.execute("component.relink", &json!({"component": component, "path": a, "names": "both"})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(linked_names(&s, component), ["Body_A"]);
    let _ = std::fs::remove_dir_all(dir);
}

/// #42592: a body that a Combine used up keeps its name as long as the design keeps settings for it,
/// as one a Remove took does: a sync gives the linked body a number and says why, and the body that
/// is gone comes back with its material. With nothing kept for it, its name is free.
#[test]
fn relink_sync_passes_over_the_name_of_a_body_a_combine_used_up() {
    let dir = folder("names-used-up");
    let (one, two) = (dir.join("one.solidcraft"), dir.join("two.solidcraft"));
    named_parts(&one, &["Pin"]);
    named_parts(&two, &["Lug"]);
    for settings in [true, false] {
        let mut s = Session::default();
        for (name, x) in [("Base", 300), ("Lug", 305)] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
        }
        if settings {
            run(&mut s, "material.assign", json!({"bodies": ["Lug"], "material": "Steel"}));
            run(&mut s, "body.mass", json!({"body": "Lug", "include": false}));
        }
        let join = run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Lug"], "operation": "join"}))["feature"].clone();
        let weighed = |s: &mut Session, name: &str| {
            let r = run(s, "inspect.measure", json!({}));
            let body = r["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name}: {r}"));
            (body["material"].as_str().unwrap().to_string(), body["mass_g"].as_f64().unwrap())
        };
        let component = run(&mut s, "component.insert_design", json!({"path": one}))["component"].as_u64().unwrap();
        let linked = weighed(&mut s, "Pin");
        assert!(linked.0 == "Default" && linked.1 > 0.0, "{linked:?}");
        let name = if settings { "Lug (2)" } else { "Lug" };
        // To the other design and back: the same name again.
        for path in [&two, &one, &two] {
            let out = run(&mut s, "component.relink", json!({"component": component, "path": path, "names": "sync"}));
            if path == &one {
                continue;
            }
            assert_eq!(linked_names(&s, component), [name], "{out}");
            assert_eq!(weighed(&mut s, name), linked);
            let told = out["warnings"].to_string();
            assert_eq!(told.contains("`Lug` still keeps the material or other settings of a body that is gone"), settings, "{told}");
        }
        if settings {
            run(&mut s, "timeline.delete", json!({"feature": join}));
            assert_eq!(weighed(&mut s, "Lug"), ("Steel".to_string(), 0.0));
            assert_eq!(weighed(&mut s, "Lug (2)"), linked);
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// `keep` is what relinking always did: the names are replaced when the body count changes.
/// `sync` takes the new source's names whatever the count.
#[test]
fn relink_names_when_the_body_count_changes() {
    let dir = folder("names-count");
    let (one, two) = (dir.join("one.solidcraft"), dir.join("two.solidcraft"));
    named_parts(&one, &["Body_A"]);
    named_parts(&two, &["Body_B", "Extra"]);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": one}))["component"].as_u64().unwrap();
    run(&mut s, "component.relink", json!({"component": component, "path": two}));
    assert_eq!(linked_names(&s, component), ["Body_B", "Extra"]);
    run(&mut s, "component.relink", json!({"component": component, "path": one, "names": "keep"}));
    assert_eq!(linked_names(&s, component), ["Body_A"]);
    run(&mut s, "component.relink", json!({"component": component, "path": two, "names": "sync"}));
    assert_eq!(linked_names(&s, component), ["Body_B", "Extra"]);
}

/// A session on `source`'s design with its id counter set back to `next`, as in a file another
/// program wrote. SolidCraft itself never gives an id twice (#28014), not even after an undo, so
/// this is how a test makes a row id that names another row.
fn with_counter_at(source: &Session, next: u64) -> Session {
    let mut design = (*source.doc).clone();
    design.next_id = next;
    Session::new(design)
}

fn configured_part(path: &Path) -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "25 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 10, "height": 10, "corner": [0,0,0], "body_name": "Bolt"}));
    run(&mut s, "config.configure", json!({"params": ["L"]}));
    run(&mut s, "config.row", json!({"name": "Default", "rename": "Short"}));
    run(&mut s, "config.row", json!({"name": "Long", "values": {"L": "30 mm"}}));
    let id = |name: &str| s.doc.configs.rows.iter().find(|r| r.name == name).unwrap().id;
    let (short, long) = (id("Short"), id("Long"));
    run(&mut s, "config.activate", json!({"row": short}));
    run(&mut s, "file.save", json!({"path": path}));
    (s, short, long)
}

fn assert_variant_length(s: &mut Session, occurrence: u64, length: f64) {
    let p = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
    assert_eq!(p["body_count"], 1, "{p}");
    assert!((p["total"]["volume_mm3"].as_f64().unwrap() - length * 100.0).abs() < 1e-5, "{p}");
    let bbox = &p["total"]["bbox"];
    assert!((bbox["max"][0].as_f64().unwrap() - bbox["min"][0].as_f64().unwrap() - length).abs() < 1e-6, "{p}");
}

#[test]
fn linked_configurations_keep_distinct_sizes_through_reuse_updates_and_offline_reopen() {
    let dir = folder("configuration-lifecycle");
    let file = dir.join("family.sc");
    let assembly = dir.join("assembly.sc");
    let (mut source, short, long) = configured_part(&file);
    let bytes = std::fs::read(&file).unwrap();
    let mut s = Session::default();
    let small = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Short", "reuse": true}));
    let large = run(&mut s, "component.insert_design", json!({"path": file, "configuration": long, "reuse": true, "translate": [50,0,0]}));
    let saved = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "translate": [100,0,0]}));
    let small_id = small["component"].as_u64().unwrap();
    let large_id = large["component"].as_u64().unwrap();
    let saved_id = saved["component"].as_u64().unwrap();
    assert_ne!(small_id, large_id);
    assert_ne!(small_id, saved_id, "an explicit row differs from following the saved state");
    assert_eq!(s.doc.links[&small_id].configuration, Some(short));
    assert_eq!(s.doc.links[&large_id].configuration, Some(long));
    assert_eq!(s.doc.links[&saved_id].configuration, None);
    let reused = run(&mut s, "component.insert_design", json!({"path": file, "configuration": short, "reuse": true}));
    assert_eq!(reused["component"], small_id, "name and fixed id identify the same row");
    let reused_saved = run(&mut s, "component.insert_design", json!({"path": file, "configuration": null, "reuse": true}));
    assert_eq!(reused_saved["component"], saved_id);
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "selecting a row never saves the source");
    let occurrences = [small["occurrence"].as_u64().unwrap(), large["occurrence"].as_u64().unwrap(), saved["occurrence"].as_u64().unwrap()];
    for (occurrence, length) in occurrences.into_iter().zip([25.0, 30.0, 25.0]) {
        assert_variant_length(&mut s, occurrence, length);
    }
    run(&mut source, "config.row", json!({"name": short, "rename": "Short renamed", "values": {"L": "27 mm"}}));
    run(&mut source, "config.activate", json!({"row": long}));
    run(&mut source, "file.save", json!({"path": file}));
    for _ in 0..2 {
        run(&mut s, "component.update_links", json!({}));
        for (occurrence, length) in occurrences.into_iter().zip([27.0, 30.0, 30.0]) {
            assert_variant_length(&mut s, occurrence, length);
        }
    }
    let links = run(&mut s, "component.links", json!({}));
    assert_eq!(links["links"].as_array().unwrap().iter().find(|l| l["component"] == small_id).unwrap()["configuration"], short);
    run(&mut s, "file.save", json!({"path": assembly}));
    std::fs::remove_file(&file).unwrap();
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": assembly}));
    assert_eq!(reopened.doc.links[&small_id].configuration, Some(short));
    for (occurrence, length) in occurrences.into_iter().zip([27.0, 30.0, 30.0]) {
        assert_variant_length(&mut reopened, occurrence, length);
    }
    let mut uncached = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (occurrence, length) in occurrences.into_iter().zip([27.0, 30.0, 30.0]) {
        assert_variant_length(&mut uncached, occurrence, length);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_configurations_reject_invalid_or_deleted_rows_without_retargeting() {
    let dir = folder("configuration-errors");
    let file = dir.join("family.sc");
    let (mut source, short, long) = configured_part(&file);
    run(&mut source, "config.row", json!({"name": "Degenerate", "values": {"L": "0 mm"}}));
    run(&mut source, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": short}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    let valid = run(&mut s, "component.insert_design", json!({"path": file, "configuration": long}));
    let valid_component = valid["component"].as_u64().unwrap();
    let valid_occurrence = valid["occurrence"].as_u64().unwrap();
    let before = s.doc.clone();
    let undo = s.undo.len();
    for configuration in [json!("Missing"), json!(u64::MAX), json!(true), json!({}), json!("Degenerate")] {
        for command in ["component.insert_design", "component.relink"] {
            let mut params = json!({"path": file, "configuration": configuration});
            if command == "component.relink" {
                params["component"] = json!(component);
            }
            assert!(s.execute(command, &params).is_err(), "{command}: {params}");
            assert_eq!(s.doc, before);
            assert_eq!(s.undo.len(), undo);
            assert_variant_length(&mut s, occurrence, 25.0);
        }
    }
    run(&mut source, "config.row", json!({"name": long, "values": {"L": "32 mm"}}));
    run(&mut source, "config.activate", json!({"row": long}));
    run(&mut source, "config.row", json!({"name": short, "delete": true}));
    run(&mut source, "config.row", json!({"name": "Short", "values": {"L": "40 mm"}}));
    run(&mut source, "file.save", json!({"path": file}));
    assert!(s.execute("component.update_links", &json!({"component": component})).is_err());
    assert_eq!(s.doc, before, "a new row with the old name must not take the deleted row's link");
    assert_eq!(s.undo.len(), undo);
    assert!(s.execute("component.update_links", &json!({"components": [component]})).is_err());
    assert_eq!(s.doc, before, "a list in which every link fails also rolls back");
    let result = run(&mut s, "component.update_links", json!({"components": [component, valid_component]}));
    assert_eq!(result["failed"].as_array().unwrap().len(), 1);
    assert_eq!(result["updated"].as_array().unwrap().len(), 1);
    assert_eq!(s.doc.links[&component], before.links[&component], "failed list updates retain the old digest and row");
    assert_variant_length(&mut s, occurrence, 25.0);
    assert_variant_length(&mut s, valid_occurrence, 32.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A configured part written again by the same steps keeps its links (#24267): the rows get the
/// identities they had, so Update Links follows the rebuilt file and its changed values.
#[test]
fn linked_configurations_follow_a_source_rebuilt_by_the_same_steps() {
    let dir = folder("configuration-rebuilt");
    let file = dir.join("family.sc");
    let (source, _, long) = configured_part(&file);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Long"}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    let identity = s.doc.links[&component].configuration_identity;
    assert_eq!(identity, source.doc.configs.row_identity(long));
    assert!(identity.is_some());
    assert_variant_length(&mut s, occurrence, 30.0);

    // The same steps again, in a new session, over the same file.
    let (mut rebuilt, _, long_again) = configured_part(&file);
    assert_eq!(long_again, long);
    assert_eq!(rebuilt.doc.configs.row_identity(long), identity);
    run(&mut s, "component.update_links", json!({"component": component}));
    assert_variant_length(&mut s, occurrence, 30.0);

    // And the link follows a value the rebuilt design changes afterwards.
    run(&mut rebuilt, "config.row", json!({"name": "Long", "values": {"L": "42 mm"}}));
    run(&mut rebuilt, "file.save", json!({"path": file}));
    run(&mut s, "component.update_links", json!({"component": component}));
    assert_variant_length(&mut s, occurrence, 42.0);
    assert_eq!(s.doc.links[&component].configuration_identity, identity);
    let _ = std::fs::remove_dir_all(dir);
}

/// A design never gives an id twice (#28014): a row undone and made again under the same name
/// takes a new id. Update Links treats the undone row as deleted: it refuses the update, and the
/// link keeps its row and values. (A design built again by the same steps in a new session still
/// gives its rows the same ids and identities, #24267.)
#[test]
fn linked_configurations_do_not_follow_a_row_made_again_after_undo() {
    let dir = folder("configuration-undo-same-name");
    let file = dir.join("family.sc");
    let (mut source, _, _) = configured_part(&file);
    run(&mut source, "config.row", json!({"name": "Extra", "values": {"L": "35 mm"}}));
    let row = source.doc.configs.rows.iter().find(|r| r.name == "Extra").unwrap().id;
    run(&mut source, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": row}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    let identity = s.doc.links[&component].configuration_identity;
    assert!(identity.is_some());
    assert_variant_length(&mut s, occurrence, 35.0);

    run(&mut source, "edit.undo", json!({}));
    assert!(source.doc.configs.rows.iter().all(|r| r.name != "Extra"));
    run(&mut source, "config.row", json!({"name": "Extra", "values": {"L": "40 mm"}}));
    let again = source.doc.configs.rows.iter().find(|r| r.name == "Extra").unwrap().id;
    assert_ne!(again, row, "a row made again after an undo takes a new id");
    assert_eq!(source.doc.configs.row_identity(row), None);
    run(&mut source, "file.save", json!({"path": file}));
    let before = s.doc.clone();
    assert!(s.execute("component.update_links", &json!({"component": component})).is_err());
    assert_eq!(s.doc, before, "the link keeps its row and values");
    assert_variant_length(&mut s, occurrence, 35.0);
    assert_eq!(s.doc.links[&component].configuration_identity, identity);
    let _ = std::fs::remove_dir_all(dir);
}

/// A source that deletes the row a link selected is told apart from one that made the row again
/// (a recycled id): Update Links used to call both "replaced". The link keeps its row and values.
#[test]
fn update_links_says_a_row_the_source_deleted_was_deleted() {
    let dir = folder("configuration-deleted");
    let file = dir.join("family.sc");
    let (mut source, _, long) = configured_part(&file);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": long}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    assert_variant_length(&mut s, occurrence, 30.0);
    run(&mut source, "config.row", json!({"name": "Long", "delete": true}));
    run(&mut source, "file.save", json!({"path": file}));
    let before = s.doc.clone();
    let error = s.execute("component.update_links", &json!({"component": component})).unwrap_err().to_string();
    assert!(error.contains("was deleted from the source design"), "{error}");
    assert!(!error.contains("replaced"), "{error}");
    assert_eq!(s.doc, before, "the link keeps its row and values");
    assert_variant_length(&mut s, occurrence, 30.0);
    // Break Link keeps the bodies and says the same in its warning about the history.
    let broken = run(&mut s, "component.break_link", json!({"component": component}));
    let warnings = broken["warnings"].to_string();
    assert!(warnings.contains("was deleted from the source design") && !warnings.contains("replaced"), "{warnings}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_configurations_reject_row_ids_recycled_after_source_undo() {
    for legacy in [false, true] {
        let dir = folder(if legacy { "configuration-undo-legacy" } else { "configuration-undo" });
        let file = dir.join("family.sc");
        let assembly = dir.join("assembly.sc");
        let (mut source, _, _) = configured_part(&file);
        run(&mut source, "config.row", json!({"name": "Victim", "values": {"L": "35 mm"}}));
        let row = source.doc.configs.rows.iter().find(|r| r.name == "Victim").unwrap().id;
        if legacy {
            std::sync::Arc::make_mut(&mut source.doc_mut().configs.row_identities).remove(&row);
        }
        run(&mut source, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "reuse": true}));
        let component = inserted["component"].as_u64().unwrap();
        let occurrence = inserted["occurrence"].as_u64().unwrap();
        let identity = s.doc.links[&component].configuration_identity;
        assert_eq!(identity.is_none(), legacy);
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": assembly}));
        assert_eq!(reopened.doc.links[&component].configuration_identity, identity);
        s = reopened;

        run(&mut source, "edit.undo", json!({}));
        source = with_counter_at(&source, row);
        // The replacement deliberately has identical geometry: another link can warm the
        // shared read cache, but neither that cache nor reuse may bypass the identity check.
        run(&mut source, "config.row", json!({"name": "Replacement", "values": {"L": "35 mm"}}));
        let replacement = source.doc.configs.rows.iter().find(|r| r.name == "Replacement").unwrap().id;
        assert_eq!(replacement, row, "the counter set back gives the row id again");
        assert_ne!(source.doc.configs.row_identity(row), identity);
        run(&mut source, "file.save", json!({"path": file}));
        let fresh = run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "reuse": true}));
        let fresh_component = fresh["component"].as_u64().unwrap();
        assert_ne!(fresh_component, component, "a replacement row must not reuse the stale definition");
        let before = s.doc.clone();
        let undo = s.undo.len();
        for (command, params) in [
            ("component.update_links", json!({"component": component})),
            ("component.relink", json!({"component": component, "path": file})),
            ("component.relink", json!({"component": component, "path": file, "parameters": {"L": "35 mm"}})),
        ] {
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains("replaced"), "{error}");
            assert_eq!(s.doc, before);
            assert_eq!(s.undo.len(), undo);
            assert_variant_length(&mut s, occurrence, 35.0);
        }
        let result = run(&mut s, "component.update_links", json!({"components": [component, fresh_component]}));
        assert_eq!(result["failed"][0]["component"], component);
        assert_eq!(s.doc.links[&component], before.links[&component]);
        // An explicit selection intentionally accepts the replacement and records its identity.
        run(&mut s, "component.relink", json!({"component": component, "path": file, "configuration": row}));
        assert_eq!(s.doc.links[&component].configuration_identity, source.doc.configs.row_identity(row));
        run(&mut source, "config.row", json!({"name": row, "rename": "Renamed", "values": {"L": "80 mm"}}));
        run(&mut source, "file.save", json!({"path": file}));
        run(&mut s, "component.update_links", json!({"component": component}));
        assert_variant_length(&mut s, occurrence, 80.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn insert_configuration_identity_accepts_the_same_row_after_a_rename() {
    for legacy in [false, true] {
        let dir = folder(if legacy { "insert-identity-rename-legacy" } else { "insert-identity-rename" });
        let file = dir.join("family.sc");
        let (mut source, _, row) = configured_part(&file);
        if legacy {
            std::sync::Arc::make_mut(&mut source.doc_mut().configs.row_identities).remove(&row);
            run(&mut source, "file.save", json!({"path": file}));
        }
        let identity = source.doc.configs.row_identity(row);
        assert_eq!(identity.is_none(), legacy);
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "configuration_identity": identity}));
        let component = first["component"].as_u64().unwrap();
        assert_eq!(s.doc.links[&component].configuration_identity, identity);
        assert_variant_length(&mut s, first["occurrence"].as_u64().unwrap(), 30.0);

        run(&mut source, "config.row", json!({"name": row, "rename": "Renamed", "values": {"L": "32 mm"}}));
        assert_eq!(source.doc.configs.row_identity(row), identity);
        run(&mut source, "file.save", json!({"path": file}));
        let renamed = run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "configuration_identity": identity}));
        assert_variant_length(&mut s, renamed["occurrence"].as_u64().unwrap(), 32.0);
        assert_eq!(s.doc.links[&renamed["component"].as_u64().unwrap()].configuration_identity, identity);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn insert_configuration_identity_refuses_a_recycled_row_before_new_or_reused_insert() {
    for legacy in [false, true] {
        let dir = folder(if legacy { "insert-identity-recycled-legacy" } else { "insert-identity-recycled" });
        let file = dir.join("family.sc");
        let (mut source, _, _) = configured_part(&file);
        run(&mut source, "config.row", json!({"name": "Victim", "values": {"L": "35 mm"}}));
        let row = source.doc.configs.rows.iter().find(|r| r.name == "Victim").unwrap().id;
        if legacy {
            std::sync::Arc::make_mut(&mut source.doc_mut().configs.row_identities).remove(&row);
        }
        let identity = source.doc.configs.row_identity(row);
        run(&mut source, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let original =
            run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "configuration_identity": identity, "reuse": true}));

        run(&mut source, "edit.undo", json!({}));
        source = with_counter_at(&source, row);
        run(&mut source, "config.row", json!({"name": "Replacement", "values": {"L": "35 mm"}}));
        assert_eq!(source.doc.configs.rows.iter().find(|r| r.name == "Replacement").unwrap().id, row);
        assert_ne!(source.doc.configs.row_identity(row), identity);
        run(&mut source, "file.save", json!({"path": file}));
        // An unchecked caller may intentionally select the replacement and warm both the
        // source read cache and the reusable definition. Neither bypasses the next check.
        run(&mut s, "component.insert_design", json!({"path": file, "configuration": row, "reuse": true}));
        let before = s.doc.clone();
        let undo = s.undo.len();
        for reuse in [false, true] {
            for from_memory in [false, true] {
                let mut params = json!({"configuration": row, "configuration_identity": identity, "reuse": reuse});
                if from_memory {
                    params["document"] = json!(source.doc.to_json());
                } else {
                    params["path"] = json!(file);
                }
                let error = s.execute("component.insert_design", &params).unwrap_err();
                assert!(matches!(&error, crate::EngineError::BadParams { .. }), "{error}");
                assert!(error.to_string().contains("was replaced"), "{error}");
                assert_eq!(s.doc, before);
                assert_eq!(s.undo.len(), undo);
                assert_variant_length(&mut s, original["occurrence"].as_u64().unwrap(), 35.0);
            }
        }
        let error = s
            .execute(
                "component.relink",
                &json!({
                    "component": original["component"],
                    "occurrence": original["occurrence"],
                    "path": file,
                    "configuration": row,
                    "configuration_identity": identity
                }),
            )
            .unwrap_err();
        assert!(error.to_string().contains("was replaced"), "{error}");
        assert_eq!(s.doc, before);
        assert_eq!(s.undo.len(), undo);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn relinking_one_occurrence_selects_a_configuration_and_keeps_other_placements() {
    let dir = folder("configuration-placement");
    let file = dir.join("family.sc");
    let (_, short, long) = configured_part(&file);
    let mut s = Session::default();
    let small = run(&mut s, "component.insert_design", json!({"path": file, "configuration": short, "reuse": true}));
    let component = small["component"].as_u64().unwrap();
    let first = small["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [50,0,0]}))["occurrence"].as_u64().unwrap();
    let was = s.doc.occurrences.iter().find(|o| o.id == second).unwrap().clone();
    let before = s.doc.clone();
    let result = run(&mut s, "component.relink", json!({"component": component, "occurrence": second, "path": file, "configuration": "Long"}));
    let linked = result["component"].as_u64().unwrap();
    assert_ne!(linked, component);
    let now = s.doc.occurrences.iter().find(|o| o.id == second).unwrap();
    assert_eq!((now.parent, now.transform, now.grounded), (was.parent, was.transform, was.grounded));
    assert_eq!(s.doc.links[&linked].configuration, Some(long));
    assert_eq!(s.doc.links[&component].configuration, Some(short));
    assert_variant_length(&mut s, first, 25.0);
    assert_variant_length(&mut s, second, 30.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
    assert_variant_length(&mut s, second, 25.0);
    run(&mut s, "edit.redo", json!({}));
    assert_variant_length(&mut s, second, 30.0);
    // A single placement can change row in place; omitting the selector preserves that row.
    run(&mut s, "component.relink", json!({"component": linked, "path": file}));
    assert_eq!(s.doc.links[&linked].configuration, Some(long));
    assert_variant_length(&mut s, second, 30.0);
    run(&mut s, "component.relink", json!({"component": linked, "path": file, "configuration": null}));
    assert_eq!(s.doc.links[&linked].configuration, None);
    assert_variant_length(&mut s, second, 25.0);
    run(&mut s, "component.relink", json!({"component": linked, "path": file, "configuration": long}));
    let other = dir.join("other.sc");
    part(&other, 45);
    run(&mut s, "component.relink", json!({"component": linked, "path": other}));
    assert_eq!(s.doc.links[&linked].configuration, None, "a different file does not inherit source-local row ids");
    assert!((volume(&mut s) - (2500.0 + 9000.0)).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn relinking_through_a_source_alias_preserves_the_selected_configuration() {
    let dir = folder("configuration-alias");
    let file = dir.join("family.sc");
    let alias = dir.join("alias.sc");
    let (mut source, short, long) = configured_part(&file);
    run(&mut source, "config.activate", json!({"row": long}));
    run(&mut source, "file.save", json!({"path": file}));
    std::os::unix::fs::symlink(&file, &alias).unwrap();
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "configuration": short}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    for path in [&alias, &file] {
        let result = run(&mut s, "component.relink", json!({"component": component, "path": path}));
        assert_eq!(result["geometry_changed"], false);
        assert_eq!(s.doc.links[&component].configuration, Some(short));
        assert_variant_length(&mut s, occurrence, 25.0);
    }
    // Repairing a refused old source must still work, without treating it as an alias.
    s.doc_mut().links.get_mut(&component).unwrap().path = r"\\blocked-link-server\parts\family.sc".into();
    run(&mut s, "component.relink", json!({"component": component, "path": file}));
    assert_eq!(s.doc.links[&component].configuration, None);
    run(&mut s, "component.relink", json!({"component": component, "path": file, "configuration": short}));
    run(&mut s, "component.relink", json!({"component": component, "path": alias, "configuration": null}));
    assert_eq!(s.doc.links[&component].configuration, None);
    assert_variant_length(&mut s, occurrence, 30.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_configuration_cache_keeps_materials_distinct_for_identical_geometry() {
    let dir = folder("configuration-material-cache");
    let file = dir.join("family.sc");
    let mut source = properties_part(&file, "Steel", None, [12, 34, 56]);
    run(&mut source, "config.configure", json!({"materials": ["Cube"]}));
    run(&mut source, "config.row", json!({"name": "Default", "rename": "Steel row"}));
    run(&mut source, "config.row", json!({"name": "Aluminum row", "values": {"material:Cube": "Aluminum"}}));
    run(&mut source, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let steel = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Steel row"}))["component"].as_u64().unwrap();
    let aluminum = run(&mut s, "component.insert_design", json!({"path": file, "configuration": "Aluminum row"}))["component"].as_u64().unwrap();
    for _ in 0..2 {
        run(&mut s, "component.update_links", json!({"components": [steel, aluminum]}));
        assert_link_properties(&mut s, steel, "Steel", 7.85, [12, 34, 56]);
        assert_link_properties(&mut s, aluminum, "Aluminum", 2.7, [12, 34, 56]);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replace_with_link_by_path_does_not_reuse_a_pinned_configuration() {
    let dir = folder("configuration-replacement");
    let file = dir.join("family.sc");
    let (mut source, short, long) = configured_part(&file);
    let mut s = Session::default();
    let pinned = run(&mut s, "component.insert_design", json!({"path": file, "configuration": short}));
    let pinned_component = pinned["component"].as_u64().unwrap();
    let pinned_occurrence = pinned["occurrence"].as_u64().unwrap();
    let local = run(&mut s, "component.create", json!({"name": "Local bolt"}));
    let local_occurrence = local["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 25, "width": 10, "height": 10, "corner": [0,0,0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let replaced = run(&mut s, "component.replace_with_link", json!({"component": local["component"], "path": file}));
    let replacement = replaced["component"].as_u64().unwrap();
    assert_ne!(replacement, pinned_component, "a path alone must follow saved source state even when a pinned row currently matches it");
    assert_eq!(s.doc.links[&replacement].configuration, None);
    assert_variant_length(&mut s, pinned_occurrence, 25.0);
    assert_variant_length(&mut s, local_occurrence, 25.0);
    run(&mut source, "config.activate", json!({"row": long}));
    run(&mut source, "file.save", json!({"path": file}));
    run(&mut s, "component.update_links", json!({}));
    assert_variant_length(&mut s, pinned_occurrence, 25.0);
    assert_variant_length(&mut s, local_occurrence, 30.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn insert_design_accepts_matrix_and_rotation_placement() {
    let dir = folder("placement-test");
    let file = dir.join("part.sc");
    part(&file, 20);

    let mut s = Session::default();

    // 1. Insert with to_matrix (row-major 3x4).
    let to_m = [0.0, 1.0, 0.0, 100.0, -1.0, 0.0, 0.0, 50.0, 0.0, 0.0, 1.0, 25.0];
    let res1 = run(&mut s, "component.insert_design", json!({"path": file, "name": "PlacedMatrix", "to_matrix": to_m}));
    let occ1_id = res1["occurrence"].as_u64().unwrap();
    let occ1 = s.doc.occurrences.iter().find(|o| o.id == occ1_id).unwrap();
    assert!((occ1.transform[1][0] - 1.0).abs() < 1e-6);
    assert!((occ1.transform[0][1] - (-1.0)).abs() < 1e-6);
    assert_eq!(occ1.transform[3], [100.0, 50.0, 25.0, 1.0]);

    // 2. Reuse with to_matrix.
    let to_m2 = [1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 20.0, 0.0, 0.0, 1.0, 30.0];
    let res2 = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "to_matrix": to_m2}));
    let occ2_id = res2["occurrence"].as_u64().unwrap();
    let occ2 = s.doc.occurrences.iter().find(|o| o.id == occ2_id).unwrap();
    assert_eq!(occ2.transform[3], [10.0, 20.0, 30.0, 1.0]);

    // 3. Insert with axis, angle and translate.
    let res3 = run(
        &mut s,
        "component.insert_design",
        json!({"path": file, "name": "PlacedTurn", "axis": [0, 0, 1], "angle": "90 deg", "translate": [5, 10, 15]}),
    );
    let occ3_id = res3["occurrence"].as_u64().unwrap();
    let occ3 = s.doc.occurrences.iter().find(|o| o.id == occ3_id).unwrap();
    assert!((occ3.transform[0][1] - 1.0).abs() < 1e-6);
    assert!((occ3.transform[1][0] - (-1.0)).abs() < 1e-6);
    assert_eq!(occ3.transform[3], [5.0, 10.0, 15.0, 1.0]);

    // 4. Matrix with length expression in translation column.
    let expr_m = json!([1, 0, 0, "40 mm", 0, 1, 0, "60 mm", 0, 0, 1, 0]);
    let res4 = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true, "matrix": expr_m}));
    let occ4_id = res4["occurrence"].as_u64().unwrap();
    let occ4 = s.doc.occurrences.iter().find(|o| o.id == occ4_id).unwrap();
    assert_eq!(occ4.transform[3], [40.0, 60.0, 0.0, 1.0]);

    // 5. Conflicting parameters refused.
    assert!(s.execute("component.insert_design", &json!({"path": file, "to_matrix": to_m, "matrix": to_m})).is_err());
    assert!(s.execute("component.insert_design", &json!({"path": file, "to_matrix": to_m, "translate": [1, 0, 0]})).is_err());
    assert!(s.execute("component.insert_design", &json!({"path": file, "matrix": to_m, "axis": [0, 0, 1]})).is_err());

    let _ = std::fs::remove_dir_all(dir);
}

/// #20890: deleting a component removes its own placements of a linked part; a link another
/// component still places stays, with its bodies, and goes with the last placement.
#[test]
fn deleting_a_component_keeps_a_linked_part_another_component_still_places() {
    let dir = folder("delete-shared-link");
    let file = dir.join("part.sc");
    part(&file, 30);
    let mut s = Session::default();
    let route1 = run(&mut s, "component.create", json!({"name": "Route 1", "grounded": false}))["component"].as_u64().unwrap();
    let first = run(&mut s, "component.insert_design", json!({"path": file, "name": "Elbow", "reuse": false, "translate": [500, 0, 0]}));
    let elbow = first["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    let route2 = run(&mut s, "component.create", json!({"name": "Route 2", "grounded": false}))["component"].as_u64().unwrap();
    let second = run(&mut s, "component.insert_design", json!({"path": file, "name": "Elbow", "reuse": true, "translate": [1000, 0, 0]}));
    assert_eq!(second["component"], first["component"]);
    run(&mut s, "component.activate", json!({"component": 0}));

    let deleted = run(&mut s, "component.delete", json!({"component": "Route 1"}));
    let gone: Vec<u64> = deleted["deleted"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert_eq!(gone, vec![route1], "{deleted}");
    assert!(s.doc.components.iter().any(|c| c.id == elbow), "the link another component places stays");
    assert!(s.doc.links.contains_key(&elbow));
    let kept = second["occurrence"].as_u64().unwrap();
    let placed: Vec<_> = s.doc.occurrences.iter().filter(|o| o.component == elbow).collect();
    assert_eq!(placed.len(), 1, "only Route 2's placement is left");
    assert_eq!((placed[0].id, placed[0].parent), (kept, route2));
    assert_linked_bounds(&mut s, kept, [1000.0, 0.0, 0.0], [1010.0, 20.0, 30.0]);
    assert_eq!(s.model.state().bodies.len(), 1, "the part's body is still there");
    let owner = s.doc.components.iter().find(|c| c.id == elbow).map(|c| c.parent);
    assert!(
        owner.is_some_and(|p| p == 0 || p == route2 || s.doc.components.iter().any(|c| c.id == p)),
        "the kept link is not left under a deleted component"
    );

    // The last placement takes the link with it.
    let deleted = run(&mut s, "component.delete", json!({"component": "Route 2"}));
    let gone: Vec<u64> = deleted["deleted"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert!(gone.contains(&route2) && gone.contains(&elbow), "{deleted}");
    assert!(s.doc.links.is_empty());
    assert!(s.doc.occurrences.is_empty());
    assert!(s.model.state().bodies.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// #20890: a kept linked part moves up to the component the deleted one sat in, not to the root.
#[test]
fn a_kept_linked_part_moves_up_to_the_component_the_deleted_one_sat_in() {
    let dir = folder("delete-shared-link-nested");
    let file = dir.join("part.sc");
    part(&file, 30);
    let mut s = Session::default();
    let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}))["component"].as_u64().unwrap();
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.components.iter().find(|c| c.id == inner).map(|c| c.parent), Some(outer));
    let first = run(&mut s, "component.insert_design", json!({"path": file, "name": "Elbow", "reuse": false, "translate": [500, 0, 0]}));
    let elbow = first["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "component.insert_design", json!({"path": file, "name": "Elbow", "reuse": true, "translate": [1000, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    run(&mut s, "component.delete", json!({"component": "Inner"}));
    assert!(s.doc.components.iter().all(|c| c.id != inner));
    assert_eq!(s.doc.components.iter().find(|c| c.id == elbow).map(|c| c.parent), Some(outer));
    let _ = std::fs::remove_dir_all(dir);
}

/// A saved design of boxes, each `(name, edge length, x, material)`, in this build order.
fn boxes(path: &Path, parts: &[(&str, u32, u32, &str)]) {
    let mut s = Session::default();
    for (name, size, x, material) in parts {
        run(&mut s, "solid.box", json!({"length": size, "width": size, "height": size, "body_name": name, "corner": [x, 0, 0]}));
        run(&mut s, "material.assign", json!({"bodies": [name], "material": material}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

/// Each linked body of `component` by name: its volume rounded to mm³ and its material.
fn linked_bodies(s: &Session, component: u64) -> std::collections::BTreeMap<String, (i64, String)> {
    let state = s.model.state();
    state
        .bodies
        .iter()
        .filter(|b| b.component == component)
        .map(|b| (b.name.clone(), (b.volume().unwrap_or_default().round() as i64, s.doc.body_material(&b.name))))
        .collect()
}

/// #21371: the issue's two versions of a design with three boxes. In the second, the first box
/// is replaced by a new one built last, so the design lists the same number of bodies in
/// another order. The assembly gave the middle box a name of its own.
fn reordered_versions(dir: &Path) -> (PathBuf, PathBuf) {
    let (v1, v2) = (dir.join("child_v1.sc"), dir.join("child_v2.sc"));
    boxes(&v1, &[("PartA", 10, 0, "Aluminum"), ("PartB", 20, 50, "Steel"), ("PartC", 30, 100, "Brass")]);
    boxes(&v2, &[("PartB", 20, 50, "Steel"), ("PartC", 30, 100, "Brass"), ("PartA_New", 10, 0, "Steel")]);
    (v1, v2)
}

fn reordered_assembly(v1: &Path) -> (Session, u64) {
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": v1, "name": "SubAsm"}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "PartB", "name": "Bracket"}));
    let before = [("PartA", (1000, "Aluminum")), ("Bracket", (8000, "Steel")), ("PartC", (27000, "Brass"))];
    assert_eq!(linked_bodies(&s, component), std::collections::BTreeMap::from(before.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))));
    (s, component)
}

/// Surviving bodies keep the assembly's names for them, wherever the design now lists them,
/// and the new box takes its own new source name with the material the design gives it (never
/// inheriting the deleted body's name).
fn assert_reordered(s: &Session, component: u64, what: &str) {
    let after = [("PartA_New", (1000, "Steel")), ("Bracket", (8000, "Steel")), ("PartC", (27000, "Brass"))];
    assert_eq!(linked_bodies(s, component), std::collections::BTreeMap::from(after.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))), "{what}");
    assert!(!s.doc.materials.contains_key("PartA"), "{what}: deleted body material must be pruned");
}

#[test]
fn relink_keeps_each_body_its_name_when_the_design_lists_its_bodies_in_another_order() {
    let dir = folder("reordered-relink");
    let (v1, v2) = reordered_versions(&dir);
    let (mut s, component) = reordered_assembly(&v1);
    run(&mut s, "component.relink", json!({"component": component, "path": v2}));
    assert_reordered(&s, component, "relink");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn update_links_keeps_each_body_its_name_when_the_design_lists_its_bodies_in_another_order() {
    let dir = folder("reordered-update");
    let (v1, v2) = reordered_versions(&dir);
    let (mut s, component) = reordered_assembly(&v1);
    // The design saved over in place.
    std::fs::copy(&v2, &v1).unwrap();
    run(&mut s, "component.update_links", json!({}));
    assert_reordered(&s, component, "update links");
    let _ = std::fs::remove_dir_all(dir);
}

/// Two versions of one design with two steel boxes named `Pin` and `Pin (2)`. In the second,
/// the boxes hold each other's numbered name, so each name is on the other box.
fn swapped_pin_versions(dir: &Path) -> (PathBuf, PathBuf) {
    let (v1, v2) = (dir.join("pins_v1.sc"), dir.join("pins_v2.sc"));
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pin", "corner": [0, 0, 0]}));
    run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Pin (2)", "corner": [50, 0, 0]}));
    run(&mut part, "material.assign", json!({"bodies": ["Pin", "Pin (2)"], "material": "Steel"}));
    run(&mut part, "file.save", json!({"path": v1}));
    run(&mut part, "body.rename", json!({"body": "Pin", "name": "Spare"}));
    run(&mut part, "body.rename", json!({"body": "Pin (2)", "name": "Pin"}));
    run(&mut part, "body.rename", json!({"body": "Spare", "name": "Pin (2)"}));
    run(&mut part, "file.save", json!({"path": v2}));
    (v1, v2)
}

/// The assembly links the first version and makes its small box aluminium.
fn pin_assembly(v1: &Path) -> (Session, u64) {
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": v1, "name": "Pins"}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Pin"], "material": "Aluminum"}));
    assert_pins(&s, component, "before");
    (s, component)
}

/// Each box keeps its assembly name, and the aluminium stays on the small box: a numbered name
/// passed to the other box in the design, but each box is the same body.
fn assert_pins(s: &Session, component: u64, what: &str) {
    let want = [("Pin", (1000, "Aluminum")), ("Pin (2)", (8000, "Steel"))];
    assert_eq!(linked_bodies(s, component), std::collections::BTreeMap::from(want.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))), "{what}");
}

#[test]
fn update_links_keeps_each_body_its_name_and_material_when_numbered_names_change_bodies() {
    let dir = folder("swapped-pins-update");
    let (v1, v2) = swapped_pin_versions(&dir);
    let (mut s, component) = pin_assembly(&v1);
    // The design saved over in place.
    std::fs::copy(&v2, &v1).unwrap();
    run(&mut s, "component.update_links", json!({}));
    assert_pins(&s, component, "update links");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_keeps_each_body_its_name_and_material_when_numbered_names_change_bodies() {
    let dir = folder("swapped-pins-relink");
    let (v1, v2) = swapped_pin_versions(&dir);
    let (mut s, component) = pin_assembly(&v1);
    run(&mut s, "component.relink", json!({"component": component, "path": v2}));
    assert_pins(&s, component, "relink");
    let _ = std::fs::remove_dir_all(dir);
}

/// An assembly of its own 10 x 10 x 10 box and the linked design `part` (a 10 x 20 box), saved
/// as `assembly` in `dir` without the bodies of linked designs.
fn saved_without_linked_bodies(dir: &Path, part: &Path, assembly: &str) -> (Session, PathBuf) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100,0,0]}));
    run(&mut s, "component.insert_design", json!({"path": part}));
    let file = dir.join(assembly);
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved.get("warnings").is_none(), "leaving the linked bodies out is the request, not a warning: {saved}");
    (s, file)
}

/// The STEP text or records each link's Import feature holds in the design file at `file`.
fn linked_payloads(file: &Path) -> Vec<bool> {
    let doc = solidcraft_io::read_design(&std::fs::read(file).unwrap()).unwrap();
    assert!(!doc.links.is_empty());
    doc.links
        .values()
        .map(|link| match &doc.feature(link.feature).unwrap().kind {
            solidcraft_doc::FeatureKind::Import { step, records, .. } => !step.is_empty() || records.is_some(),
            _ => panic!("a link's feature is an Import"),
        })
        .collect()
}

/// `file.save`'s `linked_bodies: false` (#8170): the file keeps each link without its bodies,
/// opening it reads them from the linked design again, and the design keeps the choice.
#[test]
fn a_design_saved_without_linked_bodies_reads_them_from_the_linked_files_when_it_opens() {
    let dir = folder("left-out");
    for (part_name, assembly) in [("part.json", "assembly.json"), ("part.sc", "assembly.sc")] {
        let source = dir.join(part_name);
        part(&source, 30);
        let mut whole = Session::default();
        run(&mut whole, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100,0,0]}));
        run(&mut whole, "component.insert_design", json!({"path": source}));
        let whole_file = dir.join(format!("whole-{assembly}"));
        run(&mut whole, "file.save", json!({"path": whole_file}));
        assert_eq!(linked_payloads(&whole_file), [true], "a save keeps the linked bodies unless asked not to");

        let (mut s, file) = saved_without_linked_bodies(&dir, &source, assembly);
        assert_eq!(linked_payloads(&file), [false]);
        let lean = std::fs::read(&file).unwrap();
        assert!(lean.len() < std::fs::read(&whole_file).unwrap().len());
        // The session keeps its bodies: 10 x 10 x 10 and 10 x 20 x 30.
        assert!((volume(&mut s) - 7000.0).abs() < 1e-5);
        assert!(!s.is_dirty());

        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": file}));
        assert_eq!(reply["errors"], 0);
        assert!(reply.get("warnings").is_none(), "{reply}");
        assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
        assert!(!opened.is_dirty(), "reading the bodies back is no change to the design");
        assert!(!opened.linked_bodies, "the design keeps the choice its file was saved with");
        assert!(!opened.doc.linked_bodies_left_out, "only the file carries the mark");
        // A later save needs no option, and a plain JSON file is the same bytes again.
        run(&mut opened, "file.save", json!({}));
        assert_eq!(linked_payloads(&file), [false]);
        if assembly.ends_with(".json") {
            assert_eq!(std::fs::read(&file).unwrap(), lean);
        }
        // Save As keeps the choice too; `linked_bodies: true` puts the bodies back in the file.
        let copy = dir.join(format!("copy-{assembly}"));
        run(&mut opened, "file.save_as", json!({"path": copy}));
        assert_eq!(linked_payloads(&copy), [false]);
        run(&mut opened, "file.save", json!({"linked_bodies": true}));
        assert_eq!(linked_payloads(&copy), [true]);
        assert!(opened.linked_bodies);
        let again = Session::opened_at(solidcraft_io::read_design(&std::fs::read(&copy).unwrap()).unwrap(), None, copy.to_str());
        assert!(again.linked_bodies);
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn corrupt_first_link_record(kind: &mut solidcraft_doc::FeatureKind) {
    let solidcraft_doc::FeatureKind::Import { records: Some(records), .. } = kind else { panic!("native linked records expected") };
    let mut bad = (**records).clone();
    // Structurally valid, but the vertex no longer meets its incident edge curves.
    bad.bodies[0].brep.as_mut().unwrap().vertices[0].point[2] += 0.5;
    bad.warnings.push("historical read notice that must not repeat".into());
    *records = solidcraft_kernel::SharedRecords::new(bad);
}

#[test]
fn unchanged_link_reports_a_host_record_refused_on_reopen() {
    let dir = folder("left-out-host-refusal");
    let source = dir.join("part.sc");
    let mut valid = Session::default();
    run(&mut valid, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "LinkedPin"}));
    run(&mut valid, "file.save", json!({"path": source}));
    let source_bytes = std::fs::read(&source).unwrap();
    let (host, file) = saved_without_linked_bodies(&dir, &source, "assembly.json");
    assert_eq!(linked_payloads(&file), [false]);
    let feature = host.doc.links.values().next().unwrap().feature;
    let name = host.doc.feature(feature).unwrap().body_names[0].clone();
    let mut opened = Session::default();
    // Inject the damaged record only after hydration, never into the valid linked source or
    // the lean saved host. The actual doc.open path must report the host evaluator's refusal.
    let reply = super::with_left_out_record_edit(
        &source,
        |feature| corrupt_first_link_record(&mut feature.kind),
        || run(&mut opened, "doc.open", json!({"path": file})),
    );
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
    assert_eq!(linked_payloads(&file), [false]);
    assert_eq!(opened.model.state().bodies.len(), 1, "only the host's own box survives");
    let report = opened.model.result(feature).unwrap().import_report.as_ref().unwrap();
    let issue = report.issues.iter().find(|i| solidcraft_doc::import_defects::lost_kind(i.kind)).unwrap();
    assert!(issue.detail.contains("geometry disagrees"), "{issue:?}");
    let warnings = reply["warnings"].as_array().expect("doc.open must not silently drop a linked body");
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains(&name) && w.contains(&issue.detail))), "{reply}");
    assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains("changed since")), "{reply}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_link_reports_a_source_record_refused_during_evaluation() {
    let dir = folder("left-out-source-refusal");
    let seed = dir.join("seed.sc");
    let source = dir.join("part.sc");
    let mut valid = Session::default();
    run(&mut valid, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "LostPin"}));
    run(&mut valid, "file.save", json!({"path": seed}));
    let mut part = Session::default();
    let inserted = run(&mut part, "component.insert_design", json!({"path": seed}));
    let feature = inserted["feature"].as_u64().unwrap();
    let lost_name = part.doc.feature(feature).unwrap().body_names[0].clone();
    let doc = part.doc_mut();
    // An ordinary import in the source, not a link whose own file could restore the body.
    doc.links.clear();
    let import = doc.feature_mut(feature).unwrap();
    corrupt_first_link_record(&mut import.kind);
    run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50,0,0], "body_name": "Survivor"}));
    let refusal = part.model.result(feature).unwrap().import_report.as_ref().unwrap();
    assert!(
        refusal.issues.iter().any(|i| solidcraft_doc::import_defects::lost_kind(i.kind) && i.detail.contains("geometry disagrees")),
        "{refusal:?}"
    );
    std::fs::write(&source, solidcraft_io::write_design_container(&part.doc).unwrap()).unwrap();
    let source_bytes = std::fs::read(&source).unwrap();
    let (_, file) = saved_without_linked_bodies(&dir, &source, "assembly.json");
    assert_eq!(linked_payloads(&file), [false]);
    // The source has not changed since insertion or the host's lean save.
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file}));
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
    assert_eq!(opened.model.state().bodies.len(), 2, "the source survivor and host's own box remain");
    assert!(!opened.model.state().bodies.iter().any(|b| b.name == lost_name));
    let warnings = reply["warnings"].as_array().expect("a refusal in the linked source must reach doc.open");
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains(&lost_name) && w.contains("geometry disagrees"))), "{reply}");
    for excluded in ["changed since", "historical read notice"] {
        assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains(excluded)), "{reply}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_link_names_the_refusal_when_its_source_keeps_no_body() {
    let dir = folder("left-out-source-refusal-alone");
    let seed = dir.join("seed.sc");
    let source = dir.join("part.sc");
    let mut valid = Session::default();
    run(&mut valid, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "LostPin"}));
    run(&mut valid, "file.save", json!({"path": seed}));
    let mut part = Session::default();
    let inserted = run(&mut part, "component.insert_design", json!({"path": seed}));
    let feature = inserted["feature"].as_u64().unwrap();
    let lost_name = part.doc.feature(feature).unwrap().body_names[0].clone();
    // Linked while its one body is good; the source then holds that Import alone, refused.
    std::fs::write(&source, solidcraft_io::write_design_container(&part.doc).unwrap()).unwrap();
    let (_, file) = saved_without_linked_bodies(&dir, &source, "assembly.json");
    let doc = part.doc_mut();
    doc.links.clear();
    corrupt_first_link_record(&mut doc.feature_mut(feature).unwrap().kind);
    part.refresh();
    assert!(part.model.state().bodies.is_empty(), "the source keeps no body");
    std::fs::write(&source, solidcraft_io::write_design_container(&part.doc).unwrap()).unwrap();
    let mut opened = Session::default();
    let said = match opened.execute("doc.open", &json!({"path": file})) {
        Ok(reply) => {
            let errors: Vec<String> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
            format!("{reply} {errors:?}")
        }
        Err(e) => e.to_string(),
    };
    assert!(said.contains("no solid bodies to link"), "{said}");
    assert!(said.contains(&lost_name) && said.contains("geometry disagrees"), "the refusal must be named: {said}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Each body the session shows: its name and its box (to 1e-6 mm), sorted by name.
fn named_boxes(s: &mut Session) -> Vec<(String, Vec<f64>)> {
    let measured = run(s, "inspect.measure", json!({}));
    let mut bodies: Vec<(String, Vec<f64>)> = measured["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let corners =
                ["min", "max"].iter().flat_map(|k| b["bbox"][k].as_array().unwrap().iter().map(|v| (v.as_f64().unwrap() * 1e6).round() / 1e6));
            (b["name"].as_str().unwrap().to_string(), corners.collect())
        })
        .collect();
    bodies.sort_by(|a, b| a.0.cmp(&b.0));
    bodies
}

/// #25325: a link that keeps the design's components (`structure: true`) holds the bodies of
/// each component's first placement only and shows the other placements itself. Saved without
/// linked bodies, the design read them back as a flat link does, every placement a body, so a
/// component placed twice came back with its second placement twice. A flat link to the same
/// file in the same design takes all of the file's bodies again, not the structured read's.
#[test]
fn a_link_that_keeps_the_components_reads_its_bodies_back_once_per_placement() {
    let dir = folder("left-out-structure");
    let source = dir.join("part.sc");
    let mut part = Session::default();
    let block = run(&mut part, "component.create", json!({"name": "Block", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,0,0], "body_name": "Block"}));
    run(&mut part, "occurrence.copy", json!({"occurrence": block, "translate": [30, 0, 0]}));
    run(&mut part, "file.save", json!({"path": source}));
    // One 10 mm cube for each placement: at the origin, and 30 mm along X.
    let placed = [vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0], vec![30.0, 0.0, 0.0, 40.0, 10.0, 10.0]];
    for (assembly, flat_too) in [("assembly.sc", false), ("both.sc", true)] {
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": source, "structure": true}));
        if flat_too {
            run(&mut s, "component.insert_design", json!({"path": source}));
        }
        let before = named_boxes(&mut s);
        let links = if flat_too { 2 } else { 1 };
        assert_eq!(before.len(), 2 * links, "{assembly}: two placements for each link: {before:?}");
        let mut boxes: Vec<Vec<f64>> = before.iter().map(|(_, b)| b.clone()).collect();
        boxes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut expected: Vec<Vec<f64>> = placed.iter().flat_map(|b| std::iter::repeat_n(b.clone(), links)).collect();
        expected.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(boxes, expected, "{assembly}");
        let file = dir.join(assembly);
        run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
        assert!(linked_payloads(&file).iter().all(|kept| !kept), "{assembly}: saved without the linked bodies");

        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": file}));
        assert_eq!(reply["errors"], 0, "{assembly}: {reply}");
        assert_eq!(named_boxes(&mut opened), before, "{assembly}: the same bodies, names and places as before the save");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked design that changed, or is gone, when a design saved without its bodies opens.
#[test]
fn a_design_saved_without_linked_bodies_says_which_linked_files_changed_or_are_missing() {
    let dir = folder("left-out-sources");
    let source = dir.join("part.json");
    part(&source, 30);
    let (_, file) = saved_without_linked_bodies(&dir, &source, "assembly.json");

    // Changed while the design was closed: the bodies are the file's new ones.
    part(&source, 45);
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file}));
    assert_eq!(reply["errors"], 0);
    let warnings = reply["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("changed since this design was saved")), "{reply}");
    assert!((volume(&mut opened) - 10_000.0).abs() < 1e-5);
    let listed = run(&mut opened, "component.links", json!({}));
    assert_eq!(listed["links"][0]["changed"], true, "Update Links still has the changed file to take in: {listed}");
    // Until then the link is not what its file gave it: a save keeps its bodies and says so.
    let saved = run(&mut opened, "file.save", json!({}));
    assert!(saved["warnings"][0].as_str().unwrap().contains("changed since this design read it"), "{saved}");
    assert_eq!(linked_payloads(&file), [true]);
    run(&mut opened, "component.update_links", json!({}));
    assert_eq!(run(&mut opened, "component.links", json!({}))["links"][0]["changed"], false);
    assert!(run(&mut opened, "file.save", json!({})).get("warnings").is_none());
    assert_eq!(linked_payloads(&file), [false]);

    // Gone: the design opens, the link's feature says why it has no bodies, and a save keeps
    // the link as it is.
    std::fs::remove_file(&source).unwrap();
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file}));
    assert_eq!(reply["errors"], 1);
    assert!(reply["warnings"][0].as_str().unwrap().contains("has no bodies"), "{reply}");
    let error = opened.model.results.iter().find_map(|r| r.error.clone()).unwrap();
    assert!(error.contains("saved without them") && error.contains("Update Links reads them"), "{error}");
    assert!((volume(&mut opened) - 1000.0).abs() < 1e-5);
    run(&mut opened, "file.save", json!({}));
    assert_eq!(linked_payloads(&file), [false]);
    // The file is back: Update Links reads it.
    part(&source, 30);
    run(&mut opened, "component.update_links", json!({}));
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// `doc.open`'s `linked_bodies: "folder"`: a link to a file outside the design's own folder is
/// not read as the design opens. It has no bodies, is listed as not read, and Update Links
/// reads it; a link inside the folder is read as ever.
#[test]
fn a_design_saved_without_linked_bodies_can_open_reading_only_its_own_folder() {
    let dir = folder("left-out-folder");
    let (inside, outside) = (dir.join("project").join("parts"), dir.join("elsewhere"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let (near, far) = (inside.join("near.json"), outside.join("far.json"));
    part(&near, 30);
    part(&far, 45);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": near}));
    let far_component = run(&mut s, "component.insert_design", json!({"path": far, "translate": [50,0,0]}))["component"].as_u64().unwrap();
    let file = dir.join("project").join("assembly.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert_eq!(linked_payloads(&file), [false, false]);

    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file, "linked_bodies": "folder"}));
    assert_eq!(reply["errors"], 1);
    assert!(reply["warnings"][0].as_str().unwrap().contains("in another folder"), "{reply}");
    // Only the 10 x 20 x 30 part beside the design.
    assert!((volume(&mut opened) - 6000.0).abs() < 1e-5);
    let listed = run(&mut opened, "component.links", json!({}));
    let changed: Vec<bool> = listed["links"].as_array().unwrap().iter().map(|l| l["changed"] == true).collect();
    assert_eq!(changed, [false, true], "the link not read is the one Update Links has to read: {listed}");
    run(&mut opened, "component.update_links", json!({"component": far_component}));
    assert!((volume(&mut opened) - 15_000.0).abs() < 1e-5);

    // Without the option every link is read.
    let mut all = Session::default();
    assert_eq!(run(&mut all, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut all) - 15_000.0).abs() < 1e-5);
    assert!(all.execute("doc.open", &json!({"path": file, "linked_bodies": "some"})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// A plain JSON part keeps no model of its own, so the first open of a design saved without
/// linked bodies evaluates it and keeps that evaluation in the local store of reused imports;
/// the next open takes it from there, until the part's file changes.
#[test]
fn a_design_saved_without_linked_bodies_evaluates_an_unchanged_part_once() {
    let dir = folder("left-out-reuse");
    let source = dir.join("part.json");
    part(&source, 30);
    let (_, file) = saved_without_linked_bodies(&dir, &source, "assembly.json");
    let reused = || super::REUSED.with(|n| n.replace(0));
    reused();
    let mut first = Session::default();
    run(&mut first, "doc.open", json!({"path": file}));
    assert_eq!(reused(), 0, "nothing is kept of a part before it is first read");
    let mut second = Session::default();
    assert_eq!(run(&mut second, "doc.open", json!({"path": file}))["errors"], 0);
    assert_eq!(reused(), 1);
    assert!((volume(&mut second) - 7000.0).abs() < 1e-5);
    // Other bytes are another design: evaluated, and then kept in their turn.
    part(&source, 45);
    let mut changed = Session::default();
    run(&mut changed, "doc.open", json!({"path": file}));
    assert_eq!(reused(), 0);
    assert!((volume(&mut changed) - 10_000.0).abs() < 1e-5);
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": file}));
    assert_eq!(reused(), 1);
    assert!((volume(&mut again) - 10_000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// Bodies that may be the only copy are never left out: a link whose file cannot be read when
/// the design is saved keeps them, and the save says so.
#[test]
fn a_save_without_linked_bodies_keeps_the_bodies_of_a_link_whose_file_is_gone() {
    let dir = folder("left-out-unreachable");
    let source = dir.join("part.json");
    part(&source, 30);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source}));
    std::fs::remove_file(&source).unwrap();
    let file = dir.join("assembly.json");
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved["warnings"][0].as_str().unwrap().contains("keeps its bodies in the file"), "{saved}");
    assert_eq!(linked_payloads(&file), [true]);
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut opened) - 6000.0).abs() < 1e-5);
    assert!(!opened.linked_bodies);
    let _ = std::fs::remove_dir_all(dir);
}

/// Two designs saved without linked bodies that link each other: opening one ends, with the
/// link that returns to it reported, instead of reading the pair for ever.
#[test]
fn designs_saved_without_linked_bodies_that_link_each_other_open_with_the_loop_reported() {
    let dir = folder("left-out-loop");
    let (a, b) = (dir.join("a.json"), dir.join("b.json"));
    part(&a, 30);
    let mut second = Session::default();
    run(&mut second, "component.insert_design", json!({"path": a}));
    run(&mut second, "file.save", json!({"path": b, "linked_bodies": false}));
    // Linking `b` into `a` itself is refused now, so the loop is made by saving the design that
    // links `b` under another name and putting that file in `a`'s place.
    let mut first = Session::default();
    run(&mut first, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [0,0,0]}));
    run(&mut first, "component.insert_design", json!({"path": b}));
    let aside = dir.join("a-aside.json");
    run(&mut first, "file.save", json!({"path": aside, "linked_bodies": false}));
    std::fs::copy(&aside, &a).unwrap();
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": a}));
    assert!(reply["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{reply}");
    // Its own 10 x 20 x 30 box is there whatever became of the link.
    assert!(volume(&mut opened) >= 6000.0 - 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// A link made before links recorded which file they read cannot tell whether its file is still
/// that one, so a save without linked bodies keeps its bodies until Update Links makes the record.
#[test]
fn a_save_without_linked_bodies_keeps_the_bodies_of_a_link_with_no_record_of_its_file() {
    let dir = folder("left-out-no-record");
    let source = dir.join("part.json");
    part(&source, 30);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source}));
    s.doc_mut().links.values_mut().for_each(|l| l.file_sha256 = None);
    let file = dir.join("assembly.json");
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved["warnings"][0].as_str().is_some_and(|w| w.contains("no record")), "{saved}");
    assert_eq!(linked_payloads(&file), [true]);
    run(&mut s, "component.update_links", json!({}));
    let saved = run(&mut s, "file.save", json!({}));
    assert!(saved.get("warnings").is_none(), "{saved}");
    assert_eq!(linked_payloads(&file), [false]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Two linked designs, both saved without linked bodies, that link the same part: opening the
/// design above them reads that part once, not once for each way to it.
#[test]
fn a_part_that_two_linked_designs_saved_without_bodies_share_is_read_once() {
    let dir = folder("left-out-shared");
    let source = dir.join("part.json");
    part(&source, 30);
    let (_, left) = saved_without_linked_bodies(&dir, &source, "left.json");
    let (_, right) = saved_without_linked_bodies(&dir, &source, "right.json");
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": left}));
    run(&mut s, "component.insert_design", json!({"path": right, "translate": [500, 0, 0]}));
    let file = dir.join("top.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert_eq!(linked_payloads(&file), [false, false]);

    let read = || super::EVALUATED.with(|n| n.replace(0));
    read();
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    assert_eq!(read(), 3, "left, right and the part they share");
    // Each of the two: its own 10 x 10 x 10 box and the 10 x 20 x 30 part.
    assert!((volume(&mut opened) - 14_000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// `linked_bodies: folder` holds for the designs a linked design reads in its turn: one saved
/// without the bodies of a link outside the design's folder and its own is not read in part.
#[test]
fn a_linked_design_saved_without_bodies_reads_no_further_than_the_folders_allowed() {
    let dir = folder("left-out-nested-folder");
    let (project, elsewhere) = (dir.join("project"), dir.join("elsewhere"));
    std::fs::create_dir_all(project.join("parts")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (near, far) = (project.join("parts").join("near.json"), elsewhere.join("far.json"));
    part(&near, 30);
    part(&far, 30);
    let top = |middle: &Path, name: &str| {
        let mut s = Session::default();
        let component = run(&mut s, "component.insert_design", json!({"path": middle}))["component"].as_u64().unwrap();
        let file = project.join(name);
        run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
        (file, component)
    };

    // The linked design reaches out of the project folder.
    let (_, reaching) = saved_without_linked_bodies(&project, &far, "reaching.json");
    let (file, component) = top(&reaching, "top-reaching.json");
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file, "linked_bodies": "folder"}));
    assert_eq!(reply["errors"], 1, "{reply}");
    assert!(reply["warnings"][0].as_str().is_some_and(|w| w.contains("another folder")), "{reply}");
    assert!(volume(&mut opened).abs() < 1e-5, "none of the linked design comes in, not the part of it in the folder");
    let held = opened.execute("component.update_links", &json!({"components": [component], "linked_bodies": "folder"})).unwrap_err().to_string();
    assert!(held.contains("another folder"), "{held}");
    assert!(volume(&mut opened).abs() < 1e-5);
    // Update Links as the user runs it reads every file.
    run(&mut opened, "component.update_links", json!({}));
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
    let mut all = Session::default();
    assert_eq!(run(&mut all, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut all) - 7000.0).abs() < 1e-5);

    // The linked design stays inside the project folder.
    let (_, staying) = saved_without_linked_bodies(&project, &near, "staying.json");
    let (file, _) = top(&staying, "top-staying.json");
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file, "linked_bodies": "folder"}))["errors"], 0);
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);

    // A linked design in another folder, read because the caller chose it, reads its own folder.
    let (_, away) = saved_without_linked_bodies(&elsewhere, &far, "away.json");
    let (file, component) = top(&away, "top-away.json");
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file, "linked_bodies": "folder"}))["errors"], 1);
    let read = run(&mut opened, "component.update_links", json!({"components": [component], "linked_bodies": "folder"}));
    assert_eq!(read["failed"].as_array().map_or(0, Vec::len), 0, "{read}");
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
    assert!(opened.execute("component.update_links", &json!({"linked_bodies": "some"})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// Eight designs saved without linked bodies, each linking the next twice and the last linking
/// the first: there are 128 ways round the loop, and opening one ends after a bounded number of
/// reads instead of following each.
#[test]
fn designs_linked_in_a_loop_by_two_links_each_open_after_a_bounded_number_of_reads() {
    let dir = folder("left-out-wide-loop");
    let file = |n: usize| dir.join(format!("d{n}.json"));
    part(&file(1), 30);
    let twice = |s: &mut Session, next: &Path| {
        run(s, "component.insert_design", json!({"path": next}));
        run(s, "component.insert_design", json!({"path": next, "translate": [500, 0, 0]}));
    };
    for n in (2..=8).rev() {
        let mut s = Session::default();
        twice(&mut s, &file(if n == 8 { 1 } else { n + 1 }));
        run(&mut s, "file.save", json!({"path": file(n), "linked_bodies": false}));
    }
    // Linking the second design into the first itself is refused now, so the loop is made by
    // saving a new design with the first one's box under another name and putting that file in its place.
    let mut first = Session::default();
    run(&mut first, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [0,0,0]}));
    twice(&mut first, &file(2));
    let aside = dir.join("d1-aside.json");
    run(&mut first, "file.save", json!({"path": aside, "linked_bodies": false}));
    std::fs::copy(&aside, file(1)).unwrap();
    assert_eq!(linked_payloads(&file(1)), [false, false]);

    let read = || super::EVALUATED.with(|n| n.replace(0));
    read();
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file(1)}));
    assert!(reply["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{reply}");
    let reads = read();
    assert!(reads <= super::READ_AGAIN + 8, "{reads} reads");
    // Its own 10 x 20 x 30 box is there whatever became of the links.
    assert!(volume(&mut opened) >= 6000.0 - 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// Linked designs that reach out of the folders allowed are each refused for that alone: however
/// many there are, a linked design that stays inside is still read.
#[test]
fn many_linked_designs_reaching_out_of_the_folder_hold_up_no_design_inside_it() {
    let dir = folder("left-out-many-outside");
    let (project, elsewhere) = (dir.join("project"), dir.join("elsewhere"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (near, far) = (project.join("near.json"), elsewhere.join("far.json"));
    part(&near, 30);
    part(&far, 30);
    let (_, reaching) = saved_without_linked_bodies(&project, &far, "reaching-0.json");
    let (_, staying) = saved_without_linked_bodies(&project, &near, "staying.json");
    let count = super::READ_AGAIN + 2;
    let mut s = Session::default();
    for n in 0..count {
        // The same design under another name beside it: its link to the part outside is kept.
        let copy = project.join(format!("reaching-{n}.json"));
        if n > 0 {
            std::fs::copy(&reaching, &copy).unwrap();
        }
        run(&mut s, "component.insert_design", json!({"path": copy}));
    }
    run(&mut s, "component.insert_design", json!({"path": staying, "translate": [500, 0, 0]}));
    let file = project.join("top.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));

    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file, "linked_bodies": "folder"}));
    assert_eq!(reply["errors"], count, "{reply}");
    assert!(reply["warnings"].as_array().unwrap().iter().all(|w| w.as_str().is_some_and(|w| w.contains("another folder"))), "{reply}");
    // The design that stays inside: its own 10 x 10 x 10 box and the 10 x 20 x 30 part.
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// Recovering a design follows the rule its open followed: a link in another folder that was not
/// read before the copy was made is read by `doc.recover` only when the caller reads every file.
#[test]
fn recovering_a_design_saved_without_linked_bodies_reads_only_the_folders_allowed() {
    let dir = folder("left-out-recover");
    let (project, elsewhere, recovery) = (dir.join("project"), dir.join("elsewhere"), dir.join("recovery"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let far = elsewhere.join("far.json");
    part(&far, 30);
    let (_, file) = saved_without_linked_bodies(&project, &far, "assembly.json");
    // Opened as the app opens it: the link outside the folder waits, and the copy is made so.
    let mut s = Session::default();
    assert_eq!(run(&mut s, "doc.open", json!({"path": file, "linked_bodies": "folder"}))["errors"], 1);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]}));
    let mut autosaver = crate::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
    assert!(autosaver.save(&s).unwrap());
    drop(autosaver);
    let entry = crate::recovery::orphans(&recovery).pop().unwrap();

    let mut held = Session::default();
    let reply = run(&mut held, "doc.recover", json!({"dir": recovery, "id": entry.id, "linked_bodies": "folder"}));
    assert_eq!(reply["errors"], 1, "{reply}");
    assert!(reply["warnings"][0].as_str().is_some_and(|w| w.contains("another folder")), "{reply}");
    // Its own boxes, 10 x 10 x 10 and 5 x 5 x 5, without the 10 x 20 x 30 part.
    assert!((volume(&mut held) - 1125.0).abs() < 1e-5);
    run(&mut held, "component.update_links", json!({}));
    assert!((volume(&mut held) - 7125.0).abs() < 1e-5);

    let mut all = Session::default();
    let reply = run(&mut all, "doc.recover", json!({"dir": recovery, "id": entry.id}));
    assert_eq!(reply["errors"], 0, "{reply}");
    assert!((volume(&mut all) - 7125.0).abs() < 1e-5);
    assert!(all.execute("doc.recover", &json!({"dir": recovery, "id": entry.id, "linked_bodies": "some"})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// The Import feature of each link in the design saved at `file`: whether the link is to a STEP
/// file, and whether its bodies are in the file.
fn bodies_in_file(file: &Path) -> Vec<(bool, bool)> {
    let doc = solidcraft_io::read_design(&std::fs::read(file).unwrap()).unwrap();
    let mut kept: Vec<(bool, bool)> = doc
        .links
        .values()
        .map(|link| match &doc.feature(link.feature).unwrap().kind {
            solidcraft_doc::FeatureKind::Import { step, records, .. } => (link.step_names.is_some(), !step.is_empty() || records.is_some()),
            _ => panic!("a link's feature is an Import"),
        })
        .collect();
    kept.sort_unstable();
    kept
}

/// A 10 mm cube at x = 100, `height` tall, exported as a STEP file at `step`.
fn step_block(step: &Path, height: u32) {
    let mut block = Session::default();
    run(&mut block, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [100,0,0]}));
    run(&mut block, "file.export", json!({"path": step}));
}

/// A save without linked bodies leaves out the bodies of a linked STEP file (Insert STEP) too,
/// and opening the design reads them from the STEP file again. A STEP file that changed while
/// the design was closed comes in with its new bodies and is listed as changed; a missing one
/// leaves its component without bodies, saying why.
#[test]
fn a_save_without_linked_bodies_leaves_out_a_linked_step_file_and_opening_reads_it() {
    let dir = folder("left-out-step");
    let source = dir.join("part.json");
    part(&source, 30);
    let step = dir.join("block.step");
    step_block(&step, 10);

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source}));
    run(&mut s, "file.insert_step", json!({"path": step}));
    assert_eq!(s.doc.links.len(), 2, "the design and the STEP file are both linked");
    let file = dir.join("assembly.json");
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved.get("warnings").is_none(), "{saved}");
    assert_eq!(bodies_in_file(&file), [(false, false), (true, false)], "both links are saved without their bodies");

    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    // The 10 x 20 x 30 part and the 10 x 10 x 10 block: 6000 + 1000 mm³.
    assert!((volume(&mut opened) - 7000.0).abs() < 1e-5);
    let listed = run(&mut opened, "component.links", json!({}));
    assert!(listed["links"].as_array().unwrap().iter().all(|l| l["changed"] != true), "{listed}");
    // Opening is no change, and saving again gives the same bytes.
    let bytes = std::fs::read(&file).unwrap();
    run(&mut opened, "file.save", json!({}));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    // Saved with the bodies again, the STEP text is back in the file.
    let mut whole = Session::default();
    run(&mut whole, "doc.open", json!({"path": file}));
    let back = dir.join("whole.json");
    run(&mut whole, "file.save", json!({"path": back, "linked_bodies": true}));
    assert_eq!(bodies_in_file(&back), [(false, true), (true, true)]);

    // The block grows to 10 x 10 x 20 while the design is closed: 6000 + 2000 mm³.
    step_block(&step, 20);
    let mut changed = Session::default();
    let reply = run(&mut changed, "doc.open", json!({"path": file}));
    assert_eq!(reply["errors"], 0, "{reply}");
    assert!(reply["warnings"].to_string().contains("STEP file changed"), "{reply}");
    assert!((volume(&mut changed) - 8000.0).abs() < 1e-5);
    let listed = run(&mut changed, "component.links", json!({}));
    assert_eq!(listed["links"].as_array().unwrap().iter().filter(|l| l["changed"] == true).count(), 1, "{listed}");

    // The STEP file is gone: its component has no bodies, and the open says why.
    std::fs::remove_file(&step).unwrap();
    let mut missing = Session::default();
    let reply = run(&mut missing, "doc.open", json!({"path": file}));
    assert_eq!(reply["errors"], 1, "{reply}");
    assert!(reply["warnings"].to_string().contains("has no bodies"), "{reply}");
    assert!((volume(&mut missing) - 6000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked STEP file that cannot be read when the design is saved keeps its bodies in the
/// file, and the save names it.
#[test]
fn a_save_without_linked_bodies_keeps_a_missing_step_files_bodies() {
    let dir = folder("left-out-step-missing");
    let step = dir.join("block.step");
    step_block(&step, 10);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    std::fs::remove_file(&step).unwrap();
    let file = dir.join("assembly.json");
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved["warnings"].to_string().contains("keeps its bodies in the file"), "{saved}");
    assert_eq!(bodies_in_file(&file), [(true, true)]);
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut opened) - 1000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// The mesh bodies a linked design brings (an STL part on a board) are left out with its solids,
/// and opening the design reads them back from the design file.
#[test]
fn a_save_without_linked_bodies_leaves_out_a_linked_designs_mesh_bodies() {
    let dir = folder("left-out-meshes");
    let (board, stl) = (dir.join("board.json"), dir.join("Chip.stl"));
    std::fs::write(&stl, super::tests::tetra_stl()).unwrap();
    let meshes = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect() };
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Board"}));
    run(&mut part, "file.insert_mesh", json!({"path": stl}));
    run(&mut part, "file.save", json!({"path": board}));
    let chip = meshes(&part);
    assert_eq!(chip.len(), 1, "{chip:?}");

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": board}));
    assert_eq!(meshes(&s), chip);
    let file = dir.join("assembly.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    let doc = solidcraft_io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let held: Vec<usize> = doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::MeshImport { meshes, .. } => Some(meshes.len()),
            _ => None,
        })
        .collect();
    assert_eq!(held, [0], "the linked design's Mesh Import feature is saved without its meshes");

    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    assert_eq!(meshes(&opened), chip);
    // The 10 x 20 x 2 board and the chip, a tetrahedron with 10 mm legs: 400 + 1000 / 6 mm³.
    assert!((volume(&mut opened) - (400.0 + 1000.0 / 6.0)).abs() < 1e-5, "{}", volume(&mut opened));
    let listed = run(&mut opened, "component.links", json!({}));
    assert!(listed["links"].as_array().unwrap().iter().all(|l| l["changed"] != true), "{listed}");
    let bytes = std::fs::read(&file).unwrap();
    run(&mut opened, "file.save", json!({}));
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "opening is no change");

    // The board loses its chip while the assembly is closed: opened, the assembly has no mesh
    // bodies and no empty Mesh Import feature left, as Update Links would leave it.
    let mut bare = Session::default();
    run(&mut bare, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Board"}));
    run(&mut bare, "file.save", json!({"path": board}));
    let mut lost = Session::default();
    assert_eq!(run(&mut lost, "doc.open", json!({"path": file}))["errors"], 0);
    assert!(meshes(&lost).is_empty(), "{:?}", meshes(&lost));
    assert!(!lost.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::MeshImport { .. })));
    assert!((volume(&mut lost) - 400.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// The folder rule of a design saved without linked bodies holds for a linked STEP file: opened
/// with `linked_bodies: "folder"`, a STEP file outside the design's folder is not read, and is
/// listed as changed until Update Links reads it.
#[test]
fn a_linked_step_file_in_another_folder_is_read_only_when_allowed() {
    let dir = folder("left-out-step-folder");
    let (parts, assembly) = (dir.join("parts"), dir.join("assembly"));
    std::fs::create_dir_all(&parts).unwrap();
    std::fs::create_dir_all(&assembly).unwrap();
    let step = parts.join("block.step");
    step_block(&step, 10);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    let file = assembly.join("assembly.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert_eq!(bodies_in_file(&file), [(true, false)]);

    let mut held = Session::default();
    let reply = run(&mut held, "doc.open", json!({"path": file, "linked_bodies": "folder"}));
    assert_eq!(reply["errors"], 1, "{reply}");
    assert!(reply["warnings"].to_string().contains("its linked STEP file is in another folder"), "{reply}");
    let listed = run(&mut held, "component.links", json!({}));
    assert_eq!(listed["links"][0]["changed"], true, "{listed}");
    run(&mut held, "component.update_links", json!({}));
    assert!((volume(&mut held) - 1000.0).abs() < 1e-5);

    let mut all = Session::default();
    assert_eq!(run(&mut all, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut all) - 1000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// A STEP file read into B-rep records (`reader: "cadmpeg"`) keeps its records in the file of a
/// design saved without linked bodies: reading the file again gives STEP text, not those records.
#[test]
fn a_save_without_linked_bodies_keeps_a_step_file_read_into_records() {
    let dir = folder("left-out-step-records");
    let step = dir.join("block.step");
    step_block(&step, 10);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step, "reader": "cadmpeg"}));
    let file = dir.join("assembly.json");
    let saved = run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert!(saved["warnings"].to_string().contains("B-rep records"), "{saved}");
    assert_eq!(bodies_in_file(&file), [(true, true)]);
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    assert!((volume(&mut opened) - 1000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// A mesh someone inserted in a linked component (an STL, not the linked design's own meshes)
/// stays in the file of a design saved without linked bodies: the design would not give it back.
#[test]
fn a_save_without_linked_bodies_keeps_a_mesh_inserted_in_a_linked_component() {
    let dir = folder("left-out-own-mesh");
    let (source, stl) = (dir.join("part.json"), dir.join("Chip.stl"));
    part(&source, 30);
    std::fs::write(&stl, super::tests::tetra_stl()).unwrap();
    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": source}))["component"].as_u64().unwrap();
    let mesh = run(&mut s, "file.insert_mesh", json!({"path": stl}))["feature"].as_u64().unwrap();
    s.doc_mut().feature_mut(mesh).unwrap().component = comp;
    s.refresh();
    let file = dir.join("assembly.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert_eq!(bodies_in_file(&file), [(false, false)], "the linked design's solids are left out");
    let doc = solidcraft_io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    assert!(
        doc.features
            .iter()
            .any(|f| f.component == comp && matches!(&f.kind, solidcraft_doc::FeatureKind::MeshImport { meshes, .. } if meshes.len() == 1)),
        "the inserted mesh keeps its triangles"
    );
    let mut opened = Session::default();
    assert_eq!(run(&mut opened, "doc.open", json!({"path": file}))["errors"], 0);
    // The 10 x 20 x 30 part and the tetrahedron with 10 mm legs: 6000 + 1000 / 6 mm³.
    assert!((volume(&mut opened) - (6000.0 + 1000.0 / 6.0)).abs() < 1e-5, "{}", volume(&mut opened));
    let _ = std::fs::remove_dir_all(dir);
}

/// A board with one 2 x 2 x 10 pin part placed twice, at x = 0 and x = `second`, as a STEP file.
fn step_board(path: &Path, second: f64) {
    use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};
    let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let pin = box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 10.0)).unwrap();
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Board".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0), "U1".into()), (1, at(second), "U2".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Pin".into(), body: &pin, color: None }],
            children: Vec::new(),
        },
    ];
    std::fs::write(path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
}

/// A flattened STEP import (`flatten: true`) builds every placement of a part placed twice in
/// the import's own component. Read again after the file changed, as an assembly saved without
/// linked bodies opens or as Update Links reads it, it still builds both: it has no components
/// below it to show a skipped placement.
#[test]
fn a_changed_flattened_step_file_keeps_every_placement_when_read_again() {
    let dir = folder("left-out-step-flat");
    let step = dir.join("board.step");
    step_board(&step, 5.0);
    let pins = |s: &Session| s.model.state().bodies.iter().filter(|b| !b.body.is_mesh()).count();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step, "flatten": true}));
    assert_eq!(pins(&s), 2);
    let file = dir.join("assembly.json");
    run(&mut s, "file.save", json!({"path": file, "linked_bodies": false}));
    assert_eq!(bodies_in_file(&file), [(true, false)]);

    // The second pin moves to x = 8: the file changed while the design was closed.
    step_board(&step, 8.0);
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": file}));
    assert_eq!(reply["errors"], 0, "{reply}");
    assert_eq!(pins(&opened), 2, "{reply}");
    // Two 2 x 2 x 10 pins.
    assert!((volume(&mut opened) - 80.0).abs() < 1e-5);

    // Update Links reads the changed file the same way.
    step_board(&step, 11.0);
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert_eq!(pins(&s), 2);
    assert!((volume(&mut s) - 80.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_physical_override_survives_a_link_update() {
    let dir = folder("override-update");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 5.0}));
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    let saved = s.doc.components.iter().find(|x| x.id == c).and_then(|x| x.physical_override);
    assert_eq!(saved.map(|o| o.mass), Some(5.0));
}

#[test]
fn a_collision_shape_survives_a_link_update() {
    let dir = folder("collision-update");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "body.collision", json!({"component": c, "shape": "box"}));
    assert!(!s.doc.collision_shapes.is_empty());
    let before = s.doc.collision_shapes.clone();
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    assert_eq!(s.doc.collision_shapes, before);
}

/// A robot's leg of 3 kg, saved: a component `Leg` with a `Shin` of 40 x 20 x 10 mm that collides as
/// a box, and a `Screw` on it that doesn't collide.
fn robot_leg(path: &Path) -> Session {
    let mut leg = Session::default();
    run(&mut leg, "component.create", json!({"name": "Leg", "activate": true}));
    run(&mut leg, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Shin"}));
    run(&mut leg, "solid.cylinder", json!({"base": [20, 10, 10], "radius": 3, "height": 5, "operation": "new", "body_name": "Screw"}));
    run(&mut leg, "component.activate", json!({"component": "root"}));
    run(&mut leg, "body.collision", json!({"body": "Shin", "shape": "box"}));
    run(&mut leg, "body.collision", json!({"body": "Screw", "shape": "none"}));
    run(&mut leg, "component.physical_override", json!({"component": "Leg", "mass": 3}));
    run(&mut leg, "file.save", json!({"path": path}));
    leg
}

/// Changes the saved leg.
fn change_leg(leg: &mut Session, command: &str, params: Value) {
    run(leg, command, params);
    run(leg, "file.save", json!({}));
}

/// The mass override (kg) of the component `name`.
fn override_kg(s: &Session, name: &str) -> Option<f64> {
    s.doc.components.iter().find(|c| c.name == name).unwrap().physical_override.map(|o| o.mass)
}

fn insert(s: &mut Session, file: &Path, structure: bool) -> u64 {
    run(s, "component.insert_design", json!({"path": file, "structure": structure}))["component"].as_u64().unwrap()
}

/// A linked part collides as in its own design, for both ways to link and through an assembly that
/// is linked itself, and the components a link keeps have their mass overrides: a robot export
/// writes the 3 kg and the box of 40 x 20 x 10 mm, and no collision for the screw.
#[test]
fn a_linked_part_keeps_its_collision_shapes_and_mass_overrides() {
    use solidcraft_doc::CollisionShape as Shape;
    let dir = folder("robot-settings");
    let file = dir.join("leg.solidcraft");
    robot_leg(&file);
    for structure in [false, true] {
        let middle_file = dir.join(format!("middle-{structure}.solidcraft"));
        let mut middle = Session::default();
        insert(&mut middle, &file, structure);
        run(&mut middle, "file.save", json!({"path": middle_file}));
        let mut top = Session::default();
        insert(&mut top, &middle_file, structure);
        for (s, which) in [(&middle, "linked"), (&top, "linked twice")] {
            assert_eq!((s.doc.collision_shape("Shin"), s.doc.collision_shape("Screw")), (Shape::Box, Shape::None), "{which}, structure {structure}");
            let robot = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &Default::default()).unwrap();
            assert_eq!(robot.xml.matches("<collision>").count(), 1, "{which}, structure {structure}: {}", robot.xml);
            assert!(robot.xml.contains("<box size=\"0.04 0.02 0.01\"/>"), "{which}, structure {structure}: {}", robot.xml);
            if structure {
                assert_eq!(override_kg(s, "Leg"), Some(3.0), "{which}");
                assert!(robot.xml.contains("<mass value=\"3\"/>"), "{which}: {}", robot.xml);
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Update Links follows the collision shapes of the linked design, for the copies made of a body
/// too, until `body.collision` sets the body in the assembly, also to what the design says then.
#[test]
fn update_links_follows_a_collision_shape_and_keeps_the_assemblys_choice() {
    use solidcraft_doc::CollisionShape as Shape;
    let dir = folder("collision-follows");
    let file = dir.join("leg.solidcraft");
    let mut leg = robot_leg(&file);
    for structure in [false, true] {
        let mut shape = |body: &str, shape: &str| change_leg(&mut leg, "body.collision", json!({"body": body, "shape": shape}));
        shape("Shin", "box");
        let mut s = Session::default();
        insert(&mut s, &file, structure);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let pattern = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Shin"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50}));
        let copies = made(&s, &pattern);
        let [copy] = &copies[..] else { panic!("{copies:?}") };
        let shapes = |s: &Session| (s.doc.collision_shape("Shin"), s.doc.collision_shape(copy));
        assert_eq!(shapes(&s), (Shape::Box, Shape::Box));
        for (says, is) in [("sphere", Shape::Sphere), ("auto", Shape::Auto), ("cylinder", Shape::Cylinder)] {
            let before = shapes(&s);
            shape("Shin", says);
            let r = run(&mut s, "component.update_links", json!({}));
            assert_eq!(r["updated"].as_array().unwrap().len(), 1, "{r}");
            assert_eq!(shapes(&s), (is, is), "structure {structure}");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(shapes(&s), before, "one undo step");
            run(&mut s, "edit.redo", json!({}));
        }
        // The same as the design says now, so only the record of it tells it from an inherited one.
        run(&mut s, "body.collision", json!({"body": "Shin", "shape": "cylinder"}));
        let assembly = dir.join(format!("assembly-{structure}.solidcraft"));
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": assembly}));
        // Twice: what the first update records must not undo the choice at the next one.
        for (says, is) in [("sphere", Shape::Sphere), ("none", Shape::None)] {
            shape("Shin", says);
            shape("Screw", says);
            run(&mut s, "component.update_links", json!({}));
            assert_eq!(s.doc.collision_shape("Shin"), Shape::Cylinder, "structure {structure}, the design says {says}");
            assert_eq!(s.doc.collision_shape("Screw"), is, "the other body still follows, structure {structure}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Update Links follows the mass override of a component the link keeps, and the opposite-hand part
/// made of it follows with it, until `component.physical_override` sets or clears it in the assembly.
#[test]
fn update_links_follows_a_mass_override_and_keeps_the_assemblys_choice() {
    let dir = folder("override-follows");
    let file = dir.join("leg.solidcraft");
    let mut leg = robot_leg(&file);
    let mut says = |mass: Value| change_leg(&mut leg, "component.physical_override", json!({"component": "Leg", "mass": mass}));
    let mut s = Session::default();
    insert(&mut s, &file, true);
    let plane = json!({"origin": [-50, 0, 0], "normal": [1, 0, 0]});
    run(&mut s, "component.mirror", json!({"components": ["Leg:1"], "plane": plane, "as": "opposite_hand"}));
    let both = |s: &Session| (override_kg(s, "Leg"), override_kg(s, "Leg (mirror)"));
    assert_eq!(both(&s), (Some(3.0), Some(3.0)));
    for mass in [Some(4.0), None, Some(2.0)] {
        let before = both(&s);
        says(json!(mass));
        let r = run(&mut s, "component.update_links", json!({}));
        assert_eq!(r["updated"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(both(&s), (mass, mass));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(both(&s), before, "one undo step");
        run(&mut s, "edit.redo", json!({}));
    }
    let linked = dir.join("linked.solidcraft");
    run(&mut s, "file.save", json!({"path": linked}));
    // Another mass, none, and the one the design gives now.
    for here in [Some(7.0), None, Some(2.0)] {
        says(json!(2.0));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": linked}));
        run(&mut s, "component.physical_override", json!({"component": "Leg", "mass": here}));
        let assembly = dir.join("assembly.solidcraft");
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": assembly}));
        for mass in [json!(5.0), Value::Null, json!(6.0)] {
            says(mass.clone());
            run(&mut s, "component.update_links", json!({}));
            assert_eq!(override_kg(&s, "Leg"), here, "stays when the design says {mass}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A link saved before links took these settings reads them from an unchanged file at the next
/// Update Links, once, and keeps the ones set by hand in the assembly.
#[test]
fn an_older_link_takes_the_robot_settings_and_keeps_the_assemblys_own() {
    use solidcraft_doc::CollisionShape as Shape;
    let dir = folder("robot-settings-legacy");
    let file = dir.join("leg.solidcraft");
    robot_leg(&file);
    for by_hand in [false, true] {
        let mut s = Session::default();
        let c = insert(&mut s, &file, true);
        // As an earlier version saved it.
        let doc = s.doc_mut();
        let link = doc.links.get_mut(&c).unwrap();
        link.inherited.iter_mut().for_each(|body| body.collision = None);
        link.tree.as_mut().unwrap().overrides = None;
        doc.collision_shapes.clear();
        doc.components.iter_mut().for_each(|c| c.physical_override = None);
        if by_hand {
            run(&mut s, "body.collision", json!({"body": "Shin", "shape": "sphere"}));
            run(&mut s, "component.physical_override", json!({"component": "Leg", "mass": 7}));
            // That version kept no record of who set them.
            let link = s.doc_mut().links.get_mut(&c).unwrap();
            link.inherited.iter_mut().for_each(|body| body.collision_set_here = false);
            link.tree.as_mut().unwrap().overrides_set_here.clear();
        }
        let assembly = dir.join(format!("assembly-{by_hand}.solidcraft"));
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": assembly}));
        let has = |s: &Session| (s.doc.collision_shape("Shin"), s.doc.collision_shape("Screw"), override_kg(s, "Leg"));
        let (shin, mass) = if by_hand { (Shape::Sphere, Some(7.0)) } else { (Shape::Auto, None) };
        assert_eq!(has(&s), (shin, Shape::Auto, mass), "opens as it was saved");
        let (shin, mass) = if by_hand { (Shape::Sphere, Some(7.0)) } else { (Shape::Box, Some(3.0)) };
        for _ in 0..2 {
            run(&mut s, "component.update_links", json!({}));
            assert_eq!(has(&s), (shin, Shape::None, mass), "set by hand: {by_hand}");
        }
        let last = run(&mut s, "component.update_links", json!({}));
        assert!(last["updated"].as_array().unwrap().is_empty(), "nothing more to take: {last}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Opening an older assembly can read a link again, with no undo step (`settle_old_links`): that
/// leaves how the assembly collides and its mass overrides to Update Links.
#[test]
fn opening_an_older_assembly_leaves_the_robot_settings_to_update_links() {
    use solidcraft_doc::CollisionShape as Shape;
    const EXPRESSION: &str = "part_number_expression";
    let dir = folder("robot-settings-open");
    let file = dir.join("leg.solidcraft");
    robot_leg(&file);
    let mut s = Session::default();
    let c = insert(&mut s, &file, true);
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    // As an earlier version saved it: neither taken, and the part's expression still on the link.
    let expression = json!("'UNIT-' + number(span, 0)");
    let doc = s.doc_mut();
    doc.collision_shapes.clear();
    doc.components.iter_mut().for_each(|c| c.physical_override = None);
    let link = doc.links.get_mut(&c).unwrap();
    link.inherited.iter_mut().for_each(|body| body.collision = None);
    link.tree.as_mut().unwrap().overrides = None;
    link.inherited_metadata.0.insert(EXPRESSION.into(), expression.clone());
    doc.components.iter_mut().find(|x| x.id == c).unwrap().metadata.0.insert(EXPRESSION.into(), expression);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": true}));

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": assembly}));
    assert!(opened.doc.links[&c].inherited_metadata.get(EXPRESSION).is_none(), "the link was read again");
    assert_eq!((opened.doc.collision_shape("Shin"), override_kg(&opened, "Leg")), (Shape::Auto, None), "as it was saved");
    run(&mut opened, "component.update_links", json!({}));
    assert_eq!((opened.doc.collision_shape("Shin"), override_kg(&opened, "Leg")), (Shape::Box, Some(3.0)), "from the same file");
    let _ = std::fs::remove_dir_all(dir);
}

/// A Hole placed on a neighbour-qualified face of a linked component (`F<id>:link:<hash1>#[…]`)
/// must survive deleting an unrelated cut elsewhere in the linked part and running
/// `component.relink` — both when deleting the cut makes the face whole again and when an
/// assembly-level cut still splits the linked face — while replacing the target face itself with
/// a new feature's face at the same coordinates still asks to reselect.
#[test]
fn hole_on_linked_qualified_face_survives_relink_when_distant_cut_deleted() {
    let dir = folder("hole-qualified-face-relink");
    let before = dir.join("beam-before.sc");
    let after = dir.join("beam-after.sc");
    let replaced = dir.join("beam-replaced.sc");

    let mut beam = Session::default();
    run(&mut beam, "solid.box", json!({"corner": [0, 0, 0], "length": 200, "width": 40, "height": 20, "body_name": "Beam"}));
    run(&mut beam, "solid.hole", json!({"position": [50, 20, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 8, "name": "PilotA"}));
    run(&mut beam, "solid.hole", json!({"position": [125, 20, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 8, "name": "PilotB"}));
    // Distant cut at x = 155..167 splits F1:+z into x = 0..155 and x = 167..200.
    run(&mut beam, "solid.box", json!({"corner": [155, -2, 12], "length": 12, "width": 44, "height": 10, "operation": "cut", "name": "DistantCut"}));
    run(&mut beam, "file.save", json!({"path": before}));

    // Delete the unrelated distant cut: F1:+z becomes whole in the linked part.
    run(&mut beam, "timeline.delete", json!({"features": ["DistantCut"]}));
    run(&mut beam, "file.save", json!({"path": after}));

    // Negative source: replace the original block with a brand-new box at the exact same
    // coordinates so the original target face stem (`F1:+z`) no longer exists.
    run(&mut beam, "timeline.delete", json!({"features": ["PilotA", "PilotB"]}));
    let box_id = beam.doc.features.first().unwrap().id;
    run(&mut beam, "timeline.delete", json!({"feature": box_id}));
    run(&mut beam, "solid.box", json!({"corner": [0, 0, 0], "length": 200, "width": 40, "height": 20, "body_name": "Beam"}));
    run(&mut beam, "file.save", json!({"path": replaced}));

    let hole_vol = std::f64::consts::PI * 9.0 * 10.0;
    let pilot_vol = 2.0 * std::f64::consts::PI * 9.0 * 8.0;

    // Case 1: deleting DistantCut makes the linked top face whole again (`F<id>:link:<hash1>`).
    // Both `"keep"` and `"sync"` relink modes must keep MountHole green.
    {
        let mut s = Session::default();
        let link = run(&mut s, "component.insert_design", json!({"path": before, "name": "Beam"}));
        let comp = link["component"].as_u64().unwrap();
        let hole_id = run(
            &mut s,
            "solid.hole",
            json!({"position": [25, 20, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "MountHole"}),
        )["feature"]
            .as_u64()
            .unwrap();
        let stored = s.doc.feature(hole_id).unwrap().face_names.clone();
        assert!(
            stored.first().is_some_and(|n| n.contains(":link:") && n.contains("#[")),
            "expected linked neighbour-qualified face name: {stored:?}"
        );
        assert_eq!(s.model.result(hole_id).and_then(|r| r.error.clone()), None);

        for mode in ["keep", "sync"] {
            run(&mut s, "component.relink", json!({"component": comp, "path": after, "names": mode}));
            let res = s.model.result(hole_id).unwrap();
            assert_eq!(res.error, None, "mode={mode}: hole must survive relink when distant cut is deleted");
            assert_eq!(res.warning, None, "mode={mode}: hole should rebuild without warning");
            let v = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let expected = 200.0 * 40.0 * 20.0 - pilot_vol - hole_vol;
            assert!((v - expected).abs() < 0.05, "mode={mode}: {v} vs {expected}");
        }

        // Negative check: when the target face stem itself disappears, MountHole must ask to reselect.
        run(&mut s, "component.relink", json!({"component": comp, "path": replaced, "names": "keep"}));
        let err = s.model.result(hole_id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(err.contains("no longer exists as it was picked; reselect it"), "{err}");
    }

    // Case 2: an assembly-level cut (`AssemblyCut`) also splits the linked face, so MountHole's
    // stored qualifier carries both `:link:` faces (inherited across both sides of AssemblyCut)
    // and the assembly cut face (`F<asm>:-x`). Deleting DistantCut and relinking leaves both
    // assembly pieces sharing inherited linked neighbours; MountHole must still resolve at its
    // pick point and survive cold reopen.
    {
        let mut s = Session::default();
        let link = run(&mut s, "component.insert_design", json!({"path": before, "name": "Beam"}));
        let comp = link["component"].as_u64().unwrap();
        let asm_cut_id = run(
            &mut s,
            "solid.box",
            json!({"corner": [90, -2, 12], "length": 10, "width": 44, "height": 10, "operation": "cut", "targets": ["Beam"], "name": "AssemblyCut"}),
        )["feature"]
            .as_u64()
            .unwrap();
        let hole_id = run(
            &mut s,
            "solid.hole",
            json!({"position": [25, 20, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "MountHole"}),
        )["feature"]
            .as_u64()
            .unwrap();
        let stored = s.doc.feature(hole_id).unwrap().face_names.clone();
        assert!(
            stored.first().is_some_and(|n| n.contains(":link:") && n.contains("#[") && n.contains(&format!("F{asm_cut_id}:"))),
            "expected linked + assembly neighbour qualifier: {stored:?}"
        );

        run(&mut s, "component.relink", json!({"component": comp, "path": after, "names": "sync"}));
        let res = s.model.result(hole_id).unwrap();
        assert_eq!(res.error, None, "hole on assembly-split linked face must survive relink");
        assert_eq!(res.warning, None);

        let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        let reopened_res = reopened.model.result(hole_id).unwrap();
        assert_eq!(reopened_res.error, None, "cold reopen must keep hole resolved");
        assert_eq!(reopened_res.warning, None);
    }

    let _ = std::fs::remove_dir_all(dir);
}

/// When `component.relink` binds an existing carried face name to an opposite/incompatible face
/// on the replacement design, `component.relink` reports the per-joint frame deviation, flags the
/// incompatible re-binding in `joint_errors` and `warnings`, and reports the moved occurrence.
#[test]
fn relink_reports_incompatible_face_rebinding_and_occurrence_displacement() {
    let dir = folder("relink-incompatible-face");
    let frame_v1 = dir.join("base_frame_v1.sc");
    let frame_v2 = dir.join("base_frame_v2.sc");
    let slide = dir.join("slide_block.sc");

    let mut v1 = Session::default();
    run(&mut v1, "solid.box", json!({"length": 100, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "BaseFrame"}));
    run(&mut v1, "file.save", json!({"path": frame_v1}));

    // Same box history rotated 180 deg around Z at its centre so the carried face name that was
    // the +X end face (normal +X, x = 100) lands on the -X end face (normal -X, x = 0).
    let mut v2 = Session::default();
    run(&mut v2, "solid.box", json!({"length": 100, "width": 40, "height": 22, "corner": [0, 0, 0], "body_name": "BaseFrame"}));
    run(&mut v2, "solid.move", json!({"bodies": ["BaseFrame"], "axis": [0, 0, 1], "angle": "180 deg", "origin": [50, 20, 0]}));
    run(&mut v2, "file.save", json!({"path": frame_v2}));

    let mut blk = Session::default();
    run(&mut blk, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "SlideBlock"}));
    run(&mut blk, "file.save", json!({"path": slide}));

    let mut asm = Session::default();
    let frame = run(&mut asm, "component.insert_design", json!({"path": frame_v1, "name": "BaseFrame"}));
    let frame_comp = frame["component"].as_u64().unwrap();
    let frame_occ = frame["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": frame_occ, "grounded": true}));

    let block = run(&mut asm, "component.insert_design", json!({"path": slide, "name": "SlideBlock"}));
    let block_occ = block["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": block_occ, "grounded": false}));

    let created = run(
        &mut asm,
        "joint.create",
        json!({
            "name": "EndJoint",
            "type": "rigid",
            "a": {"occurrence": frame_occ, "face": [100, 20, 10]},
            "b": {"occurrence": block_occ, "face": [0, 10, 10]}
        }),
    );
    assert_eq!(created["errors"], json!([]), "{created}");

    let result = run(&mut asm, "component.relink", json!({"component": frame_comp, "path": frame_v2}));
    assert_eq!(result["geometry_changed"], true, "{result}");

    let devs = result["joint_deviations"].as_array().unwrap();
    let dev = devs.iter().find(|d| d["name"] == "EndJoint").unwrap_or_else(|| panic!("expected EndJoint deviation: {result}"));
    assert_eq!(dev["side"], "a", "{dev}");
    assert!(dev["face"].as_str().is_some_and(|f| f.contains(":link:")), "{dev}");
    assert!(dev["origin_shift_mm"].as_f64().unwrap() > 99.0, "{dev}");
    assert!(dev["normal_angle_deg"].as_f64().unwrap() > 179.0, "{dev}");
    assert_eq!(dev["incompatible"], true, "{dev}");

    let errs = result["joint_errors"].as_array().unwrap();
    assert!(errs.iter().any(|e| e["name"] == "EndJoint" && e["why"].as_str().is_some_and(|w| w.contains("incompatible face"))), "{result}");

    let moved = result["moved_occurrences"].as_array().unwrap();
    let occ = moved.iter().find(|m| m["occurrence"] == block_occ).unwrap_or_else(|| panic!("expected moved SlideBlock: {result}"));
    assert!(occ["translation_mm"].as_f64().unwrap() > 50.0, "{occ}");
    assert!(occ["rotation_deg"].as_f64().unwrap() > 179.0, "{occ}");

    let warnings = result["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("EndJoint") && s.contains("incompatible face"))), "{result}");
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("SlideBlock") && s.contains("moved by"))), "{result}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A legitimate resize that shifts a mated face parallel to itself reports the deviation and
/// occurrence move without flagging an incompatible face error.
#[test]
fn relink_reports_mild_face_shift_without_flagging_incompatible() {
    let dir = folder("relink-mild-shift");
    let plate_short = dir.join("mount_plate_short.sc");
    let plate_tall = dir.join("mount_plate_tall.sc");
    let cap_file = dir.join("cap_block.sc");

    part(&plate_short, 30);
    part(&plate_tall, 45);
    part(&cap_file, 10);

    let mut asm = Session::default();
    let plate = run(&mut asm, "component.insert_design", json!({"path": plate_short, "name": "MountPlate"}));
    let plate_comp = plate["component"].as_u64().unwrap();
    let plate_occ = plate["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": plate_occ, "grounded": true}));

    let cap = run(&mut asm, "component.insert_design", json!({"path": cap_file, "name": "CapBlock"}));
    let cap_occ = cap["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": cap_occ, "grounded": false}));

    let created = run(
        &mut asm,
        "joint.create",
        json!({
            "name": "TopMount",
            "type": "rigid",
            "a": {"occurrence": plate_occ, "face": [5, 10, 30]},
            "b": {"occurrence": cap_occ, "face": [5, 10, 0]}
        }),
    );
    assert_eq!(created["errors"], json!([]), "{created}");

    let result = run(&mut asm, "component.relink", json!({"component": plate_comp, "path": plate_tall}));
    assert_eq!(result["joint_errors"], json!([]), "{result}");
    assert_eq!(result["joint_conflicts"], json!([]), "{result}");

    let devs = result["joint_deviations"].as_array().unwrap();
    let dev = devs.iter().find(|d| d["name"] == "TopMount").unwrap_or_else(|| panic!("expected TopMount deviation: {result}"));
    assert!((dev["origin_shift_mm"].as_f64().unwrap() - 15.0).abs() < 1e-3, "{dev}");
    assert!(dev["normal_angle_deg"].as_f64().unwrap() < 1e-3, "{dev}");
    assert_eq!(dev["incompatible"], false, "{dev}");

    let moved = result["moved_occurrences"].as_array().unwrap();
    let occ = moved.iter().find(|m| m["occurrence"] == cap_occ).unwrap_or_else(|| panic!("expected moved CapBlock: {result}"));
    assert!((occ["translation_mm"].as_f64().unwrap() - 15.0).abs() < 1e-3, "{occ}");
    assert!(occ["rotation_deg"].as_f64().unwrap() < 1e-3, "{occ}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Single-placement relink must not silently re-bind a joint face via geometric proximity onto an
/// opposite-normal face sitting on the same plane.
#[test]
fn relink_placement_refuses_incompatible_face_fallback() {
    let dir = folder("relink-placement-opposite-face");
    let block_v1 = dir.join("mount_block_v1.sc");
    let block_v2 = dir.join("mount_block_v2.sc");
    let cap_file = dir.join("cap_block.sc");

    let mut v1 = Session::default();
    run(&mut v1, "solid.box", json!({"length": 100, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "MountBlock"}));
    run(&mut v1, "file.save", json!({"path": block_v1}));

    // Shifted up by 20 mm so its bottom (-Z) face lies on z = 20 where v1's top (+Z) face was.
    let mut v2 = Session::default();
    run(&mut v2, "solid.box", json!({"length": 100, "width": 40, "height": 20, "corner": [0, 0, 20], "body_name": "MountBlock"}));
    run(&mut v2, "file.save", json!({"path": block_v2}));

    part(&cap_file, 10);

    let mut asm = Session::default();
    let inserted = run(&mut asm, "component.insert_design", json!({"path": block_v1, "name": "MountBlock"}));
    let comp = inserted["component"].as_u64().unwrap();
    let first = inserted["occurrence"].as_u64().unwrap();
    let second = run(&mut asm, "occurrence.copy", json!({"occurrence": first, "translate": [200, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": second, "grounded": true}));

    let cap = run(&mut asm, "component.insert_design", json!({"path": cap_file, "name": "CapBlock"}));
    let cap_occ = cap["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": cap_occ, "grounded": false}));

    let created = run(
        &mut asm,
        "joint.create",
        json!({
            "name": "TopSeat",
            "type": "rigid",
            "a": {"occurrence": second, "face": [250, 20, 20]},
            "b": {"occurrence": cap_occ, "face": [5, 10, 0]}
        }),
    );
    assert_eq!(created["errors"], json!([]), "{created}");

    let result = run(&mut asm, "component.relink", json!({"component": comp, "occurrence": second, "path": block_v2}));
    let errs = result["joint_errors"].as_array().unwrap();
    assert!(
        errs.iter().any(|e| e["name"] == "TopSeat" && e["why"].as_str().is_some_and(|w| w.contains("no longer exists"))),
        "expected TopSeat to fail instead of rebinding to opposite-normal face: {result}"
    );
    assert_eq!(result["moved_occurrences"], json!([]), "failed joint must not move CapBlock: {result}");
    let _ = std::fs::remove_dir_all(dir);
}

/// #22615: A between-two-faces midplane joint origin with a hole-circle snap keeps its persistent
/// face names across `component.relink` and automatically re-centers the joined shaft when the
/// relinked part's wall spacing changes.
#[test]
fn between_faces_midplane_origin_survives_component_relink() {
    let dir = folder("between-faces-midplane-relink");
    let clevis_v1 = dir.join("clevis_v1.sc");
    let clevis_v2 = dir.join("clevis_v2.sc");

    let save_clevis = |path: &Path, upper_z: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "LowerEar"}));
        run(&mut s, "solid.hole", json!({"position": [16, 20, 5], "diameter": 8}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, upper_z], "body_name": "UpperEar"}));
        run(&mut s, "file.save", json!({"path": path}));
    };
    save_clevis(&clevis_v1, 25.0);
    save_clevis(&clevis_v2, 35.0);

    let mut asm = Session::default();
    let inserted = run(&mut asm, "component.insert_design", json!({"path": clevis_v1, "name": "Clevis"}));
    let comp = inserted["component"].as_u64().unwrap();
    let clevis_occ = inserted["occurrence"].as_u64().unwrap();
    run(&mut asm, "occurrence.ground", json!({"occurrence": clevis_occ, "grounded": true}));

    run(&mut asm, "component.create", json!({"name": "Pin"}));
    run(&mut asm, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 4, "height": 16, "body_name": "Pin"}));
    run(&mut asm, "component.activate", json!({"component": "root"}));
    let pin_occ = asm.doc.occurrences.iter().find(|o| o.name.starts_with("Pin")).unwrap().id;

    let created = run(
        &mut asm,
        "joint.create",
        json!({
            "name": "CenterPin",
            "type": "revolute",
            "a": {"occurrence": clevis_occ, "faces": [[2, 2, 5], [2, 2, 25]], "snap": {"circle": [20, 20, 2.5]}},
            "b": {"occurrence": pin_occ, "faces": [[0, 0, 0], [0, 0, 16]], "snap": {"circle": [4, 0, 8]}},
        }),
    );
    assert_eq!(created["errors"], json!([]), "{created}");

    let pin_mid = |s: &Session| {
        let t = solidcraft_doc::joints::occurrence_world(&s.doc, pin_occ);
        solidcraft_doc::apply_point(&t, cad_values::Vec3::new(0.0, 0.0, 8.0))
    };
    let before = pin_mid(&asm);
    assert!((before.x - 16.0).abs() < 1e-6 && (before.y - 20.0).abs() < 1e-6 && (before.z - 15.0).abs() < 1e-6, "{before:?}");

    let relink = run(&mut asm, "component.relink", json!({"component": comp, "path": clevis_v2}));
    assert_eq!(relink["joint_errors"], json!([]), "{relink}");
    let after = pin_mid(&asm);
    assert!((after.x - 16.0).abs() < 1e-6 && (after.y - 20.0).abs() < 1e-6 && (after.z - 20.0).abs() < 1e-6, "{after:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn link_status_ignores_cache_only_resaves_and_detects_design_edits() {
    let dir = folder("cache-only-resave");
    let source = dir.join("source.sc");
    let assembly = dir.join("assembly.sc");
    part(&source, 10);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source}));
    run(&mut s, "file.save", json!({"path": assembly}));
    let changed = |session: &mut Session| run(session, "component.links", json!({}))["links"][0]["changed"].clone();
    assert_eq!(changed(&mut s), false);

    let cached = std::fs::read(&source).unwrap();
    let mut opened_source = Session::default();
    run(&mut opened_source, "doc.open", json!({"path": source}));
    run(&mut opened_source, "file.save", json!({"cache": false}));
    let uncached = std::fs::read(&source).unwrap();
    assert_ne!(cached, uncached, "the cache toggle must change the saved container");
    assert_eq!(
        solidcraft_io::write_design(&solidcraft_io::read_design(&cached).unwrap()).unwrap(),
        solidcraft_io::write_design(&solidcraft_io::read_design(&uncached).unwrap()).unwrap(),
        "the cache toggle must preserve the design"
    );
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": assembly}));
    assert_eq!(changed(&mut reopened), false);

    part(&source, 20);
    assert_eq!(changed(&mut reopened), true);
    assert_eq!(run(&mut reopened, "component.update_links", json!({}))["updated"], json!(["source"]));
    assert_eq!(changed(&mut reopened), false);
    let _ = std::fs::remove_dir_all(dir);
}

/// A links to B. C links to A. All three files are initially acyclic.
fn link_chain(dir: &Path) -> (Session, Value) {
    let (a, b, c) = (dir.join("a.sc"), dir.join("b.sc"), dir.join("c.sc"));
    part(&b, 10);
    let mut assembly = Session::default();
    let b_component = run(&mut assembly, "component.insert_design", json!({"path": b}))["component"].clone();
    run(&mut assembly, "file.save", json!({"path": a}));
    let mut outer = Session::default();
    run(&mut outer, "component.insert_design", json!({"path": a}));
    run(&mut outer, "file.save", json!({"path": c}));
    (assembly, b_component)
}

fn names_link_cycle(message: &str, files: &[&str]) -> bool {
    let mentions_cycle =
        message.to_ascii_lowercase().split(|ch: char| !ch.is_ascii_alphabetic()).any(|word| matches!(word, "cycle" | "cyclic" | "circular"));
    let chain = message.replace('→', "->");
    let paths: Vec<_> = chain.split("->").collect();
    mentions_cycle
        && paths.windows(files.len() + 1).any(|route| {
            // Any rotation of the same closed chain is an equivalent diagnostic.
            (0..files.len()).any(|start| {
                route.iter().zip(files.iter().cycle().skip(start)).all(|(path, file)| {
                    path.trim_end_matches(|ch: char| ch.is_whitespace() || matches!(ch, '`' | '"' | '\'' | ')' | ']' | '.')).ends_with(file)
                })
            })
        })
}

#[test]
fn inserting_a_design_refuses_a_transitive_link_cycle() {
    let dir = folder("insert-transitive");
    link_chain(&dir);
    let mut leaf = Session::default();
    run(&mut leaf, "doc.open", json!({"path": dir.join("b.sc")}));
    let before = leaf.doc.to_json();
    let undo = leaf.undo.len();
    // The proposed B → C edge closes B → C → A → B.
    let error = leaf.execute("component.insert_design", &json!({"path": dir.join("c.sc"), "reuse": true})).unwrap_err().to_string();
    assert!(names_link_cycle(&error, &["a.sc", "b.sc", "c.sc"]), "{error}");
    assert_eq!(leaf.doc.to_json(), before);
    assert_eq!(leaf.undo.len(), undo);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn inserting_a_design_refuses_a_transitive_cycle_through_a_path_alias() {
    let dir = folder("insert-transitive-alias");
    let original_dir = dir.join("original");
    let alias_dir = dir.join("alias");
    std::fs::create_dir_all(&original_dir).unwrap();
    std::fs::create_dir_all(&alias_dir).unwrap();
    let a = original_dir.join("a.sc");
    let a_alias = alias_dir.join("a.sc");
    let b = dir.join("b.sc");
    part(&a, 10);
    std::os::unix::fs::symlink(&a, &a_alias).unwrap();

    let mut source = Session::default();
    run(&mut source, "component.insert_design", json!({"path": a_alias}));
    run(&mut source, "file.save", json!({"path": b}));
    let mut destination = Session::default();
    run(&mut destination, "doc.open", json!({"path": a}));
    let before = destination.doc.to_json();
    let undo = destination.undo.len();

    // From either directory, ../b.sc is the same design. It already links to A's alias.
    let error = destination.execute("component.insert_design", &json!({"path": b})).unwrap_err().to_string();
    assert!(names_link_cycle(&error, &["a.sc", "b.sc"]), "{error}");
    assert_eq!(destination.doc.to_json(), before);
    assert_eq!(destination.undo.len(), undo);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relinking_refuses_a_link_cycle_without_replacing_the_source() {
    let dir = folder("relink-transitive");
    let (mut assembly, b_component) = link_chain(&dir);
    let before = assembly.doc.to_json();
    let undo = assembly.undo.len();
    // Replacing A → B with A → C would leave C → A in place.
    let error = assembly.execute("component.relink", &json!({"component": b_component, "path": dir.join("c.sc")})).unwrap_err().to_string();
    assert!(names_link_cycle(&error, &["a.sc", "c.sc"]), "{error}");
    assert_eq!(assembly.doc.to_json(), before);
    assert_eq!(assembly.undo.len(), undo);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn updating_refuses_a_cycle_introduced_while_the_assembly_is_open() {
    let dir = folder("update-transitive");
    let (mut assembly, b_component) = link_chain(&dir);
    let before = assembly.doc.to_json();
    let undo = assembly.undo.len();
    // Simulate an external change to B. Its replacement has the relative link to A from C.
    std::fs::copy(dir.join("c.sc"), dir.join("b.sc")).unwrap();
    let error = assembly.execute("component.update_links", &json!({"component": b_component})).unwrap_err().to_string();
    assert!(names_link_cycle(&error, &["a.sc", "b.sc"]), "{error}");
    assert_eq!(assembly.doc.to_json(), before);
    assert_eq!(assembly.undo.len(), undo);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn opening_a_saved_cyclic_design_warns_and_keeps_its_cached_bodies() {
    let dir = folder("open-transitive");
    link_chain(&dir);
    // Reproduce a cycle already present on disk, without asking a command to create one.
    std::fs::copy(dir.join("c.sc"), dir.join("b.sc")).unwrap();
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": dir.join("a.sc")}));
    assert!(
        reply["warnings"]
            .as_array()
            .is_some_and(|warnings| warnings.iter().filter_map(Value::as_str).any(|warning| names_link_cycle(warning, &["a.sc", "b.sc"]))),
        "{reply}"
    );
    assert!((volume(&mut opened) - 2000.0).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn updating_a_list_keeps_the_cyclic_link_and_updates_the_valid_link() {
    let dir = folder("update-list-transitive");
    let (mut assembly, b_component) = link_chain(&dir);
    let valid = dir.join("valid.sc");
    part(&valid, 10);
    let valid_component = run(&mut assembly, "component.insert_design", json!({"path": valid, "translate": [20,0,0]}))["component"].clone();
    let b_key = b_component.as_u64().unwrap();
    let before = assembly.doc.links[&b_key].clone();
    std::fs::copy(dir.join("c.sc"), dir.join("b.sc")).unwrap();
    part(&valid, 20);

    let reply = run(&mut assembly, "component.update_links", json!({"components": [b_component, valid_component]}));
    assert_eq!(reply["updated"], json!(["valid"]), "{reply}");
    assert_eq!(reply["failed"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(reply["failed"][0]["component"], b_component, "{reply}");
    let reason = reply["failed"][0]["error"].as_str().unwrap();
    assert!(names_link_cycle(reason, &["a.sc", "b.sc"]), "{reply}");
    assert_eq!(assembly.doc.links.get(&b_key), Some(&before));
    assert!((volume(&mut assembly) - 6000.0).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reusing_a_linked_definition_refuses_a_cycle_introduced_in_its_source() {
    let dir = folder("reuse-transitive");
    let (mut assembly, _) = link_chain(&dir);
    let occurrences = assembly.doc.occurrences.len();
    let undo = assembly.undo.len();
    let source = dir.join("b.sc");
    std::fs::copy(dir.join("c.sc"), &source).unwrap();

    let error = assembly.execute("component.insert_design", &json!({"path": source, "reuse": true})).unwrap_err().to_string();
    assert!(names_link_cycle(&error, &["a.sc", "b.sc"]), "{error}");
    assert_eq!(assembly.doc.occurrences.len(), occurrences);
    assert_eq!(assembly.undo.len(), undo);
    let _ = std::fs::remove_dir_all(dir);
}

fn without_design_format(bytes: &[u8]) -> Vec<u8> {
    let mut value: Value = serde_json::from_slice(bytes).unwrap();
    let fields = value.as_object_mut().unwrap();
    fields.remove("format");
    fields.remove("format_pending");
    serde_json::to_vec(&value).unwrap()
}

fn damage_unused_blob(bytes: Vec<u8>) -> Vec<u8> {
    use std::io::{Cursor, Write};

    // Leave the ZIP headers and CRC untouched so a reader using the blob sees a bad checksum.
    let marker = b"unused payload to damage after writing the ZIP";
    let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("blobs/unused.bin", options).unwrap();
    zip.write_all(marker).unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    let offset = bytes.windows(marker.len()).position(|window| window == marker).unwrap();
    bytes[offset] ^= 1;
    bytes
}

fn replace_with_fallback_source(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    let bytes = if path.extension().unwrap() == "json" { without_design_format(&bytes) } else { damage_unused_blob(bytes) };
    solidcraft_io::read_design(&bytes).unwrap();
    let digest = solidcraft_doc::DesignLink::file_digest(&bytes);
    std::fs::write(path, bytes).unwrap();
    digest
}

fn assert_fallback_link(s: &mut Session, component: u64, digest: &str) {
    assert_eq!(s.doc.links[&component].file_sha256.as_deref(), Some(digest));
    assert_eq!(run(s, "component.links", json!({}))["links"][0]["changed"], false);
    assert!((volume(s) - 4000.0).abs() < 1e-6);
}

fn assert_insert_fingerprint_fallback(name: &str) {
    let dir = folder(name);
    let source = dir.join(name);
    part(&source, 20);
    let digest = replace_with_fallback_source(&source);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": source}))["component"].as_u64().unwrap();
    assert_fallback_link(&mut s, component, &digest);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn insert_design_uses_a_whole_file_digest_for_untagged_json() {
    assert_insert_fingerprint_fallback("insert-untagged.json");
}

#[test]
fn insert_design_uses_a_whole_file_digest_for_a_damaged_unused_blob() {
    assert_insert_fingerprint_fallback("insert-damaged.sc");
}

fn assert_update_fingerprint_fallback(name: &str) {
    let dir = folder(name);
    let source = dir.join(name);
    part(&source, 10);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": source}))["component"].as_u64().unwrap();
    part(&source, 20);
    let digest = replace_with_fallback_source(&source);
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], true);
    let reply = run(&mut s, "component.update_links", json!({"component": component}));
    assert_eq!(reply["updated"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_fallback_link(&mut s, component, &digest);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn update_links_uses_a_whole_file_digest_for_untagged_json() {
    assert_update_fingerprint_fallback("update-untagged.json");
}

#[test]
fn update_links_uses_a_whole_file_digest_for_a_damaged_unused_blob() {
    assert_update_fingerprint_fallback("update-damaged.sc");
}

fn assert_relink_fingerprint_fallback(name: &str) {
    let dir = folder(name);
    let previous = dir.join("previous.sc");
    part(&previous, 10);
    let source = dir.join(name);
    part(&source, 20);
    let digest = replace_with_fallback_source(&source);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": previous}))["component"].as_u64().unwrap();
    run(&mut s, "component.relink", json!({"component": component, "path": source}));
    assert_fallback_link(&mut s, component, &digest);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_uses_a_whole_file_digest_for_untagged_json() {
    assert_relink_fingerprint_fallback("relink-untagged.json");
}

#[test]
fn relink_uses_a_whole_file_digest_for_a_damaged_unused_blob() {
    assert_relink_fingerprint_fallback("relink-damaged.sc");
}

#[test]
fn cycle_walk_follows_links_in_untagged_json_dependencies() {
    let dir = folder("untagged-link-cycle");
    let (assembly, _) = link_chain(&dir);
    let untagged = without_design_format(&solidcraft_io::write_design(&assembly.doc).unwrap());
    assert_eq!(solidcraft_io::read_design(&untagged).unwrap().links.len(), 1);
    std::fs::write(dir.join("a.sc"), untagged).unwrap();

    let mut leaf = Session::default();
    run(&mut leaf, "doc.open", json!({"path": dir.join("b.sc")}));
    let error = leaf.execute("component.insert_design", &json!({"path": dir.join("c.sc")})).unwrap_err();
    assert!(matches!(error, crate::EngineError::LinkCycle { .. }), "{error}");
    assert!(names_link_cycle(&error.to_string(), &["a.sc", "b.sc", "c.sc"]), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_long_acyclic_link_graph_opens_and_can_be_inserted() {
    let dir = folder("long-link-chain");
    let source = dir.join("source.sc");
    part(&source, 10);
    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path": source}));
    let entry = dir.join("entry.sc");
    run(&mut assembly, "file.save", json!({"path": entry}));
    let mut doc = (*assembly.doc).clone();
    doc.links.values_mut().next().unwrap().path = "node0.sc".into();
    std::fs::write(&entry, solidcraft_io::write_design(&doc).unwrap()).unwrap();

    // The descendants need only link metadata. The entry retains the real body's snapshot.
    let mut node = solidcraft_doc::Document::new("Dependency");
    for i in 0..4_097 {
        if i < 4_096 {
            node.links.insert(1, solidcraft_doc::DesignLink { path: format!("node{}.sc", i + 1), ..Default::default() });
        } else {
            node.links.clear();
        }
        std::fs::write(dir.join(format!("node{i}.sc")), solidcraft_io::write_design(&node).unwrap()).unwrap();
    }

    let mut opened = Session::default();
    let open = run(&mut opened, "doc.open", json!({"path": entry}));
    let mut top = Session::default();
    let insert = top.execute("component.insert_design", &json!({"path": entry}));
    assert!(open["link_warning"].is_null() && insert.is_ok(), "open replied {open}; insert returned {insert:?}");
    assert!((volume(&mut top) - 2000.0).abs() < 1e-6);
    // A loop at the far end, node4095 <-> node4096, does not pass through the unsaved session
    // the entry is linked into: nothing can link back to a design that has no file, so the new
    // edge closes no loop and the insert is valid. Opening the entry still warns about the loop.
    node.links.insert(1, solidcraft_doc::DesignLink { path: "node4095.sc".into(), ..Default::default() });
    std::fs::write(dir.join("node4096.sc"), solidcraft_io::write_design(&node).unwrap()).unwrap();
    let inserted = Session::default().execute("component.insert_design", &json!({"path": entry}));
    assert!(inserted.is_ok(), "{}", inserted.unwrap_err());
    let reopened = run(&mut Session::default(), "doc.open", json!({"path": entry}));
    let warning = reopened["link_warning"].as_str().unwrap_or_default();
    assert!(names_link_cycle(warning, &["node4095.sc", "node4096.sc"]), "{reopened}");
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_filing_cycle(error: crate::EngineError) {
    assert!(matches!(error, crate::EngineError::LinkCycle { .. }), "{error}");
    assert!(names_link_cycle(&error.to_string(), &["a.sc", "b.sc"]), "{error}");
}

fn assert_save_as_preserves_session_on_link_cycle(dir: &Path, destination: &Path) {
    let original = dir.join("c.sc");
    let original_bytes = std::fs::read(&original).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": original}));
    let before = s.doc.to_json();
    let path = s.path.clone();
    let undo = s.undo.len();
    let error = s.execute("file.save_as", &json!({"path": destination})).unwrap_err();
    assert_filing_cycle(error);
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.path, path);
    assert_eq!(s.undo.len(), undo);
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
    assert!(!destination.exists());
    assert!(!dir.join("b.sc").exists());
}

#[test]
fn save_as_refuses_to_close_a_link_cycle_without_changing_the_session_or_disk() {
    let dir = folder("save-as-link-cycle");
    link_chain(&dir);
    let destination = dir.join("b.sc");
    std::fs::remove_file(&destination).unwrap();
    assert_save_as_preserves_session_on_link_cycle(&dir, &destination);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn save_as_refuses_a_link_cycle_at_a_missing_destination_through_a_directory_alias() {
    let dir = folder("save-as-directory-alias-link-cycle");
    let target_dir = dir.join("project");
    let alias_dir = dir.join("alias");
    std::fs::create_dir_all(&target_dir).unwrap();
    link_chain(&target_dir);
    std::fs::remove_file(target_dir.join("b.sc")).unwrap();
    std::os::unix::fs::symlink(&target_dir, &alias_dir).unwrap();

    assert_save_as_preserves_session_on_link_cycle(&target_dir, &alias_dir.join("b.sc"));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn save_as_refuses_a_link_cycle_at_the_missing_target_of_a_symbolic_link() {
    let dir = folder("save-as-dangling-link-cycle");
    link_chain(&dir);
    std::fs::remove_file(dir.join("b.sc")).unwrap();
    let alias_dir = dir.join("alias");
    std::fs::create_dir_all(&alias_dir).unwrap();
    let alias = alias_dir.join("b.sc");
    let target = Path::new("../b.sc");
    std::os::unix::fs::symlink(target, &alias).unwrap();

    assert_save_as_preserves_session_on_link_cycle(&dir, &alias);
    assert_eq!(std::fs::read_link(alias).unwrap(), target);
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_transfer_preserves_files_on_link_cycle(command: &str, case: &str) {
    let dir = folder(case);
    link_chain(&dir);
    let (original, destination) = (dir.join("c.sc"), dir.join("b.sc"));
    std::fs::remove_file(&destination).unwrap();
    let original_bytes = std::fs::read(&original).unwrap();
    let error = Session::default().execute(command, &json!({"path": original, "destination": destination})).unwrap_err();
    assert_filing_cycle(error);
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
    assert!(!destination.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn move_refuses_to_close_a_link_cycle_without_removing_the_source() {
    assert_transfer_preserves_files_on_link_cycle("file.move", "move-link-cycle");
}

#[test]
fn copy_refuses_to_close_a_link_cycle_without_creating_the_destination() {
    assert_transfer_preserves_files_on_link_cycle("file.copy", "copy-link-cycle");
}

/// Saves `design` with a link to each of `links` (a file name, kept as written), by hand: linking
/// into a loop is refused, so the files the loop is built from are written, not inserted.
fn design_linking(path: &Path, links: &[&str]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0]}));
    let mut doc = (*s.doc).clone();
    for (id, link) in (1u64..).zip(links) {
        doc.links.insert(id, solidcraft_doc::DesignLink { path: (*link).into(), feature: 1, ..Default::default() });
    }
    std::fs::write(path, solidcraft_io::write_design(&doc).unwrap()).unwrap();
}

/// B links C and C links B, both saved: a loop on disk below B.
fn loop_below_b(dir: &Path) -> PathBuf {
    design_linking(&dir.join("b.sc"), &["c.sc"]);
    design_linking(&dir.join("c.sc"), &["b.sc"]);
    dir.join("b.sc")
}

#[test]
fn a_loop_below_b_does_not_block_linking_b_into_an_unrelated_design() {
    let dir = folder("loop-below-insert");
    let b = loop_below_b(&dir);
    let a = dir.join("a.sc");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0]}));
    run(&mut s, "file.save", json!({"path": a}));
    // A has no links, so the new edge A -> B closes no loop: B never reaches A.
    let inserted = s.execute("component.insert_design", &json!({"path": b}));
    assert!(inserted.is_ok(), "{}", inserted.unwrap_err());
    assert_eq!(s.doc.links.len(), 1);
    // An unsaved session has nothing that could link to it.
    let fresh = Session::default().execute("component.insert_design", &json!({"path": b}));
    assert!(fresh.is_ok(), "{}", fresh.unwrap_err());
    // A loop through the target still refuses: C is linked from B and links B.
    let mut in_loop = Session::default();
    run(&mut in_loop, "doc.open", json!({"path": dir.join("c.sc")}));
    let error = in_loop.execute("component.insert_design", &json!({"path": b})).unwrap_err();
    assert!(matches!(error, crate::EngineError::LinkCycle { .. }), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn save_as_and_copy_of_a_design_linking_into_a_loop_are_not_refused() {
    let dir = folder("loop-below-save-as");
    loop_below_b(&dir);
    let x = dir.join("x.sc");
    design_linking(&x, &["b.sc"]);
    let mut open = Session::default();
    let opened = run(&mut open, "doc.open", json!({"path": x}));
    assert!(opened["link_warning"].is_string(), "{opened}");
    let (y, z) = (dir.join("y.sc"), dir.join("z.sc"));
    let saved = open.execute("file.save_as", &json!({"path": y}));
    assert!(saved.is_ok(), "{}", saved.unwrap_err());
    let copied = Session::default().execute("file.copy", &json!({"path": x, "destination": z}));
    assert!(copied.is_ok(), "{}", copied.unwrap_err());
    for file in [&y, &z] {
        let doc = solidcraft_io::read_design(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(doc.links.len(), 1, "{}", file.display());
    }
    // Writing into the loop itself is still refused: C -> B -> C.
    let error = Session::default().execute("file.copy", &json!({"path": x, "destination": dir.join("c.sc")}));
    assert!(error.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_loop_past_the_edge_limit_is_never_silent_on_insert_or_open() {
    let dir = folder("loop-past-limit");
    let (a, b) = (dir.join("a.sc"), dir.join("b.sc"));
    // B: 65,537 links to a missing file (one past the walk limit), then a link back to A.
    let mut bs = Session::default();
    run(&mut bs, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [0, 0, 0]}));
    let mut doc = (*bs.doc).clone();
    for id in 0..=65_536u64 {
        doc.links.insert(id, solidcraft_doc::DesignLink { path: "missing.sc".into(), feature: 1, ..Default::default() });
    }
    doc.links.insert(65_537, solidcraft_doc::DesignLink { path: "a.sc".into(), feature: 1, ..Default::default() });
    std::fs::write(&b, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
    part(&a, 10);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": a}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": b}));
    let warnings = inserted["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("b.sc") && w.contains("reached its limit"))), "{inserted}");
    run(&mut s, "file.save", json!({}));
    let reopened = run(&mut Session::default(), "doc.open", json!({"path": a}));
    assert!(reopened["link_warning"].as_str().is_some_and(|w| w.contains("a.sc") && w.contains("reached its limit")), "{reopened}");
    let _ = std::fs::remove_dir_all(dir);
}

fn transfer_with_missing_links(command: &str, filename: &str, link_count: u64) -> Value {
    let dir = folder(&format!("{command}-{filename}-{link_count}"));
    let source = dir.join("assembly.sc");
    let destination = dir.join(filename);
    let mut assembly = solidcraft_doc::Document::new("Assembly");
    assembly.links =
        (1..=link_count).map(|id| (id, solidcraft_doc::DesignLink { path: "Missing.sc".into(), feature: 1, ..Default::default() })).collect();
    let bytes = solidcraft_io::write_design(&assembly).unwrap();
    std::fs::write(&source, &bytes).unwrap();

    let reply = Session::default().execute(command, &json!({"path": source, "destination": destination}));
    let source_exists = source.exists();
    let copied = std::fs::read(&destination);
    let _ = std::fs::remove_dir_all(dir);

    assert_eq!(source_exists, command == "file.copy");
    assert_eq!(copied.unwrap(), bytes);
    reply.unwrap()
}

#[test]
fn copy_names_the_destination_in_the_headless_link_check_warning() {
    let reply = transfer_with_missing_links("file.copy", "copy.sc", 65_537);
    assert_eq!(
        reply["warnings"],
        json!(["The link check for copy.sc reached its limit. No cycle was found in the links checked. You can continue using the design."])
    );
}

#[test]
fn move_names_the_destination_in_the_headless_link_check_warning() {
    let reply = transfer_with_missing_links("file.move", "moved.sc", 65_537);
    assert_eq!(
        reply["warnings"],
        json!(["The link check for moved.sc reached its limit. No cycle was found in the links checked. You can continue using the design."])
    );
}

#[test]
fn transfers_have_no_warnings_when_the_link_check_finishes() {
    for command in ["file.copy", "file.move"] {
        let reply = transfer_with_missing_links(command, "destination.sc", 10);
        assert!(reply.get("warnings").is_none_or(|warnings| warnings.as_array().is_some_and(Vec::is_empty)), "{reply}");
    }
}

#[test]
fn move_can_break_an_existing_link_cycle_when_the_source_path_disappears() {
    let dir = folder("move-breaks-link-cycle");
    link_chain(&dir);
    let (original, destination) = (dir.join("b.sc"), dir.join("moved.sc"));
    // A already names B. Replace B out of band with a saved design that names A.
    std::fs::copy(dir.join("c.sc"), &original).unwrap();
    let mut s = Session::default();
    let open = run(&mut s, "doc.open", json!({"path": original}));
    assert!(names_link_cycle(open["link_warning"].as_str().unwrap(), &["a.sc", "b.sc"]), "{open}");

    let mut fresh = Session::default();
    run(&mut fresh, "file.move", json!({"path": original, "destination": destination}));
    assert!(!original.exists());
    assert!(run(&mut fresh, "doc.open", json!({"path": destination}))["link_warning"].is_null());
    assert!((volume(&mut fresh) - 2000.0).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn update_links_split_face_follows_each_stored_pick() {
    let dir = folder("split-face-picks");
    let source = dir.join("part.sc");
    let mut part = Session::default();
    run(&mut part, "sketch.create", json!({"plane":"XY"}));
    run(&mut part, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
    run(&mut part, "sketch.finish", json!({}));
    run(&mut part, "solid.extrude", json!({"distance":10}));
    run(&mut part, "file.save", json!({"path":source}));
    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path":source,"name":"linked"}));
    run(&mut assembly, "component.create", json!({"name":"block","activate":true}));
    run(&mut assembly, "solid.box", json!({"length":10,"width":10,"height":5,"corner":[100,0,0]}));
    run(&mut assembly, "component.activate", json!({"component":"root"}));
    run(&mut assembly, "sketch.create", json!({"name":"Attached","plane":{"face":[30,15,10]}}));
    run(&mut assembly, "sketch.finish", json!({}));
    run(&mut assembly, "sketch.create", json!({"name":"Removed","plane":{"face":[20,15,10]}}));
    run(&mut assembly, "sketch.finish", json!({}));
    run(
        &mut assembly,
        "joint.create",
        json!({"name":"Seat","type":"rigid",
        "a":{"occurrence":"linked","face":[5,25,10]},"b":{"occurrence":"block","face":[105,5,0]}}),
    );
    run(&mut assembly, "joint.origin", json!({"name":"RightSeat","occurrence":"linked","face":[30,15,10]}));
    let attached = assembly.doc.features.iter().find(|f| f.name == "Attached").unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &attached.kind else { panic!("not a sketch") };
    let mut whole_face = solidcraft_doc::face_anchor::plane_face_anchor(plane).unwrap().target.clone();
    // The slot removes this stored point, but the lineage still covers both remaining pieces.
    whole_face.point = crate::Vec3::new(20., 15., 10.);
    assembly.doc_mut().print_faces.insert(whole_face.body.clone(), whole_face.clone());
    assembly.doc_mut().configs.columns.push(solidcraft_doc::config::Column::FaceAppearance(whole_face.clone()));
    assembly.doc_mut().appearances.faces.push(solidcraft_doc::appearance::FaceLook {
        body: whole_face.body.clone(),
        point: whole_face.point,
        look: solidcraft_doc::appearance::Look::custom([190, 20, 30], 1.0),
        name: Some(whole_face.name.clone()),
        strict_name: true,
        certificate: whole_face.certificate.clone(),
    });
    let names = assembly.doc.to_json();
    run(&mut assembly, "component.update_links", json!({}));
    assert_eq!(assembly.doc.to_json(), names, "a no-op update must keep face names");
    run(&mut part, "sketch.create", json!({"plane":{"face":[20,15,10]}}));
    run(&mut part, "sketch.rectangle.two_point", json!({"p0":[18,-5],"p1":[22,35]}));
    run(&mut part, "sketch.finish", json!({}));
    run(&mut part, "solid.extrude", json!({"distance":2,"operation":"cut","direction":"flip"}));
    run(&mut part, "file.save", json!({"path":source}));
    let reply = run(&mut assembly, "component.update_links", json!({}));
    let warnings = reply["warnings"].as_array().unwrap();
    assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains("feature Attached:")), "{reply}");
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("feature Removed:")), "{reply}");
    let joints = run(&mut assembly, "joint.list", json!({}));
    assert_eq!(joints["errors"], json!([]), "{joints}");
    let x = joints["joints"][0]["frame_a"]["origin"][0].as_f64().unwrap();
    assert!(x < 18., "{joints}");
    let sketch = assembly.doc.features.iter().find(|f| f.name == "Attached").unwrap().id;
    assert_eq!(assembly.model.result(sketch).unwrap().error, None);
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &assembly.doc.feature(sketch).unwrap().kind else { panic!("not a sketch") };
    let anchor = solidcraft_doc::face_anchor::plane_face_anchor(plane).unwrap();
    let state = assembly.model.state();
    let body = state.bodies.iter().find(|b| b.definition_name() == anchor.target.body).unwrap();
    let indices = assembly.doc.configuration_face_indices(body, &anchor.target).unwrap();
    assert_eq!(indices.len(), 1);
    assert!(body.body.point_lies_on_face(indices[0], crate::Vec3::new(30., 15., 10.), 1e-6).unwrap().is_some());
    let named = assembly.doc.assembly.origins.iter().find(|o| o.name == "RightSeat").unwrap();
    let frame = solidcraft_doc::joints::resolve_origin(&assembly.doc, &state, &named.origin).unwrap();
    assert!(solidcraft_doc::apply_point(&frame, crate::Vec3::ZERO).x > 22., "the named origin follows the right piece beyond the slot");
    let print = assembly.doc.print_faces.get(&whole_face.body).unwrap();
    let solidcraft_doc::config::Column::FaceAppearance(configured) = assembly.doc.configs.columns.last().unwrap() else {
        panic!("not a face column")
    };
    let appearance = assembly.doc.appearances.faces.iter().find(|f| f.look.color == [190, 20, 30]).unwrap();
    let painted = solidcraft_doc::config::ConfigFaceTarget {
        name: appearance.name.clone().unwrap(),
        certificate: appearance.certificate.clone(),
        ..whole_face.clone()
    };
    for target in [print, configured, &painted] {
        let pieces = assembly.doc.configuration_face_indices(body, target).unwrap();
        assert_eq!(pieces.len(), 2, "the 18..22 slot leaves two pieces of the original top face");
        for x in [5., 30.] {
            assert!(pieces.iter().any(|&i| body.body.point_lies_on_face(i, crate::Vec3::new(x, 15., 10.), 1e-6).unwrap().is_some()));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_as_says_when_the_link_check_stops_at_its_limit_as_opening_the_copy_does() {
    let dir = folder("save-as-link-check-limit");
    let source = dir.join("assembly.sc");
    let mut assembly = solidcraft_doc::Document::new("Assembly");
    assembly.links =
        (1..=65_537).map(|id| (id, solidcraft_doc::DesignLink { path: "Missing.sc".into(), feature: 1, ..Default::default() })).collect();
    std::fs::write(&source, solidcraft_io::write_design(&assembly).unwrap()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": source}));

    for (command, filename) in [("file.save_as", "copy.sc"), ("file.save", "other.sc")] {
        let copy = dir.join(filename);
        let saved = run(&mut s, command, json!({"path": copy}));
        let warning = saved["link_warning"].as_str().unwrap_or_else(|| panic!("{command}: {saved}"));
        assert_eq!(
            warning,
            format!("The link check for {filename} reached its limit. No cycle was found in the links checked. You can continue using the design.")
        );
        assert_eq!(saved["warnings"].as_array().and_then(|w| w.last()), Some(&saved["link_warning"]), "{saved}");
        let reopened = run(&mut Session::default(), "doc.open", json!({"path": copy}));
        assert_eq!(reopened["link_warning"], saved["link_warning"], "{reopened}");
    }
    // The file it is already on was checked when it was opened or saved there.
    let again = run(&mut s, "file.save", json!({}));
    assert!(again.get("link_warning").is_none() && again.get("warnings").is_none(), "{again}");
    let _ = std::fs::remove_dir_all(dir);
}

/// #28246: relinking all instances of a linked `.sc` design to a renamed file must not rename a
/// generic-named body (such as `Body3`) to the new filename or unhide hidden bodies across any of
/// the component's placements.
#[test]
fn relink_all_instances_preserves_generic_body_name_and_hidden_visibility() {
    let dir = folder("relink-hidden-generic-body");
    let old_part = dir.join("Battery.sc");
    let new_part = dir.join("Battery PAP 20 B3.sc");

    // Source design: visible Housing, hidden solid Body3, hidden surface Surface Partition.
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Housing"}));
    run(&mut part, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [40, 0, 0], "body_name": "Body3"}));
    run(&mut part, "sketch.create", json!({"plane": "XY"}));
    run(&mut part, "sketch.line", json!({"points": [[0, 30], [20, 30]]}));
    run(&mut part, "sketch.finish", json!({}));
    run(&mut part, "surface.extrude", json!({"curves": ["l1"], "distance": 10, "body_name": "Surface Partition"}));
    run(&mut part, "browser.visibility", json!({"items": ["Body3", "Surface Partition"], "visible": false}));
    run(&mut part, "file.save", json!({"path": old_part}));
    std::fs::copy(&old_part, &new_part).unwrap();

    // 1. Assembly with two placements (Battery:1 and Battery:2).
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": old_part}));
    let comp = inserted["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 80, 0]}));

    let world_visibility = |s: &Session| -> std::collections::BTreeMap<String, bool> {
        s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), s.body_visible(&b.name))).collect()
    };
    let names_before = linked_names(&s, comp);
    let before = world_visibility(&s);
    assert_eq!(before.get("Housing"), Some(&true));
    assert_eq!(before.get("Housing (Battery:2)"), Some(&true));
    assert_eq!(before.get("Battery"), Some(&false));
    assert_eq!(before.get("Battery (Battery:2)"), Some(&false));
    assert_eq!(before.get("Surface Partition"), Some(&false));
    assert_eq!(before.get("Surface Partition (Battery:2)"), Some(&false));

    // Relink all instances to the renamed file: must keep the body's existing name instead of
    // renaming it to the new filename (`Battery PAP 20 B3`) and keep it hidden across all instances.
    run(&mut s, "component.relink", json!({"component": comp, "path": new_part}));
    assert_eq!(
        linked_names(&s, comp),
        names_before,
        "relink (names: keep) must keep the body's existing name instead of renaming it to the linked filename"
    );
    assert_eq!(world_visibility(&s), before, "all instances must keep the exact same visibility after relink");

    // 2. Assembly where the hidden solid body was named `Body3` (matching its source body name),
    //    relinked to the renamed file `Battery PAP 20 B3.sc`: keeps `Body3` and stays hidden in
    //    both Battery:1 and Battery:2.
    run(&mut s, "body.rename", json!({"body": "Battery", "name": "Body3"}));
    if let Some(link) = s.doc_mut().links.get_mut(&comp) {
        link.path = old_part.to_string_lossy().into_owned();
        link.source_names = vec!["Housing".into(), "Battery".into(), "Surface Partition".into()];
    }
    let before_body3 = world_visibility(&s);
    assert_eq!(before_body3.get("Body3"), Some(&false));
    assert_eq!(before_body3.get("Body3 (Battery:2)"), Some(&false));
    run(&mut s, "component.relink", json!({"component": comp, "path": new_part}));
    assert_eq!(linked_names(&s, comp), ["Housing", "Body3", "Surface Partition"]);
    assert_eq!(world_visibility(&s), before_body3, "Body3 must stay hidden in every placement after relink");

    // 3. Relink to a revision that adds a new hidden body (`Helper`) while the user explicitly
    //    unhid `Body3` in Battery:1: surviving visibility stays intact, and the newly added hidden
    //    body starts hidden across every placement.
    run(&mut s, "browser.visibility", json!({"items": ["Body3"], "visible": true}));
    let v2_part = dir.join("Battery PAP 20 B3 v2.sc");
    run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Helper"}));
    run(&mut part, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
    run(&mut part, "file.save", json!({"path": v2_part}));
    run(&mut s, "component.relink", json!({"component": comp, "path": v2_part}));
    let added = world_visibility(&s);
    assert_eq!(added.get("Body3"), Some(&true), "explicitly unhidden surviving body stays visible");
    assert_eq!(added.get("Body3 (Battery:2)"), Some(&false), "still-hidden placement stays hidden");
    assert_eq!(added.get("Helper"), Some(&false), "newly added hidden body is hidden in Battery:1");
    assert_eq!(added.get("Helper (Battery:2)"), Some(&false), "newly added hidden body is hidden in Battery:2");

    // 4. Relinking a deleted locally renamed body when the new source introduces a different body
    //    bearing that local assembly name must not falsely match the deleted body via `old_names`
    //    when valid old records exist (the replacement gets a disambiguated name and fresh visibility).
    let replace_v1 = dir.join("replace_v1.sc");
    let replace_v2 = dir.join("replace_v2.sc");
    let mut r1 = Session::default();
    run(&mut r1, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Keep"}));
    run(&mut r1, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "PartA"}));
    run(&mut r1, "file.save", json!({"path": replace_v1}));
    let mut r2 = Session::default();
    run(&mut r2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Keep"}));
    run(&mut r2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "PartA_New"}));
    run(&mut r2, "file.save", json!({"path": replace_v2}));
    let mut rs = Session::default();
    let rcomp = run(&mut rs, "component.insert_design", json!({"path": replace_v1}))["component"].as_u64().unwrap();
    run(&mut rs, "body.rename", json!({"body": "PartA", "name": "PartA_New"}));
    run(&mut rs, "browser.visibility", json!({"items": ["PartA_New"], "visible": false}));
    run(&mut rs, "component.relink", json!({"component": rcomp, "path": replace_v2}));
    assert_eq!(linked_names(&rs, rcomp), ["Keep", "PartA_New (2)"]);
    assert!(rs.body_visible("PartA_New (2)"), "new replacement body starts visible rather than inheriting deleted body's hidden state");
    assert!(
        !rs.visibility.hidden_bodies.iter().any(|n| n == "PartA_New"),
        "deleted body's hidden entry is pruned: {:?}",
        rs.visibility.hidden_bodies
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// #29003: multi-body `component.relink` (`names: "sync"`) batches renames in a single pass,
/// preserves materials, appearances, and downstream feature references, and gives a body whose
/// new name is taken (by a live body or a Remove feature) a numbered name, reported.
#[test]
fn relink_sync_names_batches_multi_body_and_preserves_refs_and_warnings() {
    let dir = folder("relink-sync-batch");
    let v1 = dir.join("v1.sc");
    let v2 = dir.join("v2.sc");
    named_parts(&v1, &["Alpha", "Beta", "Gamma", "Delta"]);
    // All four source names differ from v1 (so realign keeps old slots and sync_names renames
    // by position): SyncA / SyncB succeed, ClashBody collides with a local body, KeptRemoved
    // is kept by a local Remove feature: those two take numbered names.
    named_parts(&v2, &["SyncA", "SyncB", "ClashBody", "KeptRemoved"]);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [180, 0, 0], "body_name": "ClashBody"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "body_name": "KeptRemoved"}));
    run(&mut s, "solid.remove", json!({"bodies": ["KeptRemoved"]}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [2, 2, 6], "body_name": "CutTool"}));

    let component = run(&mut s, "component.insert_design", json!({"path": v1}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Alpha"], "material": "Steel"}));
    run(&mut s, "material.assign", json!({"bodies": ["Beta"], "material": "Aluminum"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Beta"], "color": "#ff0000"}));
    let comb_id = run(&mut s, "solid.combine", json!({"target": "Alpha", "tools": ["CutTool"], "operation": "cut"}))["feature"].as_u64().unwrap();

    let out = run(&mut s, "component.relink", json!({"component": component, "path": v2, "names": "sync"}));
    assert_eq!(linked_names(&s, component), ["SyncA", "SyncB", "ClashBody (2)", "KeptRemoved (2)"]);
    assert_eq!(s.doc.body_material("SyncA"), "Steel");
    assert_eq!(s.doc.body_material("SyncB"), "Aluminum");
    assert!(s.doc.appearances.bodies.contains_key("SyncB"));
    assert!(!s.doc.appearances.bodies.contains_key("Beta"));
    let comb = s.doc.feature(comb_id).unwrap();
    assert!(
        matches!(&comb.kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "SyncA"),
        "downstream combine target should follow batched rename: {:?}",
        comb.kind
    );
    assert!(s.model.result(comb_id).is_some_and(|r| r.error.is_none()), "downstream combine should remain valid");
    let warnings = out["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w.as_str().is_some_and(
            |w| w.contains("body Gamma is called ClashBody (2) instead of ClashBody") && w.contains("another body is called `ClashBody`")
        )),
        "expected live collision warning: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| {
            w.as_str().is_some_and(|w| {
                w.contains("body Delta is called KeptRemoved (2) instead of KeptRemoved") && w.contains("still used by Remove feature")
            })
        }),
        "expected Remove feature collision warning: {warnings:?}"
    );

    // Also verify chained batch renames (SyncA -> AlphaRenamed freeing "SyncA", then SyncB -> SyncA),
    // verifying a Combine targeting the second body ("SyncB") lands on "SyncA" rather than
    // double-renaming to "AlphaRenamed"; a body already numbered for a taken name keeps that name.
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [32, 2, 6], "body_name": "CutToolB"}));
    let comb_b_id = run(&mut s, "solid.combine", json!({"target": "SyncB", "tools": ["CutToolB"], "operation": "cut"}))["feature"].as_u64().unwrap();
    let link_feat = s.doc.links.get(&component).unwrap().feature;
    let mut chain_warnings = Vec::new();
    super::sync_names(
        &mut s,
        component,
        link_feat,
        "v2",
        &["AlphaRenamed".into(), "SyncA".into(), "ClashBody".into(), "KeptRemoved".into()],
        &mut chain_warnings,
    );
    assert_eq!(linked_names(&s, component), ["AlphaRenamed", "SyncA", "ClashBody (2)", "KeptRemoved (2)"]);
    assert_eq!(s.doc.body_material("AlphaRenamed"), "Steel");
    assert_eq!(s.doc.body_material("SyncA"), "Aluminum");
    assert!(s.doc.appearances.bodies.contains_key("SyncA"));
    let comb_b = s.doc.feature(comb_b_id).unwrap();
    assert!(
        matches!(&comb_b.kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "SyncA"),
        "chained batch must not double-rename second body target to AlphaRenamed: {:?}",
        comb_b.kind
    );
    assert!(s.model.result(comb_b_id).is_some_and(|r| r.error.is_none()), "chained Combine on second body should stay valid");
    assert!(
        chain_warnings.iter().any(|w| w.contains("body ClashBody (2) keeps its name instead of ClashBody")),
        "expected kept numbered name warning: {chain_warnings:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// `names: "sync"`: a body whose new name another part's body already has takes the numbered name
/// Insert Design gives in the same case, instead of keeping the name of the part it replaced.
#[test]
fn relink_sync_names_gives_a_taken_name_a_number_as_insert_design_does() {
    let dir = folder("relink-sync-taken");
    let (a1, a2, b1) = (dir.join("a1.sc"), dir.join("a2.sc"), dir.join("b1.sc"));
    named_parts(&a1, &["Part_A"]);
    named_parts(&a2, &["Part_B"]);
    named_parts(&b1, &["Part_B"]);

    // The name Insert Design gives a2's body next to b1's.
    let mut inserted = Session::default();
    run(&mut inserted, "component.insert_design", json!({"path": b1}));
    let c = run(&mut inserted, "component.insert_design", json!({"path": a2}))["component"].as_u64().unwrap();
    assert_eq!(linked_names(&inserted, c), ["Part_B (2)"]);

    let mut s = Session::default();
    let a = run(&mut s, "component.insert_design", json!({"path": a1}))["component"].as_u64().unwrap();
    let b = run(&mut s, "component.insert_design", json!({"path": b1}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Part_A"], "material": "Steel"}));
    let out = run(&mut s, "component.relink", json!({"component": a, "path": a2, "names": "sync"}));
    assert_eq!(linked_names(&s, a), linked_names(&inserted, c), "the relinked body must not keep the replaced part's name");
    assert_eq!(linked_names(&s, b), ["Part_B"]);
    assert_eq!(s.doc.body_material("Part_B (2)"), "Steel");
    let warnings = out["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("body Part_A is called Part_B (2) instead of Part_B"))),
        "the reply says which name the body took: {warnings:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// `names: "sync"`: when the source's names shift along the bodies (`A B C` -> `B C D`), each body
/// takes the name the next one gives up, whatever the order, rather than keeping its old name.
#[test]
fn relink_sync_names_follows_names_shifted_along_the_bodies() {
    let dir = folder("relink-sync-shift");
    let v1 = dir.join("v1.sc");
    named_parts(&v1, &["A", "B", "C"]);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": v1}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "Steel"}));
    let feature = s.doc.links.get(&component).unwrap().feature;
    let mut warnings = Vec::new();
    super::sync_names(&mut s, component, feature, "v1", &["B".into(), "C".into(), "D".into()], &mut warnings);
    assert_eq!(linked_names(&s, component), ["B", "C", "D"]);
    assert_eq!(s.doc.body_material("B"), "Steel");
    assert!(warnings.is_empty(), "no body keeps a name: {warnings:?}");

    let _ = std::fs::remove_dir_all(dir);
}

/// #29003: batch `names: "sync"` computes placed-body `Combine` tool renames against the post-batch
/// body set so freeing a colliding placement label (`X (K:2) -> Freed`, `B -> X`) resolves to
/// `"X (K:2)"` instead of a stale `@occ[...]` fallback key.
#[test]
fn relink_sync_names_batch_updates_placed_combine_tool_after_freeing_label() {
    let dir = folder("relink-sync-placed-combine");
    let v1 = dir.join("K.sc");
    let v2 = dir.join("K_v2.sc");
    named_parts(&v1, &["X (K:2)", "B"]);
    named_parts(&v2, &["Freed", "X"]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": v1}))["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 50, 0]}));

    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [35, 50, 0], "body_name": "HostBox"}));
    let comb = run(&mut s, "solid.combine", json!({"target": "HostBox", "tools": ["B (K:2)"], "operation": "cut", "keep_tools": true}))["feature"]
        .as_u64()
        .unwrap();

    run(&mut s, "component.relink", json!({"component": comp, "path": v2, "names": "sync"}));
    assert_eq!(linked_names(&s, comp), ["Freed", "X"]);

    let comb_feat = s.doc.feature(comb).unwrap();
    let tools: Vec<&str> = match &comb_feat.kind {
        solidcraft_doc::FeatureKind::Combine { tools, .. } => tools.iter().map(|t| t.0.as_str()).collect(),
        other => panic!("expected Combine feature, got {other:?}"),
    };
    assert_eq!(tools, ["X (K:2)"], "placed Combine tool should follow post-batch world name `X (K:2)`");
    let res = s.model.result(comb).unwrap();
    assert!(res.error.is_none(), "Combine should stay valid: {:?}", res.error);

    let _ = std::fs::remove_dir_all(dir);
}

/// A linked part whose block is made again (a new feature, the same box) names its faces
/// otherwise. A relink finds the face a joint was on where it was, so the joint keeps working and
/// nothing moves; the reply says the joint's face was found again. A block made again 1 mm taller
/// has no face where the joint's face was: its top is near, but it is not that face, so the joint
/// stays in error and nothing moves.
#[test]
fn relink_finds_again_a_joint_face_whose_feature_was_made_again() {
    let dir = folder("remade-block-joint-face");
    let (before, after, taller, cap_file) = (dir.join("block-v1.sc"), dir.join("block-v2.sc"), dir.join("block-v2-taller.sc"), dir.join("cap.sc"));
    let block = |height: f64| json!({"length": 100, "width": 40, "height": height, "corner": [0, 0, 0], "body_name": "Block"});
    let mut part_doc = Session::default();
    run(&mut part_doc, "solid.box", block(20.0));
    run(&mut part_doc, "file.save", json!({"path": before}));
    let box_id = part_doc.doc.features.first().unwrap().id;
    run(&mut part_doc, "timeline.delete", json!({"feature": box_id}));
    run(&mut part_doc, "solid.box", block(20.0));
    run(&mut part_doc, "file.save", json!({"path": after}));
    let box_id = part_doc.doc.features.first().unwrap().id;
    run(&mut part_doc, "timeline.delete", json!({"feature": box_id}));
    run(&mut part_doc, "solid.box", block(21.0));
    run(&mut part_doc, "file.save", json!({"path": taller}));
    part(&cap_file, 10);

    let faces = |s: &Session| -> Vec<String> {
        s.doc.assembly.joints.iter().find(|j| j.name == "TopSeat").map(|j| j.a.snap.face_names().into_iter().cloned().collect()).unwrap_or_default()
    };
    // The block as it was, grounded, and a cap seated on its top by a rigid joint.
    let assembly = || -> (Session, u64) {
        let mut asm = Session::default();
        let inserted = run(&mut asm, "component.insert_design", json!({"path": before, "name": "Block"}));
        let comp = inserted["component"].as_u64().unwrap();
        let occurrence = inserted["occurrence"].as_u64().unwrap();
        run(&mut asm, "occurrence.ground", json!({"occurrence": occurrence, "grounded": true}));
        let cap = run(&mut asm, "component.insert_design", json!({"path": cap_file, "name": "Cap", "translate": [45, 10, 20]}));
        let cap_occurrence = cap["occurrence"].as_u64().unwrap();
        run(&mut asm, "occurrence.ground", json!({"occurrence": cap_occurrence, "grounded": false}));
        let created = run(
            &mut asm,
            "joint.create",
            json!({"name": "TopSeat", "type": "rigid",
                "a": {"occurrence": occurrence, "face": [50, 20, 20]},
                "b": {"occurrence": cap_occurrence, "face": [5, 10, 0]}}),
        );
        assert_eq!(created["errors"], json!([]), "{created}");
        (asm, comp)
    };

    let (mut asm, comp) = assembly();
    let picked = faces(&asm);
    assert!(picked.iter().any(|f| f.contains(":link:")), "{picked:?}");
    let relinked = run(&mut asm, "component.relink", json!({"component": comp, "path": after}));
    assert_eq!(relinked["joint_errors"], json!([]), "{relinked}");
    assert_eq!(relinked["moved_occurrences"], json!([]), "{relinked}");
    let listed = run(&mut asm, "joint.list", json!({}));
    assert_eq!(listed["errors"], json!([]), "{listed}");
    // The face was named otherwise: the joint names it as it is called now.
    assert_ne!(faces(&asm), picked, "{relinked}");
    let warnings: Vec<&str> = relinked["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.starts_with("joint TopSeat named a face the new design calls otherwise")), "{warnings:?}");

    // 1 mm taller: the top is 1 mm above where the joint's face was. It is not taken.
    let (mut asm, comp) = assembly();
    let picked = faces(&asm);
    let relinked = run(&mut asm, "component.relink", json!({"component": comp, "path": taller}));
    let errors: Vec<&str> = relinked["joint_errors"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    assert!(errors.contains(&"TopSeat") && errors.iter().all(|n| *n == "TopSeat"), "the joint stays in error: {relinked}");
    assert_eq!(relinked["moved_occurrences"], json!([]), "{relinked}");
    assert_eq!(faces(&asm), picked, "the joint keeps the face it named: {relinked}");
    let warnings: Vec<&str> = relinked["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(!warnings.iter().any(|w| w.contains("calls otherwise")), "{warnings:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A gear's pitch circle picked on a linked wheel names the wheel's round face. When the wheel is
/// made again (a new feature, the same cylinder), a relink finds that face again where it was,
/// and the warning names the motion link it did that for, as it names a joint.
#[test]
fn relink_names_a_motion_link_whose_gear_circle_was_found_again() {
    let dir = folder("remade-wheel-gear-circle");
    let (before, after) = (dir.join("wheel-v1.sc"), dir.join("wheel-v2.sc"));
    let wheel = json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 5, "body_name": "Wheel"});
    let mut part_doc = Session::default();
    run(&mut part_doc, "solid.cylinder", wheel.clone());
    run(&mut part_doc, "file.save", json!({"path": before}));
    let made = part_doc.doc.features.first().unwrap().id;
    run(&mut part_doc, "timeline.delete", json!({"feature": made}));
    run(&mut part_doc, "solid.cylinder", wheel);
    run(&mut part_doc, "file.save", json!({"path": after}));

    let mut asm = Session::default();
    run(&mut asm, "component.create", json!({"name": "Base"}));
    run(&mut asm, "solid.box", json!({"length": 80, "width": 60, "height": 5, "corner": [-20, -30, -10]}));
    run(&mut asm, "component.activate", json!({"component": "root"}));
    run(&mut asm, "occurrence.ground", json!({"occurrence": "Base", "grounded": true}));
    run(&mut asm, "component.create", json!({"name": "Mate", "grounded": false}));
    run(&mut asm, "solid.cylinder", json!({"base": [30, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 5}));
    run(&mut asm, "component.activate", json!({"component": "root"}));
    let inserted = run(&mut asm, "component.insert_design", json!({"path": before, "name": "Wheel"}));
    let (comp, wheel) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    run(&mut asm, "occurrence.ground", json!({"occurrence": wheel, "grounded": false}));
    // `flip`: b's z along a's, so the wheel and the mate stay as they are (not turned over onto
    // z < 0, where the gear's circle is picked on nothing).
    let axis = |occurrence: Value, x: f64| json!({"occurrence": occurrence, "point": [x, 0, 0], "z": [0, 0, 1]});
    for (name, b, x) in [("Drive", json!(wheel), 0.0), ("Driven", json!("Mate"), 30.0)] {
        run(&mut asm, "joint.create", json!({"type": "revolute", "name": name, "flip": true, "a": axis(json!("Base"), x), "b": axis(b, x)}));
    }
    let gear = run(&mut asm, "joint.gear", json!({"a": "Drive", "b": "Driven", "ra": {"occurrence": wheel, "circle": [10, 0, 2.5]}, "rb": 20}));
    assert_eq!(gear["link"], json!(0), "{gear}");
    let coupling = |s: &Session| s.doc.assembly.links.first().and_then(|l| l.coupling.clone());
    let picked = coupling(&asm);

    let relinked = run(&mut asm, "component.relink", json!({"component": comp, "path": after}));
    // The circle names the wheel's round face as it is called now, and the link still works.
    assert_ne!(coupling(&asm), picked, "{relinked}");
    let listed = run(&mut asm, "joint.list", json!({}));
    assert!(listed["links"][0].get("error").is_none_or(Value::is_null), "{listed}");
    let warnings: Vec<&str> = relinked["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let named = |w: &&str| w.contains("motion link Drive -> Driven") && w.contains("named a face the new design calls otherwise");
    assert!(warnings.iter().any(named), "{warnings:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The steps of #36544: a linked design's body is renamed (and made longer, `edited`), and the
/// features of this design that use the body follow it through Update Links, as do its material
/// and its eye, also when the design gained a body since. A name the body was given here stays,
/// and undo brings the old name back.
#[test]
fn update_links_keeps_features_on_a_body_its_design_renamed() {
    for (edited, local) in [(false, None), (true, None), (false, Some("Mine")), (false, Some("part (left)"))] {
        let dir = folder(&format!("renamed-body-{edited}-{}", local.map_or(0, str::len)));
        let file = dir.join("part.sc");
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]}));
        run(&mut source, "file.save", json!({"path": file}));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": file}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["part"], "component": "root"}));
        if let Some(name) = local {
            run(&mut s, "body.rename", json!({"body": "part", "name": name}));
        }
        let was = local.unwrap_or("part");
        run(&mut s, "solid.move", json!({"bodies": [was], "translate": [0, 0, 30]}));
        run(&mut s, "material.assign", json!({"bodies": [was], "material": "Brass"}));
        run(&mut s, "browser.visibility", json!({"items": [was], "visible": false}));

        let made = source.model.state().bodies[0].name.clone();
        run(&mut source, "body.rename", json!({"body": made, "name": "rail profile"}));
        if edited {
            let id = source.doc.features[0].id;
            run(&mut source, "timeline.edit", json!({"feature": id, "set": {"length": 50}}));
            run(&mut source, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Extra"}));
        }
        run(&mut source, "file.save", json!({}));
        let updated = run(&mut s, "component.update_links", json!({}));

        let case = format!("edited {edited}, local {local:?}");
        assert_eq!(updated["warnings"], json!([]), "{case}");
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{case}: {errors:?}");
        let now = local.unwrap_or("rail profile");
        let state = s.model.state();
        let names = if edited { vec![now, "Extra"] } else { vec![now] };
        assert_eq!(state.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), names, "{case}");
        let at = solidcraft_kernel::measure(&state.bodies[0].body).unwrap();
        assert!((at.centroid.z - 35.0).abs() < 1e-6, "{case}: the body is still moved up, z {}", at.centroid.z);
        assert!((at.centroid.x - if edited { 25.0 } else { 20.0 }).abs() < 1e-6, "{case}: x {}", at.centroid.x);
        assert_eq!(s.doc.materials.get(now).map(String::as_str), Some("Brass"), "{case}");
        assert_eq!(s.visibility.hidden_bodies, [now], "{case}");

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.model.state().bodies[0].name, was, "{case}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{case}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A body the linked design renamed doesn't take the name that a body the design lost had here:
/// a feature that moved the lost body fails, and doesn't move the renamed one instead.
#[test]
fn update_links_gives_no_renamed_body_the_name_of_a_lost_one() {
    let dir = folder("renamed-to-lost");
    let file = dir.join("part.sc");
    let mut source = Session::default();
    for (x, name) in [(0, "P"), (100, "Q")] {
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name}));
    }
    run(&mut source, "file.save", json!({"path": file}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    run(&mut s, "body.rename", json!({"body": "P", "name": "Keep"}));
    run(&mut s, "solid.move", json!({"bodies": ["Keep"], "translate": [0, 0, 30]}));

    let lost = source.doc.features[0].id;
    run(&mut source, "timeline.delete", json!({"feature": lost}));
    run(&mut source, "body.rename", json!({"body": "Q", "name": "Keep"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "body_name": "R"}));
    run(&mut source, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));

    let state = s.model.state();
    assert_eq!(state.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Keep (2)", "R"]);
    let at = solidcraft_kernel::measure(&state.bodies[0].body).unwrap();
    assert!((at.centroid.z - 5.0).abs() < 1e-6, "the renamed body stays where its design has it, z {}", at.centroid.z);
    assert_eq!(s.model.results.iter().filter(|r| r.error.is_some()).count(), 1, "only the move of the lost body fails");
    let _ = std::fs::remove_dir_all(dir);
}

/// A body the design at another path calls otherwise is another body to the link, as is a renamed
/// one to a design saved without link bodies, and what was set on it here goes with the old one.
/// Relink and opening the design say so, naming the body and what was lost, and say nothing about
/// a body nothing was set on. Update Links follows the renamed body, so nothing is lost.
#[test]
fn update_and_relink_say_which_overrides_a_renamed_linked_body_took_with_it() {
    for how in ["update", "relink", "open"] {
        let relink = how == "relink";
        let dir = folder(&format!("lost-overrides-{how}"));
        let file = dir.join("src.sc");
        let mut source = Session::default();
        for (i, name) in ["Pin", "Cap", "Nut"].into_iter().enumerate() {
            run(&mut source, "solid.box", json!({"length": 10 + i, "width": 10, "height": 10, "corner": [i * 100, 0, 0], "body_name": name}));
        }
        run(&mut source, "file.save", json!({"path": file}));
        let mut s = Session::default();
        let component = run(&mut s, "component.insert_design", json!({"path": file}))["component"].clone();
        run(&mut s, "material.assign", json!({"bodies": ["Pin"], "material": "Brass"}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Pin"], "color": "#010203"}));

        let host = dir.join("host.sc");
        if how == "open" {
            run(&mut s, "file.save", json!({"path": host, "linked_bodies": false}));
        }
        run(&mut source, "body.rename", json!({"body": "Pin", "name": "Stud"}));
        run(&mut source, "body.rename", json!({"body": "Cap", "name": "Lid"}));
        let changed = dir.join(if relink { "changed.sc" } else { "src.sc" });
        run(&mut source, "file.save", json!({"path": changed}));
        let reply = match how {
            "relink" => run(&mut s, "component.relink", json!({"component": component, "path": changed})),
            "open" => run(&mut Session::default(), "doc.open", json!({"path": host})),
            _ => run(&mut s, "component.update_links", json!({})),
        };
        let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let lost: Vec<&&str> = warnings.iter().filter(|w| w.contains("set on it here")).collect();
        if how == "update" {
            assert_eq!(warnings, [""; 0], "{how}");
            assert_eq!(s.doc.materials.get("Stud").map(String::as_str), Some("Brass"), "{how}");
            assert!(s.doc.appearances.bodies.contains_key("Stud"), "{how}");
            let _ = std::fs::remove_dir_all(dir);
            continue;
        }
        assert_eq!(lost.len(), 1, "{how}: {warnings:?}");
        assert!(
            lost[0].contains("no body called `Pin` now") && lost[0].contains("material and appearance set on it here were removed"),
            "{how}: {warnings:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A linked custom material whose definition was edited here is a local override though its name
/// is the one the link brought; one left alone is not. The design has another body in its place.
#[test]
fn update_links_says_an_edited_custom_material_went_with_a_replaced_linked_body() {
    for edited in [true, false] {
        let dir = folder(&format!("lost-custom-{edited}"));
        let file = dir.join("src.sc");
        let mut source = properties_part(&file, "Alloy", Some(3.0), [12, 34, 56]);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": file}));
        if edited {
            s.doc_mut().user_materials.iter_mut().find(|m| m.name == "Alloy").unwrap().density = 4.0;
        }
        let cube = source.doc.features[0].id;
        run(&mut source, "timeline.delete", json!({"feature": cube}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut source, "file.save", json!({}));
        let warnings = run(&mut s, "component.update_links", json!({}))["warnings"].to_string();
        assert_eq!(warnings.contains("the material set on it here was removed"), edited, "edited {edited}: {warnings}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Bodies the design left unnamed take the file's name, numbered in build order (`src`,
/// `src (2)`). Deleting one in the design passes its number on, so the numbers say nothing about
/// which body is which: the host's references must stay on the bodies their faces and design
/// names show, and one to the deleted body must fail instead of taking its neighbour.
#[test]
fn update_links_keeps_references_off_the_body_that_took_a_deleted_bodys_number() {
    for deleted in [0, 1] {
        let dir = folder(&format!("renumbered-{deleted}"));
        let src = dir.join("src.sc");
        let mut source = Session::default();
        for i in 0..3 {
            run(&mut source, "solid.box", json!({"length": 10 + i, "width": 10, "height": 10, "corner": [i * 100, 0, 0], "operation": "new"}));
        }
        run(&mut source, "file.save", json!({"path": src}));
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": src, "name": "L"}));
        run(&mut s, "component.activate", json!({"component": linked["component"]}));
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["src", "src (2)", "src (3)"]);
        let picked = names(&s)[deleted].clone();
        run(&mut s, "solid.move", json!({"bodies": [picked], "translate": [0, 0, 50]}));

        let first = source.doc.features[deleted].id;
        run(&mut source, "timeline.delete", json!({"features": [first.to_string()]}));
        run(&mut source, "file.save", json!({"path": src}));
        let updated = run(&mut s, "component.update_links", json!({}));

        let mut left = vec!["src", "src (2)", "src (3)"];
        let gone = left.remove(deleted);
        assert_eq!(names(&s), left, "deleted {deleted}");
        let warnings = updated["warnings"].to_string();
        assert!(warnings.contains(&format!("unknown body `{gone}`")), "deleted {deleted}: {warnings}");
        // Neither surviving body was moved in the deleted one's place.
        for b in s.model.state().bodies.iter() {
            let z = solidcraft_kernel::measure(&b.body).unwrap().centroid.z;
            assert!((z - 5.0).abs() < 1e-6, "deleted {deleted}: {} at z {z}", b.name);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A later Remove takes the link's bodies out of the model (as a frozen saved copy does): Relink
/// and Update Links read the new source but show none of it, and each says so.
#[test]
fn relink_and_update_links_warn_when_a_later_feature_removes_the_linked_bodies() {
    let dir = folder("masked-link");
    let source = dir.join("source.sc");
    let other = dir.join("other.sc");
    let write = |path: &Path, height: u32| {
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": height, "body_name": "Bracket"}));
        run(&mut p, "file.save", json!({"path": path}));
    };
    write(&source, 10);
    write(&other, 20);

    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": source, "name": "Housing"}))["component"].as_u64().unwrap();
    // Linked and not removed: nothing to say.
    let plain = run(&mut s, "component.relink", json!({"component": component, "path": other}));
    assert_eq!(plain["warnings"], json!([]), "{plain}");

    run(&mut s, "component.activate", json!({"component": component}));
    let remove = run(&mut s, "solid.remove", json!({"bodies": ["Bracket"]}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    let told = |reply: &Value| -> String {
        reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("not shown")).collect::<Vec<_>>().join(" ")
    };

    // A Remove that is suppressed, or past the timeline marker, hides nothing.
    let link_feature = s.doc.links.get(&component).unwrap().feature;
    run(&mut s, "timeline.suppress", json!({"feature": remove.to_string(), "suppressed": true}));
    assert_eq!(told(&run(&mut s, "component.relink", json!({"component": component, "path": source}))), "");
    run(&mut s, "timeline.suppress", json!({"feature": remove.to_string(), "suppressed": false}));
    let at = s.doc.features.iter().position(|f| f.id == remove).unwrap();
    assert!(super::masked_link_warning(&s, component, link_feature).is_some());
    run(&mut s, "timeline.rollback", json!({"position": at}));
    assert!(super::masked_link_warning(&s, component, link_feature).is_none(), "past the marker");
    run(&mut s, "timeline.rollback", json!({"position": "end"}));

    let relinked = run(&mut s, "component.relink", json!({"component": component, "path": source}));
    let said = told(&relinked);
    assert!(said.contains("Housing") && said.contains("Bracket") && said.contains("timeline.delete"), "{relinked}");
    assert!(said.contains("all the linked bodies"), "the only body is removed: {relinked}");

    write(&source, 30);
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["Housing"]), "{updated}");
    assert!(told(&updated).contains("Bracket"), "{updated}");

    let _ = std::fs::remove_dir_all(dir);
}

/// A STEP or IGES file given to Insert Design is not read as a design, whose reader answered
/// only "HDR resource admission: expected value at line 1 column 1": the refusal names
/// file.insert_step, which inserts it, and leaves the design as it was. A file of another kind
/// keeps its own refusal, and `reuse` still places one more occurrence of the link
/// file.insert_step keeps to a STEP file.
#[test]
fn insert_design_refuses_a_step_file_and_names_file_insert_step() {
    let dir = folder("insert-design-step");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [0, 0, 0]}));
    let step = dir.join("bracket.step");
    run(&mut part, "file.export", json!({"path": step}));
    let bytes = std::fs::read(&step).unwrap();
    for name in ["bracket.stp", "bracket.igs"] {
        std::fs::write(dir.join(name), &bytes).unwrap();
    }
    std::fs::write(dir.join("bracket.dat"), &bytes).unwrap();

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
    let undo = s.undo.len();
    let components = s.doc.components.len();
    for (name, kind) in [("bracket.step", "a STEP file"), ("bracket.stp", "a STEP file"), ("bracket.igs", "an IGES file")] {
        let path = dir.join(name);
        let refused = s.execute("component.insert_design", &json!({"path": path, "translate": [0, 40, 0]})).unwrap_err().to_string();
        assert!(refused.contains(&format!("{name} is {kind}")), "{name}: {refused}");
        assert!(refused.contains("file.insert_step"), "{name}: {refused}");
        assert!(!refused.contains("HDR"), "{name}: {refused}");
        assert_eq!((s.undo.len(), s.doc.components.len(), s.doc.links.len()), (undo, components, 0), "{name}: nothing changed");
    }
    // Another kind of file keeps the refusal it had: it is no CAD file file.insert_step reads.
    let other = s.execute("component.insert_design", &json!({"path": dir.join("bracket.dat")})).unwrap_err().to_string();
    assert!(!other.contains("file.insert_step"), "{other}");
    assert_eq!(s.undo.len(), undo);

    // The command the refusal names inserts the same file, and Insert Design reuses its link.
    let inserted = run(&mut s, "file.insert_step", json!({"path": step}));
    let component = inserted["component"].as_u64().unwrap();
    assert_eq!(s.doc.links.len(), 1, "file.insert_step keeps a link to the STEP file");
    let reused = run(&mut s, "component.insert_design", json!({"path": step, "reuse": true, "translate": [0, 40, 0]}));
    assert_eq!(reused["component"].as_u64(), Some(component), "{reused}");
    assert!(reused["occurrence"].as_u64().is_some(), "{reused}");
    // Without a link to reuse, the STEP file is refused as above.
    let stp = s.execute("component.insert_design", &json!({"path": dir.join("bracket.stp"), "reuse": true})).unwrap_err().to_string();
    assert!(stp.contains("file.insert_step"), "{stp}");
    let with_cfg = s.execute("component.insert_design", &json!({"path": step, "reuse": true, "configuration": "Default"})).unwrap_err().to_string();
    assert!(with_cfg.contains("file.insert_step"), "{with_cfg}");
    assert!(!with_cfg.contains("HDR"), "{with_cfg}");
    let _ = std::fs::remove_dir_all(dir);
}

fn body_volume(s: &Session, name: &str) -> f64 {
    let state = s.model.state();
    let body = state.body(name).unwrap_or_else(|| panic!("missing body `{name}`"));
    solidcraft_kernel::measure(&body.body).unwrap().volume
}

fn saved_distinct_boxes(path: &Path, specs: &[(&str, f64, &str)]) {
    let mut s = Session::default();
    for (i, &(name, side, material)) in specs.iter().enumerate() {
        run(&mut s, "solid.box", json!({"length": side, "width": side, "height": side, "body_name": name, "corner": [i as f64 * 40.0, 0, 0]}));
        run(&mut s, "material.assign", json!({"bodies": [name], "material": material}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

/// `component.relink` (`names: "sync"`) resolves a 2-cycle swap (`["Beta", "Alpha"] -> ["Alpha", "Beta"]`)
/// in a single pass with zero collision warnings, preserving each body's geometry and material.
#[test]
fn relink_sync_names_resolves_2cycle_swap_in_one_pass() {
    let dir = folder("relink-sync-2cycle");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 6.0, "Brass")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));
    assert_eq!(linked_names(&s, comp), ["Beta", "Alpha"]);

    let out = run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.is_empty(), "expected zero warnings on 2-cycle sync: {warnings:?}");
    assert_eq!(linked_names(&s, comp), ["Alpha", "Beta"]);
    assert!((body_volume(&s, "Alpha") - 1000.0).abs() < 1e-3);
    assert!((body_volume(&s, "Beta") - 216.0).abs() < 1e-3);
    assert_eq!(s.doc.body_material("Alpha"), "Steel");
    assert_eq!(s.doc.body_material("Beta"), "Brass");

    let _ = std::fs::remove_dir_all(dir);
}

/// `component.relink` (`names: "sync"`) resolves a 3-cycle rotation
/// (`["Motor (2)", "Bracket", "Motor"] -> ["Motor", "Motor (2)", "Bracket"]`) in one pass with
/// zero collision warnings and exact body volumes and materials.
#[test]
fn relink_sync_names_resolves_3cycle_rotation_in_one_pass() {
    let dir = folder("relink-sync-3cycle");
    let src = dir.join("subassembly.sc");
    saved_distinct_boxes(&src, &[("Motor", 10.0, "Steel"), ("Motor (2)", 6.0, "Aluminum"), ("Bracket", 8.0, "Brass")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Motor", "name": "RotTmp"}));
    run(&mut s, "body.rename", json!({"body": "Bracket", "name": "Motor"}));
    run(&mut s, "body.rename", json!({"body": "Motor (2)", "name": "Bracket"}));
    run(&mut s, "body.rename", json!({"body": "RotTmp", "name": "Motor (2)"}));
    assert_eq!(linked_names(&s, comp), ["Motor (2)", "Bracket", "Motor"]);

    let out = run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.is_empty(), "expected zero warnings on 3-cycle sync: {warnings:?}");
    assert_eq!(linked_names(&s, comp), ["Motor", "Motor (2)", "Bracket"]);
    assert!((body_volume(&s, "Motor") - 1000.0).abs() < 1e-3);
    assert!((body_volume(&s, "Motor (2)") - 216.0).abs() < 1e-3);
    assert!((body_volume(&s, "Bracket") - 512.0).abs() < 1e-3);
    assert_eq!(s.doc.body_material("Motor"), "Steel");
    assert_eq!(s.doc.body_material("Motor (2)"), "Aluminum");
    assert_eq!(s.doc.body_material("Bracket"), "Brass");

    let _ = std::fs::remove_dir_all(dir);
}

/// An internal cycle (`Beta <-> Alpha`) resolves with no warning in the same batch as a genuine
/// external collision (`LocalName -> Clash` against an outside body `Clash`), which keeps its
/// numbered fallback and warning.
#[test]
fn relink_sync_names_resolves_cycle_alongside_external_collision() {
    let dir = folder("relink-sync-cycle-ext-clash");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 6.0, "Aluminum"), ("Clash", 8.0, "Brass")]);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "body_name": "Clash"}));
    run(&mut s, "material.assign", json!({"bodies": ["Clash"], "material": "Copper"}));
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    assert_eq!(linked_names(&s, comp), ["Alpha", "Beta", "Clash (2)"]);

    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));
    run(&mut s, "body.rename", json!({"body": "Clash (2)", "name": "LocalName"}));
    assert_eq!(linked_names(&s, comp), ["Beta", "Alpha", "LocalName"]);

    let out = run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    let warnings: Vec<&str> = out["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(warnings.len(), 1, "only the external collision should warn: {warnings:?}");
    assert!(
        warnings[0].contains("body LocalName is called Clash (2) instead of Clash") && warnings[0].contains("another body is called `Clash`"),
        "unexpected warning text: {warnings:?}"
    );
    assert_eq!(linked_names(&s, comp), ["Alpha", "Beta", "Clash (2)"]);
    assert!((body_volume(&s, "Alpha") - 1000.0).abs() < 1e-3);
    assert!((body_volume(&s, "Beta") - 216.0).abs() < 1e-3);
    assert!((body_volume(&s, "Clash (2)") - 512.0).abs() < 1e-3);
    assert_eq!(s.doc.body_material("Alpha"), "Steel");
    assert_eq!(s.doc.body_material("Beta"), "Aluminum");
    assert_eq!(s.doc.body_material("Clash (2)"), "Brass");
    assert_eq!(s.doc.body_material("Clash"), "Copper");

    let _ = std::fs::remove_dir_all(dir);
}

/// Cyclical `names: "sync"` remaps per-body materials, body appearances, face appearances,
/// visibility, and downstream feature references simultaneously so nothing swaps or breaks.
#[test]
fn relink_sync_names_cycle_preserves_materials_appearances_and_downstream_features() {
    let dir = folder("relink-sync-cycle-refs");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));
    assert_eq!(linked_names(&s, comp), ["Beta", "Alpha"]);

    // Assign distinct local overrides (materials, body looks, face looks) and downstream cuts.
    run(&mut s, "material.assign", json!({"bodies": ["Beta"], "material": "Brass"}));
    run(&mut s, "material.assign", json!({"bodies": ["Alpha"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Beta"], "color": "#ff0000"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Alpha"], "color": "#0000ff"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "body": "Beta", "color": "#00ff00"}));
    run(&mut s, "appearance.assign", json!({"faces": [[46, 6, 12]], "body": "Alpha", "color": "#ffff00"}));
    run(&mut s, "browser.visibility", json!({"items": ["Beta"], "visible": false}));

    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [2, 2, 6], "body_name": "CutTool0"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [42, 2, 8], "body_name": "CutTool1"}));
    let comb0 = run(&mut s, "solid.combine", json!({"target": "Beta", "tools": ["CutTool0"], "operation": "cut"}))["feature"].as_u64().unwrap();
    let comb1 = run(&mut s, "solid.combine", json!({"target": "Alpha", "tools": ["CutTool1"], "operation": "cut"}))["feature"].as_u64().unwrap();

    let red = s.doc.appearances.bodies.get("Beta").cloned().unwrap();
    let blue = s.doc.appearances.bodies.get("Alpha").cloned().unwrap();
    assert_ne!(red, blue);
    let green = s.doc.appearances.faces.iter().find(|f| f.body == "Beta").unwrap().look.clone();
    let yellow = s.doc.appearances.faces.iter().find(|f| f.body == "Alpha").unwrap().look.clone();
    assert_ne!(green, yellow);

    let out = run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.is_empty(), "expected zero warnings: {warnings:?}");
    assert_eq!(linked_names(&s, comp), ["Alpha", "Beta"]);

    // Local materials, body appearances, face appearances, and visibility all followed their bodies.
    assert_eq!(s.doc.body_material("Alpha"), "Brass");
    assert_eq!(s.doc.body_material("Beta"), "Copper");
    assert_eq!(s.doc.appearances.bodies.get("Alpha"), Some(&red));
    assert_eq!(s.doc.appearances.bodies.get("Beta"), Some(&blue));
    assert_eq!(s.doc.appearances.faces.iter().find(|f| f.body == "Alpha").map(|f| &f.look), Some(&green));
    assert_eq!(s.doc.appearances.faces.iter().find(|f| f.body == "Beta").map(|f| &f.look), Some(&yellow));
    assert!(!s.body_visible("Alpha"), "hidden state should follow slot 0 (`Beta` -> `Alpha`)");
    assert!(s.body_visible("Beta"), "visible state should follow slot 1 (`Alpha` -> `Beta`)");

    // Downstream Combine features followed their bodies and rebuilt cleanly.
    assert!(
        matches!(&s.doc.feature(comb0).unwrap().kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "Alpha"),
        "comb0 should target Alpha: {:?}",
        s.doc.feature(comb0).unwrap().kind
    );
    assert!(
        matches!(&s.doc.feature(comb1).unwrap().kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "Beta"),
        "comb1 should target Beta: {:?}",
        s.doc.feature(comb1).unwrap().kind
    );
    assert!(s.model.result(comb0).is_some_and(|r| r.error.is_none()), "comb0 should rebuild without error");
    assert!(s.model.result(comb1).is_some_and(|r| r.error.is_none()), "comb1 should rebuild without error");
    assert!((body_volume(&s, "Alpha") - (1000.0 - 64.0)).abs() < 1e-3);
    assert!((body_volume(&s, "Beta") - (1728.0 - 64.0)).abs() < 1e-3);

    let _ = std::fs::remove_dir_all(dir);
}

/// A single `edit.undo` after cyclical `component.relink` (`names: "sync"`) restores the exact
/// original body names, materials, body/face appearances, and downstream feature targets.
#[test]
fn relink_sync_names_cycle_single_undo_restores_all_state() {
    let dir = folder("relink-sync-cycle-undo");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));
    run(&mut s, "material.assign", json!({"bodies": ["Beta"], "material": "Brass"}));
    run(&mut s, "material.assign", json!({"bodies": ["Alpha"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Beta"], "color": "#ff0000"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Alpha"], "color": "#0000ff"}));
    run(&mut s, "appearance.assign", json!({"faces": [[5, 5, 10]], "body": "Beta", "color": "#00ff00"}));
    run(&mut s, "appearance.assign", json!({"faces": [[46, 6, 12]], "body": "Alpha", "color": "#ffff00"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [2, 2, 6], "body_name": "CutTool0"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [42, 2, 8], "body_name": "CutTool1"}));
    let comb0 = run(&mut s, "solid.combine", json!({"target": "Beta", "tools": ["CutTool0"], "operation": "cut"}))["feature"].as_u64().unwrap();
    let comb1 = run(&mut s, "solid.combine", json!({"target": "Alpha", "tools": ["CutTool1"], "operation": "cut"}))["feature"].as_u64().unwrap();

    let red = s.doc.appearances.bodies.get("Beta").cloned().unwrap();
    let blue = s.doc.appearances.bodies.get("Alpha").cloned().unwrap();
    let green = s.doc.appearances.faces.iter().find(|f| f.body == "Beta").unwrap().look.clone();
    let yellow = s.doc.appearances.faces.iter().find(|f| f.body == "Alpha").unwrap().look.clone();

    let out = run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert!(out["warnings"].as_array().unwrap().is_empty(), "expected zero warnings: {out}");
    assert_eq!(linked_names(&s, comp), ["Alpha", "Beta"]);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(linked_names(&s, comp), ["Beta", "Alpha"]);
    assert_eq!(s.doc.body_material("Beta"), "Brass");
    assert_eq!(s.doc.body_material("Alpha"), "Copper");
    assert_eq!(s.doc.appearances.bodies.get("Beta"), Some(&red));
    assert_eq!(s.doc.appearances.bodies.get("Alpha"), Some(&blue));
    assert_eq!(s.doc.appearances.faces.iter().find(|f| f.body == "Beta").map(|f| &f.look), Some(&green));
    assert_eq!(s.doc.appearances.faces.iter().find(|f| f.body == "Alpha").map(|f| &f.look), Some(&yellow));
    assert!(matches!(&s.doc.feature(comb0).unwrap().kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "Beta"));
    assert!(matches!(&s.doc.feature(comb1).unwrap().kind, solidcraft_doc::FeatureKind::Combine { target, .. } if target == "Alpha"));
    assert!(s.model.result(comb0).is_some_and(|r| r.error.is_none()));
    assert!(s.model.result(comb1).is_some_and(|r| r.error.is_none()));

    let _ = std::fs::remove_dir_all(dir);
}

/// Cyclical `component.relink` (`names: "sync"`) keeps drawing references consistent across
/// model `edit.undo`/`edit.redo` (with and without intermediate drawing edits) and across
/// drawing-local `edit.undo`/`edit.redo` spanning the relink step. Also verifies the pattern
/// output-reordering guard stays intact on `Document::drawing_as_named_in`.
#[test]
fn relink_sync_names_cycle_undo_and_redo_preserve_drawing_references() {
    use solidcraft_doc::drawing::balloon::Balloon;
    use solidcraft_doc::drawing::dimension::ModelEdge;

    let dir = folder("relink-sync-cycle-drawings");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src}));
    let comp = ins["component"].as_u64().unwrap();
    let occ = ins["occurrence"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "drawing.create", json!({"name": "D1"}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let view_id = solidcraft_doc::ids::decode(view["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));

    let st = s.model.state();
    let beta_body = st.body("Beta").unwrap();
    let alpha_body = st.body("Alpha").unwrap();
    let beta_edge = solidcraft_doc::naming::edge_names(beta_body)[0].clone();
    let alpha_edge = solidcraft_doc::naming::edge_names(alpha_body)[0].clone();
    let beta_feat = beta_body.feature;
    let alpha_feat = alpha_body.feature;

    let mut d = (*s.doc.drawings[0]).clone();
    let b1_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(1)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b1_id,
        view: view_id,
        edge: ModelEdge { body: "Beta".into(), origin_feature: beta_feat, name: beta_edge, path: vec![occ] },
        at: [10.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    let b2_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(2)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b2_id,
        view: view_id,
        edge: ModelEdge { body: "Alpha".into(), origin_feature: alpha_feat, name: alpha_edge, path: vec![occ] },
        at: [20.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));

    // Pre-relink drawing undo step so drawing-local undo can jump back across the relink.
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}));
    run(&mut s, "drawing.close", json!({}));

    let balloon_bodies = |s: &Session| -> (String, String) {
        let dr = &s.doc.drawings[0];
        (dr.balloons.by_id(b1_id).unwrap().edge.body.clone(), dr.balloons.by_id(b2_id).unwrap().edge.body.clone())
    };
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()));

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Model undo/redo before any drawing edit restores and re-applies the swapped names.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Post-relink drawing edit + model undo keeps the edited sheet and restores pre-relink names.
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 3"}));
    run(&mut s, "drawing.close", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 3);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 3, "model undo keeps post-relink drawing edits");
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()));

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Drawing-local undo across the relink step keeps body names matching the live model.
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 2);
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 1);
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 2);
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Guard check: inferred `drawing_as_named_in` alone still ignores pattern slot reordering.
    let d_now = s.doc.drawings[0].clone();
    let mut reordered = (*s.doc).clone();
    let mut pat_feat = reordered.features.iter().find(|f| !f.body_names.is_empty()).unwrap().clone();
    pat_feat.id = 99_001;
    pat_feat.body_names = vec!["Alpha".into(), "Beta".into()];
    reordered.features.push(pat_feat);
    let mut swapped_slots = reordered.clone();
    swapped_slots.features.last_mut().unwrap().body_names = vec!["Beta".into(), "Alpha".into()];
    assert!(reordered.drawing_as_named_in(&d_now, &swapped_slots).is_none());

    let _ = std::fs::remove_dir_all(dir);
}

/// Accepting a background/scratch session that ran a cyclical `component.relink` (`names: "sync"`)
/// remaps all renamed bodies simultaneously in visibility state instead of keeping only the first pair.
#[test]
fn relink_sync_names_cycle_in_computed_session_remaps_all_hidden_bodies() {
    let dir = folder("relink-sync-cycle-computed");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "browser.visibility", json!({"items": ["Beta"], "visible": false}));
    let mut computed = s.scratch();
    run(&mut computed, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));

    // User concurrently hides `Alpha` while the worker relinks `Beta <-> Alpha`.
    run(&mut s, "browser.visibility", json!({"items": ["Alpha"], "visible": false}));
    s.accept_computed(computed).unwrap();

    assert!(!s.body_visible("Alpha"), "pre-relink hide on Beta must follow to Alpha");
    assert!(!s.body_visible("Beta"), "concurrent hide on Alpha must follow to Beta");

    let _ = std::fs::remove_dir_all(dir);
}

/// Cyclical `component.relink` (`names: "sync"`) updates pitch-circle hole references
/// (`centre_circles[].holes`) cleanly and restores them on `edit.undo`.
#[test]
fn relink_sync_names_cycle_renames_drawing_centre_circles_and_undoes() {
    use solidcraft_doc::drawing::centre_circle::CentreCircle;
    use solidcraft_doc::drawing::dimension::ModelEdge;

    let dir = folder("relink-sync-cycle-centre-circles");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src}));
    let comp = ins["component"].as_u64().unwrap();
    let occ = ins["occurrence"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "drawing.create", json!({"name": "D1"}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let view_id = solidcraft_doc::ids::decode(view["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));

    let st = s.model.state();
    let beta_body = st.body("Beta").unwrap();
    let alpha_body = st.body("Alpha").unwrap();
    let beta_edges = solidcraft_doc::naming::edge_names(beta_body);
    let alpha_edges = solidcraft_doc::naming::edge_names(alpha_body);

    let mut d = (*s.doc.drawings[0]).clone();
    let cc_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(9)).unwrap();
    d.add_centre_circles([std::sync::Arc::new(CentreCircle {
        id: cc_id,
        view: view_id,
        holes: vec![
            ModelEdge { body: "Beta".into(), origin_feature: beta_body.feature, name: beta_edges[0].clone(), path: vec![occ] },
            ModelEdge { body: "Alpha".into(), origin_feature: alpha_body.feature, name: alpha_edges[0].clone(), path: vec![occ] },
            ModelEdge { body: "Beta".into(), origin_feature: beta_body.feature, name: beta_edges[1].clone(), path: vec![occ] },
        ],
        overshoot_mm: 2.0,
        from_centre: false,
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));

    let hole_bodies = |s: &Session| -> Vec<String> { s.doc.drawings[0].centre_circle(cc_id).unwrap().holes.iter().map(|h| h.body.clone()).collect() };
    assert_eq!(hole_bodies(&s), ["Beta", "Alpha", "Beta"]);

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert_eq!(hole_bodies(&s), ["Alpha", "Beta", "Alpha"]);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(hole_bodies(&s), ["Beta", "Alpha", "Beta"]);

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(hole_bodies(&s), ["Alpha", "Beta", "Alpha"]);

    let _ = std::fs::remove_dir_all(dir);
}

/// Cyclical `component.relink` (`names: "sync"`) remaps `locked_bodies` and `control_nets` by
/// placed world name (`Beta (K:2)` <-> `Alpha (K:2)`) and restores `control_nets` on `edit.undo`.
#[test]
fn relink_sync_names_cycle_remaps_placed_locked_bodies_and_control_nets_and_undoes() {
    let dir = folder("relink-sync-cycle-placed-locks-nets");
    let src = dir.join("sub.sc");
    {
        let mut sub = Session::default();
        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 8], [40, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[40, 0], [0, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 10, "body_name": "Alpha"}));

        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[60, 0], [80, 10], [100, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[100, 0], [60, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 12, "body_name": "Beta"}));
        run(&mut sub, "file.save", json!({"path": src}));
    }

    let mut s = Session::default();
    let ins1 = run(&mut s, "component.insert_design", json!({"path": src, "name": "K"}));
    let comp = ins1["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 40, 0]}));
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    assert!(s.model.state().body("Beta").is_some());
    assert!(s.world_state().unwrap().body("Beta (K:2)").is_some());
    assert!(s.world_state().unwrap().body("Alpha (K:2)").is_some());

    s.visibility.locked_bodies.push("Beta (K:2)".into());
    // `[28, 6.7, 5]` lies on the first spline (`Alpha` in sub.sc, swapped to `Beta` here),
    // translated by `[0, 40, 0]` in placement `K:2` -> `[28, 46.7, 5]` hits `Beta (K:2)`.
    run(&mut s, "inspect.control_net", json!({"faces": [[28, 46.7, 5]]}));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta (K:2)"]);

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert_eq!(s.visibility.locked_bodies, ["Alpha (K:2)"]);
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Alpha (K:2)"]);
    assert_eq!(s.control_net_overlay().len(), 1);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.visibility.locked_bodies, ["Beta (K:2)"]);
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta (K:2)"]);
    assert_eq!(s.control_net_overlay().len(), 1);

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.visibility.locked_bodies, ["Alpha (K:2)"]);
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Alpha (K:2)"]);

    let _ = std::fs::remove_dir_all(dir);
}

/// Renaming a component, and so its occurrences, when no body itself is renamed keeps a hidden body hidden under its
/// updated placed name in a second placement.
#[test]
fn component_rename_keeps_hidden_body_in_second_placement() {
    let dir = folder("occurrence-rename-hidden-placed");
    let src = dir.join("part.sc");
    saved_distinct_boxes(&src, &[("Part", 10.0, "Steel")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src, "name": "K"}));
    let comp = ins["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]}));

    run(&mut s, "browser.visibility", json!({"items": ["Part (K:2)"], "visible": false}));
    assert!(!s.body_visible("Part (K:2)"));
    assert!(s.body_visible("Part"));

    run(&mut s, "component.rename", json!({"component": comp, "name": "Spare"}));
    assert!(!s.body_visible("Part (Spare:2)"), "renamed second placement must stay hidden");
    assert_eq!(s.visibility.hidden_bodies, ["Part (Spare:2)"]);
    assert!(s.body_visible("Part"));

    let _ = std::fs::remove_dir_all(dir);
}

/// Checkpoint restoration (`edit.restore_checkpoint`) restores hidden bodies and remaps `control_nets`
/// cleanly for both a cyclical relink (`Alpha <-> Beta`) and a simple single-body rename.
#[test]
fn relink_sync_names_cycle_and_single_restore_checkpoint_keep_hidden_and_control_nets() {
    let dir = folder("relink-sync-checkpoint");
    let src = dir.join("sub.sc");
    {
        let mut sub = Session::default();
        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 8], [40, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[40, 0], [0, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 10, "body_name": "Alpha"}));

        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[60, 0], [80, 10], [100, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[100, 0], [60, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 12, "body_name": "Beta"}));
        run(&mut sub, "file.save", json!({"path": src}));
    }

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    // `[28, 6.7, 5]` lies on the first spline (`Alpha` in sub.sc -> `Beta` here); pick before hiding.
    run(&mut s, "inspect.control_net", json!({"faces": [[28, 6.7, 5]]}));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta"]);
    run(&mut s, "browser.visibility", json!({"items": ["Beta"], "visible": false}));

    let cp_cycle = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert!(!s.body_visible("Alpha"));
    assert!(s.body_visible("Beta"));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Alpha"]);

    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": cp_cycle}));
    assert!(!s.body_visible("Beta"), "checkpoint restore must keep Beta hidden");
    assert!(s.body_visible("Alpha"), "checkpoint restore must show Alpha again");
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta"], "checkpoint restore must put the net back on Beta");
    assert_eq!(s.control_net_face_count(), 1, "the hidden body's net is kept");

    // Simple single-body rename across a checkpoint must remap control_nets once and not clobber visibility.
    let cp_single = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Gamma"}));
    assert!(!s.body_visible("Gamma"));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Gamma"]);

    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": cp_single}));
    assert!(!s.body_visible("Beta"));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta"]);
    assert_eq!(s.control_net_face_count(), 1, "the hidden body's net is kept");

    let _ = std::fs::remove_dir_all(dir);
}

/// Running `file.save_as` after a cyclical `component.relink` preserves drawing body renames
/// across subsequent `edit.undo` / `edit.redo` even when document pointers change.
#[test]
fn relink_sync_names_cycle_save_as_and_undo_preserve_drawing_references() {
    use solidcraft_doc::drawing::balloon::Balloon;
    use solidcraft_doc::drawing::dimension::ModelEdge;

    let dir = folder("relink-sync-save-as-drawings");
    let src = dir.join("sub.sc");
    let saved = dir.join("saved-copy.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src}));
    let comp = ins["component"].as_u64().unwrap();
    let occ = ins["occurrence"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "drawing.create", json!({"name": "D1"}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let view_id = solidcraft_doc::ids::decode(view["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));

    let st = s.model.state();
    let beta_body = st.body("Beta").unwrap();
    let alpha_body = st.body("Alpha").unwrap();
    let mut d = (*s.doc.drawings[0]).clone();
    let b1_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(11)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b1_id,
        view: view_id,
        edge: ModelEdge {
            body: "Beta".into(),
            origin_feature: beta_body.feature,
            name: solidcraft_doc::naming::edge_names(beta_body)[0].clone(),
            path: vec![occ],
        },
        at: [10.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    let b2_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(12)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b2_id,
        view: view_id,
        edge: ModelEdge {
            body: "Alpha".into(),
            origin_feature: alpha_body.feature,
            name: solidcraft_doc::naming::edge_names(alpha_body)[0].clone(),
            path: vec![occ],
        },
        at: [20.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    run(&mut s, "file.save_as", json!({"path": saved}));

    let balloon_bodies = |s: &Session| -> (String, String) {
        let dr = &s.doc.drawings[0];
        (dr.balloons.by_id(b1_id).unwrap().edge.body.clone(), dr.balloons.by_id(b2_id).unwrap().edge.body.clone())
    };
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()), "undo after file.save_as must restore drawing balloon bodies");

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()), "redo after file.save_as must reapply drawing balloon bodies");

    let _ = std::fs::remove_dir_all(dir);
}

/// Editing and finishing a sketch followed by later features after a cyclical `component.relink`
/// keeps drawing balloon body references aligned across two undos and two redos.
#[test]
fn relink_sync_names_cycle_sketch_edit_with_later_features_undoes_and_redoes_drawings() {
    use solidcraft_doc::drawing::balloon::Balloon;
    use solidcraft_doc::drawing::dimension::ModelEdge;

    let dir = folder("relink-sync-sketch-edit-drawings");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src}));
    let comp = ins["component"].as_u64().unwrap();
    let occ = ins["occurrence"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    // A sketch followed by later features so finishing the edit rebuilds downstream features and replaces `s.doc`.
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PostSketch"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [110, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Post"}));
    run(&mut s, "solid.move", json!({"bodies": ["Post"], "translate": [0, 0, 2]}));

    run(&mut s, "drawing.create", json!({"name": "D1"}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let view_id = solidcraft_doc::ids::decode(view["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));

    let st = s.model.state();
    let beta_body = st.body("Beta").unwrap();
    let alpha_body = st.body("Alpha").unwrap();
    let mut d = (*s.doc.drawings[0]).clone();
    let b1_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(21)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b1_id,
        view: view_id,
        edge: ModelEdge {
            body: "Beta".into(),
            origin_feature: beta_body.feature,
            name: solidcraft_doc::naming::edge_names(beta_body)[0].clone(),
            path: vec![occ],
        },
        at: [10.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    let b2_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(22)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b2_id,
        view: view_id,
        edge: ModelEdge {
            body: "Alpha".into(),
            origin_feature: alpha_body.feature,
            name: solidcraft_doc::naming::edge_names(alpha_body)[0].clone(),
            path: vec![occ],
        },
        at: [20.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    run(&mut s, "sketch.edit", json!({"sketch": sk}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [105, 5]]}));
    run(&mut s, "sketch.finish", json!({}));

    let balloon_bodies = |s: &Session| -> (String, String) {
        let dr = &s.doc.drawings[0];
        (dr.balloons.by_id(b1_id).unwrap().edge.body.clone(), dr.balloons.by_id(b2_id).unwrap().edge.body.clone())
    };
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()), "undoing sketch edit stays post-relink");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()), "second undo restores pre-relink balloon bodies");

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()), "first redo reapplies relink balloon bodies");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()), "second redo preserves relink balloon bodies");

    let _ = std::fs::remove_dir_all(dir);
}

/// Editing a drawing after a cyclical `component.relink`, then undoing the model and the drawing in
/// both orders, keeps drawing body references synchronized with the active model document.
#[test]
fn relink_sync_names_cycle_model_and_drawing_undo_in_both_orders() {
    use solidcraft_doc::drawing::balloon::Balloon;
    use solidcraft_doc::drawing::dimension::ModelEdge;

    let dir = folder("relink-sync-both-undo-orders");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let ins = run(&mut s, "component.insert_design", json!({"path": src}));
    let comp = ins["component"].as_u64().unwrap();
    let occ = ins["occurrence"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "drawing.create", json!({"name": "D1"}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let view_id = solidcraft_doc::ids::decode(view["view"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));

    let st = s.model.state();
    let beta_body = st.body("Beta").unwrap();
    let alpha_body = st.body("Alpha").unwrap();
    let mut d = (*s.doc.drawings[0]).clone();
    let b1_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(31)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b1_id,
        view: view_id,
        edge: ModelEdge {
            body: "Beta".into(),
            origin_feature: beta_body.feature,
            name: solidcraft_doc::naming::edge_names(beta_body)[0].clone(),
            path: vec![occ],
        },
        at: [10.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    let b2_id = d.allocate_id(&mut solidcraft_doc::ids::IdSource::seeded(32)).unwrap();
    d.balloons.add([std::sync::Arc::new(Balloon {
        id: b2_id,
        view: view_id,
        edge: ModelEdge {
            body: "Alpha".into(),
            origin_feature: alpha_body.feature,
            name: solidcraft_doc::naming::edge_names(alpha_body)[0].clone(),
            path: vec![occ],
        },
        at: [20.0, 10.0],
        parts_list: None,
        along: None,
        tip: None,
    })]);
    s.doc_mut().put_drawing(std::sync::Arc::new(d));

    run(&mut s, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}));
    run(&mut s, "drawing.close", json!({}));

    let balloon_bodies = |s: &Session| -> (String, String) {
        let dr = &s.doc.drawings[0];
        (dr.balloons.by_id(b1_id).unwrap().edge.body.clone(), dr.balloons.by_id(b2_id).unwrap().edge.body.clone())
    };
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Order 1: undo model first, then undo drawing.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 2);
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()), "model undo after a drawing edit restores pre-relink names");
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 1);
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()), "drawing undo while model is undone keeps pre-relink names");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 2);
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));

    // Order 2: undo drawing first, then undo model.
    run(&mut s, "drawing.open", json!({"drawing": "D1"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 1);
    assert_eq!(balloon_bodies(&s), ("Alpha".into(), "Beta".into()));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.drawings[0].sheets.len(), 1);
    assert_eq!(balloon_bodies(&s), ("Beta".into(), "Alpha".into()), "model undo after drawing undo restores pre-relink names");

    let _ = std::fs::remove_dir_all(dir);
}

/// Accepting a computed scratch session preserves `computed.selection` on the swapped body
/// without `remap_hidden_bodies_map` remapping it back a second time.
#[test]
fn accept_computed_preserves_selected_body_across_cycle_relink() {
    let dir = folder("relink-sync-accept-selected");
    let src = dir.join("sub.sc");
    saved_distinct_boxes(&src, &[("Alpha", 10.0, "Steel"), ("Beta", 12.0, "Aluminum")]);

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Beta"}]}));
    assert_eq!(s.selection, vec![crate::Sel::Body { name: "Beta".into() }]);

    let mut computed = s.scratch();
    run(&mut computed, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    assert_eq!(computed.selection, vec![crate::Sel::Body { name: "Alpha".into() }]);

    s.accept_computed(computed).unwrap();
    assert_eq!(s.selection, vec![crate::Sel::Body { name: "Alpha".into() }], "selection must stay on the swapped body");

    let _ = std::fs::remove_dir_all(dir);
}

/// Accepting a computed scratch session that renamed bodies (cyclical `component.relink`) also
/// remaps this session's `control_nets` to the renamed body names.
#[test]
fn accept_computed_remaps_control_nets_across_cycle_relink() {
    let dir = folder("relink-sync-accept-control-net");
    let src = dir.join("sub.sc");
    {
        let mut sub = Session::default();
        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 8], [40, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[40, 0], [0, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 10, "body_name": "Alpha"}));

        run(&mut sub, "sketch.create", json!({"plane": "XY"}));
        run(&mut sub, "sketch.spline.fit_point", json!({"points": [[60, 0], [80, 10], [100, 0]]}));
        run(&mut sub, "sketch.line", json!({"points": [[100, 0], [60, 0]]}));
        run(&mut sub, "sketch.finish", json!({}));
        run(&mut sub, "solid.extrude", json!({"distance": 12, "body_name": "Beta"}));
        run(&mut sub, "file.save", json!({"path": src}));
    }

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": src}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Alpha", "name": "SwapTmp"}));
    run(&mut s, "body.rename", json!({"body": "Beta", "name": "Alpha"}));
    run(&mut s, "body.rename", json!({"body": "SwapTmp", "name": "Beta"}));

    run(&mut s, "inspect.control_net", json!({"faces": [[28, 6.7, 5]]}));
    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Beta"]);

    let mut computed = s.scratch();
    run(&mut computed, "component.relink", json!({"component": comp, "path": src, "names": "sync"}));
    s.accept_computed(computed).unwrap();

    assert_eq!(s.control_nets.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(), ["Alpha"], "accept_computed must remap control_nets");
    assert_eq!(s.control_net_face_count(), 1, "control net must remain active on renamed body");

    let _ = std::fs::remove_dir_all(dir);
}

/// A linked body follows its design from a given mass to left out of the mass and back; once the
/// assembly has set either one, it keeps that whichever way the design changes.
#[test]
fn update_links_follows_a_body_between_a_given_mass_and_left_out() {
    let dir = folder("mass-given-or-left-out");
    let file = dir.join("part.solidcraft");
    let mut part = part_given_a_mass(&file);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let mut design_says = |choice: Value| {
        run(&mut part, "body.mass", choice);
        run(&mut part, "file.save", json!({}));
    };
    assert!((mass_g(&mut s, c) - 250.0).abs() < 1e-6, "as inserted");
    design_says(json!({"body": "Cube", "include": false}));
    run(&mut s, "component.update_links", json!({}));
    assert!(mass_g(&mut s, c).abs() < 1e-9, "left out as in the part");
    assert_eq!(s.doc.body_mass("Cube"), None, "a body left out holds no mass");
    design_says(json!({"body": "Cube", "mass": 0.5}));
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 500.0).abs() < 1e-6, "given a mass again in the part");

    run(&mut s, "body.mass", json!({"body": "Cube", "include": false}));
    design_says(json!({"body": "Cube", "mass": 0.75}));
    run(&mut s, "component.update_links", json!({}));
    assert!(mass_g(&mut s, c).abs() < 1e-9, "left out by the assembly's own choice");
    run(&mut s, "body.mass", json!({"body": "Cube", "mass": 0.1}));
    design_says(json!({"body": "Cube", "include": false}));
    run(&mut s, "component.update_links", json!({}));
    assert!((mass_g(&mut s, c) - 100.0).abs() < 1e-6, "weighs what the assembly gave it");
    let _ = std::fs::remove_dir_all(dir);
}

/// The copies of a linked body follow its design's mass as the body does, copies of copies too;
/// one that was given another mass, or left out, in the assembly keeps that.
#[test]
fn update_links_passes_a_given_mass_on_to_the_copies() {
    let dir = folder("given-mass-copies");
    let file = dir.join("part.solidcraft");
    let mut part = part_given_a_mass(&file);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 30}));
    let copies = made(&s, &pattern);
    let [first, second, own, left_out] = &copies[..] else { panic!("{copies:?}") };
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": [first], "plane": "XZ"}));
    let mirrored = made(&s, &mirror);
    let [of_copy] = &mirrored[..] else { panic!("{mirrored:?}") };
    let following: [&str; 4] = ["Cube", first, second, of_copy];
    for name in following {
        assert_eq!(s.doc.body_mass(name), Some(0.25), "{name} as made");
    }
    run(&mut s, "body.mass", json!({"body": own, "mass": 2.0}));
    run(&mut s, "body.mass", json!({"body": left_out, "include": false}));

    let choices = [
        (json!({"body": "Cube", "mass": 0.5}), Some(0.5), true),
        (json!({"body": "Cube", "mass": null}), None, true),
        (json!({"body": "Cube", "mass": 0.75}), Some(0.75), true),
        (json!({"body": "Cube", "include": false}), None, false),
        (json!({"body": "Cube", "mass": 0.25}), Some(0.25), true),
    ];
    for (choice, mass, counted) in choices {
        run(&mut part, "body.mass", choice.clone());
        run(&mut part, "file.save", json!({}));
        run(&mut s, "component.update_links", json!({}));
        for name in following {
            assert_eq!((s.doc.body_mass(name), s.doc.adds_mass(name)), (mass, counted), "{name} after {choice}");
        }
        assert_eq!(s.doc.body_mass(own), Some(2.0), "its own mass stays after {choice}");
        // Once the part leaves its body out too, this copy says the same and follows from there.
        if mass != Some(0.25) {
            assert!(!s.doc.adds_mass(left_out), "left out stays after {choice}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The names of the bodies the feature of `reply` made.
fn made(s: &Session, reply: &Value) -> Vec<String> {
    let id = reply["feature"].as_u64().unwrap();
    s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect()
}
