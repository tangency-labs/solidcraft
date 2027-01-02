//! The annotations, notes and named selections of a component in the file Extract to File writes (#42842).

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom as _;

use crate::Session;

#[track_caller]
fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn id(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap()
}

/// A point of the unit below, in its own frame, where the design has it: turned a quarter turn about Z and moved to
/// x = 100, its second placement `y` further along Y.
fn placed([x, y, z]: [f64; 3], along: f64) -> Value {
    json!([100.0 - y, x + along, z])
}

fn plane(s: &mut Session, component: u64, name: &str, on: Value) -> u64 {
    id(&run(s, "annotation.plane.add", json!({"component": component, "name": name, "on": on})), "plane")
}

fn datum(s: &mut Session, plane: u64, letters: &str, face: Value) {
    run(s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": face}, "at": [30, 20], "letters": letters}));
}

const TOP: [f64; 3] = [25.0, 15.0, 8.0];
const PIN_TOP: [f64; 3] = [5.5, 5.5, 18.0];

/// A block `Base` in the assembly, and a component `Unit` with a subcomponent `Pin` on it, turned, moved and placed
/// twice. All three have annotations, notes and named selections. Returns the unit and the pin.
fn assembly() -> (Session, u64, u64) {
    let mut s = Session::default();
    let block = |s: &mut Session, name: &str, size: [i32; 3], corner: [i32; 3]| {
        let [length, width, height] = size;
        let p = json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name});
        run(s, "solid.box", p);
    };
    block(&mut s, "Base", [10, 10, 10], [0, -50, 0]);
    let unit = run(&mut s, "component.create", json!({"name": "Unit", "grounded": false}));
    let (unit, first) = (id(&unit, "component"), id(&unit, "occurrence"));
    block(&mut s, "UnitBody", [30, 20, 8], [0, 0, 0]);
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": unit}));
    let (pin, on_unit) = (id(&pin, "component"), id(&pin, "occurrence"));
    block(&mut s, "PinBody", [4, 4, 10], [0, 0, 0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": on_unit, "translate": [5, 5, 8]}));
    run(&mut s, "occurrence.move", json!({"occurrence": first, "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [100, 0, 0]}));
    let second = id(&run(&mut s, "occurrence.copy", json!({"component": unit, "translate": [0, 200, 0]})), "occurrence");

    let side = plane(&mut s, unit, "Side", json!({"view": "front"}));
    plane(&mut s, unit, "Top", json!({"face": placed(TOP, 0.0)}));
    let pin_side = plane(&mut s, pin, "Pin side", json!({"view": "front"}));
    let front = plane(&mut s, 0, "Assembly", json!({"view": "front"}));
    datum(&mut s, side, "A", placed(TOP, 0.0));
    datum(&mut s, side, "B", json!({"point": placed(TOP, 200.0), "path": [second]}));
    datum(&mut s, side, "C", json!([5, -45, 10]));
    datum(&mut s, pin_side, "A", placed(PIN_TOP, 0.0));
    datum(&mut s, front, "A", json!([5, -45, 10]));
    run(&mut s, "sketch.project", json!({"sketch": side, "refs": [{"edge": [15, 0, 8]}]}));
    run(&mut s, "sketch.dimension", json!({"sketch": side, "entities": ["l1"]}));
    let size = s.doc.annotations.plane(side).unwrap().sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    for controls in [json!({"face": placed(PIN_TOP, 0.0)}), json!({"dimension": size})] {
        let characteristic = if controls.get("face").is_some() { "flatness" } else { "straightness" };
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": side, "controls": controls, "at": [30, 40], "characteristic": characteristic, "tolerance_mm": 0.05}),
        );
    }
    run(&mut s, "note.add", json!({"plane": side, "anchor": placed(TOP, 0.0), "text": "unit"}));
    run(&mut s, "note.add", json!({"component": pin, "anchor": placed(PIN_TOP, 0.0), "text": "pin"}));
    run(&mut s, "note.add", json!({"component": 0, "anchor": [5, -45, 10], "text": "base"}));
    run(&mut s, "annotation.standard", json!({"component": unit, "standard": "asme"}));
    let copy = {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.definition_name() == "UnitBody" && b.name != "UnitBody").unwrap().name.clone()
    };
    let items = json!([
        {"type": "face", "body": "UnitBody", "point": placed(TOP, 0.0)},
        {"type": "face", "body": copy, "point": placed(TOP, 200.0)},
        {"type": "face", "body": "PinBody", "point": placed(PIN_TOP, 0.0)},
        {"type": "occurrence", "path": [first, on_unit]},
        {"type": "body", "name": "Base"},
    ]);
    run(&mut s, "named_selection.save", json!({"name": "Unit", "items": items}));
    run(&mut s, "named_selection.save", json!({"name": "Base only", "items": [{"type": "body", "name": "Base"}]}));
    (s, unit, pin)
}

/// Kind or name, component and status of each annotation and plane.
fn read(s: &mut Session) -> Vec<(String, u64, String)> {
    let row = |v: &Value, name: &str| (v[name].as_str().unwrap().to_string(), id(v, "component"), v["status"].as_str().unwrap().to_string());
    let planes = run(s, "annotation.plane.list", json!({}));
    let list = run(s, "annotation.list", json!({}));
    let planes = planes["planes"].as_array().unwrap().iter().map(|v| row(v, "name"));
    planes.chain(list["items"].as_array().unwrap().iter().map(|v| row(v, "kind"))).collect()
}

/// What `annotation.check` says about the design.
fn findings(s: &mut Session) -> Vec<String> {
    let checked = run(s, "annotation.check", json!({}));
    checked["findings"].as_array().unwrap().iter().map(|f| f["why"].as_str().unwrap().to_string()).collect()
}

fn ok(rows: &[(&str, u64)]) -> Vec<(String, u64, String)> {
    rows.iter().map(|(name, component)| (name.to_string(), *component, "ok".to_string())).collect()
}

#[track_caller]
fn at(v: &Value, want: [f64; 3]) {
    let got = Vec3::from(serde_json::from_value::<[f64; 3]>(v.clone()).unwrap());
    assert!(got.dist(Vec3::from(want)) < 1e-9, "{v} is not {want:?}");
}

/// In the new file the unit's annotations are the root's and the pin's its own, all found, with their points where
/// the unit is there. What is on the assembly's block stays in the assembly, and is said. Nothing of the assembly's
/// own comes along.
#[test]
fn an_extracted_file_has_the_components_own_annotations_notes_and_selections() {
    let dir = crate::tests::Folder::new("extract-annotations");
    let (mut s, unit, pin) = assembly();
    let file = dir.path("unit.sc");
    let mut before = findings(&mut s);
    let out = run(&mut s, "component.extract", json!({"component": unit, "path": file}));
    let notices: Vec<&str> = out["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(notices, ["datum C on Side stays in this design: what it is on is not in unit"]);

    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    let mut rows = read(&mut part);
    rows.sort();
    let mut want =
        ok(&[("Side", 0), ("Top", 0), ("Pin side", pin), ("dimension", 0), ("datum", 0), ("datum", 0), ("frame", 0), ("frame", 0), ("datum", pin)]);
    want.sort();
    assert_eq!(rows, want);
    // The frame on the unit's plane for the pin's face is found as it was in the assembly, and nothing else.
    before.retain(|why| !why.contains("`Base`"));
    assert_eq!(before, [format!("body `PinBody` belongs to component {pin}, and its plane to component {unit}")]);
    assert_eq!(findings(&mut part), [format!("body `PinBody` belongs to component {pin}, and its plane to component 0")]);
    let list = run(&mut part, "annotation.list", json!({}));
    for item in list["items"].as_array().unwrap().iter().filter(|item| !item["record"]["controls"]["face"].is_null()) {
        let on_pin = item["references"][0]["body"] == "PinBody";
        at(&item["record"]["controls"]["face"]["at"], if on_pin { PIN_TOP } else { TOP });
    }
    // The plane on the face is the face's, 8 mm up.
    let top = part.doc.annotations.planes.iter().find(|p| p.name == "Top").unwrap();
    let solidcraft_doc::annotations::PlaneSource::Face { plane, .. } = &top.on else { panic!("{top:?}") };
    assert!((plane.origin.z - 8.0).abs() < 1e-9 && plane.x.z.abs() < 1e-9 && plane.y.z.abs() < 1e-9, "{plane:?}");
    assert_eq!(part.doc.annotations.standards.keys().copied().collect::<Vec<_>>(), [0]);

    let notes = run(&mut part, "note.list", json!({}));
    let notes = notes["notes"].as_array().unwrap();
    assert_eq!(notes.iter().map(|n| (n["text"].as_str().unwrap(), id(n, "component"))).collect::<Vec<_>>(), [("unit", 0), ("pin", pin)]);
    at(&notes[0]["anchor"], TOP);
    at(&notes[1]["anchor"], PIN_TOP);

    // One item for the face picked on both placements, the pin's face and its placement.
    assert_eq!(part.doc.named_selections.iter().map(|x| (x.name.as_str(), x.items.len())).collect::<Vec<_>>(), [("Unit", 3)]);
    let applied = run(&mut part, "named_selection.apply", json!({"selection": "Unit"}));
    assert_eq!((id(&applied, "selected"), id(&applied, "skipped")), (3, 0));
    at(&part.doc.named_selections[0].items[0]["point"], TOP);
}

/// #34414: a linked note is linked to the same in the file, where the unit is there, whichever placement it was linked
/// through, and follows it. One linked to the assembly's block is a point there, and the reply says so.
#[test]
fn a_linked_note_is_linked_in_the_file_too() {
    let dir = crate::tests::Folder::new("extract-linked-notes");
    let (mut s, unit, pin) = assembly();
    let maker = |s: &Session, body: &str| s.doc.features.iter().find(|f| f.body_names.iter().any(|name| name == body)).unwrap().id;
    let block = maker(&s, "UnitBody");
    for (component, text, place) in [
        (unit, "face", json!({"anchor": placed(TOP, 0.0), "link": true})),
        (unit, "second", json!({"anchor": placed(TOP, 200.0), "link": true})),
        (pin, "on pin", json!({"anchor": placed(PIN_TOP, 0.0), "link": true})),
        (unit, "body", json!({"link": {"body": "UnitBody", "offset": [1, 2, 3]}})),
        (unit, "feature", json!({"link": {"feature": block, "offset": [4, 5, 6]}})),
        (unit, "on base", json!({"anchor": [5, -45, 10], "link": true})),
    ] {
        let mut note = json!({"component": component, "text": text, "requirement": text == "face"});
        note.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
        run(&mut s, "note.add", note);
    }
    assert!(s.doc.notes.iter().skip(3).all(|n| n.link.is_some()));
    let file = dir.path("unit.sc");
    let out = run(&mut s, "component.extract", json!({"component": unit, "path": file}));
    let said = "the link of the note \"on base\" stays in this design: what it is on is not in unit";
    assert!(out["notices"].as_array().unwrap().iter().filter(|n| n.as_str().unwrap().contains("the link of")).eq([said]), "{out}");

    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    let listed = |part: &mut Session| -> Vec<Value> {
        let notes = run(part, "note.list", json!({}))["notes"].as_array().unwrap().clone();
        notes.into_iter().filter(|n| !["unit", "pin"].contains(&n["text"].as_str().unwrap())).collect()
    };
    let notes = listed(&mut part);
    let rows: Vec<_> = notes.iter().map(|n| (n["text"].as_str().unwrap(), n["link"]["kind"].as_str(), n["link"]["status"].as_str())).collect();
    let linked = |text, kind| (text, Some(kind), Some("ok"));
    let want = [linked("face", "face"), linked("second", "face"), linked("on pin", "face"), linked("body", "body"), linked("feature", "feature")];
    assert_eq!(rows, [&want[..], &[("on base", None, None)]].concat());
    for (note, want) in notes.iter().zip([TOP, TOP, PIN_TOP, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]) {
        at(&note["anchor"], want);
    }
    assert_eq!(notes.iter().map(|n| n["requirement"] == true).collect::<Vec<_>>(), [true, false, false, false, false, false]);
    // (the block's point, where the unit is turned back: x and y of the unit are y and 100 - x of the assembly)
    at(&notes[5]["anchor"], [-45.0, 95.0, 10.0]);

    let block = maker(&part, "UnitBody");
    run(&mut part, "timeline.edit", json!({"feature": block, "set": {"height": "12"}}));
    at(&listed(&mut part)[0]["anchor"], [25.0, 15.0, 12.0]);
}

/// Where the assembly has the annotation plane `id` now, in the design's frame.
fn frame_of(s: &Session, id: u64) -> cad_values::Plane {
    let plane = s.doc.annotations.plane(id).unwrap();
    s.doc.annotation_plane_frame(&s.doc.evaluation_values(), &s.model.state(), plane).unwrap()
}

/// A datum of a subcomponent's plane that is on another part stays in the assembly, as the reply says: on a plane of
/// the design's own, where the plane was, as the subcomponent is gone from it. The rest of the plane is in the file. A
/// frame there that names this datum goes along with its face, and the reply says that its datum doesn't.
#[test]
fn what_is_not_on_a_subcomponent_stays_when_its_plane_goes() {
    let dir = crate::tests::Folder::new("extract-annotations-left");
    let (mut s, unit, pin) = assembly();
    let side = s.doc.annotations.planes.iter().find(|p| p.name == "Pin side").unwrap().id;
    datum(&mut s, side, "C", json!([5, -45, 10]));
    let p = json!({
        "plane": side, "controls": {"face": placed(PIN_TOP, 0.0)}, "at": [30, 40],
        "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "C"}],
    });
    run(&mut s, "annotation.frame.add", p);
    let (before, at) = (s.doc.annotations.clone(), frame_of(&s, side));
    let kept = before.plane(side).unwrap().datums.iter().find(|d| d.letters == "C").unwrap().clone();

    let file = dir.path("unit.sc");
    let out = run(&mut s, "component.extract", json!({"component": unit, "path": file}));
    let notices: Vec<&str> = out["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for said in [
        "datum C on Pin side stays in this design: what it is on is not in unit",
        "the ∥ frame on Pin side goes into unit without its datum C, which stays in this design",
    ] {
        assert!(notices.contains(&said), "{said}: {notices:?}");
    }
    let plane = s.doc.annotations.plane(side).unwrap().clone();
    assert_eq!((plane.component, plane.frames.len()), (0, 0));
    assert_eq!(plane.datums, [kept]);
    let now = frame_of(&s, side);
    assert!(now.origin.dist(at.origin) < 1e-9 && now.x.dist(at.x) < 1e-9 && now.y.dist(at.y) < 1e-9, "{now:?} is not {at:?}");
    let rows = read(&mut s);
    assert!(rows.iter().filter(|row| row.0 == "Pin side").eq(&ok(&[("Pin side", 0)])), "{rows:?}");
    assert!(rows.iter().filter(|row| row.0 == "datum" && row.1 == 0).eq(&ok(&[("datum", 0), ("datum", 0)])), "{rows:?}");

    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    let there = part.doc.annotations.plane(side).unwrap();
    let letters: Vec<&str> = there.datums.iter().map(|d| d.letters.as_str()).collect();
    assert_eq!((there.component, letters, there.frames.len()), (pin, vec!["A"], 1));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations, before);
}

/// What is projected onto a plane of the part from a sketch of the assembly stays out of the file, like what is projected
/// from another part.
#[test]
fn a_projection_of_a_sketch_outside_the_part_is_not_in_the_file() {
    let dir = crate::tests::Folder::new("extract-annotations-sketch");
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Outside"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 5]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let unit = id(&run(&mut s, "component.create", json!({"name": "Unit", "grounded": false})), "component");
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 8, "operation": "new", "body_name": "UnitBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let side = plane(&mut s, unit, "Side", json!({"view": "front"}));
    datum(&mut s, side, "A", json!(TOP));
    run(&mut s, "sketch.project", json!({"sketch": side, "refs": [{"sketch": "Outside", "curve": "l1"}]}));
    let before = s.doc.annotations.clone();
    let file = dir.path("unit.sc");
    let out = run(&mut s, "component.extract", json!({"component": unit, "path": file}));
    assert_eq!(out["notices"], json!(["what is projected onto Side, with its dimensions, stays in this design: what it is on is not in unit"]));
    assert_eq!(s.doc.annotations.plane(side).unwrap().sketch, before.plane(side).unwrap().sketch, "it stays in the assembly");
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    let there = part.doc.annotations.plane(side).unwrap();
    assert_eq!((there.sketch.links.len(), there.datums.len()), (0, 1));
}

/// A selected corner goes along with its body, and so does what is selected on a linked part that is placed in the
/// component and elsewhere: there, on the placement in the component only.
#[test]
fn corners_and_shared_linked_parts_stay_in_the_named_selections() {
    let dir = crate::tests::Folder::new("extract-annotations-shared");
    let mut s = Session::default();
    let block = id(&run(&mut s, "component.create", json!({"name": "Block"})), "component");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BlockBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}));
    let (holder, placed_at) = (id(&holder, "component"), id(&holder, "occurrence"));
    run(&mut s, "solid.box", json!({"length": 60, "width": 5, "height": 2, "body_name": "HolderBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = id(&run(&mut s, "occurrence.copy", json!({"component": block, "translate": [30, 0, 0]})), "occurrence");
    run(&mut s, "occurrence.reparent", json!({"occurrence": copy, "parent": holder}));
    run(&mut s, "occurrence.move", json!({"occurrence": placed_at, "translate": [0, 100, 0]}));
    run(&mut s, "file.save", json!({"path": dir.path("assembly.sc")}));
    run(&mut s, "component.extract", json!({"component": block, "path": dir.path("block.sc")}));
    let inner = {
        let world = s.world_state().unwrap();
        let at = |b: &&solidcraft_doc::ModelBody| b.definition_name() == "BlockBody" && b.body.exact_bounds().unwrap().min.y > 50.0;
        world.bodies.iter().find(at).unwrap().name.clone()
    };
    let save = |s: &mut Session, name: &str, items: Value| {
        run(s, "named_selection.save", json!({"name": name, "items": items}));
    };
    save(&mut s, "Corner", json!([{"type": "vertex", "body": "HolderBody", "point": [60, 105, 2]}]));
    save(
        &mut s,
        "Shared",
        json!([{"type": "face", "body": inner, "point": [35, 105, 10]}, {"type": "vertex", "body": inner, "point": [30, 100, 10]}]),
    );
    save(&mut s, "Elsewhere", json!([{"type": "body", "name": "BlockBody"}]));
    let file = dir.path("holder.sc");
    run(&mut s, "component.extract", json!({"component": holder, "path": file}));

    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    let kept: Vec<_> = part.doc.named_selections.iter().map(|x| (x.name.as_str(), x.items.len())).collect();
    assert_eq!(kept, [("Corner", 1), ("Shared", 2)]);
    let corner = part.doc.named_selections[0].items[0].clone();
    assert_eq!(corner["body"], "HolderBody");
    at(&corner["point"], [60.0, 5.0, 2.0]);
    let [face, vertex] = &part.doc.named_selections[1].items[..] else { panic!("two items") };
    assert_eq!(face["body"], vertex["body"]);
    at(&face["point"], [35.0, 5.0, 10.0]);
    at(&vertex["point"], [30.0, 0.0, 10.0]);
    for (name, items) in [("Corner", 1), ("Shared", 2)] {
        let applied = run(&mut part, "named_selection.apply", json!({"selection": name}));
        assert_eq!((id(&applied, "selected"), id(&applied, "skipped")), (items, 0), "{name}");
    }
}

/// In the assembly the unit keeps what it had, once: a link brings in no annotations. The pin is not a component
/// there any more, and what it had is in the file; Break Link brings it in with the pin, and Undo brings it back.
#[test]
fn an_extracted_component_keeps_its_annotations_in_the_assembly_once() {
    let dir = crate::tests::Folder::new("extract-annotations-assembly");
    let (mut s, unit, pin) = assembly();
    let before = (s.doc.annotations.clone(), s.doc.notes.clone(), s.doc.named_selections.clone());
    run(&mut s, "component.extract", json!({"component": unit, "path": dir.path("unit.sc")}));
    let names = |s: &Session| s.doc.annotations.planes.iter().map(|p| (p.name.clone(), p.component)).collect::<Vec<_>>();
    let kept = [("Side".to_string(), unit), ("Top".to_string(), unit), ("Assembly".to_string(), 0)];
    assert_eq!(names(&s), kept);
    assert_eq!(s.doc.notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["unit", "base"]);
    let design = dir.path("assembly.sc");
    run(&mut s, "file.save", json!({"path": design}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": design}));
    assert_eq!(names(&reopened), kept);
    run(&mut reopened, "component.break_link", json!({"component": unit}));
    assert!(names(&reopened).iter().filter(|(_, component)| *component == unit).eq(&kept[..2]), "{:?}", names(&reopened));
    let planes = &reopened.doc.annotations.planes;
    let pins: Vec<_> = planes.iter().filter(|p| p.name == "Pin side").map(|p| (p.component != unit, p.datums.len())).collect();
    assert_eq!((planes.len(), pins), (4, vec![(true, 1)]));
    let mut texts: Vec<&str> = reopened.doc.notes.iter().map(|n| n.text.as_str()).collect();
    texts.sort_unstable();
    assert_eq!(texts, ["base", "pin", "unit"]);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!((s.doc.annotations.clone(), s.doc.notes.clone(), s.doc.named_selections.clone()), before);
    assert!(s.doc.annotations.planes.iter().any(|p| p.component == pin));
}
