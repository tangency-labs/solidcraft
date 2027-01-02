//! #42642: the copy of a component has annotation planes, datums, tolerance frames and notes of its own.
#![allow(clippy::unwrap_used)]
use crate::Session;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, PlaneSource};
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A component `name` placed at x = `x` with a plate 60 x 40 x 8 mm, `body`: its id and its placement's.
fn plate(s: &mut Session, name: &str, body: &str, x: i32) -> (u64, u64) {
    let made = run(s, "component.create", json!({"name": name, "parent": 0, "grounded": false}));
    let ids = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "body_name": body, "operation": "new"}));
    run(s, "component.activate", json!({"component": 0}));
    if x != 0 {
        run(s, "occurrence.move", json!({"occurrence": ids.1, "translate": [x, 0, 0]}));
    }
    ids
}

fn plane(s: &mut Session, component: u64, name: &str, on: Value) -> u64 {
    run(s, "annotation.plane.add", json!({"component": component, "name": name, "on": on}))["plane"].as_u64().unwrap()
}

fn datum(s: &mut Session, plane: u64, letters: &str, on: Value) {
    run(s, "annotation.datum.add", json!({"plane": plane, "controls": on, "at": [30, -10], "letters": letters}));
}

fn frame(s: &mut Session, plane: u64, characteristic: &str, face: [i32; 3], datums: &[&str]) {
    let datums: Vec<Value> = datums.iter().map(|letters| json!({"letters": letters})).collect();
    let params =
        json!({"plane": plane, "controls": {"face": face}, "at": [30, 20], "characteristic": characteristic, "tolerance_mm": 0.05, "datums": datums});
    run(s, "annotation.frame.add", params);
}

fn planes(s: &Session, component: u64) -> Vec<AnnotationPlane> {
    s.doc.annotations.planes.iter().filter(|p| p.component == component).cloned().collect()
}

/// Where each datum and frame on a face of `plane` was picked.
fn picks(plane: &AnnotationPlane) -> Vec<(String, Vec3)> {
    let on = plane.datums.iter().map(|d| &d.controls).chain(plane.frames.iter().map(|f| &f.controls));
    let of = |controls: &ModelControls| match controls {
        ModelControls::Face { face, at } => Some((face.body.clone(), *at)),
        _ => None,
    };
    on.filter_map(of).collect()
}

fn near(a: Vec3, b: [f64; 3]) {
    assert!(a.dist(Vec3::new(b[0], b[1], b[2])) < 1e-6, "{a:?} != {b:?}");
}

/// A dimension of `kind` on `plane`.
fn dimension(s: &mut Session, plane: u64, kind: &str, on: Value) {
    run(s, "sketch.dimension", json!({"sketch": plane, "entities": on, "type": kind, "text_at": [-20, 4]}));
}

/// The dimensions of `component` as they measure now: the name of the plane and the text of each.
fn measured(s: &mut Session, component: u64) -> Vec<(String, String)> {
    let listed = run(s, "annotation.list", json!({}));
    let items = listed["items"].as_array().unwrap().iter().filter(|i| i["kind"] == "dimension" && i["component"] == component);
    let of = |i: &Value| {
        let plane = s.doc.annotations.plane(i["plane"].as_u64().unwrap()).unwrap();
        (plane.name.clone(), i["text"].as_str().unwrap().to_string())
    };
    items.map(of).collect()
}

/// The hole of [`plate`], 12 mm wide at (20, 20) of the part.
fn hole(s: &mut Session, part: u64, body: &str) {
    run(s, "component.activate", json!({"component": part}));
    let hole = json!({"radius": 6, "height": 20, "base": [20, 20, -5], "axis": "Z", "operation": "cut", "targets": [body], "name": "Hole"});
    run(s, "solid.cylinder", hole);
    run(s, "component.activate", json!({"component": 0}));
}

/// Where the first circle of the sketch of `plane` is drawn.
fn circle_at(s: &Session, plane: &AnnotationPlane) -> Vec3 {
    let now = crate::cmd::annotation::plane_now(s, plane);
    let centre = now.sketch.curves.iter().find_map(|curve| match curve.kind {
        solidcraft_sketch::CurveKind::Circle { c, .. } => now.sketch.point(c),
        _ => None,
    });
    let frame = s.doc.annotation_plane_frame(&s.doc.evaluation_values(), &s.model.state(), plane).unwrap();
    frame.to_world(centre.unwrap())
}

/// Every annotation of the design is found on the model, and no letter is missing or repeated.
fn all_found(s: &mut Session, count: usize) {
    let listed = run(s, "annotation.list", json!({}));
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), count, "{listed}");
    assert!(items.iter().all(|i| i["status"] == "ok" && i["attention"].as_array().is_none_or(Vec::is_empty)), "{listed}");
}

/// The original stands 100 mm along x, and the copy 60 mm beside it: each annotation is on the copy's own body, and what
/// was picked in space moved along. Deleting the original leaves the copy's as they are.
#[test]
fn a_copy_has_its_own_annotations_and_notes_on_its_own_faces() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 100);
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [130, 20, 0]}));
    datum(&mut s, front, "B", json!({"edge": {"edge": [130, 0, 8]}}));
    frame(&mut s, front, "flatness", [130, 20, 8], &[]);
    frame(&mut s, front, "parallelism", [130, 20, 8], &["A"]);
    plane(&mut s, part, "Top", json!({"face": [130, 20, 8]}));
    run(&mut s, "annotation.standard", json!({"component": part, "standard": "asme"}));
    run(&mut s, "note.add", json!({"anchor": [130, 20, 8], "text": "Deburr all edges", "component": part, "requirement": true}));
    run(&mut s, "note.add", json!({"anchor": [130, 0, 4], "text": "On the front", "plane": front}));
    all_found(&mut s, 4);
    let before = s.doc.to_json();
    let original = planes(&s, part);

    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let new = reply["component"].as_u64().unwrap();
    assert_eq!(planes(&s, part), original);
    all_found(&mut s, 8);
    let copy = planes(&s, new);
    let names: Vec<&str> = copy.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Front", "Top"]);
    let mut ids: Vec<u64> = s.doc.annotations.ids().chain(s.doc.notes.iter().filter_map(|n| n.id.number())).collect();
    let all = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!((all, ids.len()), (16, 16));
    let letters: Vec<&str> = copy[0].datums.iter().map(|d| d.letters.as_str()).collect();
    assert_eq!(letters, ["A", "B"]);
    assert_eq!(copy[0].frames[1].datums, original[0].frames[1].datums);
    assert_eq!(s.doc.annotations.standards.get(&new), s.doc.annotations.standards.get(&part));
    for ((body, at), (old, was)) in picks(&copy[0]).into_iter().zip(picks(&original[0])) {
        assert_eq!((old.as_str(), body == old), ("P", false));
        near(at, [was.x, was.y + 60.0, was.z]);
    }
    let PlaneSource::Face { plane: at, .. } = &copy[1].on else { panic!("{:?}", copy[1].on) };
    let PlaneSource::Face { plane: was, .. } = &original[1].on else { panic!("{:?}", original[1].on) };
    near(at.origin, [was.origin.x, was.origin.y + 60.0, was.origin.z]);
    let notes: Vec<_> = s.doc.notes.iter().filter(|n| n.component == new).cloned().collect();
    assert_eq!(
        notes.iter().map(|n| (n.text.as_str(), n.plane)).collect::<Vec<_>>(),
        [("Deburr all edges", None), ("On the front", Some(copy[0].id))]
    );
    assert_eq!((notes[0].requirement, notes[1].requirement), (true, false), "the copy of an instruction is one too");
    near(notes[0].anchor, [130.0, 80.0, 8.0]);
    near(notes[1].anchor, [130.0, 60.0, 4.0]);

    let pasted = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), pasted);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&pasted).unwrap());
    reopened.refresh();
    all_found(&mut reopened, 8);
    run(&mut s, "component.delete", json!({"component": part}));
    all_found(&mut s, 4);
    assert_eq!(planes(&s, new), copy);
}

/// A part inside the copied one, in a turned original; and a body that came into the part from outside, which an import
/// stands in for in the copy.
#[test]
fn a_copy_takes_the_annotations_of_the_parts_inside_it_and_of_a_body_from_outside() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Unit", "parent": 0, "grounded": false}));
    let (unit, placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": unit, "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": placed, "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    // Turned, the cube is in x -10 to 0 and y 0 to 10.
    let front = plane(&mut s, inner, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [-10, 4, 5]}));
    run(&mut s, "note.add", json!({"anchor": [-3, 4, 10], "text": "Inside", "component": inner}));
    let reply = run(&mut s, "component.paste_new", json!({"component": unit, "translate": [0, 0, 50]}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    all_found(&mut s, 2);
    near(picks(&s.doc.annotations.planes[1])[0].1, [-10.0, 4.0, 55.0]);
    near(s.doc.notes[1].anchor, [-3.0, 4.0, 60.0]);
    assert_ne!(s.doc.annotations.planes[1].component, inner);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube", "operation": "new"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component": part, "bodies": ["Cube"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [1, 1, 0]}));
    dimension(&mut s, front, "vertical", json!([{"vertex": [0, 0, 0], "body": "Cube"}, {"vertex": [0, 0, 2], "body": "Cube"}]));
    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [20, 0, 0]}));
    assert_eq!((&reply["frozen_bodies"], &reply["notices"]), (&json!(["Cube"]), &json!([])), "{reply}");
    all_found(&mut s, 4);
    let new = reply["component"].as_u64().unwrap();
    assert_eq!(measured(&mut s, new), [("Front".to_string(), "2".to_string())]);
    near(picks(&s.doc.annotations.planes[1])[0].1, [21.0, 1.0, 0.0]);
}

/// What is on another part's body, or measures to it, has nothing to be on in the copy: it stays, and the reply says so.
/// So does a datum on such a dimension. The rest is copied.
#[test]
fn a_copy_names_the_annotations_that_stay_with_the_original() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 0);
    plate(&mut s, "Other", "Far", 300);
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [30, 20, 0]}));
    datum(&mut s, front, "B", json!({"face": [330, 20, 0]}));
    frame(&mut s, front, "flatness", [330, 20, 8], &[]);
    let side = plane(&mut s, part, "Far side", json!({"face": [330, 20, 8]}));
    run(&mut s, "note.add", json!({"anchor": [30, 20, 8], "text": "Deburr", "plane": side}));
    dimension(&mut s, front, "vertical", json!([{"vertex": [0, 0, 0], "body": "P"}, {"vertex": [0, 0, 8], "body": "P"}]));
    dimension(&mut s, front, "horizontal", json!([{"vertex": [60, 0, 8], "body": "P"}, {"vertex": [300, 0, 8], "body": "Far"}]));
    datum(&mut s, front, "C", json!({"dimension": "k2"}));

    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    let new = reply["component"].as_u64().unwrap();
    let stays = |what: &str| format!("{what} stays with the original: what it is on could not be copied");
    let mut want = vec![
        stays("annotation plane Far side, with what is on it,"),
        stays("datum B on Front"),
        stays(&format!("the {} frame on Front", solidcraft_geom::gdt::Characteristic::Flatness.text())),
        stays("dimension k2 on Front"),
        stays("datum C on Front"),
    ];
    want.sort();
    assert_eq!(reply["notices"], json!(want), "{reply}");
    let copy = planes(&s, new);
    assert_eq!((copy.len(), copy[0].datums.len(), copy[0].frames.len()), (1, 1, 0));
    assert_eq!(measured(&mut s, new), [("Front".to_string(), "8".to_string())]);
    let note = s.doc.notes.iter().find(|n| n.component == new).unwrap();
    assert_eq!((note.text.as_str(), note.plane), ("Deburr", None));
}

/// Pasted into a design in inches, which would read ASME: the part keeps the standard it was read in.
#[test]
fn a_part_pasted_into_another_design_keeps_its_annotations() {
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, "Plate", "P", 100);
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [130, 20, 0]}));
    run(&mut s, "note.add", json!({"anchor": [130, 20, 8], "text": "Deburr", "component": part}));
    let mut target = Session::default();
    run(&mut target, "document.units", json!({"units": "in"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    all_found(&mut target, 1);
    let copy = &target.doc.annotations.planes[0];
    near(picks(copy)[0].1, [130.0, 20.0, 0.0]);
    near(target.doc.notes[0].anchor, [130.0, 20.0, 8.0]);
    let standard = |s: &Session, component: u64| s.doc.annotations.standard_in_use(component, &s.doc.units);
    assert_eq!(standard(&target, copy.component), standard(&s, part));
}

/// Datum B is on another part, so it stays: the copied frame that names it is named too. Datum C was deleted, so the
/// original's frame misses it as the copy's does: no notice.
#[test]
fn a_copied_frame_whose_datum_stays_is_named() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 0);
    plate(&mut s, "Other", "Far", 300);
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    datum(&mut s, front, "A", json!({"face": [30, 20, 0]}));
    datum(&mut s, front, "B", json!({"face": [330, 20, 0]}));
    datum(&mut s, front, "C", json!({"face": [0, 20, 4]}));
    frame(&mut s, front, "surface_profile", [30, 20, 8], &["A", "B"]);
    frame(&mut s, front, "surface_profile", [60, 20, 4], &["A", "C"]);
    let c = s.doc.annotations.datum_lettered(part, "C").unwrap().id;
    run(&mut s, "annotation.datum.delete", json!({"datum": c}));

    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    let profile = solidcraft_geom::gdt::Characteristic::SurfaceProfile.text();
    let want = [
        "datum B on Front stays with the original: what it is on could not be copied".to_string(),
        format!("the {profile} frame on Front names datum B, which the copy does not have"),
    ];
    assert_eq!(reply["notices"], json!(want), "{reply}");
    let copy = planes(&s, reply["component"].as_u64().unwrap());
    assert_eq!((copy[0].datums.len(), copy[0].frames.len()), (1, 2));
}

/// Fill the design up to `planes` annotation planes and `notes` notes of its own.
fn fill(s: &mut Session, planes: usize, notes: usize) {
    plane(s, 0, "Own", json!({"view": "front"}));
    run(s, "note.add", json!({"anchor": [0, 0, 0], "text": "Own"}));
    let (own, note) = (s.doc.annotations.planes.last().unwrap().clone(), s.doc.notes.last().unwrap().clone());
    let doc = s.doc_mut();
    while doc.annotations.planes.len() < planes {
        let id = doc.allocate_id().unwrap();
        doc.annotations.planes.push(AnnotationPlane { id, ..own.clone() });
    }
    while doc.notes.len() < notes {
        let id = doc.new_object_id().unwrap();
        doc.notes.push(solidcraft_doc::notes::Note { id, ..note.clone() });
    }
}

/// A design holds 1,000 annotation planes and 1,000 notes. With room for one more of each, a part is pasted with
/// the first of its planes and notes, and the reply counts the rest.
#[test]
fn annotations_past_the_limit_of_a_design_stay_and_the_part_is_pasted() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 0);
    for name in ["First", "Second", "Third"] {
        plane(&mut s, part, name, json!({"view": "front"}));
    }
    for text in ["One", "Two"] {
        run(&mut s, "note.add", json!({"anchor": [30, 20, 8], "text": text, "component": part}));
    }
    fill(&mut s, 999, 999);
    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    let want = [
        "1 note stays with the original: a design has at most 1000 notes",
        "2 annotation planes stay with the original: a design has at most 1000 annotation planes",
    ];
    let mut notices: Vec<String> = serde_json::from_value(reply["notices"].clone()).unwrap();
    notices.sort();
    assert_eq!(notices, want, "{reply}");
    let new = reply["component"].as_u64().unwrap();
    let names: Vec<String> = planes(&s, new).into_iter().map(|p| p.name).collect();
    let notes: Vec<&str> = s.doc.notes.iter().filter(|n| n.component == new).map(|n| n.text.as_str()).collect();
    assert_eq!((names, notes), (vec!["First".to_string()], vec!["One"]));
    assert_eq!((s.doc.annotations.planes.len(), s.doc.notes.len()), (1000, 1000));
}

/// #44672: Break Link brings in a linked part's datum, frame and the plane on its top on the part's body, also when the
/// body was renamed in this design first.
#[test]
fn break_link_keeps_the_annotations_of_a_part_whose_body_was_renamed_here() {
    let dir = std::env::temp_dir().join(format!("solidcraft-annotation-rename-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bracket.sc");
    let mut part = Session::default();
    let (inner, _) = plate(&mut part, "Bracket", "Plate", 0);
    let front = plane(&mut part, inner, "Front", json!({"view": "front"}));
    plane(&mut part, inner, "Top", json!({"face": [30, 20, 8]}));
    datum(&mut part, front, "A", json!({"face": [30, 20, 0]}));
    frame(&mut part, front, "flatness", [30, 20, 8], &[]);
    run(&mut part, "file.save", json!({"path": path}));
    for renamed in [None, Some("Base")] {
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": path, "name": "Linked"}))["component"].as_u64().unwrap();
        if let Some(name) = renamed {
            run(&mut s, "body.rename", json!({"body": "Plate", "name": name}));
        }
        let reply = run(&mut s, "component.break_link", json!({"component": linked}));
        assert_eq!(reply["history"], true, "{renamed:?}: {reply}");
        all_found(&mut s, 2);
        let listed = run(&mut s, "annotation.plane.list", json!({}));
        assert!(listed["planes"].as_array().unwrap().iter().all(|p| p["status"] == "ok"), "{renamed:?}: {listed}");
        let body = renamed.unwrap_or("Plate");
        let on: Vec<String> = s.doc.annotations.planes.iter().flat_map(|p| picks(p).into_iter().map(|(b, _)| b)).collect();
        assert_eq!(on, [body, body], "{renamed:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Break Link into a design with no room for the note of a part inside the linked one: the history comes in, the note
/// stays, and the reply says so.
#[test]
fn break_link_brings_the_history_in_where_a_note_has_no_room() {
    let dir = std::env::temp_dir().join(format!("solidcraft-annotation-limit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.sc");
    let mut part = Session::default();
    let (inner, _) = plate(&mut part, "Inner", "P", 0);
    run(&mut part, "note.add", json!({"anchor": [30, 20, 8], "text": "Deburr", "component": inner}));
    run(&mut part, "file.save", json!({"path": path}));
    for (notes, arrives) in [(999, true), (1000, false)] {
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": path, "name": "Part"}))["component"].as_u64().unwrap();
        fill(&mut s, 1, notes);
        let reply = run(&mut s, "component.break_link", json!({"component": linked}));
        assert_eq!(reply["history"], true, "{notes} notes: {reply}");
        let said = reply["notices"].to_string().contains("1 note stays with the original: a design has at most 1000 notes");
        assert_eq!((s.doc.notes.iter().any(|n| n.text == "Deburr"), said), (arrives, !arrives), "{notes} notes: {reply}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #34414: a copied note is linked to the copy's own body, and follows it: also to a body that came into the part from
/// outside, moved there, which an import stands in for in the copy.
#[test]
fn a_copied_note_is_linked_to_the_copy_and_follows_it() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 100);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 50], "body_name": "Cube", "operation": "new"}));
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Cube"], "component": part}));
    let on = [[130, 20, 8], [130, 0, 8], [100, 0, 8], [104, 5, 60]];
    for at in on {
        run(&mut s, "note.add", json!({"anchor": at, "text": "x", "component": part, "link": true}));
    }
    run(&mut s, "note.add", json!({"text": "x", "component": part, "link": {"body": "P", "offset": [1, 2, 3]}}));
    let plate = s.doc.features[0].id;
    run(&mut s, "note.add", json!({"text": "x", "component": part, "link": {"feature": plate, "offset": [5, 5, 5]}}));
    let of = |s: &mut Session, component: u64| -> Vec<Value> {
        let listed = run(s, "note.list", json!({}));
        listed["notes"].as_array().unwrap().iter().filter(|n| n["component"].as_u64().unwrap_or(0) == component).cloned().collect()
    };
    let kinds = |notes: &[Value]| notes.iter().map(|n| n["link"]["kind"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let at = |note: &Value, want: [f64; 3]| {
        let p: Vec<f64> = note["anchor"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert_eq!(note["link"]["status"], "ok", "{note}");
        near(Vec3::new(p[0], p[1], p[2]), want);
    };
    let original = of(&mut s, part);
    assert_eq!(kinds(&original), ["face", "edge", "corner", "face", "body", "feature"]);

    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let new = reply["component"].as_u64().unwrap();
    let copy = of(&mut s, new);
    assert_eq!(kinds(&copy), kinds(&original));
    let want = [[130., 80., 8.], [130., 60., 8.], [100., 60., 8.], [104., 65., 60.], [101., 62., 3.], [105., 65., 5.]];
    for ((note, was), want) in copy.iter().zip(&original).zip(want) {
        assert_ne!((&note["link"]["body"], &note["link"]["feature"]), (&was["link"]["body"], &was["link"]["feature"]));
        at(note, want);
    }
    let boxed = s.doc.features.iter().rfind(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": boxed, "set": {"height": "12"}}));
    at(&of(&mut s, new)[0], [130.0, 80.0, 12.0]);
    at(&of(&mut s, part)[0], [130.0, 20.0, 8.0]);
}

/// #34414: a note of the part linked to a body that is not copied is a point in space in the copy, and the reply says so.
#[test]
fn a_copied_note_linked_to_what_stays_is_a_point_in_space() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Outside", "operation": "new"}));
    let (part, _) = plate(&mut s, "Plate", "P", 100);
    run(&mut s, "note.add", json!({"anchor": [5, 5, 10], "text": "Beside", "component": part, "link": true}));
    let link = s.doc.notes[0].link.clone();
    assert!(link.is_some());
    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    assert!(reply["notices"].to_string().contains("the link of the note \\\"Beside\\\""), "{reply}");
    assert_eq!((&s.doc.notes[0].link, &s.doc.notes[1].link), (&link, &None));
}

/// The trace of an origin plane is copied by whatever name it was projected, and so are all bodies of a feature of the
/// part.
#[test]
fn a_copy_has_what_was_projected_from_an_origin_plane_or_a_feature() {
    for of in [json!({"plane": "XZ"}), json!({"plane": "xz"}), json!({"plane": "front"}), json!({"plane": "Top"}), json!({"feature": "Slab"})] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Plate", "parent": 0, "grounded": false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "body_name": "P", "operation": "new", "name": "Slab"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let side = plane(&mut s, part, "Side", json!({"view": "right"}));
        run(&mut s, "sketch.project", json!({"sketch": side, "refs": [of.clone()]}));
        let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
        let [original, copy] = [part, reply["component"].as_u64().unwrap()].map(|c| planes(&s, c)[0].sketch.clone());
        assert_eq!((original.links.len(), copy.links.len()), (1, 1), "{of}: {reply}");
        assert_eq!(copy.curves.len(), original.curves.len(), "{of}");
    }
}

/// The plate's height on a plane for a view, and the width of its hole on a plane on its top, each with a datum or a frame
/// on it. The copy's measure the copy, are drawn on it, and follow it alone when it is changed.
#[test]
fn a_copy_has_its_own_dimensions_and_what_is_on_them() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 0);
    hole(&mut s, part, "P");
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    let top = plane(&mut s, part, "Top", json!({"face": [50, 20, 8]}));
    dimension(&mut s, front, "vertical", json!([{"vertex": [0, 0, 0], "body": "P"}, {"vertex": [0, 0, 8], "body": "P"}]));
    dimension(&mut s, top, "diameter", json!([{"edge": [26, 20, 8], "body": "P"}]));
    datum(&mut s, front, "A", json!({"face": [30, 20, 0]}));
    datum(&mut s, front, "B", json!({"dimension": "k1"}));
    let params = json!({"plane": top, "controls": {"dimension": "k1"}, "at": [30, 20], "characteristic": "position", "tolerance_mm": 0.05,
                        "diameter": true, "datums": [{"letters": "A"}]});
    run(&mut s, "annotation.frame.add", params);
    all_found(&mut s, 5);
    let sizes = |height: &str| [("Front".to_string(), height.to_string()), ("Top".to_string(), "⌀12".to_string())];
    assert_eq!(measured(&mut s, part), sizes("8"));
    let original = planes(&s, part);
    near(circle_at(&s, &original[1]), [20.0, 20.0, 8.0]);

    let reply = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let new = reply["component"].as_u64().unwrap();
    all_found(&mut s, 10);
    assert_eq!((planes(&s, part), measured(&mut s, part), measured(&mut s, new)), (original.clone(), sizes("8").to_vec(), sizes("8").to_vec()));
    let copy = planes(&s, new);
    for (plane, was) in copy.iter().zip(&original) {
        let bodies = plane.sketch.linked_bodies();
        assert!(!bodies.is_empty() && bodies.iter().all(|body| *body != "P"), "{}: {bodies:?}", plane.name);
        let on = |plane: &AnnotationPlane| -> Vec<bool> {
            let datums = plane.datums.iter().map(|d| &d.controls).chain(plane.frames.iter().map(|f| &f.controls));
            datums.map(|on| matches!(on, ModelControls::Dimension { constraint } if constraint == "k1")).collect()
        };
        assert_eq!(on(plane), on(was), "{}", plane.name);
    }
    near(circle_at(&s, &copy[1]), [20.0, 80.0, 8.0]);

    // A copy of the copy, and the copy alone made 12 mm high.
    let again = run(&mut s, "component.paste_new", json!({"component": new, "translate": [0, 60, 0]}))["component"].as_u64().unwrap();
    near(circle_at(&s, &planes(&s, again)[1]), [20.0, 140.0, 8.0]);
    let copied_box = s.doc.features.iter().find(|f| f.component == new).unwrap().name.clone();
    run(&mut s, "timeline.edit", json!({"feature": copied_box, "set": {"height": 12}}));
    assert_eq!([part, new, again].map(|c| measured(&mut s, c)[0].1.clone()), ["8", "12", "8"]);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    all_found(&mut reopened, 15);
    assert_eq!(measured(&mut reopened, new), sizes("12"));
    run(&mut s, "component.delete", json!({"component": part}));
    all_found(&mut s, 10);
}

/// Into a parent that lies on its side: the dimensions on a plane for a view and on a plane on a face measure the copy
/// and lie on it.
#[test]
fn a_turned_copy_has_its_dimensions() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, "Plate", "P", 0);
    hole(&mut s, part, "P");
    let turned = run(&mut s, "component.create", json!({"name": "Turned", "parent": 0, "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let turn = json!({"occurrence": turned["occurrence"], "space": "world", "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0]});
    run(&mut s, "occurrence.move", turn);
    let front = plane(&mut s, part, "Front", json!({"view": "front"}));
    let top = plane(&mut s, part, "Top", json!({"face": [50, 20, 8]}));
    dimension(&mut s, front, "horizontal", json!([{"vertex": [0, 0, 0], "body": "P"}, {"vertex": [60, 0, 0], "body": "P"}]));
    dimension(&mut s, top, "diameter", json!([{"edge": [26, 20, 8], "body": "P"}]));
    dimension(&mut s, top, "aligned", json!([{"vertex": [0, 0, 8], "body": "P"}, {"vertex": [0, 40, 8], "body": "P"}]));
    let reply = run(&mut s, "component.paste_new", json!({"component": part, "parent": turned["component"]}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let new = reply["component"].as_u64().unwrap();
    let want = [("Front", "60"), ("Top", "⌀12"), ("Top", "40")].map(|(plane, text)| (plane.to_string(), text.to_string()));
    assert_eq!((measured(&mut s, part), measured(&mut s, new)), (want.to_vec(), want.to_vec()));
    // The turn takes (x, y, z) to (x, -z, y).
    near(circle_at(&s, &planes(&s, new)[1]), [20.0, -8.0, 20.0]);
    all_found(&mut s, 6);
}
