//! A linked design's own components, kept as components of the design that links it (#5526).
//! Sizes are chosen so every expected box and volume is plain arithmetic: a plate 40 x 20 x 5
//! (4000 mm3), a pin 4 x 6 x 10 (240 mm3) and a rail 40 x 2 x 2 (160 mm3).

use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-tree-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // macOS's temporary folder is under /var, a link to /private/var, and a design opened from
    // it names its links by their real path; the folder's own real path keeps the two alike.
    // (Windows' real path is a `\\?\` path, so only macOS.)
    if cfg!(target_os = "macos") { dir.canonicalize().unwrap_or(dir) } else { dir }
}

fn open(path: &Path) -> Session {
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

/// A part: one box with a corner at the origin, and a part number.
fn save_part(path: &Path, size: [f64; 3], body: &str, number: &str) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": body}));
    run(&mut part, "document.metadata.set", json!({"values": {"part_number": number}}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// `unit.sc`, an assembly of 4640 mm3: a rail of its own, a linked plate, and a linked pin
/// placed twice, the second turned a quarter turn about Z through its corner at (30, 5).
fn save_unit(dir: &Path) -> PathBuf {
    let (plate, pin, unit) = (dir.join("plate.sc"), dir.join("pin.sc"), dir.join("unit.sc"));
    save_part(&plate, [40.0, 20.0, 5.0], "Plate", "PL-1");
    save_part(&pin, [4.0, 6.0, 10.0], "Pin", "PN-1");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 2, "height": 2, "corner": [0, 22, 0], "body_name": "Rail"}));
    run(&mut s, "component.insert_design", json!({"path": plate, "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": pin, "translate": [5, 5, 5], "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": pin, "reuse": true, "translate": [30, 5, 5]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "pin:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": [30, 5, 0]}));
    run(&mut s, "document.metadata.set", json!({"values": {"part_number": "UNIT-1", "description": "Bearing unit"}}));
    run(&mut s, "file.save", json!({"path": unit}));
    unit
}

/// The box around every body the design shows, in micrometres, sorted.
fn boxes(s: &Session) -> Vec<[i64; 6]> {
    let world = s.world_state().unwrap();
    let mut out: Vec<[i64; 6]> = world
        .bodies
        .iter()
        .map(|b| {
            let x = b.body.exact_bounds().unwrap();
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 1e3).round() as i64)
        })
        .collect();
    out.sort_unstable();
    out
}

/// `boxes` moved by `by` mm.
fn shifted(boxes: &[[i64; 6]], by: [i64; 3]) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = boxes.iter().map(|b| std::array::from_fn(|i| b[i] + by[i % 3] * 1000)).collect();
    out.sort_unstable();
    out
}

fn mm(boxes: &[[i64; 6]]) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = boxes.iter().map(|b| b.map(|v| v * 1000)).collect();
    out.sort_unstable();
    out
}

/// The same wrapper file and occurrence IDs can read different bodies from a dependency it
/// left out. A coordinate saved on the old linked part must not appear healthy after that read.
#[test]
fn a_route_anchor_refuses_replacement_through_an_unchanged_link_file() {
    let dir = scratch("route-transitive");
    let leaf = dir.join("Leaf.sc");
    let wrapper = dir.join("Wrapper.sc");
    let make_leaf = |x: i32, width: i32| {
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"corner": [x, 0, 0], "length": width, "width": 4, "height": 6}));
        run(&mut source, "file.save", json!({"path": leaf}));
    };
    make_leaf(0, 20);
    let mut source = Session::default();
    run(&mut source, "component.insert_design", json!({"path": leaf, "name": "Leaf"}));
    run(&mut source, "file.save", json!({"path": wrapper, "linked_bodies": false}));

    let mut host = Session::default();
    let linked = run(&mut host, "component.insert_design", json!({"path": wrapper, "name": "Wrapper", "structure": true}));
    let link = linked["component"].as_u64().unwrap();
    run(
        &mut host,
        "route.create",
        json!({"anchors": [
            {"occurrence": "Leaf:1", "point": [20, 2, 3]}, {"occurrence": [], "point": [30, 2, 3]}
        ]}),
    );
    let before = host.doc.cable_routes[0].anchors[0].clone();
    let digest = host.doc.links[&link].file_sha256.clone();
    assert_eq!(boxes(&host), mm(&[[0, 0, 0, 20, 4, 6]]));
    run(&mut host, "component.relink", json!({"component": link, "path": wrapper}));
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at", "a no-op read does not break the route");

    make_leaf(50, 30);
    let reread = run(&mut host, "component.relink", json!({"component": link, "path": wrapper}));
    assert_eq!(reread["geometry_changed"], true, "{reread}");
    assert_eq!(boxes(&host), mm(&[[50, 0, 0, 80, 4, 6]]));
    assert_eq!(host.doc.links[&link].file_sha256, digest);
    assert_eq!(host.occurrence_placement(&before.occurrence).unwrap().component, before.component);
    let after = run(&mut host, "route.list", json!({}));
    assert_eq!(after["routes"][0]["anchors"][0]["reason"], "source", "{after}");
    run(&mut host, "edit.undo", json!({}));
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at");
}

/// Switching the selected source configuration is a rebind, even if the two rows happen
/// to produce identical bodies. Ordinary reopening must leave that binding intact.
#[test]
fn a_route_anchor_pins_the_selected_link_configuration() {
    let dir = scratch("route-configuration");
    let part = dir.join("Part.sc");
    let assembly = dir.join("Assembly.sc");
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "L", "expression": "20 mm"}));
    run(&mut source, "solid.box", json!({"length": "L", "width": 4, "height": 6}));
    run(&mut source, "config.configure", json!({"params": ["L"]}));
    run(&mut source, "config.row", json!({"name": "Alternative", "values": {"L": "20 mm"}}));
    run(&mut source, "file.save", json!({"path": part}));

    let mut host = Session::default();
    let linked = run(&mut host, "component.insert_design", json!({"path": part, "configuration": "Default"}));
    let component = linked["component"].as_u64().unwrap();
    let occurrence = linked["occurrence"].as_u64().unwrap();
    run(
        &mut host,
        "route.create",
        json!({"anchors": [
            {"occurrence": [occurrence], "point": [20, 2, 3]}, {"occurrence": [], "point": [30, 2, 3]}
        ]}),
    );
    run(&mut host, "file.save", json!({"path": assembly}));
    let mut host = open(&assembly);
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at");
    let changed = run(&mut host, "component.relink", json!({"component": component, "path": part, "configuration": "Alternative"}));
    assert_eq!(changed["geometry_changed"], false, "the rows have identical bodies: {changed}");
    let listed = run(&mut host, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"][0]["reason"], "source", "{listed}");
}

/// A STEP file linked by Insert STEP keeps its payload as the link's own text: the file's
/// fingerprint pins source and payload together, so an anchor on it is made, kept and broken
/// like any other linked source, instead of being refused for a records digest it cannot have.
#[test]
fn a_route_anchor_pins_a_directly_linked_step_file_by_its_own_fingerprint() {
    let dir = scratch("route-step");
    let step = dir.join("bracket.step");
    let make_bracket = |corner: i32| {
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"corner": [corner, 0, 0], "length": 20, "width": 4, "height": 6}));
        run(&mut source, "file.export", json!({"path": step}));
    };
    make_bracket(0);
    let mut host = Session::default();
    let linked = run(&mut host, "file.insert_step", json!({"path": step}));
    let component = linked["component"].as_u64().unwrap();
    let occurrence = linked["occurrence"].as_u64().unwrap();
    assert!(host.doc.links[&component].file_sha256.is_some(), "the STEP link keeps its file fingerprint");
    run(
        &mut host,
        "route.create",
        json!({"anchors": [
            {"occurrence": [occurrence], "point": [10, 2, 3]}, {"occurrence": [], "point": [30, 2, 3]}
        ]}),
    );
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at");
    run(&mut host, "component.update_links", json!({}));
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at", "an unchanged read keeps the route");

    // The same file path with other contents: a re-sourced link, and the anchor breaks
    // rather than standing on a part the anchor was not made against.
    make_bracket(50);
    run(&mut host, "component.update_links", json!({}));
    let after = run(&mut host, "route.list", json!({}));
    assert_eq!(after["routes"][0]["anchors"][0]["reason"], "source", "{after}");
    run(&mut host, "edit.undo", json!({}));
    assert_eq!(run(&mut host, "route.list", json!({}))["routes"][0]["anchors"][0]["state"], "at");
}

/// Break Link and Package take the links out of a design whose parts stay where they are: the
/// cables on those parts, and their bodies, stay too. A cable whose source had changed before
/// still asks to be attached again.
#[test]
fn a_cable_on_linked_parts_stays_when_their_links_are_broken() {
    let dir = scratch("route-unlink");
    let unit = save_unit(&dir);
    let plate = dir.join("plate.sc");
    for structure in [false, true] {
        let source = if structure { &unit } else { &plate };
        let mut host = Session::default();
        let linked = run(&mut host, "component.insert_design", json!({"path": source, "name": "Part", "structure": structure}));
        let link = linked["component"].as_u64().unwrap();
        let (at, other) = if structure { ("plate:1", "pin:1") } else { ("Part:1", "Part:1") };
        run(
            &mut host,
            "route.create",
            json!({"name": "Cable", "od": 1, "lengths": [70], "anchors": [
                {"occurrence": at, "point": [0, 10, 5], "direction": [0, 0, 1]},
                {"occurrence": other, "point": [40, 10, 5], "direction": [0, 0, -1]}
            ]}),
        );
        run(&mut host, "route.body", json!({"route": "Cable", "body_name": "Wire"}));
        let sound = |s: &mut Session, when: &str| {
            let routes = run(s, "route.list", json!({}));
            for anchor in routes["routes"][0]["anchors"].as_array().unwrap() {
                assert_eq!(anchor["state"], "at", "{when}, structure {structure}: {routes}");
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results.iter().find_map(|r| r.error.clone()));
            run(s, "inspect.measure", json!({"bodies": ["Wire"]}))["total"]["volume_mm3"].as_f64().unwrap()
        };
        let before = sound(&mut host, "linked");
        let whole = volume(&mut host);

        let package = dir.join(format!("package-{structure}.sc"));
        run(&mut host, "file.package", json!({"path": package}));
        assert!(!host.doc.links.is_empty(), "the design itself keeps its links");
        // The package holds no model, so opening it builds the cable's body again.
        let mut packed = open(&package);
        assert!(packed.doc.links.is_empty());
        assert!((sound(&mut packed, "packaged") - before).abs() < 1e-6);
        assert!((volume(&mut packed) - whole).abs() < 1e-6);

        let saved = dir.join(format!("assembly-{structure}.sc"));
        run(&mut host, "file.save", json!({"path": saved}));
        let mut unlinked = open(&saved);
        run(&mut unlinked, "component.break_link", json!({"component": link}));
        assert!(!unlinked.doc.links.contains_key(&link));
        assert!((sound(&mut unlinked, "link broken") - before).abs() < 1e-6);
        assert!((volume(&mut unlinked) - whole).abs() < 1e-6);

        // A re-read source had broken the cable before its link goes: breaking the link does not
        // take the changed part for the one the cable was attached to.
        let mut stale = Session::default();
        std::mem::swap(&mut stale, &mut host);
        for route in &mut stale.doc_mut().cable_routes {
            for source in route.anchors.iter_mut().flat_map(|a| a.sources.iter_mut()) {
                source.fingerprint = Some("another file".into());
            }
        }
        run(&mut stale, "component.break_link", json!({"component": link}));
        let routes = run(&mut stale, "route.list", json!({}));
        assert_eq!(routes["routes"][0]["anchors"][0]["reason"], "source", "{routes}");
    }
}

/// A bill of materials as (part number, count), in its order.
fn counts(bom: &Value) -> Vec<(String, u64)> {
    bom["rows"].as_array().unwrap().iter().map(|r| (r["part_number"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap())).collect()
}

fn rows(expected: &[(&str, u64)]) -> Vec<(String, u64)> {
    expected.iter().map(|(number, count)| (number.to_string(), *count)).collect()
}

fn component(s: &Session, name: &str) -> u64 {
    let found: Vec<u64> = s.doc.components.iter().filter(|c| c.name == name).map(|c| c.id).collect();
    assert_eq!(found.len(), 1, "one component named {name}: {found:?}");
    found[0]
}

/// The placements of `component` inside `parent`, in the design's order.
fn placements(s: &Session, component: u64, parent: u64) -> Vec<u64> {
    s.doc.occurrences.iter().filter(|o| o.component == component && o.parent == parent).map(|o| o.id).collect()
}

/// Inserted with `structure`, a linked assembly's own components are components inside the
/// linked one, every body is where the assembly has it, and the bill of materials counts its
/// parts as the assembly's own design does. The insert is one undo step, and a second occurrence
/// makes nothing twice.
#[test]
fn a_linked_assembly_comes_in_as_a_subassembly_and_its_parts_count_in_the_bill_of_materials() {
    let dir = scratch("nested");
    let unit = save_unit(&dir);
    let source = open(&unit);
    // The unit as it was built: the plate, the pins (the second turned about its corner) and the rail.
    let unit_boxes = boxes(&source);
    assert_eq!(unit_boxes, mm(&[[0, 0, 0, 40, 20, 5], [5, 5, 5, 9, 11, 15], [24, 5, 5, 30, 9, 15], [0, 22, 0, 40, 24, 2]]));

    let mut s = Session::default();
    let undo = s.undo.len();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}));
    let top = inserted["component"].as_u64().unwrap();
    // The unit's plate and pin are components inside it, the pin placed twice.
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["unit", "plate", "pin"]);
    assert_eq!(inserted["subcomponents"], 2, "{inserted}");
    assert!(s.doc.assembly.joints.is_empty(), "nothing is joined to its parts: no joint is needed to hold them");
    let (plate, pin) = (component(&s, "plate"), component(&s, "pin"));
    assert_eq!((placements(&s, plate, top).len(), placements(&s, pin, top).len()), (1, 2));
    assert!(s.doc.components.iter().all(|c| c.id == top || s.doc.component_within(c.id, top)), "they are deleted with it");
    // Every body is where the unit has it, moved by the unit's placement.
    assert_eq!(boxes(&s), shifted(&unit_boxes, [100, 0, 0]));
    assert!((volume(&mut s) - 4640.0).abs() < 1e-6, "{}", volume(&mut s));
    // Each body belongs to its part: the rail to the unit itself.
    let state = s.model.state();
    let owner = |body: &str| s.doc.model_body_component(state.body(body).unwrap());
    assert_eq!((owner("Rail"), owner("Plate"), owner("Pin")), (top, plate, pin));
    assert_eq!(state.bodies.len(), 3, "the pin placed twice is one body");
    // The bill of materials counts the unit's parts as the unit's own design does; the unit is
    // a row too, because it has a body of its own.
    let own = run(&mut open(&unit), "assembly.bom", json!({}));
    assert_eq!(counts(&own), rows(&[("PL-1", 1), ("PN-1", 2)]));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({"component": top}))), counts(&own));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("PL-1", 1), ("PN-1", 2), ("UNIT-1", 1)]));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), rows(&[("UNIT-1", 1)]));
    // It is one step to undo.
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.components.is_empty() && s.doc.occurrences.is_empty() && s.doc.assembly.joints.is_empty() && s.doc.links.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(boxes(&s), shifted(&unit_boxes, [100, 0, 0]));

    // Placed again, the unit's parts count twice and nothing is made twice.
    run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 100, 0]}));
    assert_eq!(s.doc.components.len(), 3);
    let mut both = shifted(&unit_boxes, [100, 0, 0]);
    both.extend(shifted(&unit_boxes, [0, 100, 0]));
    both.sort_unstable();
    assert_eq!(boxes(&s), both);
    assert!((volume(&mut s) - 9280.0).abs() < 1e-6, "{}", volume(&mut s));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("PL-1", 2), ("PN-1", 4), ("UNIT-1", 2)]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_links_follows_the_parts_a_linked_assembly_gains_moves_renames_and_loses() {
    // The evaluation count below rests on this test's READS cache entry, which other tests clear (#37675).
    let _reads_guard = super::READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("update");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}))["component"].as_u64().unwrap();
    let (plate, pin) = (component(&s, "plate"), component(&s, "pin"));
    let pins = placements(&s, pin, top);
    let evaluated = || super::EVALUATED.with(std::cell::Cell::get);

    // Nothing changed: the unit is not read again.
    let before = evaluated();
    assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"], json!(["unit"]));
    assert_eq!(evaluated(), before);

    // The unit gains a third pin and gives its pin another part number: the same bodies, so
    // only what it places and what it calls them changes.
    let mut source = open(&unit);
    run(&mut source, "component.insert_design", json!({"path": dir.join("pin.sc"), "reuse": true, "translate": [15, 5, 5]}));
    run(&mut source, "component.metadata.set", json!({"component": "pin", "part_number": "PN-2"}));
    run(&mut source, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
    assert_eq!(boxes(&s), boxes(&source));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({"component": top}))), rows(&[("PL-1", 1), ("PN-2", 3)]));
    // The parts it had are the same components and placements here.
    assert_eq!((component(&s, "plate"), component(&s, "pin")), (plate, pin));
    assert_eq!(placements(&s, pin, top)[..2], pins[..]);
    assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"], json!(["unit"]));

    // The unit loses its second pin, moves its third and takes a thicker plate.
    save_part(&dir.join("plate.sc"), [40.0, 20.0, 8.0], "Plate", "PL-1");
    run(&mut source, "component.update_links", json!({}));
    run(&mut source, "selection.delete", json!({"occurrences": ["pin:2"]}));
    run(&mut source, "occurrence.move", json!({"occurrence": "pin:3", "translate": [0, 0, 20]}));
    run(&mut source, "component.rename", json!({"component": "pin", "name": "dowel"}));
    run(&mut source, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
    assert_eq!(boxes(&s), boxes(&source));
    assert!((volume(&mut s) - (6400.0 + 480.0 + 160.0)).abs() < 1e-6, "{}", volume(&mut s));
    assert_eq!(component(&s, "dowel"), pin, "renamed, it is the same component");
    let now = placements(&s, pin, top);
    assert_eq!(now.len(), 2);
    assert_eq!(now[0], pins[0], "the first pin is the placement it was");
    assert!(!now.contains(&pins[1]), "the second went with the unit's");
    let names: Vec<&str> = s.doc.occurrences.iter().filter(|o| o.component == pin).map(|o| o.name.as_str()).collect();
    assert!(names.iter().all(|n| n.starts_with("dowel:")), "{names:?}");

    // One undo takes the whole update back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(placements(&s, pin, top).len(), 3);
    run(&mut s, "edit.redo", json!({}));

    // The unit loses the pin altogether: its component goes here too.
    run(&mut source, "component.delete", json!({"component": "dowel"}));
    run(&mut source, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["unit", "plate"]);
    assert_eq!(boxes(&s), boxes(&source));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({"component": top}))), rows(&[("PL-1", 1)]));
    assert!(s.doc.assembly.joints.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a link keeps is saved with the design, in both file formats: it opens again with the
/// same components, occurrences and link record, and an Update Links that finds nothing changed
/// leaves it without unsaved changes.
#[test]
fn a_saved_assembly_reopens_with_its_subassemblies() {
    let dir = scratch("reopen");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let top =
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [0, 0, 50], "structure": true}))["component"].as_u64().unwrap();
    let bom = run(&mut s, "assembly.bom", json!({}));
    for (file, format) in [("machine.json", "json"), ("machine.sc", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = open(&path);
        assert_eq!(back.doc.components, s.doc.components, "{format}");
        assert_eq!(back.doc.occurrences, s.doc.occurrences, "{format}");
        let tree = back.doc.links.get(&top).and_then(|link| link.tree.clone()).unwrap();
        assert_eq!((tree.components.len(), tree.occurrences.len()), (2, 3), "{format}");
        assert_eq!(Some(&tree), s.doc.links.get(&top).and_then(|link| link.tree.as_ref()), "{format}");
        assert_eq!(boxes(&back), boxes(&s), "{format}");
        assert_eq!(run(&mut back, "assembly.bom", json!({}))["rows"], bom["rows"], "{format}");
        assert_eq!(run(&mut back, "component.update_links", json!({}))["unchanged"], json!(["unit"]), "{format}");
        assert!(!back.is_dirty(), "{format}: an update that finds nothing changed changes nothing");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part a linked subassembly keeps has no link of its own here: Update Links asked for it
/// names the subassembly to update, alone or in a list, and changes nothing.
#[test]
fn update_links_on_a_part_of_a_linked_subassembly_names_the_subassembly() {
    let dir = scratch("inner-update");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    let before = s.doc.clone();
    for params in [json!({"component": "plate"}), json!({"components": ["unit", "pin"]})] {
        let why = s.execute("component.update_links", &params).unwrap_err().to_string();
        assert!(why.contains("of the linked subassembly unit: update unit instead"), "{params}: {why}");
        assert!(!why.contains("not linked to a design"), "{params}: {why}");
    }
    assert_eq!(s.doc, before, "nothing changed");
    assert_eq!(run(&mut s, "component.update_links", json!({"component": "unit"}))["unchanged"], json!(["unit"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn subassemblies_nest_in_subassemblies() {
    let dir = scratch("levels");
    let unit = save_unit(&dir);
    // A machine: two units and a plate of its own.
    let machine = dir.join("machine.sc");
    let mut m = Session::default();
    run(&mut m, "component.insert_design", json!({"path": unit, "structure": true}));
    run(&mut m, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 60, 0]}));
    run(&mut m, "component.insert_design", json!({"path": dir.join("plate.sc"), "translate": [0, 0, 30], "structure": true}));
    run(&mut m, "file.save", json!({"path": machine}));
    assert!((volume(&mut m) - (2.0 * 4640.0 + 4000.0)).abs() < 1e-6);
    let machine_boxes = boxes(&m);
    assert_eq!(machine_boxes.len(), 9);

    // A line of two machines.
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": machine, "structure": true}))["component"].as_u64().unwrap();
    run(&mut s, "component.insert_design", json!({"path": machine, "reuse": true, "translate": [200, 0, 0]}));
    let mut both = machine_boxes.clone();
    both.extend(shifted(&machine_boxes, [200, 0, 0]));
    both.sort_unstable();
    assert_eq!(boxes(&s), both);
    assert!((volume(&mut s) - 2.0 * (2.0 * 4640.0 + 4000.0)).abs() < 1e-6, "{}", volume(&mut s));
    // machine > unit > plate, pin; and machine > plate.
    let unit_here = component(&s, "unit");
    assert_eq!(placements(&s, unit_here, top).len(), 2);
    assert_eq!(s.doc.components.iter().filter(|c| c.name == "plate").count(), 2, "the unit's plate and the machine's own");
    assert_eq!(placements(&s, component(&s, "pin"), unit_here).len(), 2);
    // Each machine has 3 plates, 4 pins and 2 units.
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("PL-1", 6), ("PN-1", 8), ("UNIT-1", 4)]));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({"component": top}))), counts(&run(&mut m, "assembly.bom", json!({}))));
    let top_level = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!((top_level["rows"][0]["definition"].clone(), top_level["rows"][0]["count"].clone()), (json!("machine"), json!(2)), "{top_level}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `component.links` with a component finds the file it is made in, through every design that
/// links the next one: the plate's own file two levels down, and the unit's for a component that
/// is no link there. A design on the way that is gone is named.
#[test]
fn the_design_file_of_a_part_inside_linked_assemblies_is_found_through_them() {
    let dir = scratch("own-files");
    // The unit is in a folder of its own, so each design's links are relative to another place.
    let inner = dir.join("unit");
    std::fs::create_dir_all(&inner).unwrap();
    let unit = save_unit(&inner);
    let mut u = open(&unit);
    run(&mut u, "component.create", json!({"name": "bracket"}));
    run(&mut u, "file.save", json!({"path": unit}));
    let machine = dir.join("machine.sc");
    let mut m = Session::default();
    run(&mut m, "component.insert_design", json!({"path": unit, "structure": true}));
    run(&mut m, "file.save", json!({"path": machine}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": machine, "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": inner.join("pin.sc"), "name": "loose"}));
    run(&mut s, "component.create", json!({"name": "own"}));
    run(&mut s, "file.save", json!({"path": dir.join("line.sc")}));

    let file = |s: &mut Session, name: &str| {
        let id = component(s, name);
        let found = run(s, "component.links", json!({"component": id}));
        let links = found["links"].as_array().unwrap();
        assert!(links.len() == 1 && links[0]["component"] == id && links[0]["name"] == name && links[0]["found"] == true, "{found}");
        (PathBuf::from(links[0]["file"].as_str().unwrap()), links[0]["path"].as_str().unwrap().to_string())
    };
    assert_eq!(file(&mut s, "plate"), (inner.join("plate.sc"), "unit/plate.sc".to_string()));
    assert_eq!(file(&mut s, "pin"), (inner.join("pin.sc"), "unit/pin.sc".to_string()));
    assert_eq!(file(&mut s, "unit"), (unit.clone(), "unit/unit.sc".to_string()));
    assert_eq!(file(&mut s, "bracket").0, unit, "no link in the unit: the unit holds it");
    // Linked by this design itself: its own link. In this design alone: no link.
    assert_eq!(file(&mut s, "machine").0, machine);
    assert_eq!(file(&mut s, "loose").0, inner.join("pin.sc"));
    assert_eq!(run(&mut s, "component.links", json!({"component": "own"}))["links"], json!([]));
    assert_eq!(run(&mut s, "component.links", json!({}))["links"].as_array().unwrap().len(), 2, "the list is this design's own links");

    // The plate's file is gone: said so. A design on the way is gone: it is named.
    std::fs::remove_file(inner.join("plate.sc")).unwrap();
    let plate = run(&mut s, "component.links", json!({"component": "plate"}));
    assert!(plate["links"][0]["found"] == false && plate["links"][0]["state"] == "missing", "{plate}");
    std::fs::remove_file(&unit).unwrap();
    let why = s.execute("component.links", &json!({"component": "pin"})).unwrap_err().to_string();
    assert!(why.contains("unit.sc") && why.contains("not found"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_joint_to_a_part_of_a_subassembly_moves_the_subassembly() {
    let dir = scratch("joint");
    let unit = save_unit(&dir);
    let unit_boxes = boxes(&open(&unit));
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let top =
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}))["component"].as_u64().unwrap();
    let plate = placements(&s, component(&s, "plate"), top)[0];
    // A slider along Z between the grounded base and the plate inside the unit.
    let origin = |occurrence: Value| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "slider", "name": "Lift", "flip": true, "a": origin(json!("Base")), "b": origin(json!(plate))}));
    let block = mm(&[[-50, 0, 0, -40, 10, 10]]);
    let with_block = |unit: Vec<[i64; 6]>| {
        let mut all = unit;
        all.extend(block.iter().copied());
        all.sort_unstable();
        all
    };
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 0])), "joined where it sits, nothing moves");
    // The joint is on the unit's occurrence, through the plate inside it: nothing is added to
    // hold the plate, and the pins need nothing either.
    let unit_here = s.doc.occurrences.iter().find(|o| o.component == top).map(|o| o.id).unwrap();
    assert_eq!(s.doc.assembly.joints.len(), 1, "{:?}", s.doc.assembly.joints);
    let lift = s.doc.assembly.joints[0].clone();
    assert_eq!((lift.b.occurrence, lift.b.inside.clone()), (unit_here, vec![plate]));
    let driven = run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 10}));
    assert_eq!(driven["moved"], true, "{driven}");
    // The plate rises 10 mm, and the rail and the pins with it.
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 10])));
    // The pins cannot be dragged out of the unit meanwhile, held by a joint or not.
    let pin = placements(&s, component(&s, "pin"), top)[0];
    assert!(s.execute("occurrence.move", &json!({"occurrence": pin, "translate": [0, 0, 5]})).is_err());
    // Without the joint the plate needs no holding either.
    run(&mut s, "joint.delete", json!({"joint": "Lift"}));
    assert!(s.doc.assembly.joints.is_empty(), "{:?}", s.doc.assembly.joints);
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 10])));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_joint_to_a_part_two_levels_down_moves_the_outer_subassembly() {
    let dir = scratch("deep-joint");
    let unit = save_unit(&dir);
    let machine = dir.join("machine.sc");
    let mut m = Session::default();
    run(&mut m, "component.insert_design", json!({"path": unit, "structure": true}));
    run(&mut m, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 60, 0]}));
    run(&mut m, "file.save", json!({"path": machine}));
    let machine_boxes = boxes(&m);

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let top = run(&mut s, "component.insert_design", json!({"path": machine, "structure": true}))["component"].as_u64().unwrap();
    let unit_here = component(&s, "unit");
    let pin = placements(&s, component(&s, "pin"), unit_here)[0];
    let origin = |occurrence: Value| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "slider", "name": "Lift", "flip": true, "a": origin(json!("Base")), "b": origin(json!(pin))}));
    // One joint, on the machine's occurrence through the unit and the pin inside it.
    let machine_here = s.doc.occurrences.iter().find(|o| o.component == top).map(|o| o.id).unwrap();
    assert_eq!(s.doc.assembly.joints.len(), 1, "{:?}", s.doc.assembly.joints);
    let lift = s.doc.assembly.joints[0].clone();
    assert_eq!((lift.b.occurrence, lift.b.inside.clone()), (machine_here, vec![placements(&s, unit_here, top)[0], pin]));
    let driven = run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 10}));
    assert_eq!(driven["moved"], true, "{driven}");
    let mut all = shifted(&machine_boxes, [0, 0, 10]);
    all.extend(mm(&[[-50, 0, 0, -40, 10, 10]]));
    all.sort_unstable();
    assert_eq!(boxes(&s), all, "both units and everything in them rise with the pin");
    // Saved and opened again, it is the same assembly with the same joint.
    let saved = dir.join("line.sc");
    run(&mut s, "file.save", json!({"path": saved}));
    let back = open(&saved);
    assert_eq!(back.doc.assembly.joints, s.doc.assembly.joints);
    assert_eq!(boxes(&back), all);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_parts_of_a_linked_assembly_stay_as_its_design_has_them_until_the_link_is_broken() {
    let dir = scratch("guards");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Cell", "activate": false}));
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "parent": "Cell", "structure": true}))["component"].as_u64().unwrap();
    let pin = component(&s, "pin");
    let placed = placements(&s, pin, top);
    let before = s.doc.clone();
    let refused =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} {p} went through"));
    // A part cannot be moved, unlocked or deleted on its own: the unit's design decides.
    assert!(refused(&mut s, "occurrence.move", json!({"occurrence": placed[0], "translate": [0, 0, 5]})).contains("linked subassembly"));
    assert!(refused(&mut s, "component.unlock", json!({"component": top})).contains("Break Link"));
    assert!(refused(&mut s, "component.delete", json!({"component": pin})).contains("linked subassembly"));
    assert!(refused(&mut s, "selection.delete", json!({"occurrences": [placed[1].to_string()]})).contains("linked subassembly"));
    assert!(refused(&mut s, "selection.delete", json!({"components": [pin.to_string()]})).contains("linked subassembly"));
    // A component around the unit does not unlock the unit's parts either.
    assert!(refused(&mut s, "component.unlock", json!({"component": "Cell"})).contains("Break Link"));
    assert_eq!(s.doc, before, "nothing changed");

    // Break Link keeps the parts and frees them.
    run(&mut s, "component.break_link", json!({"component": top}));
    assert!(s.doc.links.is_empty());
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Cell", "unit", "plate", "pin"]);
    assert!(refused(&mut s, "component.unlock", json!({"component": top})).contains("nothing holds"));
    run(&mut s, "occurrence.move", json!({"occurrence": placed[0], "translate": [0, 0, 5]}));
    run(&mut s, "selection.delete", json!({"occurrences": [placed[1].to_string()]}));
    assert_eq!(placements(&s, pin, top), [placed[0]]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `hinge.sc`: a base, grounded as the design's first part, and an arm on a revolute joint
/// "Hinge" about Z through (0, 10), limited to a quarter turn each way, saved at 0. The arm is
/// the box (0, 8, 5)..(30, 12, 9); a quarter turn puts it at (-2, 10, 5)..(2, 40, 9).
fn save_hinge(dir: &Path) -> PathBuf {
    let (base, arm, hinge) = (dir.join("base.sc"), dir.join("arm.sc"), dir.join("hinge.sc"));
    save_part(&base, [40.0, 20.0, 5.0], "Base", "BS-1");
    save_part(&arm, [30.0, 4.0, 4.0], "Arm", "AR-1");
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": base, "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": arm, "translate": [0, 8, 5], "structure": true}));
    let origin = |part: &str| json!({"occurrence": part, "point": [0, 10, 7], "z": [0, 0, 1]});
    let joint = json!({"type": "revolute", "name": "Hinge", "flip": true, "limits": [[-90, 90]], "a": origin("base"), "b": origin("arm")});
    run(&mut s, "joint.create", joint);
    run(&mut s, "file.save", json!({"path": hinge}));
    hinge
}

/// Two lists of boxes as one, in the order `boxes` gives.
fn together(a: Vec<[i64; 6]>, b: Vec<[i64; 6]>) -> Vec<[i64; 6]> {
    let mut all = a;
    all.extend(b);
    all.sort_unstable();
    all
}

/// The boxes (in micrometres) of the bodies a mesh file holds, read back into a new design. Mesh
/// points are single precision, so they are rounded to 0.01 mm.
fn boxes_in(file: &Path) -> Vec<[i64; 6]> {
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": file}));
    let world = back.world_state().unwrap();
    let mut out: Vec<[i64; 6]> = world
        .bodies
        .iter()
        .map(|b| {
            let x = solidcraft_kernel::measure(&b.body).unwrap().bbox;
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 100.0).round() as i64 * 10)
        })
        .collect();
    out.sort_unstable();
    out
}

/// A step a motion study previews turns an ordinary joint's part without changing the design; GLB
/// and OpenUSD files have the part where the preview shows it.
#[test]
fn glb_and_openusd_files_have_the_step_a_study_previews() {
    let dir = scratch("mesh-preview");
    let mut s = open(&save_hinge(&dir));
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    run(&mut s, "motion.play", json!({"study": "Swing", "step": 10, "preview": true}));
    let turned = mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]);
    assert_eq!(boxes(&s), turned, "the preview shows the arm turned");
    for name in ["step.glb", "step.usda"] {
        let file = dir.join(name);
        run(&mut s, "file.export", json!({"path": file}));
        assert_eq!(boxes_in(&file), turned, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// GLB and OpenUSD files have the parts of a flexible subassembly where its joints turn them, as
/// a STEP file does. GLB has a node for each copy. OpenUSD places a component's contents once for
/// all its placements: copies that stand alike keep the components, and copies in different poses
/// are written body by body, with a warning naming the part.
#[test]
fn glb_and_openusd_files_have_each_flexible_copy_in_its_pose() {
    let dir = scratch("mesh-files");
    let (glb, usd) = (dir.join("line.glb"), dir.join("line.usda"));
    let (mut s, top, first, second) = two_hinges(&dir);
    let (one, other) = (joint_of(&s, top, first).1, joint_of(&s, top, second).1);

    // Both arms a quarter turn about the vertical line through (0, 10): one pose for both.
    run(&mut s, "joint.drive", json!({"joint": one, "value": 90}));
    run(&mut s, "joint.drive", json!({"joint": other, "value": 90}));
    let up = mm(&[[0, 0, 50, 40, 20, 55], [-2, 10, 55, 2, 40, 59]]);
    let alike = together(up.clone(), shifted(&up, [0, 100, 0]));
    assert_eq!(boxes(&s), alike);
    run(&mut s, "file.export", json!({"path": glb}));
    assert_eq!(boxes_in(&glb), alike, "GLB, both turned alike");
    let reply = run(&mut s, "file.export", json!({"path": usd}));
    assert!(reply.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{reply}");
    assert_eq!(boxes_in(&usd), alike, "OpenUSD, both turned alike");

    // The second the other way.
    run(&mut s, "joint.drive", json!({"joint": other, "value": -90}));
    let apart = together(up, mm(&[[0, 100, 50, 40, 120, 55], [-2, 80, 55, 2, 110, 59]]));
    assert_eq!(boxes(&s), apart);
    run(&mut s, "file.export", json!({"path": glb}));
    assert_eq!(boxes_in(&glb), apart, "GLB, each in its own pose");
    let reply = run(&mut s, "file.export", json!({"path": usd}));
    assert!(reply["warnings"].to_string().contains("copies of the subassembly it is in show it in different places"), "{reply}");
    assert_eq!(boxes_in(&usd), apart, "OpenUSD, each in its own pose");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The joint an occurrence of a linked component has for the linked design's joint: its id and name.
fn joint_of(s: &Session, top: u64, occurrence: u64) -> (u64, String) {
    let id =
        s.doc.links[&top].tree.as_ref().and_then(|tree| tree.flexible.get(&occurrence)).and_then(|joints| joints.values().next().copied()).unwrap();
    (id, s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.clone()).unwrap())
}

/// Each occurrence of a linked subassembly is rigid or flexible on its own (#5526), and a
/// flexible one has its own pose (#1516): two occurrences of one hinge stand at different angles.
#[test]
fn each_occurrence_of_a_subassembly_is_rigid_or_flexible_and_has_its_own_pose() {
    let dir = scratch("flexible");
    let hinge = save_hinge(&dir);
    let saved = boxes(&open(&hinge));
    assert_eq!(saved, mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "structure": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    // Rigid, as a link is made: its design's joint is not a joint here, and it moves as one.
    assert!(s.doc.assembly.joints.is_empty());
    assert!(s.execute("joint.drive", &json!({"joint": "Hinge", "value": 90})).is_err());
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["flexible"], json!([]));

    // Flexible: the hinge is a joint here, on this occurrence's own copy of the design's parts.
    let mode = run(&mut s, "component.link_mode", json!({"component": top, "flexible": true}));
    assert_eq!((mode["structure"].clone(), mode["flexible"].clone(), mode["joints"].clone()), (json!(true), json!([first]), json!(1)), "{mode}");
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["flexible"], json!([first]));
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    assert_eq!(s.doc.assembly.joints.len(), 1, "the design's joint and no other: {:?}", s.doc.assembly.joints);
    let hinge_here = s.doc.assembly.joints[0].clone();
    assert_eq!(hinge_here.name, "Hinge");
    assert_eq!((hinge_here.a.occurrence, hinge_here.a.inside.clone()), (first, vec![base]));
    assert_eq!((hinge_here.b.occurrence, hinge_here.b.inside.clone()), (first, vec![arm]));
    assert_eq!(boxes(&s), shifted(&saved, [0, 0, 50]), "made flexible, nothing moves");

    // Driven here, it takes the pose the design takes when driven itself. The pose is this
    // occurrence's: the placements kept for the design stay where the design has them.
    let kept = s.doc.occurrences.clone();
    let driven = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    assert_eq!(driven["moved"], true, "{driven}");
    let mut source = open(&hinge);
    run(&mut source, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let up = boxes(&source);
    assert_eq!(up, mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]));
    assert_eq!(boxes(&s), shifted(&up, [0, 0, 50]));
    assert_eq!(s.doc.occurrences, kept);
    let posed: Vec<(u64, u64)> = s.doc.assembly.poses.iter().map(|p| (p.occurrence, p.inner)).collect();
    assert_eq!(posed, [(first, arm)]);
    // Its limits are the design's.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 120}));
    assert_eq!(boxes(&s), shifted(&up, [0, 0, 50]), "stopped at 90");

    // Another occurrence of the same subassembly is rigid: it shows the design as it was saved.
    let second =
        run(&mut s, "component.insert_design", json!({"path": hinge, "reuse": true, "translate": [0, 100, 50]}))["occurrence"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints.len(), 1);
    assert_eq!(boxes(&s), together(shifted(&up, [0, 0, 50]), shifted(&saved, [0, 100, 50])));
    // Made flexible, it has the joint for itself under its own name, at the design's value.
    let mode = run(&mut s, "component.link_mode", json!({"component": top, "occurrence": second, "flexible": true}));
    assert_eq!(mode["flexible"], json!([first, second]), "{mode}");
    let (other_id, other) = joint_of(&s, top, second);
    assert_eq!((joint_of(&s, top, first).0, other.as_str()), (hinge_here.id, "hinge:2: Hinge"));
    assert_eq!(boxes(&s), together(shifted(&up, [0, 0, 50]), shifted(&saved, [0, 100, 50])), "made flexible, nothing moves");
    // Joined to nothing but its own parts it is driven where it stands, as the first one is
    // (#36275), and it is no floating chain. Grounding it changes nothing about where it is.
    let down = mm(&[[0, 0, 0, 40, 20, 5], [-2, -20, 5, 2, 10, 9]]);
    let driven = run(&mut s, "joint.drive", json!({"joint": other, "value": -90}));
    assert_eq!((driven["moved"].clone(), driven["unconnected"].clone()), (json!(true), Value::Null), "{driven}");
    assert_eq!(boxes(&s), together(shifted(&up, [0, 0, 50]), shifted(&down, [0, 100, 50])), "the two stand in different poses");
    assert_eq!(run(&mut s, "joint.list", json!({}))["floating"], json!([]));
    run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": true}));
    assert_eq!(boxes(&s), together(shifted(&up, [0, 0, 50]), shifted(&down, [0, 100, 50])), "grounding moves nothing");
    // What reads the design reads each where it stands: physical properties, and a STEP file.
    let centre = |s: &mut Session, occurrence: u64| -> Vec<i64> {
        let p = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
        p["total"]["center_of_mass"].as_array().unwrap().iter().map(|v| (v.as_f64().unwrap() * 1e3).round() as i64).collect()
    };
    // The base, 4000 mm3 at (20, 10, 2.5), and the arm, 480 mm3 at (0, 25, 7) up and (0, -5, 7) down.
    assert_eq!((centre(&mut s, first), centre(&mut s, second)), (vec![17857, 11607, 52982], vec![17857, 108393, 52982]));
    let file = dir.join("line.step");
    run(&mut s, "file.export", json!({"path": file}));
    let exported = solidcraft_kernel::step_import(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut read: Vec<[i64; 6]> = exported
        .bodies
        .iter()
        .map(|b| {
            let x = b.body.exact_bounds().unwrap();
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 1e3).round() as i64)
        })
        .collect();
    read.sort_unstable();
    assert_eq!(read, boxes(&s), "the STEP assembly has each hinge in its own pose");
    // Each is driven on its own.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    assert_eq!(boxes(&s), together(shifted(&saved, [0, 0, 50]), shifted(&down, [0, 100, 50])));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    // The bill of materials counts the parts of both.
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("AR-1", 2), ("BS-1", 2)]));

    // Update Links takes the design's change (wider limits, still saved at 0), and each
    // occurrence keeps its joint and the pose it has here.
    let mut design = open(&hinge);
    run(&mut design, "joint.limits", json!({"joint": "Hinge", "min": -120, "max": 120}));
    run(&mut design, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["hinge"]));
    let both = together(shifted(&up, [0, 0, 50]), shifted(&down, [0, 100, 50]));
    assert_eq!(boxes(&s), both, "each still where it was");
    assert_eq!((joint_of(&s, top, first).0, joint_of(&s, top, second).0), (hinge_here.id, other_id), "the same joints");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 110}));
    let at = s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").map(|j| j.values[0].to_degrees()).unwrap();
    assert!((at - 110.0).abs() < 1e-6, "{at}");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));

    // Saved and opened again, each is flexible at its pose.
    let line = dir.join("line.sc");
    run(&mut s, "file.save", json!({"path": line}));
    let back = open(&line);
    assert_eq!(back.doc.links, s.doc.links);
    assert_eq!(back.doc.assembly, s.doc.assembly);
    assert_eq!(boxes(&back), both);

    // A copy of a flexible occurrence is flexible too, in the same pose, with a joint of its own.
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": second, "translate": [0, 100, 0]}))["occurrence"].as_u64().unwrap();
    assert_eq!(boxes(&s), together(both.clone(), shifted(&down, [0, 200, 50])));
    assert_eq!(joint_of(&s, top, copy).1, "hinge:3: Hinge");
    // Deleted, its joint and its pose go with it.
    run(&mut s, "selection.delete", json!({"occurrences": [copy]}));
    assert_eq!(boxes(&s), both);
    assert_eq!(s.doc.assembly.joints.len(), 2);
    assert!(s.doc.assembly.poses.iter().all(|p| p.occurrence != copy));
    assert!(!s.doc.links[&top].tree.as_ref().unwrap().flexible.contains_key(&copy));

    // One made rigid again shows the design as saved; the other keeps its pose.
    let mode = run(&mut s, "component.link_mode", json!({"component": top, "occurrence": first, "flexible": false}));
    assert_eq!(mode["flexible"], json!([second]), "{mode}");
    assert_eq!(boxes(&s), together(shifted(&saved, [0, 0, 50]), shifted(&down, [0, 100, 50])));
    assert!(s.execute("joint.drive", &json!({"joint": "Hinge", "value": 10})).is_err(), "its joint went");
    // All rigid: no joint and no pose is left.
    let mode = run(&mut s, "component.link_mode", json!({"component": top, "flexible": false}));
    assert_eq!((mode["flexible"].clone(), mode["joints"].clone()), (json!([]), json!(0)), "{mode}");
    assert!(s.doc.assembly.joints.is_empty(), "{:?}", s.doc.assembly.joints);
    assert!(s.doc.assembly.poses.is_empty());
    assert_eq!(boxes(&s), together(shifted(&saved, [0, 0, 50]), shifted(&saved, [0, 100, 50])));
    // A link that keeps no components has no parts for joints to move.
    assert!(s.execute("component.link_mode", &json!({"component": top, "structure": false, "flexible": true})).is_err());
    assert!(s.execute("component.link_mode", &json!({"component": top, "occurrence": first})).is_err(), "an occurrence needs `flexible`");
    assert!(s.execute("component.link_mode", &json!({"component": top, "occurrence": base, "flexible": true})).is_err(), "not an occurrence of it");
    assert!(s.execute("component.insert_design", &json!({"path": hinge, "flexible": "yes", "structure": true})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The placement `occurrence.properties` reports for a part of a flexible occurrence is where its
/// pose shows it and its totals are measured, as `assembly.mass_properties` frames it: the hinge
/// driven to 90 degrees turns the arm a quarter turn about +Z to (2, 10, 5) in the hinge, which
/// stands at z 50. The design's own placement of the arm, (0, 8, 5) unturned, is not where it is.
#[test]
fn a_flexible_occurrences_part_reports_the_placement_its_pose_shows() {
    let dir = scratch("flexible-placement");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "structure": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    run(&mut s, "component.link_mode", json!({"component": top, "flexible": true}));
    let arm = placements(&s, component(&s, "arm"), top)[0];
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let r = run(&mut s, "occurrence.properties", json!({"occurrence": arm, "path": [first, arm]}));
    let rounded = |v: &Value| -> Vec<i64> { v.as_array().unwrap().iter().map(|x| (x.as_f64().unwrap() * 1e3).round() as i64).collect() };
    // The arm, 30 x 4 x 4 mm, turned up: x -2..2, y 10..40, z 55..59, its centre at (0, 25, 57).
    assert_eq!(rounded(&r["total"]["center_of_mass"]), [0, 25000, 57000], "{r}");
    let (local, world) = (&r["placement"]["in_parent"], &r["placement"]["world"]);
    assert_eq!((rounded(&local["position"]), rounded(&world["position"])), (vec![2000, 10000, 5000], vec![2000, 10000, 55000]), "{r}");
    assert_eq!((rounded(&local["axis"]), (local["angle_deg"].as_f64().unwrap() * 1e3).round() as i64), (vec![0, 0, 1000], 90000), "{r}");
    // The same frame as the mass properties give the arm.
    let mass = run(&mut s, "assembly.mass_properties", json!({}));
    let framed = mass["occurrences"].as_array().unwrap().iter().find(|o| o["occurrence"] == arm).unwrap();
    assert_eq!(rounded(&framed["frame"]["origin"]), rounded(&world["position"]), "{mass}");
    for (row, k) in [(0, "x"), (1, "y"), (2, "z")] {
        let column: Vec<i64> = (0..3).map(|i| (world["matrix"][i][row].as_f64().unwrap() * 1e3).round() as i64).collect();
        assert_eq!(column, rounded(&framed["frame"][k]), "{k} axis: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint of this design made to a part of a flexible occurrence is on that occurrence's own
/// copy of the part: it moves the part by the design's joint, not the whole subassembly.
#[test]
fn a_joint_to_a_part_of_a_flexible_occurrence_moves_that_part() {
    let dir = scratch("flexible-joined");
    let hinge = save_hinge(&dir);
    let saved = boxes(&open(&hinge));
    let mut s = Session::default();
    // A grounded block, then the hinge, flexible, its base held to the block.
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let block = boxes(&s);
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "flexible": true}));
    let top = inserted["component"].as_u64().unwrap();
    let base = placements(&s, component(&s, "base"), top)[0];
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Block", "b": base, "name": "Mount"}));
    assert_eq!(boxes(&s), together(block.clone(), shifted(&saved, [0, 0, 50])), "as built, nothing moves");
    // The hinge's own joint turns the arm, the base stays on the block.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let up = mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]);
    assert_eq!(boxes(&s), together(block.clone(), shifted(&up, [0, 0, 50])));
    // The placements kept for the design are as the design has them: no joint holds them.
    let names: Vec<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["Hinge", "Mount"], "no joint is added to hold a part");
    // Break Link: the parts are the component's own again, as the design was saved, and the
    // joints the occurrence had from its design are gone with its pose.
    run(&mut s, "component.break_link", json!({"component": top}));
    assert_eq!(boxes(&s), together(block, shifted(&saved, [0, 0, 50])));
    assert!(s.doc.assembly.poses.is_empty());
    assert!(s.doc.assembly.joints.iter().all(|j| j.name != "Hinge"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Break Link on a linked subassembly keeps its components as ordinary components of this design,
/// with the bodies the link read: the linked design's history would add its components a second
/// time. A flexible occurrence is made rigid first, so its parts show the design as it was saved.
#[test]
fn breaking_the_link_of_a_flexible_occurrence_keeps_the_components_and_makes_it_rigid() {
    let dir = scratch("break-flexible");
    let hinge = save_hinge(&dir);
    let saved = boxes(&open(&hinge));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let top = inserted["component"].as_u64().unwrap();
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    assert_ne!(boxes(&s), saved, "the arm is turned by the design's joint");
    let components: Vec<String> = s.doc.components.iter().map(|c| c.name.clone()).collect();
    let out = run(&mut s, "component.break_link", json!({"component": top}));
    assert_eq!(out["history"], false, "{out}");
    assert_eq!(out["features"], json!([]), "{out}");
    let notices = out["notices"].as_array().cloned().unwrap_or_default();
    assert!(notices.iter().any(|n| n.to_string().contains("ordinary components")), "the reply says the components stay: {out}");
    assert!(s.doc.links.is_empty());
    // The components are ordinary ones now: the parts can be moved on their own.
    run(&mut s, "occurrence.move", json!({"occurrence": base, "translate": [0, 0, 5]}));
    run(&mut s, "occurrence.move", json!({"occurrence": arm, "translate": [0, 0, 5]}));
    // Rigid: no pose is left, and no joint of the linked design is either.
    assert!(s.doc.assembly.poses.is_empty());
    assert!(s.doc.assembly.joints.is_empty(), "the design's own joint is not carried");
    assert_eq!(boxes(&s), shifted(&saved, [0, 0, 5]), "both parts are as the design was saved, then moved together");
    assert_eq!(s.doc.components.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), components, "the kept components stay");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Break Link on a linked subassembly says what it takes away (#34020): the joints a flexible
/// occurrence had from its design, by name, and that the kept components, held by the link
/// before (by its joints or as one rigid piece), are free to move on their own afterwards.
#[test]
fn breaking_the_link_of_a_subassembly_names_the_joints_it_removes_and_frees_the_parts() {
    let dir = scratch("break-says-what-goes");
    let hinge = save_hinge(&dir);
    let warnings = |out: &Value| out["warnings"].as_array().cloned().unwrap_or_default().iter().map(|w| w.to_string()).collect::<Vec<_>>();
    // Flexible: the design's joint is a joint here until the link is broken.
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}))["component"].as_u64().unwrap();
    let names: Vec<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
    assert_eq!(names, ["Hinge"]);
    let out = run(&mut s, "component.break_link", json!({"component": top}));
    assert!(s.doc.assembly.joints.is_empty());
    let said = warnings(&out);
    assert!(said.iter().any(|w| w.contains("removed") && w.contains("Hinge")), "the reply names the joint it removed: {out}");
    assert!(said.iter().any(|w| w.contains("move on its own")), "the reply says the parts are free now: {out}");
    // Rigid: no joint goes, but the parts that moved as one are free afterwards, and it says so.
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": hinge, "structure": true}))["component"].as_u64().unwrap();
    let out = run(&mut s, "component.break_link", json!({"component": top}));
    let said = warnings(&out);
    assert!(said.iter().all(|w| !w.contains("removed")), "no joint was removed: {out}");
    assert!(said.iter().any(|w| w.contains("move on its own")), "the reply says the parts are free now: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A loop through a flexible occurrence closes by its design's joint: a lever of this design,
/// turning about the hinge's axis and fixed to the hinge's arm, takes the arm with it, and the
/// hinge's own joint follows. (A rigid occurrence would have to move as one, and could not.)
#[test]
fn a_loop_through_a_flexible_occurrence_moves_its_designs_joint() {
    let dir = scratch("flexible-loop");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Lever"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-100, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "flexible": true}));
    let top = inserted["component"].as_u64().unwrap();
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Block", "b": base, "name": "Mount"}));
    // The lever turns on the block about the hinge's axis, Z through (0, 10), and holds the arm.
    let axis = |part: &str| json!({"occurrence": part, "point": [0, 10, 57], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "name": "Crank", "flip": true, "a": axis("Block"), "b": axis("Lever")}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Lever", "b": arm, "name": "Link"}));
    let before = boxes(&s);
    let list = run(&mut s, "joint.list", json!({}));
    assert_eq!(list["conflicts"], json!([]), "{list}");
    let driven = run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 90}));
    assert_eq!(driven["moved"], true, "{driven}");
    // The arm went a quarter turn with the lever: the hinge's joint stands at a quarter turn.
    let angle = s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").map(|j| j.values[0].to_degrees()).unwrap();
    assert!((angle.abs() - 90.0).abs() < 1e-6, "{angle}");
    let after = boxes(&s);
    assert_ne!(after, before);
    assert!(after.contains(&[-2_000, 10_000, 55_000, 2_000, 40_000, 59_000]), "the arm, turned: {after:?}");
    assert!(after.contains(&[0, 0, 50_000, 40_000, 20_000, 55_000]), "the base, where it was: {after:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint between two datum planes means the other way round what `flip` means between two
/// frames, and a carried joint's sides are frames: carried, it must still hold its two
/// components on the same sides of the plane.
#[test]
fn a_carried_joint_between_two_datum_planes_keeps_its_side() {
    let dir = scratch("datum");
    let (base, arm, flat) = (dir.join("base.sc"), dir.join("arm.sc"), dir.join("flat.sc"));
    save_part(&base, [40.0, 20.0, 5.0], "Base", "BS-1");
    save_part(&arm, [30.0, 4.0, 4.0], "Arm", "AR-1");
    let mut design = Session::default();
    run(&mut design, "component.insert_design", json!({"path": base, "structure": true}));
    run(&mut design, "component.insert_design", json!({"path": arm, "translate": [0, 8, 5], "structure": true}));
    let plane = |part: &str| json!({"occurrence": part, "plane": "XY"});
    run(&mut design, "joint.create", json!({"type": "planar", "name": "Flat", "a": plane("base"), "b": plane("arm")}));
    run(&mut design, "file.save", json!({"path": flat}));
    let saved = boxes(&design);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": flat, "flexible": true}));
    assert_eq!(inserted["joints"], 1, "{inserted}");
    let list = run(&mut s, "joint.list", json!({}));
    assert_eq!((list["conflicts"].clone(), list["errors"].clone()), (json!([]), json!([])), "{list}");
    assert_eq!(boxes(&s), saved, "the arm is on the side of the plane the design has it on");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pose is kept for what an occurrence's joints move. When the linked design drops the joint,
/// Update Links puts that occurrence back where the design has it.
#[test]
fn update_links_takes_back_the_pose_of_what_the_design_no_longer_moves() {
    let dir = scratch("stale-pose");
    let hinge = save_hinge(&dir);
    let saved = boxes(&open(&hinge));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    assert_ne!(boxes(&s), saved);
    let mut design = open(&hinge);
    run(&mut design, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut design, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!(s.doc.assembly.joints.is_empty(), "{:?}", s.doc.assembly.joints);
    assert!(s.doc.assembly.poses.is_empty(), "{:?}", s.doc.assembly.poses);
    assert_eq!(boxes(&s), saved);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a link keeps for its linked design is that design's: nothing is made inside it, copied
/// from it or grounded in it here, and the joints a flexible occurrence has from the design
/// are not deleted or changed here. Otherwise Update Links would take what was made with it.
#[test]
fn what_a_link_keeps_is_changed_in_its_design_only() {
    let dir = scratch("kept-guards");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Cell", "activate": false}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "parent": "Cell", "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let arm_component = component(&s, "arm");
    let arm = placements(&s, arm_component, top)[0];
    let before = s.doc.clone();
    let refused =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} {p} went through"));
    for (command, params) in [
        ("component.activate", json!({"component": arm_component})),
        ("component.create", json!({"name": "Mine", "parent": arm_component})),
        ("component.insert_design", json!({"path": hinge, "parent": arm_component, "structure": true})),
        ("occurrence.copy", json!({"occurrence": arm})),
        ("occurrence.ground", json!({"occurrence": arm, "grounded": true})),
        ("joint.delete", json!({"joint": "Hinge"})),
        ("joint.limits", json!({"joint": "Hinge", "min": -10, "max": 10})),
        ("joint.edit", json!({"joint": "Hinge", "flip": false})),
        ("selection.delete", json!({"joints": ["Hinge"]})),
    ] {
        let why = refused(&mut s, command, params);
        assert!(why.contains("linked subassembly"), "{command}: {why}");
    }
    // #31970: the way out named is one that does what was asked. A rigid occurrence has none of
    // the linked design's joints here, so limits and an edit are sent to that design and Update
    // Links only; a delete may also make the occurrence rigid, told what that takes away.
    for (command, params) in
        [("joint.limits", json!({"joint": "Hinge", "min": -10, "max": 10})), ("joint.edit", json!({"joint": "Hinge", "flip": false}))]
    {
        let why = refused(&mut s, command, params);
        assert!(why.contains("change it in that design") && why.contains("component.update_links"), "{command}: {why}");
        assert!(!why.contains("rigid"), "{command} cannot be done on a rigid occurrence: {why}");
    }
    for (command, params) in [("joint.delete", json!({"joint": "Hinge"})), ("selection.delete", json!({"joints": ["Hinge"]}))] {
        let why = refused(&mut s, command, params);
        assert!(why.contains("delete it in that design") && why.contains("component.update_links"), "{command}: {why}");
        assert!(
            why.contains("component.link_mode") && why.contains("takes that occurrence's joints from the linked design out of this assembly"),
            "{command}: {why}"
        );
    }
    // A component around a flexible occurrence does not go to a design file of its own.
    let why = refused(&mut s, "component.extract", json!({"component": "Cell", "path": dir.join("cell.sc")}));
    assert!(why.contains("flexible occurrence"), "{why}");
    assert_eq!(s.doc, before, "nothing changed");

    // Rigid again needs nothing of the linked design, also when its file is gone; one undo.
    std::fs::rename(&hinge, dir.join("away.sc")).unwrap();
    run(&mut s, "component.link_mode", json!({"component": top, "occurrence": first, "flexible": false}));
    assert!(s.doc.assembly.joints.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.joints, before.assembly.joints);
    assert_eq!(s.doc.links, before.links);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A record is not trusted: a link whose record names a joint that is not on its occurrence
/// (a damaged or crafted design file) does not rewrite or delete that joint. A motion link
/// made here between the joints of two occurrences is this design's, and stays.
#[test]
fn a_link_touches_only_the_joints_that_are_on_its_occurrences() {
    let dir = scratch("stray-record");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    for name in ["A", "B"] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-60, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let origin = |part: &str| json!({"occurrence": part, "point": [-60, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "name": "Mine", "flip": true, "a": origin("A"), "b": origin("B")}));
    let mine = s.doc.assembly.joints[0].clone();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let second =
        run(&mut s, "component.insert_design", json!({"path": hinge, "reuse": true, "translate": [0, 100, 50], "flexible": true}))["occurrence"]
            .as_u64()
            .unwrap();
    let (a, b) = (joint_of(&s, top, first).1, joint_of(&s, top, second).1);
    run(&mut s, "joint.motion_link", json!({"a": a, "b": b, "ratio": -1}));
    assert_eq!(s.doc.assembly.links.len(), 1);
    // The record of the first occurrence now names the joint that is not the link's.
    let mut doc = (*s.doc).clone();
    for joint in doc.links.get_mut(&top).unwrap().tree.as_mut().unwrap().flexible.get_mut(&first).unwrap().values_mut() {
        *joint = mine.id;
    }
    s.set_doc(doc);
    let untouched = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.id == mine.id).cloned();
    run(&mut s, "component.link_mode", json!({"component": top, "flexible": true}));
    assert_eq!(untouched(&s), Some(mine.clone()), "written again from the design: not this one");
    run(&mut s, "component.link_mode", json!({"component": top, "flexible": false}));
    assert_eq!(untouched(&s), Some(mine.clone()), "made rigid: not removed");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.links.len(), 1, "the motion link between the two occurrences' joints is kept");
    run(&mut s, "component.break_link", json!({"component": top}));
    assert_eq!(untouched(&s), Some(mine));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pose is where joints last put something. A design file whose pose is no placement, or
/// names occurrences the design has not got, still opens: such a pose is dropped.
#[test]
fn a_design_with_a_damaged_pose_still_opens() {
    let dir = scratch("damaged-pose");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let mut design = serde_json::to_value(&*s.doc).unwrap();
    let poses = design["assembly"]["poses"].as_array_mut().expect("the design has a pose");
    assert_eq!(poses.len(), 1);
    let mut stray = poses[0].clone();
    stray["occurrence"] = json!(987_654);
    poses[0]["transform"][0][0] = json!(2.0);
    poses.push(stray);
    let file = dir.join("damaged.json");
    std::fs::write(&file, serde_json::to_string(&design).unwrap()).unwrap();
    let back = open(&file);
    assert!(
        back.doc.assembly.poses.iter().all(|p| solidcraft_doc::is_placement(&p.transform) && p.occurrence != 987_654),
        "{:?}",
        back.doc.assembly.poses
    );
    assert_eq!(back.doc.assembly.joints.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_inserted_flexible_brings_its_joints_and_the_list_says_which_parts_a_link_keeps() {
    let dir = scratch("flexible-insert");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let top = inserted["component"].as_u64().unwrap();
    assert_eq!((inserted["subcomponents"].clone(), inserted["joints"].clone()), (json!(2), json!(1)), "{inserted}");
    assert!(s.doc.assembly.joints.iter().any(|j| j.name == "Hinge"));
    // component.list says which components the link keeps for its design.
    let list = run(&mut s, "component.list", json!({}));
    let link_of = |name: &str| list["components"].as_array().unwrap().iter().find(|c| c["name"] == name).map(|c| c["link"].clone()).unwrap();
    assert_eq!((link_of("base"), link_of("arm")), (json!(top), json!(top)), "{list}");
    assert!(link_of("hinge").is_null(), "the linked component itself is in component.links");
    // A joint of this design named as the design's keeps its name; the design's gets its
    // occurrence's in front.
    let mut other = Session::default();
    run(&mut other, "component.create", json!({"name": "A"}));
    run(&mut other, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-60, 0, 0]}));
    run(&mut other, "component.activate", json!({"component": 0}));
    run(&mut other, "component.create", json!({"name": "B"}));
    run(&mut other, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-80, 0, 0]}));
    run(&mut other, "component.activate", json!({"component": 0}));
    let origin = |part: &str| json!({"occurrence": part, "point": [-60, 0, 0], "z": [0, 0, 1]});
    run(&mut other, "joint.create", json!({"type": "revolute", "name": "Hinge", "flip": true, "a": origin("A"), "b": origin("B")}));
    run(&mut other, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let names: Vec<&str> = other.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["Hinge", "hinge:1: Hinge"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The default is as it was: without `structure`, a linked assembly is one component holding
/// all its bodies, and Update Links keeps it so. Relink Source with `structure` makes it a
/// subassembly or one component again, and leaves the link as it is when `structure` is left
/// out.
#[test]
fn a_link_keeps_the_assembly_in_one_component_unless_asked_and_relink_changes_that() {
    let dir = scratch("flat");
    let unit = save_unit(&dir);
    let unit_boxes = boxes(&open(&unit));
    let mut s = Session::default();
    // Untold: one component, as every design came in before links kept components.
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit}));
    let top = inserted["component"].as_u64().unwrap();
    // One component holding the four bodies the unit shows, as before.
    assert_eq!(s.doc.components.len(), 1);
    assert!(inserted.get("subcomponents").is_none(), "{inserted}");
    assert_eq!(inserted["bodies"].as_array().map(Vec::len), Some(4), "{inserted}");
    assert!(s.doc.links.get(&top).is_some_and(|link| link.tree.is_none()));
    assert_eq!(boxes(&s), unit_boxes);
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("UNIT-1", 1)]));
    // Update Links keeps it so.
    let mut source = open(&unit);
    run(&mut source, "component.insert_design", json!({"path": dir.join("pin.sc"), "reuse": true, "translate": [15, 5, 5]}));
    run(&mut source, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["unit"]));
    assert_eq!(s.doc.components.len(), 1);
    assert_eq!(boxes(&s), boxes(&source));

    // Relink Source makes it a subassembly, and back.
    run(&mut s, "component.relink", json!({"component": top, "path": unit, "structure": true}));
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["unit", "plate", "pin"]);
    assert_eq!(boxes(&s), boxes(&source));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("PL-1", 1), ("PN-1", 3), ("UNIT-1", 1)]));
    assert_eq!(s.model.state().bodies.len(), 3);
    run(&mut s, "component.relink", json!({"component": top, "path": unit}));
    assert_eq!(s.doc.components.len(), 3, "it stays as the link is");
    run(&mut s, "component.relink", json!({"component": top, "path": unit, "structure": false}));
    assert_eq!(s.doc.components.len(), 1);
    assert!(s.doc.occurrences.len() == 1 && s.doc.assembly.joints.is_empty() && s.doc.body_components.is_empty() && s.doc.body_offsets.is_empty());
    assert!(s.doc.links.get(&top).is_some_and(|link| link.tree.is_none()));
    assert_eq!(boxes(&s), boxes(&source));
    assert_eq!(s.model.state().bodies.len(), 5);
    assert!(s.execute("component.insert_design", &json!({"path": unit, "structure": "yes"})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link told to keep components holds to that while its design has none: the part comes in as
/// one component, and when its design gets a component of its own, Update Links brings that in
/// as a component inside it.
#[test]
fn a_part_design_links_as_one_component_and_becomes_a_subassembly_when_it_gets_components() {
    let dir = scratch("grows");
    let part = dir.join("bracket.sc");
    save_part(&part, [40.0, 20.0, 5.0], "Bracket", "BR-1");
    save_part(&dir.join("pin.sc"), [4.0, 6.0, 10.0], "Pin", "PN-1");
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": part, "structure": true}));
    let top = inserted["component"].as_u64().unwrap();
    assert_eq!(s.doc.components.len(), 1);
    assert!(inserted.get("subcomponents").is_none() && s.doc.assembly.joints.is_empty(), "{inserted}");
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("BR-1", 1)]));
    // The bracket's design gets a pin of its own.
    let mut source = open(&part);
    run(&mut source, "component.insert_design", json!({"path": dir.join("pin.sc"), "translate": [5, 5, 5], "structure": true}));
    run(&mut source, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["bracket"]));
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["bracket", "pin"]);
    assert_eq!(boxes(&s), boxes(&source));
    assert_eq!(counts(&run(&mut s, "assembly.bom", json!({}))), rows(&[("BR-1", 1), ("PN-1", 1)]));
    assert_eq!(placements(&s, component(&s, "pin"), top).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The boxes of `boxes` that are `size` mm on every side.
fn cubes(boxes: &[[i64; 6]], size: i64) -> Vec<[i64; 6]> {
    boxes.iter().copied().filter(|b| (0..3).all(|i| b[i + 3] - b[i] == size * 1000)).collect()
}

/// A box (in micrometres) after a quarter turn about the vertical line through (`x`, `y`) mm,
/// from +X towards +Y: a point (px, py) goes to (x - (py - y), y + (px - x)).
fn quarter_turn(b: [i64; 6], x: i64, y: i64) -> [i64; 6] {
    let (x, y) = (x * 1000, y * 1000);
    [x - (b[4] - y), y + (b[0] - x), b[2], x - (b[1] - y), y + (b[3] - x), b[5]]
}

/// Two flexible occurrences of the hinge, both grounded: `hinge:1` at z 50, `hinge:2` 100 mm
/// along Y from it. Returns the session, the linked component and the two occurrences.
fn two_hinges(dir: &Path) -> (Session, u64, u64, u64) {
    let hinge = save_hinge(dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let again = run(&mut s, "component.insert_design", json!({"path": hinge, "reuse": true, "translate": [0, 100, 50], "flexible": true}));
    let second = again["occurrence"].as_u64().unwrap();
    assert_eq!(again["joints"], 1, "{again}");
    run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": true}));
    (s, top, first, second)
}

/// A side on a part's own origin plane is on the copy it was given on (`path`), and stays on
/// that part whatever pose the copy is in: a block joined to the arm of the second hinge turns
/// with that arm, about that hinge's axis through (0, 110), and not with the first hinge's.
#[test]
fn a_datum_plane_of_a_part_in_a_flexible_occurrence_goes_with_that_copy() {
    let dir = scratch("datum-copy");
    let (mut s, top, first, second) = two_hinges(&dir);
    let arm = placements(&s, component(&s, "arm"), top)[0];
    let (_, hinge_one) = joint_of(&s, top, first);
    let (_, hinge_two) = joint_of(&s, top, second);
    run(&mut s, "component.create", json!({"name": "Block", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "On arm", "flip": true,
               "a": {"occurrence": arm, "path": [second, arm], "plane": "XY"},
               "b": {"occurrence": "Block", "plane": "XY"}}),
    );
    let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    assert!(solved.errors.is_empty() && solved.conflicts.is_empty(), "{:?} {:?}", solved.errors, solved.conflicts);
    // Stored on the second hinge's own copy of the arm.
    let side = &s.doc.assembly.joints.iter().find(|j| j.name == "On arm").unwrap().a;
    assert_eq!((side.occurrence, side.inside.clone()), (second, vec![arm]));
    let at_rest = cubes(&boxes(&s), 10);
    assert_eq!(at_rest.len(), 1, "one block: {:?}", boxes(&s));
    // With a corner at the origin of the second hinge's arm, (0, 108, 55), and a face on its
    // XY plane: not at the first hinge's arm, at (0, 8, 55).
    let b = at_rest[0];
    assert!(b[0] >= -10_000 && b[3] <= 10_000 && b[1] >= 98_000 && b[4] <= 118_000 && (b[2] == 55_000 || b[5] == 55_000), "{at_rest:?}");
    // The first hinge's joint does not move it.
    run(&mut s, "joint.drive", json!({"joint": hinge_one, "value": 90}));
    assert_eq!(cubes(&boxes(&s), 10), at_rest);
    // The second hinge's joint turns it with the arm, a quarter turn about (0, 110).
    run(&mut s, "joint.drive", json!({"joint": hinge_two, "value": 90}));
    assert_eq!(cubes(&boxes(&s), 10), [quarter_turn(at_rest[0], 0, 110)]);
    // And back, and again: the side is the same on the part in every pose.
    run(&mut s, "joint.drive", json!({"joint": hinge_two, "value": 0}));
    assert_eq!(cubes(&boxes(&s), 10), at_rest);
    run(&mut s, "joint.drive", json!({"joint": hinge_two, "value": 90}));
    assert_eq!(cubes(&boxes(&s), 10), [quarter_turn(at_rest[0], 0, 110)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `joint.reach` moves the copy named by `path`: the arm of the second hinge, whose centre goes
/// from (15, 110, 57) a sixth of a turn about (0, 110). Without a path the occurrence is the
/// first hinge's, about (0, 10).
#[test]
fn reach_moves_the_copy_of_an_occurrence_that_its_path_names() {
    let dir = scratch("reach-copy");
    let (mut s, top, first, second) = two_hinges(&dir);
    let arm = placements(&s, component(&s, "arm"), top)[0];
    let (one, _) = joint_of(&s, top, first);
    let (two, _) = joint_of(&s, top, second);
    let angle = |s: &Session, joint: u64| s.doc.assembly.joints.iter().find(|j| j.id == joint).unwrap().values[0].to_degrees().round() as i64;
    // 15 mm from the axis at 60 degrees: 7.5 along X and 15 sin 60 = 12.990381 along Y.
    let reached = run(&mut s, "joint.reach", json!({"occurrence": arm, "path": [second, arm], "point": [7.5, 122.990_381_056_766_58, 57]}));
    assert_eq!(reached["reached"], true, "{reached}");
    assert_eq!((angle(&s, one), angle(&s, two)), (0, 60));
    let reached = run(&mut s, "joint.reach", json!({"occurrence": arm, "point": [7.5, -2.990_381_056_766_58, 57]}));
    assert_eq!(reached["reached"], true, "{reached}");
    assert_eq!((angle(&s, one), angle(&s, two)), (-60, 60));
    // The base is held by its hinge's occurrence, which is grounded: nothing to move.
    let base = placements(&s, component(&s, "base"), top)[0];
    let held = run(&mut s, "joint.reach", json!({"occurrence": base, "path": [second, base], "point": [0, 0, 0]}));
    assert_eq!(held["reached"], false, "{held}");
    assert!(held["reason"].as_str().is_some_and(|why| why.contains("fixed in place")), "{held}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A subassembly placed twice weighs twice what it holds: `assembly.mass_properties` lists
/// every placement of the parts inside it, each with the bodies it has there.
#[test]
fn a_subassembly_weighs_what_it_holds_in_each_of_its_occurrences() {
    let dir = scratch("mass");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 0, 100]}));
    // Untold, the parts inside are listed at the first placement only, and a warning says so.
    let first = run(&mut s, "assembly.mass_properties", json!({}));
    let said = |reply: &Value| {
        reply["warnings"].as_array().is_some_and(|all| all.iter().any(|w| w.as_str().is_some_and(|w| w.contains("first placement only"))))
    };
    assert!(said(&first), "{first}");
    let mass = run(&mut s, "assembly.mass_properties", json!({"every_placement": true}));
    assert!(first["occurrences"].as_array().unwrap().len() < mass["occurrences"].as_array().unwrap().len(), "{first}");
    assert!(s.execute("assembly.mass_properties", &json!({"every_placement": "yes"})).is_err());
    let total: f64 = mass["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|o| o["bodies"].as_array().unwrap().iter())
        .map(|b| b["volume_mm3"].as_f64().unwrap_or_else(|| panic!("{b} in {mass}")))
        .sum();
    assert!((total - 9280.0).abs() < 1e-6, "two units of 4640 mm3 each: {total}");
    // Each placement is listed by its path: the plate in the first unit and in the second.
    let plate = component(&s, "plate");
    let paths: Vec<usize> =
        mass["occurrences"].as_array().unwrap().iter().filter(|o| o["component"] == plate).map(|o| o["path"].as_array().unwrap().len()).collect();
    assert_eq!(paths, [2, 2], "{mass}");
    assert!(!said(&mass), "{mass}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link that kept its design in one component and now keeps its components: a joint that was
/// on a face of the linked component's bodies stays where it is and still moves the component,
/// and the reply names it, since it no longer follows the face.
#[test]
fn a_joint_stays_where_it_is_when_its_link_starts_to_keep_components() {
    let dir = scratch("keep-joints");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 10, "corner": [-200, 0, 0], "body_name": "Base block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.insert_design", json!({"path": unit, "translate": [0, 0, 100], "structure": false}));
    // From the base's top face up to the plate's top face, at (20, 10, 105) in the world.
    let joint = json!({"type": "slider", "name": "Lift", "flip": true,
                       "a": {"occurrence": "Base", "point": [-175, 25, 10], "z": [0, 0, 1]},
                       "b": {"occurrence": "unit", "face": [20, 10, 105]}});
    run(&mut s, "joint.create", joint);
    // The joint has brought the unit to the base. The base block is the one box it is not.
    let base_block = [-200_000, 0, 0, -150_000, 50_000, 10_000];
    let unit_of = |all: Vec<[i64; 6]>| all.into_iter().filter(|b| *b != base_block).collect::<Vec<_>>();
    let before = boxes(&s);
    assert_eq!(unit_of(before.clone()).len(), 4, "{before:?}");
    let kept = run(&mut s, "component.link_mode", json!({"component": "unit", "structure": true}));
    assert_eq!(kept["subcomponents"], 2, "{kept}");
    let warnings = kept["warnings"].to_string();
    assert!(warnings.contains("joint Lift") && warnings.contains("stay where they are"), "{warnings}");
    assert!(!warnings.contains("joint Lift:"), "it still solves: {warnings}");
    assert_eq!(boxes(&s), before, "nothing moved");
    // It still lifts the whole unit.
    let driven = run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 10}));
    assert_eq!(driven["moved"], true, "{driven}");
    let (moved, unit_before) = (unit_of(boxes(&s)), unit_of(before));
    let rise = moved[0][2] - unit_before[0][2];
    assert!(rise.abs() == 10_000, "the unit moved 10 mm along the joint: {rise}");
    assert_eq!(moved, shifted(&unit_before, [0, 0, rise / 1000]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing of this design goes into a component a link keeps, whichever command would put it
/// there: the linked design decides what its components are and hold.
#[test]
fn no_command_puts_this_designs_work_into_a_component_a_link_keeps() {
    let dir = scratch("kept-guard");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    let before = serde_json::to_string(&*s.doc).unwrap();
    let refused = |s: &mut Session, id: &str, p: Value| {
        let e = s.execute(id, &p).expect_err(&format!("{id} {p}")).to_string();
        assert!(e.contains("linked subassembly unit"), "{id}: {e}");
    };
    refused(&mut s, "component.rename", json!({"component": "plate", "name": "Plate 2"}));
    refused(&mut s, "component.metadata.set", json!({"component": "plate", "description": "changed here"}));
    // A sketch on a face of the plate that would activate the plate first: its features would
    // be made in the plate.
    refused(&mut s, "sketch.create", json!({"plane": {"face": [20, 10, 5]}, "activate_part": true}));
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the design is as it was");
    assert_eq!(s.active_component, 0);
    // The same sketch made in the design itself is this design's own, on the face.
    let features = s.doc.features.len();
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 10, 5]}}));
    assert!(s.doc.features.len() == features + 1 && s.doc.features.last().is_some_and(|f| f.component == 0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked design that has a flexible hinge inside it, saved with the arm a quarter turn up,
/// shows that way where it is linked: the link keeps the pose the design has for it, and a STEP
/// assembly has it too.
#[test]
fn a_flexible_occurrence_inside_a_linked_design_shows_in_the_pose_that_design_has() {
    let dir = scratch("inherited-pose");
    let hinge = save_hinge(&dir);
    let mid = dir.join("mid.sc");
    let mut m = Session::default();
    run(&mut m, "component.insert_design", json!({"path": hinge, "flexible": true}));
    run(&mut m, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let in_mid = boxes(&m);
    assert_eq!(in_mid, mm(&[[-2, 10, 5, 2, 40, 9], [0, 0, 0, 40, 20, 5]]));
    run(&mut m, "file.save", json!({"path": mid}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": mid, "translate": [0, 0, 50], "structure": true}));
    run(&mut s, "component.insert_design", json!({"path": mid, "reuse": true, "translate": [0, 200, 50]}));
    let expected = together(shifted(&in_mid, [0, 0, 50]), shifted(&in_mid, [0, 200, 50]));
    assert_eq!(boxes(&s), expected, "each occurrence shows the hinge as the linked design has it");
    assert_eq!(s.doc.assembly.poses.len(), 1, "the one pose, for the occurrence kept for the hinge: {:?}", s.doc.assembly.poses);
    assert!(s.doc.assembly.joints.is_empty(), "rigid here: no joint of the linked design is carried");
    // Saved and opened again, and exported.
    let top = dir.join("top.sc");
    run(&mut s, "file.save", json!({"path": top}));
    let mut back = open(&top);
    assert_eq!(boxes(&back), expected);
    let file = dir.join("top.step");
    run(&mut back, "file.export", json!({"path": file}));
    let exported = solidcraft_kernel::step_import(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut read: Vec<[i64; 6]> = exported
        .bodies
        .iter()
        .map(|b| {
            let x = b.body.exact_bounds().unwrap();
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 1e3).round() as i64)
        })
        .collect();
    read.sort_unstable();
    assert_eq!(read, expected, "the STEP assembly has the hinge in that pose in both occurrences");
    // The linked design saved with the arm back down: Update Links takes the pose back.
    run(&mut m, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    run(&mut m, "file.save", json!({"path": mid}));
    run(&mut back, "component.update_links", json!({}));
    let flat = mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]);
    assert_eq!(boxes(&back), together(shifted(&flat, [0, 0, 50]), shifted(&flat, [0, 200, 50])));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a design file says its links keep is not trusted: a record that names a joint of this
/// design's own, an occurrence that is no part of the link, or a pose for occurrences that are
/// not a subassembly's, is dropped when the design opens, and no command then acts on it.
#[test]
fn a_design_with_damaged_link_records_opens_without_them() {
    let dir = scratch("damaged-records");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-100, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let origin = |part: &str, at: [i64; 3]| json!({"occurrence": part, "point": at, "z": [0, 0, 1]});
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Mine", "flip": true, "a": origin("Base", [-95, 5, 10]), "b": origin("hinge", [0, 0, 0])}),
    );
    let mine = s.doc.assembly.joints.iter().find(|j| j.name == "Mine").unwrap().id;
    let base_occurrence = s.doc.occurrences.iter().find(|o| o.name == "Base:1").unwrap().id;
    let arm = placements(&s, component(&s, "arm"), top)[0];
    let mut design = serde_json::to_value(&*s.doc).unwrap();
    let tree = &mut design["links"][top.to_string()]["tree"];
    // The record claims this design's own joint, an occurrence outside the link, and a
    // flexible occurrence that is none of the linked component's.
    tree["flexible"][first.to_string()]["999"] = json!(mine);
    tree["flexible"][base_occurrence.to_string()] = json!({"1": mine});
    tree["occurrences"]["998"] = json!(base_occurrence);
    tree["fixed"] = json!([base_occurrence]);
    design["assembly"]["poses"] = json!([{"occurrence": base_occurrence, "inner": arm, "transform": s.doc.occurrences[0].transform},
                                         {"occurrence": first, "inner": base_occurrence, "transform": s.doc.occurrences[0].transform}]);
    let file = dir.join("damaged.json");
    std::fs::write(&file, serde_json::to_string(&design).unwrap()).unwrap();
    let mut back = open(&file);
    let tree = back.doc.links[&top].tree.clone().unwrap();
    assert!(tree.flexible.keys().eq([first].iter()), "{:?}", tree.flexible);
    assert!(tree.flexible[&first].values().all(|joint| *joint != mine), "{:?}", tree.flexible);
    assert!(tree.occurrences.values().all(|o| *o != base_occurrence) && tree.fixed.iter().all(|o| *o != base_occurrence));
    // The poses the file had are gone; the one the joint gives the arm's copy is this design's.
    assert!(back.doc.assembly.poses.iter().all(|p| p.occurrence == first && p.inner == arm), "{:?}", back.doc.assembly.poses);
    // Made rigid, the occurrence gives up the linked design's joint, and this design's stays.
    run(&mut back, "component.link_mode", json!({"component": "hinge", "flexible": false}));
    assert_eq!(back.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["Mine"]);
    run(&mut back, "joint.delete", json!({"joint": "Mine"}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked design without joints has nothing to make an occurrence flexible with: every
/// occurrence stays rigid, the reply says so, and no record of a flexible occurrence is kept.
#[test]
fn a_design_without_joints_stays_rigid_when_asked_for_flexible() {
    let dir = scratch("no-joints");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "flexible": true}));
    let top = inserted["component"].as_u64().unwrap();
    assert!(inserted.get("joints").is_none(), "{inserted}");
    assert!(s.doc.links[&top].tree.as_ref().unwrap().flexible.is_empty());
    let mode = run(&mut s, "component.link_mode", json!({"component": "unit", "flexible": true}));
    assert!(mode["flexible"].as_array().unwrap().is_empty() && mode["joints"] == 0, "{mode}");
    assert!(mode["warnings"].to_string().contains("no joints"), "{mode}");
    // A part, which has no components either.
    let part = run(&mut s, "component.insert_design", json!({"path": dir.join("plate.sc"), "flexible": true}));
    let part = part["component"].as_u64().unwrap();
    assert!(s.doc.links[&part].tree.as_ref().is_some_and(|tree| tree.flexible.is_empty() && tree.components.is_empty()));
    assert!(s.doc.assembly.poses.is_empty() && s.doc.assembly.joints.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two components inside one occurrence of a linked subassembly can be joined here only where
/// the linked design's joints move one against the other: not in a rigid occurrence, which
/// moves as one, and not two that those joints leave together.
#[test]
fn two_components_of_one_occurrence_are_joined_only_where_its_joints_move_them() {
    let dir = scratch("inner-sides");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "structure": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    let side = |part: u64, at: [i64; 3]| json!({"occurrence": part, "point": at, "z": [0, 0, 1]});
    let joint = json!({"type": "revolute", "name": "Mine", "flip": true, "a": side(base, [0, 10, 7]), "b": side(arm, [0, 10, 7])});
    let refused = s.execute("joint.create", &joint).unwrap_err().to_string();
    assert!(refused.contains("rigid occurrence"), "{refused}");
    run(&mut s, "component.link_mode", json!({"component": "hinge", "occurrence": first, "flexible": true}));
    // The arm turns against the base: a joint of this design between them is one more on the
    // same axis, and the two agree.
    run(&mut s, "joint.create", joint);
    let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    assert!(solved.errors.is_empty() && solved.conflicts.is_empty(), "{:?} {:?}", solved.errors, solved.conflicts);
    run(&mut s, "joint.delete", json!({"joint": "Mine"}));
    // Two origins on the base, which the hinge's joint does not move.
    let both = json!({"type": "rigid", "name": "Both", "a": side(base, [0, 0, 5]), "b": side(base, [40, 20, 5])});
    let refused = s.execute("joint.create", &both).unwrap_err().to_string();
    assert!(refused.contains("do not move"), "{refused}");
    // A motion link between two of the occurrence's own joints is the linked design's to make.
    let (own, _) = joint_of(&s, top, first);
    let refused = s.execute("joint.motion_link", &json!({"a": own, "b": own, "ratio": 1})).unwrap_err().to_string();
    assert!(refused.contains("two different joints"), "{refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One occurrence relinked to another design: a joint of this design to a component inside it
/// was on a component the old link kept. It stays where it is, as a frame on the occurrence,
/// and the reply names it.
#[test]
fn relinking_one_occurrence_keeps_a_joint_to_a_component_inside_it_in_place() {
    let dir = scratch("relink-inside");
    let (mut s, top, _, second) = two_hinges(&dir);
    let other = dir.join("hinge2.sc");
    std::fs::copy(dir.join("hinge.sc"), &other).unwrap();
    let arm = placements(&s, component(&s, "arm"), top)[0];
    run(&mut s, "component.create", json!({"name": "Block", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "On arm", "flip": true,
               "a": {"occurrence": arm, "path": [second, arm], "point": [0, 108, 55], "z": [0, 0, 1]},
               "b": {"occurrence": "Block", "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    let before = cubes(&boxes(&s), 10);
    assert_eq!(before.len(), 1, "{:?}", boxes(&s));
    let relinked = run(&mut s, "component.relink", json!({"component": "hinge", "occurrence": second, "path": other}));
    assert!(relinked["warnings"].to_string().contains("stays where it is"), "{relinked}");
    assert!(relinked["joint_errors"].as_array().is_none_or(Vec::is_empty), "{relinked}");
    let side = &s.doc.assembly.joints.iter().find(|j| j.name == "On arm").unwrap().a;
    assert_eq!((side.occurrence, side.inside.len()), (second, 0), "on the occurrence itself now");
    assert_eq!(cubes(&boxes(&s), 10), before, "the block stays where it was");
    // The occurrence came rigid: the joint and the pose it had for itself were its old design's.
    assert!(s.doc.assembly.poses.iter().all(|p| p.occurrence != second));
    assert_eq!(s.doc.assembly.joints.iter().filter(|j| j.a.occurrence == second && j.b.occurrence == second).count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `unit.sc`: two hinges, `hinge:1` at the origin and `hinge:2` 100 mm along Y, both flexible
/// and both held still by the unit's design (grounded), saved with their arms at 0.
fn save_unit_of_hinges(dir: &Path) -> PathBuf {
    let hinge = save_hinge(dir);
    let unit = dir.join("unit2.sc");
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let second = run(&mut s, "component.insert_design", json!({"path": hinge, "reuse": true, "translate": [0, 100, 0], "flexible": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": second["occurrence"], "grounded": true}));
    run(&mut s, "file.save", json!({"path": unit}));
    unit
}

/// The boxes of a unit of two hinges whose arms stand at `first` and `second` quarter turns
/// (1 up, -1 down, 0 as saved), moved by `at` mm: the base (0, 0, 0)..(40, 20, 5) and the arm
/// (0, 8, 5)..(30, 12, 9), which a quarter turn about Z through (0, 10) puts at
/// (-2, 10, 5)..(2, 40, 9) and a quarter turn back at (-2, -20, 5)..(2, 10, 9); the second hinge
/// 100 mm along Y.
fn unit_boxes(first: i64, second: i64, at: [i64; 3]) -> Vec<[i64; 6]> {
    let arm = |turn: i64| match turn {
        1 => [-2, 10, 5, 2, 40, 9],
        -1 => [-2, -20, 5, 2, 10, 9],
        _ => [0, 8, 5, 30, 12, 9],
    };
    let base = [0, 0, 0, 40, 20, 5];
    let one = shifted(&mm(&[base, arm(first)]), at);
    let two = shifted(&mm(&[base, arm(second)]), [at[0], at[1] + 100, at[2]]);
    together(one, two)
}

/// A flexible occurrence has the joints of the flexible occurrences inside its linked design
/// too (#1516): a machine with two units of two hinges each drives all four hinges, each to
/// its own angle, and a rigid unit shows the unit as it was saved.
#[test]
fn a_flexible_occurrence_carries_the_joints_of_the_flexible_occurrences_inside_it() {
    let dir = scratch("cascade");
    let unit = save_unit_of_hinges(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "flexible": true}));
    assert_eq!(inserted["joints"], 2, "the unit has a joint for each of its hinges: {inserted}");
    let top = inserted["component"].as_u64().unwrap();
    let again = run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 0, 100], "flexible": true}));
    let second = again["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": true}));
    let names: Vec<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
    assert_eq!(names, ["Hinge", "hinge:2: Hinge", "unit2:2: Hinge", "unit2:2: hinge:2: Hinge"]);
    // As saved: every arm at 0.
    assert_eq!(boxes(&s), together(unit_boxes(0, 0, [0, 0, 0]), unit_boxes(0, 0, [0, 0, 100])));
    // Each of the four hinges to its own angle.
    for (joint, value) in [("Hinge", 90), ("hinge:2: Hinge", -90), ("unit2:2: Hinge", -90), ("unit2:2: hinge:2: Hinge", 90)] {
        let driven = run(&mut s, "joint.drive", json!({"joint": joint, "value": value}));
        assert_eq!(driven["moved"], true, "{joint}: {driven}");
    }
    let posed = together(unit_boxes(1, -1, [0, 0, 0]), unit_boxes(-1, 1, [0, 0, 100]));
    assert_eq!(boxes(&s), posed);
    // The two arms of one unit are copies of one inner occurrence, each under its own hinge.
    // The machine's own four poses, and the two the unit was saved with (kept for a rigid unit).
    let under = |n: usize| s.doc.assembly.poses.iter().filter(|p| p.through.len() == n).count();
    assert_eq!((under(1), under(0)), (4, 2), "{:?}", s.doc.assembly.poses);
    // Saved, opened again and written as a STEP assembly, it stands the same.
    let machine = dir.join("machine.sc");
    run(&mut s, "file.save", json!({"path": machine}));
    let mut back = open(&machine);
    assert_eq!(boxes(&back), posed);
    let file = dir.join("machine.step");
    run(&mut back, "file.export", json!({"path": file}));
    let exported = solidcraft_kernel::step_import(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut read: Vec<[i64; 6]> = exported
        .bodies
        .iter()
        .map(|b| {
            let x = b.body.exact_bounds().unwrap();
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 1e3).round() as i64)
        })
        .collect();
    read.sort_unstable();
    assert_eq!(read, posed, "the STEP assembly has each of the four hinges in its own pose");
    // The second unit made rigid shows the unit as its design was saved; the first keeps its pose.
    let rigid = run(&mut back, "component.link_mode", json!({"component": top, "occurrence": second, "flexible": false}));
    assert_eq!(rigid["joints"], 2, "{rigid}");
    assert_eq!(boxes(&back), together(unit_boxes(1, -1, [0, 0, 0]), unit_boxes(0, 0, [0, 0, 100])));
    assert_eq!(back.doc.assembly.joints.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Three levels: a top design links the machine above, which was saved with its four hinges in
/// four poses. Rigid, it shows them so. Made flexible, it has all four joints, and the deepest
/// hinge moves from the top while the others stay.
#[test]
fn joints_three_levels_down_move_from_the_top_when_every_level_is_flexible() {
    let dir = scratch("cascade-3");
    let unit = save_unit_of_hinges(&dir);
    let machine = dir.join("machine.sc");
    let mut m = Session::default();
    run(&mut m, "component.insert_design", json!({"path": unit, "flexible": true}));
    let again = run(&mut m, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 0, 100], "flexible": true}));
    run(&mut m, "occurrence.ground", json!({"occurrence": again["occurrence"], "grounded": true}));
    for (joint, value) in [("Hinge", 90), ("hinge:2: Hinge", -90), ("unit2:2: Hinge", -90), ("unit2:2: hinge:2: Hinge", 90)] {
        run(&mut m, "joint.drive", json!({"joint": joint, "value": value}));
    }
    run(&mut m, "file.save", json!({"path": machine}));
    let in_machine = together(unit_boxes(1, -1, [0, 0, 0]), unit_boxes(-1, 1, [0, 0, 100]));
    assert_eq!(boxes(&m), in_machine);

    // Rigid in the top: the machine as it was saved, 300 mm along X.
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": machine, "translate": [300, 0, 0], "structure": true}));
    assert!(s.doc.assembly.joints.is_empty(), "rigid: no joint of the machine is carried");
    assert_eq!(boxes(&s), shifted(&in_machine, [300, 0, 0]));
    // Flexible: the joints the machine has for its units' hinges are joints here.
    let flexible = run(&mut s, "component.link_mode", json!({"component": inserted["component"], "flexible": true}));
    assert_eq!(flexible["joints"], 4, "{flexible}");
    assert_eq!(boxes(&s), shifted(&in_machine, [300, 0, 0]), "made flexible, it stands as it did");
    // The deepest hinge of the second unit, from the top: back to 0. The other three stay.
    let deepest = s.doc.assembly.joints.iter().find(|j| j.name == "unit2:2: hinge:2: Hinge").map(|j| j.id).unwrap();
    let driven = run(&mut s, "joint.drive", json!({"joint": deepest, "value": 0}));
    assert_eq!(driven["moved"], true, "{driven}");
    let expected = together(unit_boxes(1, -1, [300, 0, 0]), unit_boxes(-1, 0, [300, 0, 100]));
    assert_eq!(boxes(&s), expected);
    // Its pose names both flexible occurrences it is under: the unit, and the hinge in it.
    assert!(s.doc.assembly.poses.iter().any(|p| p.through.len() == 2), "{:?}", s.doc.assembly.poses);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rigid level stops it: a unit whose hinges are rigid in it has no joints to give, so a
/// machine cannot make that unit flexible, and says so.
#[test]
fn a_rigid_occurrence_on_the_way_keeps_what_is_below_it_as_saved() {
    let dir = scratch("cascade-rigid");
    let hinge = save_hinge(&dir);
    let unit = dir.join("unit-rigid.sc");
    let mut u = Session::default();
    run(&mut u, "component.insert_design", json!({"path": hinge, "structure": true}));
    run(&mut u, "file.save", json!({"path": unit}));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "flexible": true}));
    assert!(inserted.get("joints").is_none(), "{inserted}");
    assert!(inserted["warnings"].to_string().contains("no joints to carry"), "{inserted}");
    assert!(s.doc.assembly.joints.is_empty() && s.doc.assembly.poses.is_empty());
    assert_eq!(boxes(&s), mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dialog previews a motion study on a copy of the design and shows the result without
/// changing the design. An occurrence that moved is shown by a pending move; the arm of a
/// flexible hinge is no occurrence of its own, so the copy's poses are shown in place of the
/// design's (`Session::pending_poses`). The arm turns in the world, the design keeps its poses
/// and its joint's value, a copy of the session shows the design, and the world is the design's
/// again when the preview ends.
#[test]
fn a_previewed_study_shows_a_flexible_occurrences_parts_without_changing_the_design() {
    let dir = scratch("preview-poses");
    let (mut s, top, first, _) = two_hinges(&dir);
    let (hinge, name) = joint_of(&s, top, first);
    let saved = mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]);
    let up = mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]);
    let at_rest = together(shifted(&saved, [0, 0, 50]), shifted(&saved, [0, 100, 50]));
    let turned = together(shifted(&up, [0, 0, 50]), shifted(&saved, [0, 100, 50]));
    assert_eq!(boxes(&s), at_rest);
    let value = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.id == hinge).map(|j| j.values.clone());
    let (design, poses, stored) = (s.doc.clone(), s.doc.assembly.poses.clone(), value(&s));

    // As the Motion Study dialog does: the study is made and played on a copy.
    let mut copy = s.scratch();
    let keys = json!([{"joint": name, "points": [[0, 0], [10, 90]]}]);
    let study = run(&mut copy, "motion.study", json!({"name": "Swing", "steps": 10, "keys": keys}))["study"].clone();
    run(&mut copy, "motion.play", json!({"study": study, "step": 10}));
    assert_eq!(boxes(&copy), turned, "the copy shows the study's last step");
    // No occurrence moved, so no pending move can show it: only the arm's pose changed.
    assert_eq!(copy.doc.occurrences, s.doc.occurrences);
    assert_ne!(copy.doc.assembly.poses, poses);

    // Shown on the design: the arm turns, and the design is what it was.
    s.pending_poses = Some(copy.doc.assembly.poses.clone());
    assert_eq!(boxes(&s), turned);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &design), "the design is the same document");
    assert_eq!((&s.doc.assembly.poses, value(&s)), (&poses, stored));
    assert!(s.pending_moves.is_empty() && !s.moved_uncaptured(), "a shown pose is no move to capture");
    // A copy of the session solves and shows the design, not the preview.
    assert_eq!(boxes(&s.scratch()), at_rest);

    // The preview ends: the world is the design's again.
    s.pending_poses = None;
    assert_eq!(boxes(&s), at_rest);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30145 review: `model_threads` exports a scratch copy of the design, and a scratch copy drops
/// the poses a previewed study shows (`Session::pending_poses`); the copy is given them, so the
/// file with `model_threads` is the plain export's, with the arm turned. Without the preview the
/// file differs, so the poses are really in it.
#[test]
fn an_export_with_model_threads_writes_the_previewed_poses() {
    let dir = scratch("preview-model-threads");
    let (mut s, top, first, _) = two_hinges(&dir);
    let (_, name) = joint_of(&s, top, first);
    let mut copy = s.scratch();
    let keys = json!([{"joint": name, "points": [[0, 0], [10, 90]]}]);
    let study = run(&mut copy, "motion.study", json!({"name": "Swing", "steps": 10, "keys": keys}))["study"].clone();
    run(&mut copy, "motion.play", json!({"study": study, "step": 10}));
    s.pending_poses = Some(copy.doc.assembly.poses.clone());
    // The triangles: the 80-byte header of an STL differs between any two exports.
    let stl = |s: &mut Session, file: &str, threads: bool| {
        let path = dir.join(file);
        let mut p = json!({"path": path});
        if threads && let Some(m) = p.as_object_mut() {
            m.insert("model_threads".into(), json!("all"));
        }
        let reply = run(s, "file.export", p);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        (bytes.get(80..).unwrap_or_default().to_vec(), reply)
    };
    let (plain, _) = stl(&mut s, "plain.stl", false);
    let (threaded, reply) = stl(&mut s, "threaded.stl", true);
    assert_eq!(reply["modelled_threads"], json!(0), "{reply}");
    assert!(plain == threaded, "the file with model_threads shows the previewed poses");
    s.pending_poses = None;
    let (rest, _) = stl(&mut s, "rest.stl", true);
    assert!(rest != threaded, "the preview's poses change the file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `motion.play` with `preview` shows a flexible occurrence's parts the same way: the arm turns
/// by the copy's poses, which counts as moving, while the design and its history stay. Applying
/// a step ends the preview's poses with it.
#[test]
fn motion_play_preview_shows_a_flexible_occurrences_parts_without_changing_the_design() {
    let dir = scratch("play-preview-poses");
    let (mut s, top, first, _) = two_hinges(&dir);
    let (_, name) = joint_of(&s, top, first);
    let saved = mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]);
    let up = mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]);
    let at_rest = together(shifted(&saved, [0, 0, 50]), shifted(&saved, [0, 100, 50]));
    let turned = together(shifted(&up, [0, 0, 50]), shifted(&saved, [0, 100, 50]));
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": name, "points": [[0, 0], [10, 90]]}]}));
    let (design, undo) = (s.doc.clone(), s.undo.len());
    let r = run(&mut s, "motion.play", json!({"study": "Swing", "step": 10, "preview": true}));
    assert_eq!(r["moved"], true, "a turned pose is a move: {r}");
    assert_eq!(boxes(&s), turned, "the arm is shown turned");
    assert!(std::sync::Arc::ptr_eq(&s.doc, &design) && s.undo.len() == undo, "the design and its history stay");
    assert!(s.play_preview.as_ref().is_some_and(|p| p.poses) && s.pending_poses.is_some());
    run(&mut s, "motion.play", json!({"study": "Swing", "step": 0}));
    assert!(s.play_preview.is_none() && s.pending_poses.is_none(), "applying a step ends the preview's poses");
    assert_eq!(boxes(&s), at_rest);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A feature reads every part where the design has it, and the world shows the parts of a
/// flexible occurrence where its joints stand. A reference picked on a part that stands in a
/// pose would be looked for where the part is not shown, so the command is refused and says how
/// to go on. A part that stands as its design has it is picked as before: in a rigid occurrence,
/// in a flexible one whose joint does not move it, and once the occurrence is rigid again.
#[test]
fn a_reference_picked_on_a_part_in_a_pose_is_refused_and_one_on_a_part_as_designed_is_kept() {
    let dir = scratch("posed-picks");
    let hinge = save_hinge(&dir);
    let saved = mm(&[[0, 0, 0, 40, 20, 5], [0, 8, 5, 30, 12, 9]]);
    let up = mm(&[[0, 0, 0, 40, 20, 5], [-2, 10, 5, 2, 40, 9]]);
    let mut s = Session::default();
    // The first hinge is flexible, its arm a quarter turn up; the second is rigid, as saved.
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "structure": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    run(&mut s, "component.link_mode", json!({"component": top, "flexible": true}));
    let driven = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    assert_eq!(driven["moved"], true, "{driven}");
    run(&mut s, "component.insert_design", json!({"path": hinge, "reuse": true, "translate": [0, 100, 50]}));
    assert_eq!(boxes(&s), together(shifted(&up, [0, 0, 50]), shifted(&saved, [0, 100, 50])));

    // The first arm is shown at (-2, 10, 55)..(2, 40, 59): a top edge through (2, 25, 59), a
    // corner at (2, 40, 59), its top face around (0, 25, 59). Its design has it at
    // (0, 8, 55)..(30, 12, 59), where none of those picks is.
    let before = s.doc.clone();
    let refused =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} {p} went through"));
    let told = |command: &str, why: &str| {
        assert!(why.contains("inside a flexible occurrence of a linked subassembly"), "{command}: {why}");
        assert!(why.contains("does not stand as its design has it") && why.contains("component.link_mode"), "{command}: {why}");
    };
    for (command, params) in [
        ("construct.axis.edge", json!({"edge": {"edge": [2, 25, 59]}})),
        ("construct.point.vertex", json!({"point": {"vertex": [2, 40, 59]}})),
        ("construct.plane.offset", json!({"base": "XY", "through": {"vertex": [2, 40, 59]}})),
        ("construct.plane.offset", json!({"base": {"face": [0, 25, 59]}, "offset": 5})),
    ] {
        told(command, &refused(&mut s, command, params));
    }
    assert_eq!(s.doc, before, "nothing was made");
    // A sketch of the design projects what the design has, too.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    told("sketch.project", &refused(&mut s, "sketch.project", json!({"refs": [{"edge": [2, 25, 59]}]})));
    run(&mut s, "sketch.finish", json!({}));

    let axis = |s: &Session, name: &str| {
        let state = s.model.state();
        match state.construct.iter().find(|c| c.name == name).map(|c| c.geom.clone()) {
            Some(solidcraft_doc::construct::ConstructGeom::Axis { origin, dir }) => (origin, dir),
            other => panic!("{name}: {other:?}"),
        }
    };
    // The second hinge is rigid: its arm is where its design has it, (0, 108, 55)..(30, 112, 59).
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [15, 112, 59]}, "name": "On rigid arm"}));
    let (origin, along) = axis(&s, "On rigid arm");
    assert!((origin.y - 112.0).abs() < 1e-6 && (origin.z - 59.0).abs() < 1e-6 && along.x.abs() > 1.0 - 1e-9, "{origin:?} {along:?}");
    // The first hinge's base is in the flexible occurrence, and its joint does not move it.
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 0, 50]}, "name": "On base"}));
    let (origin, along) = axis(&s, "On base");
    assert!(origin.y.abs() < 1e-6 && (origin.z - 50.0).abs() < 1e-6 && along.x.abs() > 1.0 - 1e-9, "{origin:?} {along:?}");

    // Made rigid, as the message says, the first hinge stands as saved and its arm is picked.
    run(&mut s, "component.link_mode", json!({"component": top, "occurrence": first, "flexible": false}));
    assert_eq!(boxes(&s), together(shifted(&saved, [0, 0, 50]), shifted(&saved, [0, 100, 50])));
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [15, 12, 59]}, "name": "On first arm"}));
    let (origin, along) = axis(&s, "On first arm");
    assert!((origin.y - 12.0).abs() < 1e-6 && (origin.z - 59.0).abs() < 1e-6 && along.x.abs() > 1.0 - 1e-9, "{origin:?} {along:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A flexible occurrence needs the design's components, so asking for one asks for them too,
/// and asking for one without them is refused.
#[test]
fn a_flexible_occurrence_is_asked_for_with_the_designs_components() {
    let dir = scratch("implied");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let made = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    assert_eq!((made["subcomponents"].clone(), made["joints"].clone()), (json!(2), json!(1)), "{made}");
    assert!(s.execute("component.insert_design", &json!({"path": hinge, "structure": false, "flexible": true})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint origin given by a point in the world, with no occurrence named, is on the part whose
/// body the point is on. A part of a linked subassembly is built where the linked design has it,
/// and its offset takes it into its component's frame: the hinge's arm is built as the box
/// (0, 8, 5)..(30, 12, 9), its component's frame is at (0, 8, 5) in the hinge, and the hinge is
/// placed at z 50. The point (15, 10, 57) is the middle of the arm as the world shows it,
/// (0, 8, 55)..(30, 12, 59), and 2 mm above the base, (0, 0, 50)..(40, 20, 55). Taken back
/// through the arm's placement alone it is (15, 2, 2): 6 along Y and 3 along Z from the box the
/// arm is built as, sqrt(45) = 6.7 mm, further than the base's 2 mm, so the base would be picked.
#[test]
fn a_point_picked_on_a_part_of_a_linked_subassembly_is_on_that_part() {
    let dir = scratch("pick-part");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "structure": true}));
    let top = inserted["component"].as_u64().unwrap();
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    run(&mut s, "joint.origin", json!({"name": "On arm", "point": [15, 10, 57], "z": [0, 0, 1]}));
    let made = s.doc.assembly.origins[0].origin.clone();
    assert_eq!(made.occurrence, arm, "on the arm, not on the base ({base}) below it: {made:?}");
    // In the arm's own coordinates: the middle of the box (0, 0, 0)..(30, 4, 4).
    let solidcraft_doc::joints::Snap::Point { point, .. } = &made.snap else { panic!("{made:?}") };
    assert_eq!([point.x, point.y, point.z].map(|v| (v * 1e3).round() as i64), [15_000, 2_000, 2_000]);
    // A point in the base, 3 mm below the arm, is on the base as before.
    run(&mut s, "joint.origin", json!({"name": "On base", "point": [20, 10, 52], "z": [0, 0, 1]}));
    assert_eq!(s.doc.assembly.origins[1].origin.occurrence, base);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What asks where a placement is shown (`Session::occurrence_placement`: the origin drawn for
/// a component, the frame of a pick) follows a previewed study as the world does. What reports
/// the design's own placements does not. The arm's frame is at (0, 8, 5) in the hinge, which
/// stands at z 50: (0, 8, 55). A quarter turn about Z through (0, 10) takes a point (x, y) to
/// (0 - (y - 10), 10 + (x - 0)), so (0, 8) goes to (2, 10).
#[test]
fn a_previewed_study_is_where_a_shown_placement_is_asked_for() {
    let dir = scratch("preview-placement");
    let (mut s, top, first, _) = two_hinges(&dir);
    let arm = placements(&s, component(&s, "arm"), top)[0];
    let (_, name) = joint_of(&s, top, first);
    // A placement's origin in the world, in micrometres.
    let origin = |world: solidcraft_doc::Mat| [world[3][0], world[3][1], world[3][2]].map(|v| (v * 1e3).round() as i64);
    let shown = |s: &Session| origin(s.occurrence_placement(&[first, arm]).unwrap().world);
    let designed = |s: &Session| origin(s.occurrence_placement_with(&[first, arm], &s.uncaptured_moves()).unwrap().world);
    assert_eq!((shown(&s), designed(&s)), ([0, 8_000, 55_000], [0, 8_000, 55_000]));
    // As the Motion Study dialog does: the study is played on a copy, and its poses are shown.
    let mut copy = s.scratch();
    let keys = json!([{"joint": name, "points": [[0, 0], [10, 90]]}]);
    let study = run(&mut copy, "motion.study", json!({"name": "Swing", "steps": 10, "keys": keys}))["study"].clone();
    run(&mut copy, "motion.play", json!({"study": study, "step": 10}));
    s.pending_poses = Some(copy.doc.assembly.poses.clone());
    assert_eq!(shown(&s), [2_000, 10_000, 55_000], "where the preview shows the arm");
    assert_eq!(designed(&s), [0, 8_000, 55_000], "the design has it where it was");
    // The preview ends: it is shown where the design has it again.
    s.pending_poses = None;
    assert_eq!(shown(&s), [0, 8_000, 55_000]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asked to keep the components of a linked design that has none, `component.link_mode` says
/// so: the menu offers Keep Its Components on every link that keeps none, since what a link
/// holds does not say whether its design has components. The link is set to keep them, which
/// shows nothing until the design has some. A design that has components is kept without a
/// word about it.
#[test]
fn a_link_asked_to_keep_components_says_when_its_design_has_none() {
    let dir = scratch("no-components");
    let part = dir.join("bracket.sc");
    save_part(&part, [40.0, 20.0, 5.0], "Bracket", "BR-1");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let bracket = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
    let kept = run(&mut s, "component.link_mode", json!({"component": bracket, "structure": true}));
    assert_eq!((kept["structure"].clone(), kept["subcomponents"].clone()), (json!(true), json!(0)), "{kept}");
    assert!(kept["warnings"].to_string().contains("no components of its own"), "{kept}");
    assert!(s.doc.links.get(&bracket).is_some_and(|link| link.tree.is_some()), "set to keep them once it has some");
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "translate": [0, 100, 0]}))["component"].as_u64().unwrap();
    let kept = run(&mut s, "component.link_mode", json!({"component": top, "structure": true}));
    assert_eq!(kept["subcomponents"], 2, "{kept}");
    assert!(!kept["warnings"].to_string().contains("no components"), "{kept}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// As `a_joint_stays_where_it_is_when_its_link_starts_to_keep_components`, for a part the
/// linked design places twice. Kept in one component, the link has a body for each placement;
/// keeping components, it has one body for the part, at its first placement. A joint on the top
/// face of the second pin stays on that pin, and does not go to the same face of the first: in
/// the unit the second pin is the box (24, 5, 5)..(30, 9, 15), its top face around (27, 7, 15),
/// and the first is (5, 5, 5)..(9, 11, 15), 20 mm away.
#[test]
fn a_joint_on_the_second_placement_of_a_part_stays_there_when_its_link_starts_to_keep_components() {
    let dir = scratch("keep-joints-second");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 10, "corner": [-200, 0, 0], "body_name": "Base block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.insert_design", json!({"path": unit, "translate": [0, 0, 100], "structure": false}));
    // From the base's top face up to the second pin's top face, at (27, 7, 115) in the world.
    let joint = json!({"type": "slider", "name": "Lift", "flip": true,
                       "a": {"occurrence": "Base", "point": [-175, 25, 10], "z": [0, 0, 1]},
                       "b": {"occurrence": "unit", "face": [27, 7, 115]}});
    run(&mut s, "joint.create", joint);
    // The joint has brought the unit to the base. The base block is the one box it is not.
    let base_block = [-200_000, 0, 0, -150_000, 50_000, 10_000];
    let unit_of = |all: Vec<[i64; 6]>| all.into_iter().filter(|b| *b != base_block).collect::<Vec<_>>();
    let before = boxes(&s);
    assert_eq!(unit_of(before.clone()).len(), 4, "{before:?}");
    let kept = run(&mut s, "component.link_mode", json!({"component": "unit", "structure": true}));
    assert_eq!(kept["subcomponents"], 2, "{kept}");
    let warnings = kept["warnings"].to_string();
    assert!(warnings.contains("joint Lift") && warnings.contains("stay where they are"), "{warnings}");
    assert_eq!(boxes(&s), before, "nothing moved: the joint is where the second pin's face is");
    // It still lifts the whole unit, 10 mm along the joint.
    let driven = run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 10}));
    assert_eq!(driven["moved"], true, "{driven}");
    let (moved, unit_before) = (unit_of(boxes(&s)), unit_of(before));
    let rise = moved[0][2] - unit_before[0][2];
    assert!(rise.abs() == 10_000, "the unit moved 10 mm along the joint: {rise}");
    assert_eq!(moved, shifted(&unit_before, [0, 0, rise / 1000]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The linked design moves a part into another of its components (Move to Component there):
/// the same placement, in another component. Update Links keeps it the placement it is here,
/// in the component kept for that one, and a joint of this design made to it stays on it. The
/// unit's first pin goes into a new component `Cell`, which sits at the unit's origin, so
/// nothing moves: the unit stands 100 mm along X before and after, and the joint still lifts
/// it 10 mm.
#[test]
fn update_links_keeps_the_placement_and_the_joint_of_a_part_its_design_moves_into_another_component() {
    let dir = scratch("moved-in");
    let unit = save_unit(&dir);
    let unit_boxes = boxes(&open(&unit));
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}));
    let (top, unit_here) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let pin = component(&s, "pin");
    let pins = placements(&s, pin, top);
    // A slider along Z between the grounded base and the first pin inside the unit.
    let origin = |occurrence: Value| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "slider", "name": "Lift", "flip": true, "a": origin(json!("Base")), "b": origin(json!(pins[0]))}));
    let with_block = |unit: Vec<[i64; 6]>| together(unit, mm(&[[-50, 0, 0, -40, 10, 10]]));
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 0])), "joined where it sits, nothing moves");

    let mut source = open(&unit);
    run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
    run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": "Cell"}));
    run(&mut source, "file.save", json!({}));
    assert_eq!(boxes(&source), unit_boxes, "the pin is where it was in the unit");
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
    assert!(!updated["warnings"].to_string().contains("Lift"), "{updated}");
    // The same two placements of the pin, the first now in the component kept for the cell.
    let cell = component(&s, "Cell");
    let cell_here = placements(&s, cell, top);
    assert_eq!(cell_here.len(), 1);
    assert_eq!((placements(&s, pin, cell), placements(&s, pin, top)), (vec![pins[0]], vec![pins[1]]));
    // The joint reaches the pin through the cell now, and holds the unit as it did.
    let lift = s.doc.assembly.joints.iter().find(|j| j.name == "Lift").cloned().expect("the joint to the pin is kept");
    assert_eq!((lift.b.occurrence, lift.b.inside.clone()), (unit_here, vec![cell_here[0], pins[0]]));
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 0])));
    let driven = run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 10}));
    assert_eq!(driven["moved"], true, "{driven}");
    assert_eq!(boxes(&s), with_block(shifted(&unit_boxes, [100, 0, 10])));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A kept measurement (#39287) of a part its design moves into another component stays on that
/// placement of it, in each placement of the unit. Where the other component is placed twice, the
/// part is in two places and the measurement is lost rather than read at one of them.
#[test]
fn a_kept_measurement_follows_a_part_its_design_moves_into_another_component() {
    for cells in [1, 2] {
        let dir = scratch(&format!("kept-moved-in-{cells}"));
        let unit = save_unit(&dir);
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}));
        run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [200, 0, 0]}));
        // The unit's first pin stands at (5, 5, 5) in it: its side faces the block's from there.
        let world = s.world_state().unwrap();
        for x in [105.0, 205.0] {
            let corner = |b: &&solidcraft_doc::ModelBody| {
                let min = b.body.exact_bounds().unwrap().min;
                [min.x - x, min.y - 5.0, min.z - 5.0].iter().all(|d| d.abs() < 1e-6)
            };
            let pin = world.bodies.iter().find(corner).unwrap().name.clone();
            let items = json!([{"type": "face", "body": "Block", "at": [-40, 7, 7]}, {"type": "face", "body": pin, "at": [x, 8, 7]}]);
            run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
        }
        let numbers = |s: &mut Session| -> Vec<Option<i64>> {
            let list = run(s, "measurement.list", json!({}));
            list["measurements"].as_array().unwrap().iter().map(|m| m["mm"].as_f64().map(|n| (n * 1e3).round() as i64)).collect()
        };
        assert_eq!(numbers(&mut s), [Some(145_000), Some(245_000)]);

        let mut source = open(&unit);
        run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
        run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": "Cell"}));
        if cells == 2 {
            run(&mut source, "occurrence.copy", json!({"component": "Cell", "translate": [0, 50, 0]}));
        }
        run(&mut source, "file.save", json!({}));
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
        let want = if cells == 1 { [Some(145_000), Some(245_000)] } else { [None, None] };
        assert_eq!(numbers(&mut s), want, "{cells} placements of the cell");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(numbers(&mut s), [Some(145_000), Some(245_000)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// As before, where the design takes one of the other component's two placements out in the same
/// edit, or places it a second time as the part leaves it: of the placements the design had and the
/// ones it has now there is one way to the part each, so the measurement stays on it.
#[test]
fn a_kept_measurement_follows_a_moved_part_past_placements_that_come_or_go_with_it() {
    for leaves in [false, true] {
        let dir = scratch(&format!("kept-moved-past-{leaves}"));
        let unit = save_unit(&dir);
        let mut source = open(&unit);
        run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
        let second = |source: &mut Session| run(source, "occurrence.copy", json!({"component": "Cell", "translate": [0, 50, 0]}));
        if leaves {
            run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": "Cell"}));
        } else {
            second(&mut source);
        }
        run(&mut source, "file.save", json!({}));

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}));
        let world = s.world_state().unwrap();
        let first = |b: &&solidcraft_doc::ModelBody| {
            let min = b.body.exact_bounds().unwrap().min;
            [min.x - 105.0, min.y - 5.0, min.z - 5.0].iter().all(|d| d.abs() < 1e-6)
        };
        let pin = world.bodies.iter().find(first).unwrap().name.clone();
        let items = json!([{"type": "face", "body": "Block", "at": [-40, 7, 7]}, {"type": "face", "body": pin, "at": [105, 8, 7]}]);
        run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));

        let mut source = open(&unit);
        if leaves {
            run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": 0}));
            second(&mut source);
        } else {
            run(&mut source, "selection.delete", json!({"occurrences": ["Cell:2"]}));
            run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": "Cell"}));
        }
        run(&mut source, "file.save", json!({}));
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
        let row = run(&mut s, "measurement.list", json!({}))["measurements"][0].clone();
        assert!(row["mm"].as_f64().is_some_and(|mm| (mm - 145.0).abs() < 1e-6), "leaves: {leaves}, {row}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The ways to a moved part are only looked through up to a number of placements. Beyond it a
/// second way can be out of sight, so the one way found is not taken for the only one: the
/// measurement keeps its old way, where nothing is any more, and is lost.
#[test]
fn a_kept_measurement_takes_no_way_out_of_a_search_that_stopped_short() {
    use solidcraft_doc::Occurrence;
    use solidcraft_doc::measurements::{KeptMeasurement, MeasuredItem};
    // In component 1 the part, component 5, goes by its occurrence 20 from component 2 to
    // component 3. Component 4 holds `rows` of component 6, each with 300 of component 7.
    let after = |cells: &[u64], rows: u64| {
        let placed = |id: u64, component: u64, parent: u64| Occurrence {
            id,
            component,
            parent,
            name: format!("C{component}:{id}"),
            transform: solidcraft_doc::IDENTITY,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        let mut d = solidcraft_doc::Document::default();
        d.occurrences.extend([placed(20, 5, 3), placed(10, 1, 0)]);
        // The walk goes through the last placed first: component 2, one of component 3, then 4.
        let (last, others) = cells.split_last().unwrap();
        d.occurrences.extend(others.iter().map(|id| placed(*id, 3, 1)));
        d.occurrences.extend([placed(13, 4, 1), placed(*last, 3, 1), placed(11, 2, 1)]);
        d.occurrences.extend((0..rows).map(|i| placed(1000 + i, 6, 4)));
        d.occurrences.extend((0..300).map(|i| placed(5000 + i, 7, 6)));
        let item = MeasuredItem { kind: "face".into(), component: 5, path: vec![10, 11, 20], ..MeasuredItem::default() };
        let id = solidcraft_doc::ids::ObjectId::numbered(1);
        d.measurements.push(KeptMeasurement { id, name: "Area 1".into(), value: "area".into(), items: vec![item] });
        let all = d.occurrences.iter().map(|o| o.id).collect();
        super::tree::reroute_measurements(&mut d, 1, &[20].into(), &[(0, 2, 3)], &all, &all);
        assert_eq!(d.occurrences[0].parent, 3, "the part stays where the design has it now");
        d.measurements[0].items[0].path.clone()
    };
    assert_eq!(after(&[12], 1), [10, 12, 20], "the one way there is");
    assert_eq!(after(&[14, 12], 1), [10, 11, 20], "two ways");
    const { assert!(400 * 300 > solidcraft_doc::MAX_PLACEMENTS) };
    assert_eq!(after(&[14, 12], 400), [10, 11, 20], "two ways, one of them out of sight");
}

/// A design holds at most 10 000 joints. When the linked design replaces a joint by another,
/// the one here goes and the new one takes its place: the count does not grow, so a design
/// that is full takes the update. Here one joint of the design's own, 9 998 suppressed copies of
/// it and the hinge's one joint are 10 000. The hinge's design deletes `Hinge` and makes
/// `Pivot` in its place. After Update Links the design holds 10 000 joints again, `Pivot`
/// among them.
#[test]
fn a_design_full_of_joints_takes_the_joint_that_replaces_one_in_its_linked_design() {
    let dir = scratch("full");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    for name in ["A", "B"] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-60, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let origin = |part: &str| json!({"occurrence": part, "point": [-60, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "name": "Mine", "flip": true, "a": origin("A"), "b": origin("B")}));
    let mine = s.doc.assembly.joints[0].clone();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    assert_eq!(joint_of(&s, top, first).1, "Hinge");
    let limit = solidcraft_doc::joints::MAX_JOINTS;
    let mut doc = (*s.doc).clone();
    for k in doc.assembly.joints.len()..limit {
        let id = doc.allocate_id().unwrap();
        doc.assembly.joints.push(solidcraft_doc::joints::Joint { id, name: format!("Spare {k}"), suppressed: true, ..mine.clone() });
    }
    s.set_doc(doc);
    assert_eq!(s.doc.assembly.joints.len(), limit);

    let mut design = open(&hinge);
    run(&mut design, "joint.delete", json!({"joint": "Hinge"}));
    let side = |part: &str| json!({"occurrence": part, "point": [0, 10, 7], "z": [0, 0, 1]});
    let pivot = json!({"type": "revolute", "name": "Pivot", "flip": true, "limits": [[-90, 90]], "a": side("base"), "b": side("arm")});
    run(&mut design, "joint.create", pivot);
    run(&mut design, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["hinge"]), "{updated}");
    assert!(!updated["warnings"].to_string().contains("no room"), "{updated}");
    assert_eq!(joint_of(&s, top, first).1, "Pivot", "the occurrence has the joint that replaced its hinge");
    assert!(s.doc.assembly.joints.iter().all(|j| j.name != "Hinge"), "and the one it replaced is gone");
    assert_eq!(s.doc.assembly.joints.len(), limit);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body transfer that is in the timeline already is left alone, until a command turns it on
/// a component a link keeps: edited to take the plate's body out of the plate, it is refused as
/// a new transfer of that body is, and the design stays as it was.
#[test]
fn an_edited_body_transfer_cannot_take_a_body_out_of_a_component_a_link_keeps() {
    let dir = scratch("kept-transfer");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    let plate = component(&s, "plate");
    // A block of this design's own, moved into a component of this design's own.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 50], "body_name": "Block"}));
    let mine = run(&mut s, "component.create", json!({"name": "Mine", "activate": false}))["component"].as_u64().unwrap();
    let transfer = run(&mut s, "component.move_bodies", json!({"component": mine, "bodies": ["Block"]}))["features"][0].as_u64().unwrap();
    let owner = |s: &Session, body: &str| s.doc.model_body_component(s.model.state().body(body).unwrap());
    assert_eq!((owner(&s, "Block"), owner(&s, "Plate")), (mine, plate));
    let before = serde_json::to_string(&*s.doc).unwrap();
    let edit = json!({"feature": transfer, "set": {"from": plate, "bodies": ["Plate"]}});
    let refused = s.execute("timeline.edit", &edit).expect_err("the plate's body would leave the plate").to_string();
    assert!(refused.contains("linked subassembly unit"), "{refused}");
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the design is as it was");
    assert_eq!((owner(&s, "Block"), owner(&s, "Plate")), (mine, plate));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asked for every placement, the command must have every placement to weigh. A design walks at
/// most 100 000 placements, and one whose subassemblies come to more is refused, not weighed in
/// part: 317 racks of 317 slots each are 317 + 317 x 317 = 100 806 placements, from 634
/// occurrences. Untold, the 634 are listed once each, with the design itself, as before.
#[test]
fn every_placement_is_refused_where_a_design_has_more_placements_than_can_be_listed() {
    let mut s = Session::default();
    let rack = run(&mut s, "component.create", json!({"name": "Rack", "activate": false}))["component"].as_u64().unwrap();
    let slot = run(&mut s, "component.create", json!({"name": "Slot", "parent": rack, "activate": false}))["component"].as_u64().unwrap();
    let mut doc = (*s.doc).clone();
    for k in 2..=317 {
        for (component, parent, name) in [(rack, 0, "Rack"), (slot, rack, "Slot")] {
            let id = doc.allocate_id().unwrap();
            let name = format!("{name}:{k}");
            doc.occurrences.push(solidcraft_doc::Occurrence {
                id,
                component,
                parent,
                name,
                transform: solidcraft_doc::IDENTITY,
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            });
        }
    }
    s.set_doc(doc);
    assert_eq!(s.doc.occurrences.len(), 634);
    let first = run(&mut s, "assembly.mass_properties", json!({}));
    assert_eq!(first["occurrences"].as_array().map(Vec::len), Some(635), "each occurrence once, and the design itself");
    let refused = s.execute("assembly.mass_properties", &json!({"every_placement": true})).expect_err("100 806 placements").to_string();
    assert!(refused.contains("more placements than `every_placement` lists"), "{refused}");
}

/// With `every_placement`, a further placement stands in the rigid groups as the first one
/// does. A cell that holds a flexible hinge is placed twice. In each cell the hinge's joint
/// moves the arm against the base, so the arm (30 x 4 x 4 = 480 mm3) is a group of its own, the
/// base (40 x 20 x 5 = 4000 mm3) is in its hinge's group, and neither is in the cell's. Untold,
/// the hinge and its parts are listed once, in the first cell.
#[test]
fn every_placement_keeps_what_a_joint_moves_apart_in_each_placement() {
    let dir = scratch("mass-groups");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let cell_one = run(&mut s, "component.create", json!({"name": "Cell", "activate": false}))["occurrence"].as_u64().unwrap();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "parent": "Cell", "flexible": true}));
    let (top, hinge_here) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let cell_two = run(&mut s, "occurrence.copy", json!({"occurrence": cell_one, "translate": [0, 100, 0]}))["occurrence"].as_u64().unwrap();
    let (base, arm) = (placements(&s, component(&s, "base"), top)[0], placements(&s, component(&s, "arm"), top)[0]);
    let listed = |mass: &Value| (mass["occurrences"].as_array().map(Vec::len), mass["groups"].as_array().map(Vec::len));

    // Untold: the design, the two cells, the hinge, its base and its arm. The base is in the
    // hinge's group, so there are five groups.
    let first = run(&mut s, "assembly.mass_properties", json!({}));
    assert_eq!(listed(&first), (Some(6), Some(5)), "{first}");

    // Every placement: the hinge, its base and its arm once more, in the second cell, and two
    // groups more for them.
    let mass = run(&mut s, "assembly.mass_properties", json!({"every_placement": true}));
    assert_eq!(listed(&mass), (Some(9), Some(7)), "{mass}");
    let entries = mass["occurrences"].as_array().unwrap();
    let at = |path: &[u64]| entries.iter().find(|o| o["path"] == json!(path)).unwrap_or_else(|| panic!("{path:?} in {mass}"));
    let group = |path: &[u64]| at(path)["group"].as_u64().unwrap() as usize;
    let kg = |group: usize| mass["groups"][group]["mass"]["mass_kg"].as_f64().unwrap();
    let solid = |path: &[u64]| at(path)["bodies"][0]["volume_mm3"].as_f64().map(f64::round);
    for cell in [cell_one, cell_two] {
        let (of_cell, of_hinge) = (group(&[cell]), group(&[cell, hinge_here]));
        let (of_base, of_arm) = (group(&[cell, hinge_here, base]), group(&[cell, hinge_here, arm]));
        assert!(of_arm != of_base && of_arm != of_cell, "the hinge's joint moves the arm: {mass}");
        assert!(of_base == of_hinge && of_hinge != of_cell, "the base stays with its hinge: {mass}");
        assert_eq!(mass["groups"][of_arm]["occurrences"], json!([arm]), "{mass}");
        assert_eq!((solid(&[cell, hinge_here, arm]), solid(&[cell, hinge_here, base])), (Some(480.0), Some(4000.0)));
        // One material throughout, so the two groups weigh as their volumes: 480 to 4000.
        assert!((kg(of_arm) / kg(of_base) - 0.12).abs() < 1e-9, "{mass}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Replace with Link and Find Identical Copies compare a component body for body with a link
/// that holds its design in one component. A link that keeps its design's components builds a
/// part the design places twice once, so a component that builds the unit's four solids (the
/// plate, the rail, and the pin at both its places) is not compared with it: both commands say
/// why and how to go on, where the one said the copy "is not the same" and the other found no
/// copy. The way they name works: with the link in one component the copy is found and
/// replaced, and the link keeps its components again, the copy now the unit's second
/// occurrence, 100 mm along Y, where it stood.
#[test]
fn replace_with_link_says_why_it_takes_no_link_that_keeps_components_and_how_to_go_on() {
    let dir = scratch("replace");
    let unit = save_unit(&dir);
    let unit_boxes = boxes(&open(&unit));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}))["component"].as_u64().unwrap();
    // The same four solids as bodies of one component. The unit's second pin is the first
    // turned a quarter turn: the box (24, 5, 5)..(30, 9, 15), 6 x 4 x 10.
    run(&mut s, "component.create", json!({"name": "Copy"}));
    for (size, corner, body) in [
        ([40, 20, 5], [0, 0, 0], "Copy plate"),
        ([40, 2, 2], [0, 22, 0], "Copy rail"),
        ([4, 6, 10], [5, 5, 5], "Copy pin"),
        ([6, 4, 10], [24, 5, 5], "Copy pin 2"),
    ] {
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": body}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Copy:1", "translate": [0, 100, 0]}));
    let both = together(unit_boxes.clone(), shifted(&unit_boxes, [0, 100, 0]));
    assert_eq!(boxes(&s), both);
    let before = serde_json::to_string(&*s.doc).unwrap();
    let asked = [("component.replace_with_link", json!({"component": "Copy", "with": top})), ("component.copies", json!({"component": top}))];
    for (command, params) in asked {
        let why = s.execute(command, &params).expect_err(command).to_string();
        assert!(why.contains("unit keeps its linked design's components") && why.contains("component.link_mode"), "{command}: {why}");
    }
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the design is as it was");
    // The way round that the message names.
    run(&mut s, "component.link_mode", json!({"component": top, "structure": false}));
    let copies = run(&mut s, "component.copies", json!({"component": top}));
    assert_eq!(copies["copies"][0]["name"], "Copy", "{copies}");
    let replaced = run(&mut s, "component.replace_with_link", json!({"component": "Copy", "with": top}));
    assert_eq!(replaced["replaced"], json!(["Copy"]), "{replaced}");
    run(&mut s, "component.link_mode", json!({"component": top, "structure": true}));
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["unit", "plate", "pin"]);
    assert_eq!(placements(&s, top, 0).len(), 2, "the copy is the unit's second occurrence");
    assert_eq!(boxes(&s), both, "and shows what it showed");
    assert!((volume(&mut s) - 9280.0).abs() < 1e-6, "{}", volume(&mut s));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Given a design file rather than a linked component, Replace with Link takes a link to that
/// file that holds the design in one component, also where a link to it that keeps its
/// components comes first. The unit is linked twice here: first keeping its components, 200 mm
/// along Y, then in one component at the origin. A component that builds the unit's four solids,
/// 100 mm along Y, is replaced with a link to the file: it becomes the second occurrence of the
/// link in one component, and every body stays where it was. Named with `with`, a link that
/// keeps components is still refused, as the test above shows.
#[test]
fn replace_with_link_given_a_file_takes_its_link_that_holds_the_design_in_one_component() {
    let dir = scratch("replace-path");
    let unit = save_unit(&dir);
    let unit_boxes = boxes(&open(&unit));
    let mut s = Session::default();
    let kept =
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [0, 200, 0], "structure": true}))["component"].as_u64().unwrap();
    let flat = run(&mut s, "component.insert_design", json!({"path": unit}))["component"].as_u64().unwrap();
    assert!(kept < flat, "the link that keeps components is the first link to the file");
    // The same four solids as bodies of one component, as in the test above.
    run(&mut s, "component.create", json!({"name": "Copy"}));
    for (size, corner, body) in [
        ([40, 20, 5], [0, 0, 0], "Copy plate"),
        ([40, 2, 2], [0, 22, 0], "Copy rail"),
        ([4, 6, 10], [5, 5, 5], "Copy pin"),
        ([6, 4, 10], [24, 5, 5], "Copy pin 2"),
    ] {
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": body}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Copy:1", "translate": [0, 100, 0]}));
    let all = together(together(unit_boxes.clone(), shifted(&unit_boxes, [0, 100, 0])), shifted(&unit_boxes, [0, 200, 0]));
    assert_eq!(boxes(&s), all);
    let replaced = run(&mut s, "component.replace_with_link", json!({"component": "Copy", "path": unit}));
    assert_eq!((replaced["component"].as_u64(), &replaced["replaced"]), (Some(flat), &json!(["Copy"])), "{replaced}");
    assert_eq!(placements(&s, flat, 0).len(), 2, "the copy is the second occurrence of the link in one component");
    assert_eq!(placements(&s, kept, 0).len(), 1);
    assert_eq!(boxes(&s), all, "and every body is where it was");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A side on the origin plane of a part inside a linked subassembly names that plane by the
/// part's placement, from the top of this design down: here the unit's occurrence, then the
/// first pin. When the linked design moves the pin into another of its components, Update Links
/// gives that path the way there is to the pin now, through the component kept for the new one,
/// as it does the side's own way down: the joint still solves, and nothing moves. The new
/// component `Cell` sits at the unit's origin, so the pin and its plane are where they were.
#[test]
fn a_joint_on_the_origin_plane_of_a_part_its_design_moves_into_another_component_still_solves() {
    let dir = scratch("moved-datum");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}));
    let (top, unit_here) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let pin = component(&s, "pin");
    let pins = placements(&s, pin, top);
    run(&mut s, "component.create", json!({"name": "Block", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let on_pin = json!({"type": "rigid", "name": "On pin", "flip": true,
                        "a": {"occurrence": pins[0], "plane": "XY"}, "b": {"occurrence": "Block", "plane": "XY"}});
    run(&mut s, "joint.create", on_pin);
    // The placement whose XY plane the joint's side is on.
    let datum = |s: &Session| {
        let side = &s.doc.assembly.joints.iter().find(|j| j.name == "On pin").expect("the joint is kept").a;
        match &side.snap {
            solidcraft_doc::joints::Snap::Plane { plane, .. } => match plane.as_ref() {
                solidcraft_doc::PlaneRef::Datum { datum } => datum.path.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    let solved = |s: &Session| {
        let solution = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        (solution.errors, solution.conflicts)
    };
    assert_eq!(datum(&s), vec![unit_here, pins[0]]);
    assert_eq!(solved(&s), (Vec::new(), Vec::new()));
    let at_rest = boxes(&s);

    let mut source = open(&unit);
    run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
    run(&mut source, "occurrence.reparent", json!({"occurrence": "pin:1", "parent": "Cell"}));
    run(&mut source, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
    let cell = component(&s, "Cell");
    let cell_here = placements(&s, cell, top);
    assert_eq!((cell_here.len(), placements(&s, pin, cell)), (1, vec![pins[0]]), "the same pin, now in the cell");
    assert_eq!(datum(&s), vec![unit_here, cell_here[0], pins[0]]);
    assert_eq!(solved(&s), (Vec::new(), Vec::new()));
    assert_eq!(boxes(&s), at_rest);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cam's tip picked on a part of a linked subassembly's second occurrence is a joint origin on
/// that occurrence's own copy of the part. When the linked design moves the part into another of
/// its components, Update Links gives the tip the way there is to the part now, as it does the
/// follower joint's side: the cam's travel is still worked out, where the cam would keep the
/// table it last worked out and say its tip can't be found. The cam is a disc of radius 30 about
/// (10, 0), 5 mm thick, turning about Z through the origin, as in `joints_cam_tests`.
/// `follower.sc` holds a tappet, a 20 x 4 x 5 bar along +X with its end at its origin, and is
/// placed twice. The second time the tappet's end is where a knife edge on the line y = 6 meets
/// the disc, x = 10 + √(30² − 6²) = 39.394 mm, and it slides along X on the grounded base, its
/// tip at its end.
#[test]
fn a_cam_tip_on_a_part_its_design_moves_into_another_component_is_still_found() {
    let dir = scratch("moved-cam");
    let (tappet, follower) = (dir.join("tappet.sc"), dir.join("follower.sc"));
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [0, -2, 0], "body_name": "Tappet"}));
    run(&mut part, "file.save", json!({"path": tappet}));
    let mut design = Session::default();
    run(&mut design, "component.insert_design", json!({"path": tappet, "structure": true}));
    run(&mut design, "file.save", json!({"path": follower}));

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-90, -90, -20]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Cam"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CamSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 30}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (h, tip) = (6.0, 10.0 + (30.0f64 * 30.0 - 6.0 * 6.0).sqrt());
    let top =
        run(&mut s, "component.insert_design", json!({"path": follower, "translate": [0, 200, 0], "structure": true}))["component"].as_u64().unwrap();
    let second =
        run(&mut s, "component.insert_design", json!({"path": follower, "reuse": true, "translate": [tip, h, 0]}))["occurrence"].as_u64().unwrap();
    let bar = placements(&s, component(&s, "tappet"), top)[0];
    let turn = json!({"type": "revolute", "name": "Turn", "flip": true,
                      "a": {"occurrence": "Base", "point": [0, 0, 0], "z": [0, 0, 1]},
                      "b": {"occurrence": "Cam", "point": [0, 0, 0], "z": [0, 0, 1]}});
    run(&mut s, "joint.create", turn);
    let slide = json!({"type": "slider", "name": "Slide", "flip": true,
                       "a": {"occurrence": "Base", "point": [0, h, 2.5], "z": [1, 0, 0]},
                       "b": {"occurrence": bar, "path": [second, bar], "point": [0, h, 2.5], "z": [1, 0, 0]}});
    run(&mut s, "joint.create", slide);
    let cam = json!({"a": "Turn", "b": "Slide", "profile": {"sketch": "CamSketch"}, "tip": {"point": [tip, h, 2.5], "path": [second, bar]}});
    run(&mut s, "joint.cam", cam);
    let tip_side = |s: &Session| match s.doc.assembly.links.first().and_then(|l| l.coupling.clone()) {
        Some(solidcraft_doc::joints::Coupling::Cam(cam)) => cam.tip.map(|o| (o.occurrence, o.inside)),
        other => panic!("{other:?}"),
    };
    let worked_out = |s: &mut Session| {
        let listed = run(s, "joint.list", json!({}));
        let link = &listed["links"][0];
        assert!(link["error"].is_null() && link["lift"].is_object(), "{listed}");
    };
    assert_eq!(tip_side(&s), Some((second, vec![bar])));
    worked_out(&mut s);

    let mut source = open(&follower);
    run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
    run(&mut source, "occurrence.reparent", json!({"occurrence": "tappet:1", "parent": "Cell"}));
    run(&mut source, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["follower"]), "{updated}");
    let cell_here = placements(&s, component(&s, "Cell"), top);
    assert_eq!(cell_here.len(), 1);
    assert_eq!(tip_side(&s), Some((second, vec![cell_here[0], bar])));
    worked_out(&mut s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A joint origin, or the round face a gear reads, picked on a part inside the second placement
/// of a subassembly in a linked design is on that placement, below the linked component's
/// occurrence. When the design moves the part into another of its components, the way down from
/// that placement leads nowhere: Update Links names the origin through the linked component's
/// occurrence, as a joint's side is, and gives it the way there is to the part now. `rack.sc`
/// places `Sub` twice, the second 50 mm along X, with a pin inside it: a cylinder of radius 3 and
/// height 10 about Z at Sub's origin. The origin `Tip` (the top of the second pin, (50, 0, 10))
/// and a gear's first radius (its wall at (53, 0, 5), radius 3) are picked on the pin in the
/// second `Sub`. The rack then moves the pin, from the first `Sub`, into `Cell` at the rack's
/// origin: the pin is placed once, in the cell. Both still resolve, and a joint made from the
/// origin solves.
#[test]
fn a_joint_origin_picked_in_a_second_placement_inside_a_linked_subassembly_follows_its_part() {
    let dir = scratch("moved-origin");
    let rack = dir.join("rack.sc");
    let mut design = Session::default();
    let sub_one = run(&mut design, "component.create", json!({"name": "Sub"}))["occurrence"].as_u64().unwrap();
    let pin_one = run(&mut design, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
    run(&mut design, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 3, "height": 10, "body_name": "Pin"}));
    run(&mut design, "component.activate", json!({"component": 0}));
    run(&mut design, "occurrence.copy", json!({"occurrence": sub_one, "translate": [50, 0, 0]}));
    run(&mut design, "file.save", json!({"path": rack}));

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": rack, "structure": true}));
    let (top, rack_here) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let (sub, pin) = (component(&s, "Sub"), component(&s, "Pin"));
    let subs = placements(&s, sub, top);
    let pin_here = placements(&s, pin, sub)[0];
    let second = json!([rack_here, subs[1], pin_here]);
    run(&mut s, "joint.origin", json!({"name": "Tip", "occurrence": pin_here, "path": second.clone(), "point": [50, 0, 10], "z": [0, 0, 1]}));
    // A gear between two revolute joints of this design, its first radius read on the pin.
    for name in ["A", "B"] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-60, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let at = |occurrence: Value| json!({"occurrence": occurrence, "point": [-60, 0, 0], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "revolute", "name": name, "flip": true, "a": at(json!(0)), "b": at(json!(name))}));
    }
    run(&mut s, "joint.gear", json!({"a": "A", "b": "B", "ra": {"circle": [53, 0, 5], "path": second}, "rb": 5}));
    let tip = |s: &Session| s.doc.assembly.origins.iter().find(|o| o.name == "Tip").map(|o| o.origin.clone()).expect("the origin is kept");
    let radius = |s: &Session| match s.doc.assembly.links.first().and_then(|l| l.coupling.clone()) {
        Some(solidcraft_doc::joints::Coupling::Gear { ra: solidcraft_doc::joints::Size::Circle(o), .. }) => o,
        other => panic!("{other:?}"),
    };
    // Both are on the second `Sub`, and inside it on the pin.
    for o in [tip(&s), radius(&s)] {
        assert_eq!((o.occurrence, o.inside), (subs[1], vec![pin_here]));
    }

    let mut source = open(&rack);
    run(&mut source, "component.create", json!({"name": "Cell", "activate": false}));
    run(&mut source, "occurrence.reparent", json!({"occurrence": pin_one, "path": [sub_one, pin_one], "parent": "Cell"}));
    run(&mut source, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["rack"]), "{updated}");
    let cell = component(&s, "Cell");
    let cell_here = placements(&s, cell, top);
    assert_eq!((cell_here.len(), placements(&s, pin, cell)), (1, vec![pin_here]), "the same pin, now in the cell");
    let state = s.model.state();
    for o in [tip(&s), radius(&s)] {
        assert_eq!((o.occurrence, o.inside.clone()), (rack_here, vec![cell_here[0], pin_here]));
        assert!(solidcraft_doc::joints::resolve_origin(&s.doc, &state, &o).is_ok(), "{o:?}");
    }
    // A joint made from the origin now solves: a free block goes onto the pin's top.
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 100, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let on_tip =
        json!({"type": "rigid", "name": "On tip", "flip": true, "a": "Tip", "b": {"occurrence": "Block", "point": [0, 100, 0], "z": [0, 0, 1]}});
    run(&mut s, "joint.create", on_tip);
    let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    assert!(solved.errors.is_empty() && solved.conflicts.is_empty(), "{:?} {:?}", solved.errors, solved.conflicts);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A placement picked by its path is patterned as the components are: one a linked subassembly
/// keeps is refused, as `components` refuses it, and the design is left as it was.
#[test]
fn a_kept_placement_picked_by_its_path_is_not_patterned() {
    let dir = scratch("pattern-kept-path");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    let (top, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let pin = placements(&s, component(&s, "pin"), top)[0];
    let before = serde_json::to_string(&*s.doc).unwrap();
    let e = s
        .execute("solid.pattern.rectangular", &json!({"occurrences": [[occurrence, pin]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("linked subassembly unit"), "{e}");
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the design is as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `joint.motion_link` given the index of a link to replace checks that link's joints too, as
/// `joint.couple` and `joint.delete` do: two ordinary joints may not take the place of the link
/// a flexible occurrence has from its linked design.
#[test]
fn a_motion_link_does_not_replace_one_a_flexible_occurrence_has_from_its_design() {
    let dir = scratch("motion-link-replace");
    let unit = save_unit_of_hinges(&dir);
    // The unit links its two hinges' joints: each turns as the other does.
    let mut source = open(&unit);
    run(&mut source, "joint.motion_link", json!({"a": "Hinge", "b": "hinge:2: Hinge", "ratio": 1}));
    run(&mut source, "file.save", json!({}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "flexible": true}));
    run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 0, 100], "flexible": true}));
    // This design has no links of its own: both are the unit's, one for each occurrence.
    assert_eq!(s.doc.assembly.links.len(), 2, "{:?}", s.doc.assembly.links);
    let before = serde_json::to_string(&*s.doc).unwrap();
    // One joint of each occurrence: a pair no single occurrence owns, so the pair itself is allowed.
    let e = s.execute("joint.motion_link", &json!({"a": "Hinge", "b": "unit2:2: Hinge", "ratio": 1, "link": 0})).unwrap_err().to_string();
    assert!(e.contains("linked subassembly"), "{e}");
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the carried link is as it was");
    // Added as a new link, the same pair is this design's own.
    run(&mut s, "joint.motion_link", json!({"a": "Hinge", "b": "unit2:2: Hinge", "ratio": 1}));
    assert_eq!(s.doc.assembly.links.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part the linked design renames to a name this design's own part has keeps a name of its
/// own: its placement takes the next free number, since commands find a placement by its name.
#[test]
fn a_part_renamed_in_its_linked_design_keeps_a_placement_name_of_its_own() {
    let dir = scratch("rename-taken");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}))["component"].as_u64().unwrap();
    let pin = component(&s, "pin");
    let own = run(&mut s, "component.create", json!({"name": "dowel", "activate": false}))["occurrence"].as_u64().unwrap();
    let own_name = s.doc.occurrences.iter().find(|o| o.id == own).map(|o| o.name.clone()).unwrap();
    assert_eq!(own_name, "dowel:1");
    let mut source = open(&unit);
    run(&mut source, "component.rename", json!({"component": "pin", "name": "dowel"}));
    run(&mut source, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.components.iter().find(|c| c.id == pin).map(|c| c.name.as_str()), Some("dowel"));
    let mut names: Vec<&str> = s.doc.occurrences.iter().map(|o| o.name.as_str()).collect();
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all, "every placement has a name of its own: {names:?}");
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == own).map(|o| o.name.as_str()), Some("dowel:1"), "this design's own part keeps its name");
    let renamed: Vec<&str> = s.doc.occurrences.iter().filter(|o| o.component == pin).map(|o| o.name.as_str()).collect();
    assert_eq!(placements(&s, pin, top).len(), 2);
    assert!(renamed.iter().all(|n| n.starts_with("dowel:") && *n != "dowel:1"), "{renamed:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One more flexible occurrence of a linked design reads that design's joints again. When the
/// design has changed since the link last read it, that reading would change the occurrences
/// already here too: it is refused until Update Links has taken the change in, and then goes.
#[test]
fn a_flexible_occurrence_of_a_changed_design_waits_for_update_links() {
    let dir = scratch("flexible-reuse-changed");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let mut source = open(&hinge);
    run(&mut source, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Stop"}));
    run(&mut source, "file.save", json!({}));
    let before = serde_json::to_string(&*s.doc).unwrap();
    let again = json!({"path": hinge, "reuse": true, "translate": [0, 100, 0], "flexible": true});
    let e = s.execute("component.insert_design", &again).unwrap_err().to_string();
    assert!(e.contains("Update Links"), "{e}");
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "the design is as it was");
    run(&mut s, "component.update_links", json!({}));
    let inserted = run(&mut s, "component.insert_design", again);
    assert_eq!(inserted["joints"], 1, "{inserted}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A side named through the ordinary occurrence that holds a flexible one, where that is the
/// flexible occurrence's only place, is on the same copy as the side named by the flexible
/// occurrence itself: it solves, and is not refused as a second place.
#[test]
fn a_side_through_the_first_place_of_a_flexible_occurrence_is_on_its_copy() {
    let dir = scratch("through-holder");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"].as_u64().unwrap();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "parent": "Holder", "flexible": true}));
    let (top, flexible) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let arm = placements(&s, component(&s, "arm"), top)[0];
    run(&mut s, "component.create", json!({"name": "Block", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "On arm", "flip": true,
               "a": {"occurrence": arm, "path": [holder, flexible, arm], "plane": "XY"},
               "b": {"occurrence": "Block", "plane": "XY"}}),
    );
    let at = s.doc.assembly.joints.iter().position(|j| j.name == "On arm").unwrap();
    for (occurrence, inside) in [(flexible, vec![arm]), (holder, vec![flexible, arm])] {
        let side = &mut s.doc_mut().assembly.joints[at].a;
        (side.occurrence, side.inside) = (occurrence, inside.clone());
        let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        assert!(solved.errors.is_empty() && solved.conflicts.is_empty(), "{occurrence} {inside:?}: {:?} {:?}", solved.errors, solved.conflicts);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A side on a part a flexible occurrence's joints move, whose origin can't be found there, is
/// left out of the solve and says so: taken as it is, it would hold the whole subassembly.
#[test]
fn a_side_whose_origin_is_lost_on_a_moving_copy_is_left_out_and_says_so() {
    let dir = scratch("lost-origin-copy");
    let (mut s, top, _first, second) = two_hinges(&dir);
    let arm = placements(&s, component(&s, "arm"), top)[0];
    run(&mut s, "component.create", json!({"name": "Block", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "On arm", "flip": true,
               "a": {"occurrence": arm, "path": [second, arm], "plane": "XY"},
               "b": {"occurrence": "Block", "plane": "XY"}}),
    );
    let at = s.doc.assembly.joints.iter().position(|j| j.name == "On arm").unwrap();
    // The arm is a plain box: it has no round face for this origin to find.
    s.doc_mut().assembly.joints[at].a.snap = serde_json::from_value(json!({"type": "circle_center", "pick": [15, 10, 9]})).unwrap();
    let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    let id = s.doc.assembly.joints[at].id;
    assert!(solved.errors.iter().any(|(j, _, why)| *j == id && why.contains("can't be found")), "{:?}", solved.errors);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #25326: Insert Design with `structure: true` keeps a mesh body on its own subcomponent with
/// its component-frame offset so every placement of that subcomponent shows its mesh at the right
/// position, and `update_links` / `link_mode` keep the mesh ownership in sync.
#[test]
fn insert_design_with_structure_keeps_mesh_bodies_on_their_subcomponents_and_placements() {
    fn cube_stl() -> String {
        let tris = [
            // z = 0, z = 10
            ([0, 0, 0], [10, 10, 0], [10, 0, 0]),
            ([0, 0, 0], [0, 10, 0], [10, 10, 0]),
            ([0, 0, 10], [10, 0, 10], [10, 10, 10]),
            ([0, 0, 10], [10, 10, 10], [0, 10, 10]),
            // y = 0, y = 10
            ([0, 0, 0], [10, 0, 0], [10, 0, 10]),
            ([0, 0, 0], [10, 0, 10], [0, 0, 10]),
            ([0, 10, 0], [10, 10, 10], [10, 10, 0]),
            ([0, 10, 0], [0, 10, 10], [10, 10, 10]),
            // x = 0, x = 10
            ([0, 0, 0], [0, 0, 10], [0, 10, 10]),
            ([0, 0, 0], [0, 10, 10], [0, 10, 0]),
            ([10, 0, 0], [10, 10, 10], [10, 0, 10]),
            ([10, 0, 0], [10, 10, 0], [10, 10, 10]),
        ];
        let mut s = String::from("solid cube\n");
        for (a, b, c) in tris {
            s.push_str(&format!(
                "facet normal 0 0 0\nouter loop\nvertex {} {} {}\nvertex {} {} {}\nvertex {} {} {}\nendloop\nendfacet\n",
                a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]
            ));
        }
        s.push_str("endsolid cube\n");
        s
    }

    let dir = scratch("mesh-structure");
    let stl = dir.join("cube.stl");
    let source_path = dir.join("meshpart.sc");
    std::fs::write(&stl, cube_stl()).unwrap();

    let mut src = Session::default();
    src.doc_mut().name = "meshpart".into();
    run(&mut src, "file.insert_mesh", json!({"path": stl}));
    let cube_occ = src.doc.occurrences.iter().find(|o| o.parent == 0).unwrap().id;
    run(&mut src, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, -20], "body_name": "Anchor"}));
    run(&mut src, "occurrence.copy", json!({"occurrence": cube_occ, "translate": [30, 0, 0]}));
    run(&mut src, "file.save_as", json!({"path": source_path}));

    let mut asm = Session::default();
    let inserted = run(&mut asm, "component.insert_design", json!({"path": source_path, "structure": true}));
    let top = inserted["component"].as_u64().unwrap();
    let cube_comp = component(&asm, "cube");

    let mesh_boxes = |s: &Session| -> Vec<[i64; 6]> {
        let world = s.world_state().unwrap();
        let mut boxes: Vec<[i64; 6]> = world
            .bodies
            .iter()
            .filter(|b| b.body.is_mesh())
            .map(|b| {
                let bb = b.mesh_bounds();
                [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(|v| v.round() as i64)
            })
            .collect();
        boxes.sort();
        boxes
    };

    // Exact #25326 expectation: 3 bodies total, both cube mesh placements at [0..10] and [30..40],
    // and the mesh body belongs to the `cube` subcomponent rather than `meshpart`'s root.
    assert_eq!(asm.world_state().unwrap().bodies.len(), 3);
    assert_eq!(mesh_boxes(&asm), vec![[0, 0, 0, 10, 10, 10], [30, 0, 0, 40, 10, 10]]);
    let state = asm.model.state();
    let base_mesh = state.bodies.iter().find(|b| b.body.is_mesh()).unwrap();
    assert_eq!(asm.doc.model_body_component(base_mesh), cube_comp, "mesh body sits on the cube subcomponent");
    let base_solid = state.bodies.iter().find(|b| !b.body.is_mesh()).unwrap();
    assert_eq!(asm.doc.model_body_component(base_solid), top, "Anchor stays on meshpart root");

    // Non-origin first placement + Update Links: moving cube:1 to [10,0,0] and cube:2 to [40,0,0]
    // updates the mesh body's component-frame offset and both placements cleanly.
    let mut src2 = Session::default();
    src2.doc_mut().name = "meshpart".into();
    run(&mut src2, "file.insert_mesh", json!({"path": stl}));
    let first_occ = src2.doc.occurrences.iter().find(|o| o.parent == 0).unwrap().id;
    run(&mut src2, "occurrence.ground", json!({"occurrence": first_occ, "grounded": false}));
    run(&mut src2, "occurrence.move", json!({"occurrence": first_occ, "translate": [10, 0, 0]}));
    run(&mut src2, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, -20], "body_name": "Anchor"}));
    run(&mut src2, "occurrence.copy", json!({"occurrence": first_occ, "translate": [30, 0, 0]}));
    run(&mut src2, "file.save_as", json!({"path": source_path}));

    run(&mut asm, "component.update_links", json!({}));
    assert_eq!(mesh_boxes(&asm), vec![[10, 0, 0, 20, 10, 10], [40, 0, 0, 50, 10, 10]]);

    // Toggling structure: false -> true keeps both placements and cleans up / restores ownership.
    run(&mut asm, "component.link_mode", json!({"component": top, "structure": false}));
    assert_eq!(asm.world_state().unwrap().bodies.len(), 3);
    assert_eq!(mesh_boxes(&asm), vec![[10, 0, 0, 20, 10, 10], [40, 0, 0, 50, 10, 10]]);
    assert!(asm.doc.body_components.is_empty() && asm.doc.body_offsets.is_empty());

    run(&mut asm, "component.link_mode", json!({"component": top, "structure": true}));
    assert_eq!(asm.world_state().unwrap().bodies.len(), 3);
    assert_eq!(mesh_boxes(&asm), vec![[10, 0, 0, 20, 10, 10], [40, 0, 0, 50, 10, 10]]);
    let cube_comp = component(&asm, "cube");
    let state = asm.model.state();
    let base_mesh = state.bodies.iter().find(|b| b.body.is_mesh()).unwrap();
    assert_eq!(asm.doc.model_body_component(base_mesh), cube_comp);

    let _ = std::fs::remove_dir_all(&dir);
}

/// A 40 x 30 x 10 plate, `Block`, in a component of its own, placed at `first` and, turned a quarter
/// turn about Z through its corner, at `second`.
fn save_plates(path: &Path, first: [i32; 3], second: Option<[i32; 3]>) {
    let mut source = Session::default();
    let plate = run(&mut source, "component.create", json!({"name": "Plate", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut source, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    if let Some(at) = second {
        let copy = run(&mut source, "occurrence.copy", json!({"component": "Plate", "translate": at}))["occurrence"].clone();
        run(&mut source, "occurrence.move", json!({"occurrence": copy, "axis": [0, 0, 1], "angle": "90 deg", "origin": at}));
    }
    run(&mut source, "occurrence.move", json!({"occurrence": plate, "translate": first}));
    run(&mut source, "file.save", json!({"path": path}));
}

/// A post 6 x 6 x 5 on `plane`, from a sketch with a corner at `from`.
fn post(s: &mut Session, name: &str, plane: Value, from: [i32; 2]) {
    let sketch = format!("{name} sketch");
    run(s, "sketch.create", json!({"name": sketch, "plane": plane}));
    run(s, "sketch.rectangle.two_point", json!({"p0": from, "p1": [from[0] + 6, from[1] + 6]}));
    run(s, "sketch.finish", json!({}));
    let profile = json!([{"point": [from[0] + 3, from[1] + 3]}]);
    run(s, "solid.extrude", json!({"sketch": sketch, "profiles": profile, "distance": 5, "operation": "new", "body_name": name, "name": name}));
}

fn failures(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| Some(format!("{}: {}", r.name, r.error.as_ref()?))).collect()
}

/// #45570: a link that starts or stops keeping its design's components keeps what this design has on
/// its bodies' faces. The unit places a plate twice, its top 60 mm up and the second one turned, and
/// stands here twice, at X 100 and, turned as well, at Y 200. With its components kept both plates are
/// one body in a component of its own; in one component they are two bodies. Each post is on another
/// placement, or in another component.
#[test]
fn sketches_stay_on_their_faces_when_a_link_starts_or_stops_keeping_components() {
    for keeps in [false, true] {
        let dir = scratch(&format!("on-faces-{keeps}"));
        let unit = dir.join("unit.sc");
        save_plates(&unit, [0, 0, 50], Some([100, 0, 50]));

        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Cover"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let first = run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": keeps}));
        let turned = json!({"path": unit, "reuse": true, "translate": [0, 200, 0], "axis": [0, 0, 1], "angle": "90 deg"});
        run(&mut s, "component.insert_design", turned);
        post(&mut s, "First", json!({"face": [120, 15, 60]}), [117, 12]);
        post(&mut s, "Second plate", json!({"face": [180, 15, 60]}), [177, 12]);
        post(&mut s, "Second unit", json!({"face": [-15, 220, 60]}), [-18, 217]);
        run(&mut s, "construct.plane.offset", json!({"base": {"face": [105, 25, 60]}, "offset": 8, "name": "Above"}));
        // A plane on a face has its origin in the face's middle, at (120, 15).
        post(&mut s, "On the plane", json!("Above"), [-18, -13]);
        run(&mut s, "solid.mirror", json!({"bodies": ["First"], "plane": {"face": [105, 25, 60]}, "name": "Under"}));
        run(&mut s, "component.activate", json!({"component": "Cover"}));
        post(&mut s, "Cover's", json!({"face": [175, 35, 60]}), [187, 30]);
        run(&mut s, "component.activate", json!({"component": first["component"]}));
        post(&mut s, "The unit's", json!({"face": [105, 25, 60]}), [12, 22]);
        run(&mut s, "component.activate", json!({"component": 0}));

        // The first unit stands `up` mm higher than it was inserted.
        let shown = |up: i64| {
            mm(&[
                [100, 0, 50 + up, 140, 30, 60 + up],
                [170, 0, 50 + up, 200, 40, 60 + up],
                [-30, 200, 50, 0, 240, 60],
                [-40, 270, 50, 0, 300, 60],
                [117, 12, 60 + up, 123, 18, 65 + up],
                [177, 12, 60 + up, 183, 18, 65 + up],
                [-18, 217, 60, -12, 223, 65],
                [102, 2, 68 + up, 108, 8, 73 + up],
                [117, 12, 55 + up, 123, 18, 60 + up],
                // The Cover is a part of its own: its post keeps where the second plate was from it.
                [187, 30, 60, 193, 36, 65],
                [112, 22, 60 + up, 118, 28, 65 + up],
                [-28, 212, 60, -22, 218, 65],
            ])
        };
        assert_eq!((failures(&s), boxes(&s)), (vec![], shown(0)), "kept {keeps}, as made");

        let top = first["component"].as_u64().unwrap();
        let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": !keeps}));
        assert_eq!(s.doc.links[&top].tree.is_some(), !keeps);
        assert_eq!((failures(&s), &switched["warnings"]), (vec![], &json!([])), "kept {keeps}, then {}", !keeps);
        assert_eq!(boxes(&s), shown(0), "kept {keeps}, then {}", !keeps);

        // They are still on those faces, not only where those were.
        run(&mut s, "occurrence.move", json!({"occurrence": first["occurrence"], "translate": [0, 0, 30]}));
        assert_eq!((failures(&s), boxes(&s)), (vec![], shown(30)), "kept {keeps}, the first unit moved");
        let back = run(&mut s, "component.link_mode", json!({"component": top, "structure": keeps}));
        assert_eq!((failures(&s), &back["warnings"]), (vec![], &json!([])), "kept {keeps}, and back");
        assert_eq!(boxes(&s), shown(30), "kept {keeps}, and back");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// So does a sketch on a face this design made on such a body: the floor of a pocket 4 mm deep, cut
/// from a sketch that is on the plate itself.
#[test]
fn a_sketch_in_a_pocket_cut_here_stays_when_a_link_starts_or_stops_keeping_components() {
    for keeps in [false, true] {
        let dir = scratch(&format!("on-pocket-{keeps}"));
        let unit = dir.join("unit.sc");
        save_plates(&unit, [0, 0, 50], None);
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": keeps}))["component"].clone();
        run(&mut s, "sketch.create", json!({"name": "Opening", "plane": {"face": [20, 15, 60]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        let pocket = json!({"sketch": "Opening", "profiles": [{"point": [10, 10]}], "distance": 4, "direction": "negative", "operation": "cut", "targets": ["Block"], "name": "Pocket"});
        run(&mut s, "solid.extrude", pocket);
        post(&mut s, "Peg", json!({"face": [10, 10, 56]}), [7, 7]);
        let shown = mm(&[[0, 0, 50, 40, 30, 60], [7, 7, 56, 13, 13, 61]]);
        assert_eq!((failures(&s), boxes(&s)), (vec![], shown.clone()), "kept {keeps}, as made");
        for structure in [!keeps, keeps] {
            let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
            assert_eq!((failures(&s), &switched["warnings"]), (vec![], &json!([])), "kept {keeps}, now {structure}");
            assert_eq!(boxes(&s), shown, "kept {keeps}, now {structure}");
            // The plate less the pocket, and the peg.
            assert!((volume(&mut s) - (12000.0 - 400.0 + 180.0)).abs() < 1e-6, "kept {keeps}, now {structure}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The curves of sketch `Edge`: their link and their ends.
fn projected(s: &mut Session) -> Vec<Value> {
    let shown = run(s, "sketch.inspect", json!({"sketch": "Edge"}));
    shown["curves"].as_array().unwrap().iter().map(|c| json!([c["link"], c["start_at"], c["end_at"]])).collect()
}

/// What such a sketch projects by hand from the second plate is read from that plate too, not from
/// the first one: the long side that runs along Y from (100, 0). Also once the link is switched back.
#[test]
fn an_edge_projected_from_a_later_placement_stays_with_its_sketch_when_a_link_starts_to_keep_components() {
    let dir = scratch("on-faces-edge");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": false}))["component"].clone();
    run(&mut s, "sketch.create", json!({"name": "Edge", "plane": {"face": [80, 15, 10]}, "project_edges": false}));
    let link = run(&mut s, "sketch.project", json!({"refs": [{"edge": [100, 20, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = projected(&mut s);
    assert_eq!(before.len(), 1, "{link}");
    let ends = before[0].to_string();
    assert!(ends.contains("[100.0,0.0]") && ends.contains("[100.0,40.0]"), "{ends}");
    for structure in [true, false, true] {
        let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
        assert_eq!((failures(&s), &switched["warnings"]), (vec![], &json!([])), "kept {structure}");
        assert_eq!(s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>(), Vec::<String>::new(), "kept {structure}");
        assert_eq!(projected(&mut s), before, "kept {structure}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// So does a 3D point the sketch holds to a face of that plate: the constraint finds the face.
#[test]
fn a_3d_point_held_to_a_later_placement_stays_held_when_a_link_starts_or_stops_keeping_components() {
    for keeps in [false, true] {
        let dir = scratch(&format!("on-faces-point-{keeps}"));
        let unit = dir.join("unit.sc");
        save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": keeps}))["component"].clone();
        run(&mut s, "sketch.create", json!({"name": "Held", "plane": {"face": [80, 15, 10]}, "project_edges": false}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let point = run(&mut s, "sketch.point3d", json!({"point": [5, 5, 20]}))["point"].clone();
        let named = if keeps { "Block (Unit:1/Plate:2)" } else { "Block (Plate:2)" };
        run(&mut s, "sketch.constraint.on_plane", json!({"point": point, "plane": {"face": [80, 15, 10], "body": named}}));
        run(&mut s, "sketch.finish", json!({}));
        for structure in [!keeps, keeps] {
            run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
            let said: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect();
            assert_eq!(said, Vec::<String>::new(), "kept {keeps}, now {structure}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A sketch on one plate that projects an edge of the other one keeps reading that one: never the plate
/// it is on instead, though both are one body once the components are kept. So does one that projects
/// from another part of the unit.
#[test]
fn a_sketch_on_one_placement_keeps_reading_another_when_a_link_starts_or_stops_keeping_components() {
    let dir = scratch("on-faces-other");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    let parts = dir.join("parts.sc");
    let mut source = Session::default();
    for (name, corner, size) in [("Plate", [0, 0, 0], [40, 30, 10]), ("Rail", [0, 50, 0], [40, 5, 20])] {
        run(&mut source, "component.create", json!({"name": name, "grounded": false}));
        run(&mut source, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name}));
        run(&mut source, "component.activate", json!({"component": 0}));
    }
    run(&mut source, "file.save", json!({"path": parts}));
    // On the first plate from the second, on the second from the first, and on the plate from the rail.
    let cases = [(&unit, [20, 15, 10], [100, 20, 10]), (&unit, [80, 15, 10], [20, 0, 10]), (&parts, [20, 15, 10], [20, 50, 20])];
    for (path, on, edge) in cases {
        for keeps in [false, true] {
            // With the components kept, a sketch on the second plate finds no edge of the first by a point.
            if keeps && on[0] == 80 {
                continue;
            }
            let mut s = Session::default();
            let top = run(&mut s, "component.insert_design", json!({"path": path, "structure": keeps}))["component"].clone();
            run(&mut s, "sketch.create", json!({"name": "Edge", "plane": {"face": on}, "project_edges": false}));
            run(&mut s, "sketch.project", json!({"refs": [{"edge": edge}]}));
            run(&mut s, "sketch.finish", json!({}));
            let before = projected(&mut s);
            assert_eq!(before.len(), 1);
            for structure in [!keeps, keeps, !keeps] {
                let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
                assert_eq!((said(&s), &switched["warnings"]), (vec![], &json!([])), "on {on:?}, kept {keeps}, now {structure}");
                assert_eq!(projected(&mut s), before, "on {on:?}, kept {keeps}, now {structure}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 3D constraint holds to a face by its body's name alone, which means the plate the sketch is on once
/// both are one body. Held to the other plate, the sketch fails, the switch names it, and it is right
/// again once the link is switched back.
#[test]
fn a_sketch_held_to_another_placement_fails_rather_than_read_its_own_when_a_link_starts_to_keep_components() {
    let dir = scratch("on-faces-held");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": false}))["component"].clone();
    run(&mut s, "sketch.create", json!({"name": "Held", "plane": {"face": [80, 15, 10]}, "project_edges": false}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let point = run(&mut s, "sketch.point3d", json!({"point": [5, 5, 20]}))["point"].clone();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": point, "plane": {"face": [20, 15, 10], "body": "Block"}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(said(&s), Vec::<String>::new());
    let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": true}));
    let warnings = switched["warnings"].to_string();
    assert!(warnings.contains("feature Held now fails"), "{warnings}");
    let back = run(&mut s, "component.link_mode", json!({"component": top, "structure": false}));
    assert_eq!((said(&s), &back["warnings"]), (vec![], &json!([])));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The errors and the warnings of the features.
fn said(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect()
}

/// #45635: a sketch on the design's own plane that projects the outline of a part's second placement
/// keeps it, and the foot made from it stays under that plate, whichever form the link had. It follows
/// the unit it was read from, and no other.
#[test]
fn what_is_projected_from_a_later_placement_stays_there_when_a_link_starts_or_stops_keeping_components() {
    let dir = scratch("projected-copy");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    // The second plate of the only unit, the first and the second plate of the second of two.
    let one = ([[70, 20, 10], [100, 20, 10], [85, 0, 10], [85, 40, 10]], [85, 20], [70, 0, -5, 100, 40, 0]);
    let first = ([[-30, 220, 10], [0, 220, 10], [-15, 200, 10], [-15, 240, 10]], [-15, 220], [-30, 200, -5, 0, 240, 0]);
    let second = ([[-40, 285, 10], [0, 285, 10], [-20, 270, 10], [-20, 300, 10]], [-20, 285], [-40, 270, -5, 0, 300, 0]);
    for (units, (edges, inside, foot)) in [(1, one), (2, one), (2, first), (2, second)] {
        for keeps in [false, true] {
            let case = format!("{units} units, {foot:?}, kept {keeps}");
            let mut s = Session::default();
            let inserted = run(&mut s, "component.insert_design", json!({"path": unit, "structure": keeps}));
            let (top, mut moved) = (inserted["component"].clone(), inserted["occurrence"].clone());
            let mut shown = vec![[0, 0, 0, 40, 30, 10], [70, 0, 0, 100, 40, 10], foot];
            if units == 2 {
                let turned = json!({"path": unit, "reuse": true, "translate": [0, 200, 0], "axis": [0, 0, 1], "angle": "90 deg"});
                let again = run(&mut s, "component.insert_design", turned)["occurrence"].clone();
                shown.extend([[-30, 200, 0, 0, 240, 10], [-40, 270, 0, 0, 300, 10]]);
                if foot != one.2 {
                    moved = again;
                }
            }
            run(&mut s, "sketch.create", json!({"name": "Outline", "plane": "XY"}));
            run(&mut s, "sketch.project", json!({"refs": edges.map(|edge| json!({"edge": edge}))}));
            run(&mut s, "sketch.finish", json!({}));
            let extrude = json!({"sketch": "Outline", "profiles": [{"point": inside}], "distance": 5, "direction": "negative", "operation": "new", "body_name": "Foot"});
            run(&mut s, "solid.extrude", extrude);
            assert_eq!((said(&s), boxes(&s)), (vec![], mm(&shown)), "{case}, as made");
            for structure in [!keeps, keeps, !keeps] {
                let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
                assert_eq!((said(&s), &switched["warnings"]), (vec![], &json!([])), "{case}, now {structure}");
                assert_eq!(boxes(&s), mm(&shown), "{case}, now {structure}");
            }
            // Still read from there, not only left where it was.
            run(&mut s, "occurrence.ground", json!({"occurrence": moved, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": moved, "translate": [7, 0, 0]}));
            let mine = |b: &[i64; 6]| (b[1] >= 200) == (foot[1] >= 200);
            let shown: Vec<[i64; 6]> = shown.iter().map(|b| if mine(b) { [b[0] + 7, b[1], b[2], b[3] + 7, b[4], b[5]] } else { *b }).collect();
            assert_eq!((said(&s), boxes(&s)), (vec![], mm(&shown)), "{case}, its unit moved");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// So does a Combine whose tool is the second placement, which it names as the world does. (With a
/// placement as its tool it says that it can't tell where its faces came from, switched or made so.)
#[test]
fn a_combine_keeps_a_later_placement_as_its_tool_when_a_link_starts_or_stops_keeping_components() {
    for keeps in [false, true] {
        let dir = scratch(&format!("combine-copy-{keeps}"));
        let unit = dir.join("unit.sc");
        save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": keeps}))["component"].clone();
        // 10 mm of it in the second plate's end, over the plate's whole height.
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [90, 5, 0], "body_name": "Host"}));
        let tool = if keeps { "Block (Unit:1/Plate:2)" } else { "Block (Plate:2)" };
        run(&mut s, "solid.combine", json!({"target": "Host", "tools": [tool], "operation": "cut", "keep_tools": true}));
        let shown = mm(&[[0, 0, 0, 40, 30, 10], [70, 0, 0, 100, 40, 10], [100, 5, 0, 110, 15, 10]]);
        assert_eq!((failures(&s), boxes(&s)), (vec![], shown.clone()), "kept {keeps}, as made");
        for structure in [!keeps, keeps] {
            run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
            assert_eq!((failures(&s), boxes(&s)), (vec![], shown.clone()), "kept {keeps}, now {structure}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Copies of a part in the very same place are told apart too: what names one of them names that one
/// after the switch, and still does once it is switched back.
#[test]
fn a_switch_tells_apart_the_placements_of_a_part_that_are_in_one_place() {
    let dir = scratch("copies-in-one-place");
    let unit = dir.join("unit.sc");
    let mut source = Session::default();
    run(&mut source, "component.create", json!({"name": "Plate", "grounded": false}));
    run(&mut source, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    for _ in 0..2 {
        run(&mut source, "occurrence.copy", json!({"component": "Plate"}));
    }
    run(&mut source, "file.save", json!({"path": unit}));
    for copy in ["Plate:2", "Plate:3"] {
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": false}))["component"].clone();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [30, 5, 0], "body_name": "Host"}));
        let name = format!("Block ({copy})");
        run(&mut s, "solid.combine", json!({"target": "Host", "tools": [name], "operation": "cut", "keep_tools": true, "name": "Notch"}));
        for (structure, named) in [(true, format!("Block (Unit:1/{copy})")), (false, name.clone())] {
            run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
            assert_eq!(failures(&s), Vec::<String>::new(), "{copy}, now {structure}");
            let notch = s.doc.features.iter().find(|f| f.name == "Notch").unwrap();
            let solidcraft_doc::FeatureKind::Combine { tools, .. } = &notch.kind else { panic!("{copy}: a Combine") };
            assert_eq!(tools.iter().map(|tool| tool.0.as_str()).collect::<Vec<_>>(), [named.as_str()], "{copy}, now {structure}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Combine that uses its tool up can't use up one placement of a part: it keeps it, as it does when it
/// is made on one, and the switch says so. The tool is a round pin here, which has closed edges only.
#[test]
fn a_switch_says_when_a_combine_no_longer_uses_its_tool_up() {
    let dir = scratch("combine-used-copy");
    let unit = dir.join("unit.sc");
    let mut source = Session::default();
    run(&mut source, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut source, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Pin"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "occurrence.copy", json!({"component": "Pin", "translate": [60, 0, 0]}));
    run(&mut source, "file.save", json!({"path": unit}));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": false}))["component"].clone();
    // Half of the second pin is in it.
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [60, -10, 0], "body_name": "Host"}));
    run(&mut s, "solid.combine", json!({"target": "Host", "tools": ["Pin (Pin:2)"], "operation": "cut", "name": "Notch"}));
    let pin = std::f64::consts::PI * 250.0;
    let notched = 4000.0 - pin / 2.0;
    assert_eq!(said(&s), Vec::<String>::new());
    assert!((volume(&mut s) - (notched + pin)).abs() < 1e-3, "{}", volume(&mut s));
    let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": true}));
    assert_eq!(failures(&s), Vec::<String>::new());
    let warnings = switched["warnings"].to_string();
    assert!(warnings.contains("Unit: feature Notch now warns: `Pin (Unit:1/Pin:2)` is kept"), "{warnings}");
    assert!((volume(&mut s) - (notched + 2.0 * pin)).abs() < 1e-3, "{}", volume(&mut s));
    run(&mut s, "component.link_mode", json!({"component": top, "structure": false}));
    assert_eq!(said(&s), Vec::<String>::new());
    assert!((volume(&mut s) - (notched + pin)).abs() < 1e-3, "{}", volume(&mut s));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sketch made inside the second of two units reads that unit's plates, never the first one's: on one
/// plate it projects an edge of the other, and the line stays where it is in the sketch. So does a 3D
/// point held to the second plate by a sketch on the design's own plane.
#[test]
fn a_sketch_inside_a_later_unit_keeps_reading_that_unit_when_a_link_starts_or_stops_keeping_components() {
    let dir = scratch("inside-later-unit");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    // On its first plate from its second, and the other way round; the second unit stands at Y 200.
    for (on, edge) in [([20, 215, 10], [100, 220, 10]), ([80, 215, 10], [20, 200, 10])] {
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": false}))["component"].clone();
        let second = run(&mut s, "component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 200, 0]}))["occurrence"].clone();
        run(&mut s, "component.activate", json!({"component": top, "occurrence": second}));
        run(&mut s, "sketch.create", json!({"name": "Edge", "plane": {"face": on}, "project_edges": false}));
        run(&mut s, "sketch.project", json!({"refs": [{"edge": edge}]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let before = projected(&mut s);
        assert_eq!((said(&s), before.len()), (vec![], 1), "on {on:?}, as made");
        for structure in [true, false, true] {
            let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
            assert_eq!((said(&s), &switched["warnings"]), (vec![], &json!([])), "on {on:?}, now {structure}");
            assert_eq!(projected(&mut s), before, "on {on:?}, now {structure}");
        }
    }

    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": false}))["component"].clone();
    run(&mut s, "sketch.create", json!({"name": "Held", "plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let point = run(&mut s, "sketch.point3d", json!({"point": [85, 20, 20]}))["point"].clone();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": point, "plane": {"face": [80, 15, 10], "body": "Block (Plate:2)"}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(said(&s), Vec::<String>::new());
    for structure in [true, false] {
        let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": structure}));
        assert_eq!((said(&s), &switched["warnings"]), (vec![], &json!([])), "held, now {structure}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where the design has moved the plate since, what was projected from it can't be told apart from the
/// other one: the switch says so.
#[test]
fn a_switch_names_the_sketch_that_reads_a_plate_which_is_not_where_it_was() {
    let dir = scratch("projected-gone");
    let unit = dir.join("unit.sc");
    save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": false}))["component"].clone();
    run(&mut s, "sketch.create", json!({"name": "Edge", "plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [100, 20, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    save_plates(&unit, [0, 0, 0], Some([150, 0, 0]));
    let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": true}));
    let warnings = switched["warnings"].to_string();
    assert!(warnings.contains("Unit: Edge reads `Block (Plate:2)`"), "{warnings}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where the design has changed since: a sketch on a plate it no longer has fails and the switch says
/// so, whichever form the link had, and never goes to the plate that is left; one on the only plate
/// there is follows it, as on Update Links.
#[test]
fn a_switch_names_the_sketch_whose_plate_the_design_no_longer_has() {
    for keeps in [false, true] {
        let dir = scratch(&format!("on-gone-face-{keeps}"));
        let unit = dir.join("unit.sc");
        save_plates(&unit, [0, 0, 0], Some([100, 0, 0]));
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": keeps}))["component"].clone();
        post(&mut s, "Goes", json!({"face": [20, 15, 10]}), [17, 12]);
        // The plate that is left stands where neither was.
        save_plates(&unit, [200, 0, 0], None);
        let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": !keeps}));
        let warnings = switched["warnings"].to_string();
        assert!(warnings.contains("feature Goes sketch now fails"), "kept {keeps}: {warnings}");
        assert_eq!(boxes(&s), mm(&[[200, 0, 0, 240, 30, 10]]), "kept {keeps}");

        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": keeps}))["component"].clone();
        post(&mut s, "Follows", json!({"face": [220, 15, 10]}), [217, 12]);
        save_plates(&unit, [200, 0, 20], None);
        let switched = run(&mut s, "component.link_mode", json!({"component": top, "structure": !keeps}));
        assert_eq!((failures(&s), &switched["warnings"]), (vec![], &json!([])), "kept {keeps}");
        assert_eq!(boxes(&s), mm(&[[200, 0, 20, 240, 30, 30], [217, 12, 30, 223, 18, 35]]), "kept {keeps}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn insert_design_carries_body_groups_through_save_collisions_updates_and_structure() {
    let dir = scratch("body-groups");
    let house_path = dir.join("house.sc");
    let asm_path = dir.join("assembly.sc");

    // 1. Exact #26207 scenario plus nested subgroup, group name containing '/', and an ungrouped body.
    let mut house = Session::default();
    house.doc_mut().name = "house".into();
    run(&mut house, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Wall"}));
    run(&mut house, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [20, 0, 5], "operation": "new", "body_name": "Floor"}));
    run(&mut house, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [40, 0, 5], "operation": "new", "body_name": "Rafter"}));
    run(&mut house, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [60, 0, 5], "operation": "new", "body_name": "Trim"}));
    run(&mut house, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [80, 0, 5], "operation": "new", "body_name": "Yard"}));
    let structure_id =
        run(&mut house, "browser.group", json!({"folder": "bodies", "name": "Structure", "items": ["Wall", "Floor"]}))["group"].as_u64().unwrap();
    run(&mut house, "browser.group", json!({"folder": "bodies", "name": "Roof", "parent": structure_id, "items": ["Rafter"]}));
    run(&mut house, "browser.group", json!({"folder": "bodies", "name": "Walls/Trim", "items": ["Trim"]}));
    run(&mut house, "file.save_as", json!({"path": house_path}));

    let mut asm = Session::default();
    let inserted = run(&mut asm, "component.insert_design", json!({"path": house_path}));
    let comp = inserted["component"].as_u64().unwrap();

    fn groups_of(s: &Session, c: u64) -> Vec<&solidcraft_doc::BrowserGroup> {
        s.doc.browser_groups.iter().filter(|g| g.component == c && g.folder == "bodies").collect()
    }
    let groups = groups_of(&asm, comp);
    assert_eq!(groups.len(), 3, "{groups:?}");
    let structure = groups.iter().find(|g| g.name == "Structure").expect("Structure group");
    let roof = groups.iter().find(|g| g.name == "Roof").expect("Roof subgroup");
    let slash_group = groups.iter().find(|g| g.name == "Walls/Trim").expect("group name with / preserved literally");
    assert_eq!(structure.parent, None);
    assert_eq!(roof.parent, Some(structure.id));
    assert_eq!(slash_group.parent, None);
    let structure_items: Vec<&str> = structure.item_keys().collect();
    assert_eq!(structure_items, vec!["Wall", "Floor"]);
    assert_eq!(roof.item_keys().collect::<Vec<_>>(), vec!["Rafter"]);
    assert_eq!(slash_group.item_keys().collect::<Vec<_>>(), vec!["Trim"]);
    assert!(asm.doc.group_of_item(comp, "bodies", "Yard").is_none(), "ungrouped body stays loose");

    // Save and reload the assembly: groups persist verbatim.
    run(&mut asm, "file.save_as", json!({"path": asm_path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": asm_path}));
    let reloaded = groups_of(&reopened, comp);
    assert_eq!(reloaded.len(), 3, "{reloaded:?}");
    assert_eq!(reloaded.iter().find(|g| g.name == "Structure").unwrap().item_keys().collect::<Vec<_>>(), vec!["Wall", "Floor"]);

    // 2. Unchanged Update Links is a no-op (no duplicate groups or items).
    let before_groups = asm.doc.browser_groups.clone();
    let unchanged = run(&mut asm, "component.update_links", json!({}));
    assert!(unchanged["updated"].as_array().unwrap().is_empty(), "unchanged link should not report updated: {unchanged}");
    assert_eq!(asm.doc.browser_groups, before_groups);

    // 3. Removing a body from an inherited group in the assembly persists across save/reopen and
    //    Update Links, while adding a new grouped body, grouping a previously loose source body
    //    (Yard), and deleting an old one in house.sc updates the group.
    run(&mut asm, "browser.move", json!({"component": comp, "folder": "bodies", "items": ["Wall"], "group": null}));
    assert!(asm.doc.group_of_item(comp, "bodies", "Wall").is_none(), "Wall was ungrouped locally");
    let unchanged_after_ungroup = run(&mut asm, "component.update_links", json!({}));
    assert!(
        unchanged_after_ungroup["updated"].as_array().unwrap().is_empty(),
        "local ungroup should not be overwritten by unchanged Update Links: {unchanged_after_ungroup}"
    );
    assert!(asm.doc.group_of_item(comp, "bodies", "Wall").is_none(), "Wall stays ungrouped after Update Links");

    // Reopen after local ungrouping so the persisted `group_path` baseline is exercised too.
    run(&mut asm, "file.save_as", json!({"path": asm_path}));
    let mut asm = Session::default();
    run(&mut asm, "doc.open", json!({"path": asm_path}));

    run(&mut house, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [100, 0, 5], "operation": "new", "body_name": "Chimney"}));
    run(&mut house, "browser.move", json!({"folder": "bodies", "items": ["Chimney", "Yard"], "group": structure_id}));
    run(&mut house, "selection.delete", json!({"items": [{"type": "body", "name": "Floor"}]}));
    run(&mut house, "file.save_as", json!({"path": house_path}));

    let updated = run(&mut asm, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().unwrap().len(), 1, "{updated}");
    let structure = groups_of(&asm, comp).into_iter().find(|g| g.name == "Structure").unwrap();
    let mut structure_names: Vec<&str> = structure.item_keys().collect();
    structure_names.sort_unstable();
    assert_eq!(structure_names, vec!["Chimney", "Yard"], "both newly added Chimney and newly grouped Yard join Structure");
    assert!(asm.doc.group_of_item(comp, "bodies", "Wall").is_none(), "Wall stays ungrouped when Yard and Chimney join Structure");

    // 4. Body-name collision in the host assembly puts the disambiguated body name into Structure.
    let mut collided = Session::default();
    run(&mut collided, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [-30, 0, 5], "operation": "new", "body_name": "Wall"}));
    let comp2 = run(&mut collided, "component.insert_design", json!({"path": house_path}))["component"].as_u64().unwrap();
    let structure2 = groups_of(&collided, comp2).into_iter().find(|g| g.name == "Structure").unwrap();
    let names2: Vec<&str> = structure2.item_keys().collect();
    assert_eq!(names2.len(), 3, "{names2:?}");
    assert!(names2.iter().any(|n| *n != "Wall" && n.starts_with("Wall")), "disambiguated Wall name in group: {names2:?}");
    assert!(names2.contains(&"Yard"));
    assert!(names2.contains(&"Chimney"));
    let st2 = collided.model.state();
    for item in &names2 {
        assert!(st2.body(item).is_some(), "group item {item} must match a live body in the assembly");
    }

    // 5. Subcomponent structure (`structure: true`) places each body's group on its own subcomponent.
    let sub_path = dir.join("subhouse.sc");
    let mut sub_src = Session::default();
    sub_src.doc_mut().name = "subhouse".into();
    run(&mut sub_src, "component.create", json!({"name": "Wing"}));
    let wing = component(&sub_src, "Wing");
    run(&mut sub_src, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Beam"}));
    run(&mut sub_src, "browser.group", json!({"component": wing, "folder": "bodies", "name": "Framing", "items": ["Beam"]}));
    run(&mut sub_src, "file.save_as", json!({"path": sub_path}));

    let mut sub_asm = Session::default();
    let top = run(&mut sub_asm, "component.insert_design", json!({"path": sub_path, "structure": true}))["component"].as_u64().unwrap();
    let wing_in_asm = component(&sub_asm, "Wing");
    assert!(groups_of(&sub_asm, top).is_empty(), "root component should not own subcomponent's group");
    let wing_groups = groups_of(&sub_asm, wing_in_asm);
    assert_eq!(wing_groups.len(), 1, "{wing_groups:?}");
    assert_eq!(wing_groups[0].name, "Framing");
    assert_eq!(wing_groups[0].item_keys().collect::<Vec<_>>(), vec!["Beam"]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// #43918: with `structure`, the folders the linked design keeps placements in come at every
/// level, and Update Links applies what the design has changed while what was changed here stays.
#[test]
fn a_linked_assembly_keeps_its_component_folders() {
    let dir = scratch("component-folders");
    let (wing_path, child_path, asm_path) = (dir.join("wing.sc"), dir.join("child.sc"), dir.join("asm.sc"));
    fn part(s: &mut Session, name: &str, x: f64) -> String {
        run(
            s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "center": [x, 0, 5], "operation": "new_component", "component_name": name}),
        );
        placement(s, name)
    }
    fn placement(s: &Session, name: &str) -> String {
        let c = component(s, name);
        s.doc.occurrences.iter().find(|o| o.component == c).unwrap().id.to_string()
    }
    fn group(s: &mut Session, component: u64, name: &str, parent: Option<u64>, items: &[&String]) -> u64 {
        let p = json!({"component": component, "folder": "components", "name": name, "parent": parent, "items": items});
        run(s, "browser.group", p)["group"].as_u64().unwrap()
    }
    /// Each folder of `c`: its name, the name of the folder that holds it, and what it lists.
    fn folders(s: &Session, c: u64) -> Vec<(String, String, Vec<String>)> {
        let name_of = |id| s.doc.browser_group(id).map(|g| g.name.clone()).unwrap_or_default();
        let mut out: Vec<_> = s
            .doc
            .browser_groups
            .iter()
            .filter(|g| g.component == c && g.folder == "components")
            .map(|g| {
                let items = g.item_keys().map(|key| s.doc.occurrences.iter().find(|o| o.id.to_string() == key).unwrap().name.clone()).collect();
                (g.name.clone(), g.parent.map(name_of).unwrap_or_default(), items)
            })
            .collect();
        out.sort();
        out
    }
    let folder = |name: &str, parent: &str, items: &[&str]| (name.to_string(), parent.to_string(), items.iter().map(|i| i.to_string()).collect());

    let mut wing = Session::default();
    wing.doc_mut().name = "wing".into();
    let (c, d) = (part(&mut wing, "C", 40.0), part(&mut wing, "D", 60.0));
    group(&mut wing, 0, "Inner", None, &[&c, &d]);
    run(&mut wing, "file.save_as", json!({"path": wing_path}));

    let mut child = Session::default();
    child.doc_mut().name = "child".into();
    run(&mut child, "component.insert_design", json!({"path": wing_path, "name": "Wing", "structure": true}));
    let (a, b, e) = (part(&mut child, "A", 0.0), part(&mut child, "B", 20.0), part(&mut child, "E", 80.0));
    let pair = group(&mut child, 0, "Pair", None, &[&b, &a]);
    let deep = group(&mut child, 0, "Deep", Some(pair), &[&e]);
    part(&mut child, "H", 120.0);
    run(&mut child, "file.save_as", json!({"path": child_path}));

    let mut asm = Session::default();
    let top = run(&mut asm, "component.insert_design", json!({"path": child_path, "structure": true}))["component"].as_u64().unwrap();
    let wing_here = component(&asm, "Wing");
    assert_eq!(folders(&asm, top), [folder("Deep", "Pair", &["E:1"]), folder("Pair", "", &["B:1", "A:1"])]);
    assert_eq!(folders(&asm, wing_here), [folder("Inner", "", &["C:1", "D:1"])]);

    // Nothing changed in the source: nothing changes here.
    let groups = asm.doc.browser_groups.clone();
    let unchanged = run(&mut asm, "component.update_links", json!({}));
    assert!(unchanged["updated"].as_array().unwrap().is_empty(), "{unchanged}");
    assert_eq!(asm.doc.browser_groups, groups);

    // What is changed here stays through an update that brings the source's changes.
    let here_b = placement(&asm, "B");
    run(&mut asm, "browser.move", json!({"component": top, "folder": "components", "items": [here_b], "group": null}));
    let deep_here = asm.doc.browser_groups.iter().find(|g| g.name == "Deep").unwrap().id.number().unwrap();
    let here_h = placement(&asm, "H");
    run(&mut asm, "browser.move", json!({"component": top, "folder": "components", "items": [here_h], "group": deep_here}));
    run(&mut asm, "file.save_as", json!({"path": asm_path}));
    let mut asm = Session::default();
    run(&mut asm, "doc.open", json!({"path": asm_path}));

    let f = part(&mut child, "F", 100.0);
    run(&mut child, "browser.rename_group", json!({"group": pair, "name": "Couple"}));
    run(&mut child, "browser.ungroup", json!({"group": deep}));
    run(&mut child, "browser.move", json!({"folder": "components", "items": [f], "group": pair}));
    group(&mut child, 0, "Late", None, &[]);
    run(&mut child, "file.save_as", json!({"path": child_path}));
    run(&mut asm, "component.update_links", json!({}));
    // H, put into Deep here, moves up a level with the folder the source dissolved.
    assert_eq!(folders(&asm, top), [folder("Couple", "", &["A:1", "E:1", "F:1", "H:1"]), folder("Late", "", &[])]);
    assert_eq!(folders(&asm, wing_here), [folder("Inner", "", &["C:1", "D:1"])]);

    // A folder dissolved here stays dissolved while the source keeps it.
    let inner = asm.doc.browser_groups.iter().find(|g| g.name == "Inner").unwrap().id.number().unwrap();
    run(&mut asm, "browser.ungroup", json!({"group": inner}));
    run(&mut child, "browser.rename_group", json!({"group": pair, "name": "Pair"}));
    run(&mut child, "file.save_as", json!({"path": child_path}));
    run(&mut asm, "component.update_links", json!({}));
    assert_eq!(folders(&asm, wing_here), []);

    // A link made before folders were carried has no record: the next update makes them from
    // the unchanged source, and takes a folder of the same name made here by hand.
    let mut older = Session::default();
    let top = run(&mut older, "component.insert_design", json!({"path": child_path, "structure": true}))["component"].as_u64().unwrap();
    older.doc_mut().browser_groups.clear();
    older.doc_mut().links.get_mut(&top).unwrap().tree.as_mut().unwrap().folders = None;
    let here_a = placement(&older, "A");
    let by_hand = group(&mut older, top, "Pair", None, &[&here_a]);
    run(&mut older, "component.update_links", json!({}));
    assert_eq!(folders(&older, top), [folder("Late", "", &[]), folder("Pair", "", &["A:1", "E:1", "B:1", "F:1"])]);
    assert!(older.doc.browser_group(solidcraft_doc::ids::ObjectId::numbered(by_hand)).is_some(), "the folder made by hand is kept");

    // A placement the source makes again, by replacing its part with a link, stays in its folder.
    let unit_path = dir.join("unit.sc");
    let mut unit = Session::default();
    unit.doc_mut().name = "unit".into();
    part(&mut unit, "U", 0.0);
    run(&mut unit, "file.save_as", json!({"path": unit_path}));
    let listed = |s: &Session, c: u64| folders(s, c).into_iter().map(|(name, _, items)| (name, items.len())).collect::<Vec<_>>();
    run(&mut child, "component.replace_with_link", json!({"component": "A", "path": unit_path}));
    run(&mut child, "file.save_as", json!({"path": child_path}));
    run(&mut older, "component.update_links", json!({}));
    assert_eq!(listed(&older, top), [("Late".to_string(), 0), ("Pair".to_string(), 4)], "{:?}", folders(&older, top));

    // A reorganisation that fits only once every folder moving has left its old place: A holds
    // seven levels, which the source takes to D before it puts A into B.
    let stack_path = dir.join("stack.sc");
    let mut stack = Session::default();
    stack.doc_mut().name = "stack".into();
    part(&mut stack, "V", 0.0);
    let holder = group(&mut stack, 0, "A", None, &[]);
    let into_a = group(&mut stack, 0, "B", None, &[]);
    let into_c = group(&mut stack, 0, "D", None, &[]);
    let mut held = vec![group(&mut stack, 0, "L2", Some(holder), &[])];
    for level in 3..=8 {
        let parent = held.last().copied();
        held.push(group(&mut stack, 0, &format!("L{level}"), parent, &[]));
    }
    group(&mut stack, 0, "Twin", None, &[]);
    group(&mut stack, 0, "Twin", None, &[]);
    run(&mut stack, "file.save_as", json!({"path": stack_path}));
    let mut linked = Session::default();
    let top = run(&mut linked, "component.insert_design", json!({"path": stack_path, "structure": true}))["component"].as_u64().unwrap();
    run(&mut stack, "browser.move", json!({"folder": "components", "items": [held[0]], "group": into_c}));
    run(&mut stack, "browser.move", json!({"folder": "components", "items": [holder], "group": into_a}));
    run(&mut stack, "file.save_as", json!({"path": stack_path}));
    run(&mut linked, "component.update_links", json!({}));
    let parent_of = |s: &Session, name: &str| folders(s, top).into_iter().find(|f| f.0 == name).unwrap().1;
    assert_eq!([parent_of(&linked, "A"), parent_of(&linked, "L2"), parent_of(&linked, "L3")], ["B", "D", "L2"]);

    // Two folders of one name each take one of two made here.
    linked.doc_mut().browser_groups.clear();
    linked.doc_mut().links.get_mut(&top).unwrap().tree.as_mut().unwrap().folders = None;
    let by_hand = [group(&mut linked, top, "Twin", None, &[]), group(&mut linked, top, "Twin", None, &[])];
    run(&mut linked, "component.update_links", json!({}));
    let twins: Vec<u64> = linked.doc.browser_groups.iter().filter(|g| g.name == "Twin").map(|g| g.id.number().unwrap()).collect();
    assert_eq!(twins, by_hand);

    let _ = std::fs::remove_dir_all(&dir);
}

/// #29358: with `structure`, a linked assembly shows each placement as it saved it. A hidden copy
/// of its part stays hidden, a hidden first placement hides that one only, and either comes as
/// a hidden placement, which its own eye shows again.
#[test]
fn a_linked_assembly_shows_each_placement_as_it_saved_it() {
    let dir = scratch("hidden-placements");
    let shown = |s: &Session| -> Vec<[i64; 6]> {
        let world = s.world_state().unwrap();
        let mut out: Vec<[i64; 6]> = world
            .bodies
            .iter()
            .filter(|b| s.body_visible(&b.name))
            .map(|b| {
                let x = b.body.exact_bounds().unwrap();
                [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| (v * 1e3).round() as i64)
            })
            .collect();
        out.sort_unstable();
        out
    };
    let mut unit = Session::default();
    run(&mut unit, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"}));
    let first = run(&mut unit, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
    run(&mut unit, "solid.box", json!({"length": 4, "width": 6, "height": 10, "corner": [5, 5, 5], "body_name": "Pin"}));
    run(&mut unit, "component.activate", json!({"component": 0}));
    let second = run(&mut unit, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let all = mm(&[[0, 0, 0, 40, 20, 5], [5, 5, 5, 9, 11, 15], [25, 5, 5, 29, 11, 15]]);
    for hidden in [second, first] {
        let path = dir.join(format!("unit-{hidden}.sc"));
        run(&mut unit, "browser.visibility", json!({"visible": false, "paths": [[hidden]]}));
        run(&mut unit, "file.save_as", json!({"path": path}));
        run(&mut unit, "browser.visibility", json!({"visible": true, "paths": [[hidden]]}));
        let saved = shown(&open(&path));
        assert_eq!(saved.len(), 2, "the plate and one pin: {saved:?}");
        let mut s = Session::default();
        let top = run(&mut s, "component.insert_design", json!({"path": path, "translate": [100, 0, 0], "structure": true}))["occurrence"]
            .as_u64()
            .unwrap();
        assert_eq!(shown(&s), shifted(&saved, [100, 0, 0]), "placement {hidden} hidden in the design");
        let placement = s.visibility.hidden_occurrences.clone();
        assert!(placement.len() == 1 && placement[0].len() == 2 && placement[0][0] == top, "{placement:?}");
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        run(&mut s, "browser.visibility", json!({"visible": true, "paths": placement}));
        assert_eq!(shown(&s), shifted(&all, [100, 0, 0]));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #29450: a linked subassembly's pin, a component placed three times in it, keeps its body's
/// name in the design that links it, and its other placements are named from it, not from the
/// subassembly's name.
#[test]
fn a_linked_subassembly_keeps_the_names_of_its_components_bodies() {
    let dir = scratch("placed-names");
    let sub = dir.join("sub.sc");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 4, "height": 4, "body_name": "Tube"}));
    run(&mut source, "component.create", json!({"name": "Pin"}));
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 6, "corner": [0, 0, 4], "body_name": "Body1"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10}));
    run(&mut source, "file.save", json!({"path": &sub}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": &sub, "name": "SUB", "structure": true}));
    let measured = run(&mut s, "inspect.measure", json!({"names_only": true}));
    let names: Vec<&str> = measured["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Tube", "Body1", "Body1 (SUB:1/Pin:2)", "Body1 (SUB:1/Pin:3)"]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// #29575: when intermediate assemblies are saved without linked bodies (`linked_bodies: false`),
/// adding or removing bodies in a leaf part or adding a component to a reused subassembly must
/// propagate to every placement of that subassembly when opened or updated from a deeper assembly.
#[test]
fn update_links_propagates_added_bodies_and_components_through_left_out_reused_subassemblies() {
    let dir = scratch("left-out-reused-chain");
    let (p_path, s_path, l1_path, l2_path, l3_path, l3_kept_path) =
        (dir.join("P.sc"), dir.join("S.sc"), dir.join("L1.sc"), dir.join("L2.sc"), dir.join("L3.sc"), dir.join("L3_kept.sc"));

    // P: one box B1 at [0..10, 0..10, 0..10].
    let mut p = Session::default();
    run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B1"}));
    run(&mut p, "file.save", json!({"path": p_path}));

    // S: places P (structured), saved without linked bodies.
    let mut s_asm = Session::default();
    run(&mut s_asm, "component.insert_design", json!({"path": p_path, "name": "P", "structure": true}));
    run(&mut s_asm, "file.save", json!({"path": s_path, "linked_bodies": false}));

    // L1: places S twice (reused, second translated +100 X), saved without linked bodies.
    let mut l1 = Session::default();
    run(&mut l1, "component.insert_design", json!({"path": s_path, "name": "S", "structure": true}));
    run(&mut l1, "component.insert_design", json!({"path": s_path, "reuse": true, "translate": [100, 0, 0]}));
    run(&mut l1, "file.save", json!({"path": l1_path, "linked_bodies": false}));

    // L2: places L1 (structured), saved without linked bodies.
    let mut l2 = Session::default();
    run(&mut l2, "component.insert_design", json!({"path": l1_path, "name": "L1", "structure": true}));
    run(&mut l2, "file.save", json!({"path": l2_path, "linked_bodies": false}));

    // L3: places L2 (structured), saved both without and with linked bodies.
    let mut l3 = Session::default();
    run(&mut l3, "component.insert_design", json!({"path": l2_path, "name": "L2", "structure": true}));
    let initial = mm(&[[0, 0, 0, 10, 10, 10], [100, 0, 0, 110, 10, 10]]);
    assert_eq!(boxes(&l3), initial);
    run(&mut l3, "file.save_as", json!({"path": l3_path, "linked_bodies": false}));
    run(&mut l3, "file.save_as", json!({"path": l3_kept_path, "linked_bodies": true}));

    // 1. Add a second body B2 to P.sc without re-saving S, L1, or L2.
    run(&mut p, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B2"}));
    run(&mut p, "file.save", json!({"path": p_path}));

    let with_b2 = mm(&[[0, 0, 0, 10, 10, 10], [20, 0, 0, 30, 10, 10], [100, 0, 0, 110, 10, 10], [120, 0, 0, 130, 10, 10]]);
    let mut l3_reopened = open(&l3_path);
    assert_eq!(boxes(&l3_reopened), with_b2, "opening L3 must place B2 at both S:1 and S:2");
    run(&mut l3_reopened, "component.update_links", json!({}));
    assert_eq!(boxes(&l3_reopened), with_b2, "Update Links on reopened L3 keeps all four bodies");

    let mut l3_kept = open(&l3_kept_path);
    assert_eq!(boxes(&l3_kept), initial, "L3 with kept bodies holds the pre-update snapshot before Update Links");
    let updated = run(&mut l3_kept, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["L2"]), "{updated}");
    assert_eq!(boxes(&l3_kept), with_b2, "Update Links on L3_kept must place B2 at both S:1 and S:2");
    let again = run(&mut l3_kept, "component.update_links", json!({}));
    assert_eq!(again["unchanged"], json!(["L2"]), "a second Update Links finds nothing else changed: {again}");
    assert_eq!(boxes(&l3_kept), with_b2);

    // 2. Remove B2 from P.sc without re-saving S, L1, or L2: both S:1 and S:2 drop B2.
    run(&mut p, "selection.delete", json!({"items": [{"type": "body", "name": "B2"}]}));
    run(&mut p, "file.save", json!({"path": p_path}));

    let l3_after_delete = open(&l3_path);
    assert_eq!(boxes(&l3_after_delete), initial, "opening L3 drops deleted B2 from both placements");
    let updated = run(&mut l3_kept, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["L2"]), "{updated}");
    assert_eq!(boxes(&l3_kept), initial, "Update Links on L3_kept drops deleted B2 from both placements");

    // 3. Add a new child component Extra (with body E1) to S.sc without re-saving L1 or L2.
    let mut s_edit = open(&s_path);
    run(&mut s_edit, "component.update_links", json!({}));
    run(&mut s_edit, "component.create", json!({"name": "Extra"}));
    run(&mut s_edit, "solid.box", json!({"corner": [0, 30, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "E1"}));
    run(&mut s_edit, "file.save", json!({"path": s_path, "linked_bodies": false}));

    let with_extra = mm(&[[0, 0, 0, 10, 10, 10], [0, 30, 0, 5, 35, 5], [100, 0, 0, 110, 10, 10], [100, 30, 0, 105, 35, 5]]);
    let l3_with_extra = open(&l3_path);
    assert_eq!(boxes(&l3_with_extra), with_extra, "opening L3 must place Extra at both S:1 and S:2");
    let updated = run(&mut l3_kept, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["L2"]), "{updated}");
    assert_eq!(boxes(&l3_kept), with_extra, "Update Links on L3_kept must place Extra at both S:1 and S:2");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A relink to a design that no longer has a part removes the joints on that part and the motion
/// links built on them, and its reply names each one, with why: neither goes unsaid.
#[test]
fn relink_names_the_joints_and_motion_links_it_removes() {
    let dir = scratch("relink-removed-joints");
    let unit = save_unit(&dir);
    // The same unit without its second pin.
    let smaller = dir.join("unit-smaller.sc");
    let mut source = open(&unit);
    run(&mut source, "selection.delete", json!({"occurrences": ["pin:2"]}));
    run(&mut source, "file.save_as", json!({"path": smaller}));

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 50, 0], "body_name": "Lever"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let top =
        run(&mut s, "component.insert_design", json!({"path": unit, "translate": [100, 0, 0], "structure": true}))["component"].as_u64().unwrap();
    let plate = placements(&s, component(&s, "plate"), top)[0];
    let pins = placements(&s, component(&s, "pin"), top);
    let origin = |occurrence: Value| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "slider", "name": "Keep", "a": origin(json!("Base")), "b": origin(json!(plate))}));
    run(&mut s, "joint.create", json!({"type": "slider", "name": "Lift", "a": origin(json!(pins[1])), "b": origin(json!("Arm"))}));
    run(&mut s, "joint.motion_link", json!({"a": "Keep", "b": "Lift", "ratio": 1}));
    let id = |s: &Session, name: &str| s.doc.assembly.joints.iter().find(|j| j.name == name).map(|j| j.id);
    let (keep, lift) = (id(&s, "Keep").unwrap(), id(&s, "Lift").unwrap());
    assert_eq!(s.doc.assembly.links.len(), 1, "{:?}", s.doc.assembly.links);

    let relinked = run(&mut s, "component.relink", json!({"component": top, "path": smaller}));
    // The joint on the pin that is gone goes, and the motion link with it; the other stays.
    assert_eq!((id(&s, "Keep"), id(&s, "Lift")), (Some(keep), None));
    assert!(s.doc.assembly.links.is_empty(), "{:?}", s.doc.assembly.links);
    let removed = relinked["removed_joints"].as_array().cloned().unwrap_or_default();
    assert_eq!(removed.len(), 1, "{relinked}");
    assert_eq!((removed[0]["joint"].clone(), removed[0]["name"].clone()), (json!(lift), json!("Lift")), "{relinked}");
    assert!(removed[0]["why"].as_str().is_some_and(|w| w.contains("no longer in the linked design")), "{relinked}");
    let links = relinked["removed_motion_links"].as_array().cloned().unwrap_or_default();
    assert_eq!(links.len(), 1, "{relinked}");
    assert_eq!(
        (links[0]["a"].clone(), links[0]["a_name"].clone(), links[0]["b"].clone(), links[0]["b_name"].clone()),
        (json!(keep), json!("Keep"), json!(lift), json!("Lift")),
        "{relinked}"
    );
    // The values it tied: two links between the same joints differ only there.
    assert_eq!((links[0]["ia"].clone(), links[0]["ib"].clone()), (json!(0), json!(0)), "{relinked}");
    assert_eq!(links[0]["why"], json!("it went with joint Lift"), "{relinked}");
    let warnings: Vec<&str> = relinked["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.starts_with("motion link Keep (distance) -> Lift (distance) was removed")), "{warnings:?}");
    assert_eq!(warnings.iter().filter(|w| w.starts_with("joint Lift ")).count(), 1, "the joint is named once: {warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #31327: a joint a flexible occurrence has from its linked design is the design's own. A relink
/// to a design that no longer has it removes it, and the reply names it, with why, as it names a
/// joint whose part is gone.
#[test]
fn relink_names_a_joint_a_flexible_occurrence_had_from_its_design() {
    let dir = scratch("relink-flexible-joint");
    let hinge = save_hinge(&dir);
    // The same hinge without its joint.
    let loose = dir.join("hinge-loose.sc");
    let mut source = open(&hinge);
    run(&mut source, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut source, "file.save_as", json!({"path": loose}));

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "structure": true, "flexible": true}));
    let (top, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let (joint, name) = joint_of(&s, top, occurrence);
    assert_eq!(name, "Hinge");

    let relinked = run(&mut s, "component.relink", json!({"component": top, "path": loose}));
    assert!(s.doc.assembly.joints.iter().all(|j| j.id != joint), "{:?}", s.doc.assembly.joints);
    let why = "the linked design no longer has this joint here";
    assert_eq!(relinked["removed_joints"], json!([{"joint": joint, "name": "Hinge", "why": why}]), "{relinked}");
    assert_eq!(relinked["removed_motion_links"], json!([]), "{relinked}");
    let warnings: Vec<&str> = relinked["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.contains(&format!("joint Hinge was removed: {why}").as_str()), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plain number for Insert Design's angle is radians, where joints, patterns and
/// `joint.drive` read degrees: the turn stays radians, and the reply says so and gives the turn
/// in degrees, for a new link, one more occurrence of a reused one and a design held in memory.
/// An angle expression, a zero turn or no turn gets no note.
#[test]
fn a_plain_number_angle_is_named_as_radians_in_the_insert_reply() {
    let dir = scratch("radians");
    let part = dir.join("part.sc");
    save_part(&part, [10.0, 20.0, 5.0], "Plate", "P-1");
    let mut s = Session::default();
    let turned = run(&mut s, "component.insert_design", json!({"path": part, "axis": [0, 0, 1], "angle": 180}));
    let note = turned["angle_note"].as_str().unwrap_or_else(|| panic!("no angle_note: {turned}"));
    assert!(note.contains("angle 180 was read as radians (10313.2403 deg)") && note.contains("\"180 deg\""), "{note}");
    let id = turned["occurrence"].as_u64().unwrap();
    let placed = s.doc.occurrences.iter().find(|o| o.id == id).unwrap().transform;
    // cos(180 rad) = -0.59846...: still a turn of 180 radians, not half a turn.
    assert!((placed[0][0] + 0.598_460_069).abs() < 1e-6, "{placed:?}");
    let reused = run(&mut s, "component.insert_design", json!({"path": part, "reuse": true, "axis": [0, 0, 1], "angle": 0.5}));
    assert!(reused["angle_note"].as_str().is_some_and(|n| n.starts_with("angle 0.5 was read as radians")), "{reused}");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
    let held = run(&mut s, "component.insert_design", json!({"document": source.doc.to_json(), "angle": 1.5}));
    assert!(held["angle_note"].as_str().is_some_and(|n| n.starts_with("angle 1.5 was read as radians")), "{held}");
    for quiet in [
        json!({"path": part, "axis": [0, 0, 1], "angle": "180 deg"}),
        json!({"path": part, "axis": [0, 0, 1], "angle": 0}),
        json!({"path": part, "translate": [40, 0, 0]}),
        json!({"path": part, "reuse": true, "angle": "30 deg"}),
    ] {
        let reply = run(&mut s, "component.insert_design", quiet);
        assert!(reply.get("angle_note").is_none(), "{reply}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30982: updating a suppressed structured link must not re-place a visible body that another
/// link built under the same name: the body stays on the component of the link that builds it.
#[test]
fn updating_a_suppressed_structured_link_leaves_a_same_named_body_of_another_link_alone() {
    let dir = scratch("suppressed-same-name");
    let first = dir.join("first.sc");
    let second = dir.join("second.sc");
    for (path, length) in [(&first, 5.0), (&second, 10.0)] {
        let mut src = Session::default();
        run(&mut src, "component.create", json!({"name": "Child"}));
        run(&mut src, "solid.box", json!({"body_name": "Block", "length": length, "width": 2, "height": 2}));
        run(&mut src, "file.save_as", json!({"path": path}));
    }
    let mut host = Session::default();
    let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [0, 0, 0], "structure": true}));
    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
    run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
    // The suppressed link's body keeps "Block"; the visible one is "Block (2)".
    let held = |s: &Session| ["Block", "Block (2)"].map(|n| (s.doc.body_components.get(n).copied(), s.doc.body_offsets.get(n).copied()));
    let before = held(&host);
    assert!(before.iter().all(|(owner, _)| owner.is_some()), "{before:?}");

    // The first design changes on disk; only its (suppressed) link is updated.
    let mut src = Session::default();
    run(&mut src, "component.create", json!({"name": "Child"}));
    run(&mut src, "solid.box", json!({"body_name": "Block", "length": 6, "width": 2, "height": 2}));
    run(&mut src, "file.save_as", json!({"path": first}));
    run(&mut host, "component.update_links", json!({"component": one["component"]}));

    assert_eq!(held(&host), before, "each body stays on its own link's component");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design with one box, `body`, with a corner at the origin, in a component `Child`.
fn save_child(path: &Path, body: &str, length: i64) {
    let mut src = Session::default();
    run(&mut src, "component.create", json!({"name": "Child"}));
    run(&mut src, "solid.box", json!({"body_name": body, "length": length, "width": 2, "height": 2}));
    run(&mut src, "file.save_as", json!({"path": path}));
}

fn stored_names(s: &Session, inserted: &Value) -> Vec<String> {
    s.doc.feature(inserted["feature"].as_u64().unwrap()).unwrap().body_names.clone()
}

fn source_names(s: &Session, inserted: &Value) -> Vec<String> {
    s.doc.links[&inserted["component"].as_u64().unwrap()].source_names.clone()
}

/// #30982: a suppressed link's body is not in the model, but the design still holds the component
/// of its name. A new link's body takes another name, so each shows on its own component, both
/// while the first is suppressed and after. The link still records the file's own names.
#[test]
fn a_new_link_takes_no_name_a_suppressed_link_holds() {
    // (first length, first x, second length, second x, second keeps its components)
    for (case, (first_length, first_x, second_length, second_x, structure)) in
        [(5, 0, 10, 40, true), (5, -20, 10, 40, false), (10, 0, 5, 40, true), (10, -20, 5, 40, false)].into_iter().enumerate()
    {
        let dir = scratch(&format!("held-name-{case}"));
        let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
        save_child(&first, "Block", first_length);
        save_child(&second, "Block", second_length);
        let mut host = Session::default();
        let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [first_x, 0, 0], "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [second_x, 0, 0], "structure": structure}));
        let second_box = [second_x, 0, 0, second_x + second_length, 2, 2];
        assert_eq!(boxes(&host), mm(&[second_box]), "case {case}");

        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": false}));
        assert_eq!(boxes(&host), mm(&[[first_x, 0, 0, first_x + first_length, 2, 2], second_box]), "case {case}");
        assert_eq!(stored_names(&host, &one), ["Block"], "case {case}");
        assert_eq!(stored_names(&host, &two), ["Block (2)"], "case {case}");
        assert_eq!(source_names(&host, &two), ["Block"], "case {case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Nor the name of a body that a join left apart, or a cut split off: it is kept on the join, or on the cut,
/// and a Move of the linked body stays on that body when the join is back.
#[test]
fn a_new_link_takes_no_name_a_suppressed_join_or_cut_holds() {
    for cut in [false, true] {
        let dir = scratch(&format!("held-by-{}", if cut { "cut" } else { "join" }));
        let path = dir.join("part.sc");
        save_child(&path, "Block", 5);
        let mut host = Session::default();
        run(&mut host, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Bar"}));
        // A block that touches the bar along one edge, or a slot across it: `Bar (1)`.
        let (operation, size, corner) = if cut { ("cut", [1, 30, 30], [6, -10, -10]) } else { ("join", [8, 10, 10], [20, 10, 0]) };
        let mut second = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "name": "Second"});
        second["operation"] = json!(operation);
        second["targets"] = json!(["Bar"]);
        run(&mut host, "solid.box", second);
        run(&mut host, "body.rename", json!({"body": "Bar (1)", "name": "Block"}));
        let mut all = boxes(&host);
        run(&mut host, "timeline.suppress", json!({"feature": "Second", "suppressed": true}));
        let linked = run(&mut host, "component.insert_design", json!({"path": path, "translate": [100, 0, 0], "structure": true}));
        assert_eq!(stored_names(&host, &linked), ["Block (2)"], "cut: {cut}");
        run(&mut host, "solid.move", json!({"bodies": ["Block (2)"], "translate": [0, 0, 50]}));
        run(&mut host, "timeline.suppress", json!({"feature": "Second", "suppressed": false}));
        all.extend(mm(&[[100, 0, 50, 105, 2, 52]]));
        all.sort_unstable();
        assert_eq!(boxes(&host), all, "cut: {cut}");
        assert_eq!(source_names(&host, &linked), ["Block"], "cut: {cut}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Update Links matches bodies by the file's names, so the numbered body follows its source.
#[test]
fn update_links_keeps_the_name_a_new_link_took_past_a_suppressed_one() {
    let dir = scratch("held-name-update");
    let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
    save_child(&first, "Block", 5);
    save_child(&second, "Block", 10);
    let mut host = Session::default();
    let one = run(&mut host, "component.insert_design", json!({"path": first, "structure": true}));
    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
    let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));

    save_child(&second, "Block", 12);
    run(&mut host, "component.update_links", json!({"component": two["component"]}));
    assert_eq!(boxes(&host), mm(&[[40, 0, 0, 52, 2, 2]]));

    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": false}));
    assert_eq!(boxes(&host), mm(&[[0, 0, 0, 5, 2, 2], [40, 0, 0, 52, 2, 2]]));
    assert_eq!(stored_names(&host, &two), ["Block (2)"]);
    assert_eq!(source_names(&host, &two), ["Block"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A closed cube from the origin, `size` mm a side, as an STL file's text.
fn cube_stl(size: i32) -> String {
    let tris: [[[i32; 3]; 3]; 12] = [
        [[0, 0, 0], [1, 1, 0], [1, 0, 0]],
        [[0, 0, 0], [0, 1, 0], [1, 1, 0]],
        [[0, 0, 1], [1, 0, 1], [1, 1, 1]],
        [[0, 0, 1], [1, 1, 1], [0, 1, 1]],
        [[0, 0, 0], [1, 0, 0], [1, 0, 1]],
        [[0, 0, 0], [1, 0, 1], [0, 0, 1]],
        [[0, 1, 0], [1, 1, 1], [1, 1, 0]],
        [[0, 1, 0], [0, 1, 1], [1, 1, 1]],
        [[0, 0, 0], [0, 0, 1], [0, 1, 1]],
        [[0, 0, 0], [0, 1, 1], [0, 1, 0]],
        [[1, 0, 0], [1, 1, 1], [1, 0, 1]],
        [[1, 0, 0], [1, 1, 0], [1, 1, 1]],
    ];
    let mut s = String::from("solid cube\n");
    for tri in tris {
        s.push_str("facet normal 0 0 0\nouter loop\n");
        for [x, y, z] in tri {
            s.push_str(&format!("vertex {} {} {}\n", x * size, y * size, z * size));
        }
        s.push_str("endloop\nendfacet\n");
    }
    s.push_str("endsolid cube\n");
    s
}

/// Saves at `path` a solid `Anchor` at z -20..-15 (a link brings in no design without a solid)
/// and, given a size, a mesh cube; returns the name of the cube's body.
fn save_mesh_part(path: &Path, size: Option<i32>) -> Option<String> {
    let mut src = Session::default();
    let mesh = size.map(|size| {
        let stl = path.with_file_name("cube.stl");
        std::fs::write(&stl, cube_stl(size)).unwrap();
        run(&mut src, "file.insert_mesh", json!({"path": stl}));
        src.model.state().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone()
    });
    run(&mut src, "solid.box", json!({"body_name": "Anchor", "length": 5, "width": 5, "height": 5, "corner": [0, 0, -20]}));
    run(&mut src, "file.save_as", json!({"path": path}));
    mesh
}

/// The box around every body shown, mesh or exact, in whole mm, sorted.
fn mesh_and_solid_boxes(s: &Session) -> Vec<[i64; 6]> {
    let world = s.world_state().unwrap();
    let mut out: Vec<[i64; 6]> = world
        .bodies
        .iter()
        .map(|b| {
            let x = if b.body.is_mesh() { b.mesh_bounds() } else { b.body.exact_bounds().unwrap() };
            [x.min.x, x.min.y, x.min.z, x.max.x, x.max.y, x.max.z].map(|v| v.round() as i64)
        })
        .collect();
    out.sort_unstable();
    out
}

/// The names the Mesh Import feature of the link `inserted` keeps.
fn mesh_names(s: &Session, inserted: &Value) -> Vec<String> {
    let link = inserted["component"].as_u64().unwrap();
    let mesh = s.doc.features.iter().find(|f| f.component == link && matches!(f.kind, solidcraft_doc::FeatureKind::MeshImport { .. }));
    mesh.unwrap().body_names.clone()
}

/// A new link's mesh bodies, which its Mesh Import feature builds, take no held name either.
#[test]
fn a_new_links_mesh_body_takes_no_name_a_suppressed_link_holds() {
    let dir = scratch("held-mesh-name");
    let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
    let name = save_mesh_part(&second, Some(10)).unwrap();
    save_child(&first, &name, 5);
    let mut host = Session::default();
    let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": true}));
    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
    let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": false}));
    assert_eq!(mesh_and_solid_boxes(&host), [[40, 0, -20, 45, 5, -15], [40, 0, 0, 50, 10, 10]]);
    assert_eq!(mesh_names(&host, &two), [format!("{name} (2)")]);

    save_mesh_part(&second, Some(12));
    run(&mut host, "component.update_links", json!({"component": two["component"]}));
    assert_eq!(mesh_names(&host, &two), [format!("{name} (2)")]);
    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": false}));
    assert_eq!(mesh_and_solid_boxes(&host), [[-20, 0, 0, -15, 2, 2], [40, 0, -20, 45, 5, -15], [40, 0, 0, 52, 12, 12]]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link whose design gets its first mesh body through Update Links names that body past a
/// held name too: one with a component on record, or, for a link that keeps its design's
/// components, one an older body has without.
#[test]
fn a_links_first_mesh_body_from_update_links_takes_no_held_name() {
    for structure in [false, true] {
        let dir = scratch(&format!("held-first-mesh-{structure}"));
        let (first, second, probe) = (dir.join("first.sc"), dir.join("second.sc"), dir.join("probe.sc"));
        let name = save_mesh_part(&probe, Some(10)).unwrap();
        save_mesh_part(&second, None);
        let mut host = Session::default();
        // What holds the name: a flat link's own suppressed link, or the design's own box.
        let (held, held_box) = if structure {
            let own = run(&mut host, "solid.box", json!({"body_name": name, "length": 5, "width": 2, "height": 2}));
            (own, [0, 0, 0, 5, 2, 2])
        } else {
            save_child(&first, &name, 5);
            let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": true}));
            (one, [-20, 0, 0, -15, 2, 2])
        };
        run(&mut host, "timeline.suppress", json!({"feature": held["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": structure}));

        save_mesh_part(&second, Some(10));
        run(&mut host, "component.update_links", json!({"component": two["component"]}));
        let linked = [[40, 0, -20, 45, 5, -15], [40, 0, 0, 50, 10, 10]];
        assert_eq!(mesh_and_solid_boxes(&host), linked, "structure={structure}");
        run(&mut host, "timeline.suppress", json!({"feature": held["feature"], "suppressed": false}));
        assert_eq!(mesh_and_solid_boxes(&host), [held_box, linked[0], linked[1]], "structure={structure}");
        assert_eq!(mesh_names(&host, &two), [format!("{name} (2)")], "structure={structure}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Saves at `path` a solid `Anchor` and a mesh cube for each (name, size), in that order, with a
/// solid box named `solid` when given one.
fn save_meshes(path: &Path, meshes: &[(&str, i32)], solid: Option<&str>) {
    let mut src = Session::default();
    run(&mut src, "solid.box", json!({"body_name": "Anchor", "length": 5, "width": 5, "height": 5, "corner": [0, 0, -20]}));
    if let Some(solid) = solid {
        run(&mut src, "solid.box", json!({"body_name": solid, "length": 7, "width": 7, "height": 7, "corner": [0, 0, -40], "operation": "new"}));
    }
    for (name, size) in meshes {
        let stl = path.with_file_name(format!("{name}.stl"));
        std::fs::write(&stl, cube_stl(*size).replace("solid cube", &format!("solid {name}"))).unwrap();
        run(&mut src, "file.insert_mesh", json!({"path": stl}));
    }
    run(&mut src, "file.save_as", json!({"path": path}));
}

/// The name and size of every mesh cube shown, sorted.
fn mesh_sizes(s: &Session) -> Vec<(String, i64)> {
    let size = |b: &solidcraft_doc::ModelBody| (b.mesh_bounds().max.x - b.mesh_bounds().min.x).round() as i64;
    let mut out: Vec<_> = s.model.state().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| (b.name.clone(), size(b))).collect();
    out.sort_unstable();
    out
}

/// A number a link gave a mesh body stays with that mesh through Update Links: not with its place,
/// which another mesh can take when the design's meshes change order or one goes.
#[test]
fn a_numbered_mesh_name_follows_its_mesh_through_update_links() {
    let both = [("Cube", 10), ("Other", 20)];
    let swapped = [("Other", 20), ("Cube", 10)];
    let other = [("Other", 20)];
    for (case, (before, after)) in [(&both[..], &swapped[..]), (&both[..], &other[..]), (&both[..1], &other[..])].into_iter().enumerate() {
        let dir = scratch(&format!("mesh-name-follows-{case}"));
        let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
        save_child(&first, "Cube", 5);
        save_meshes(&second, before, None);
        let mut host = Session::default();
        let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": false}));
        let shown = |meshes: &[(&str, i32)]| -> Vec<(String, i64)> {
            meshes.iter().map(|(n, size)| (if *n == "Cube" { "Cube (2)" } else { n }.to_string(), i64::from(*size))).collect()
        };
        assert_eq!(mesh_sizes(&host), shown(before), "case {case}");

        save_meshes(&second, after, None);
        run(&mut host, "component.update_links", json!({"component": two["component"]}));
        let mut want = shown(after);
        want.sort_unstable();
        assert_eq!(mesh_sizes(&host), want, "case {case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A name the user gave a link's mesh body goes with its mesh too, and stays in its place when the
/// design has no mesh of that name any more.
#[test]
fn a_mesh_name_the_user_gave_is_kept_through_an_update() {
    let mesh = |name: &str| super::MeshData {
        name: name.into(),
        positions: Vec::new().into(),
        triangles: Vec::new().into(),
        corner_normals: Vec::new().into(),
        fan_diagonals: Vec::new().into(),
        color: None,
    };
    let meshes = |names: &[&str]| names.iter().map(|n| mesh(n)).collect::<Vec<_>>();
    for (stored, old, new, want) in [
        (&["Lid"][..], &["Cube"][..], &["Block"][..], &["Lid"][..]),
        (&["Lid", ""], &["Cube", "Other"], &["Other", "Cube"], &["", "Lid"]),
        (&["Lid"], &["Cube"], &["Block", "Cube"], &["", "Lid"]),
        (&["Cube (2)", "Cube (3)"], &["Cube", "Cube"], &["Cube"], &["Cube (2)"]),
        (&["Cube (2)"], &["Cube"], &["Block"], &[""]),
        (&["Cube (old)"], &["Cube"], &["Block"], &["Cube (old)"]),
        (&[], &["Cube"], &["Block"], &[]),
    ] {
        let stored: Vec<String> = stored.iter().map(|n| n.to_string()).collect();
        assert_eq!(super::names_of_updated_meshes(&stored, &meshes(old), &meshes(new)), want, "{stored:?} {old:?} {new:?}");
    }
}

/// One update can bring a solid body and the first mesh body together, both of the design's own
/// name for them, where the first of those is held: each gets a name of its own.
#[test]
fn an_update_that_brings_a_solid_and_the_first_mesh_names_them_apart() {
    for structure in [false, true] {
        let dir = scratch(&format!("held-solid-and-mesh-{structure}"));
        let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
        save_child(&first, "Cube", 5);
        save_meshes(&second, &[], None);
        let mut host = Session::default();
        let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": structure}));

        save_meshes(&second, &[("Cube", 10)], Some("Cube"));
        run(&mut host, "component.update_links", json!({"component": two["component"]}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": false}));
        let boxes = [[-20, 0, 0, -15, 2, 2], [40, 0, -40, 47, 7, -33], [40, 0, -20, 45, 5, -15], [40, 0, 0, 50, 10, 10]];
        assert_eq!(mesh_and_solid_boxes(&host), boxes, "structure={structure}");
        let names: Vec<String> = host.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let distinct: std::collections::HashSet<&String> = names.iter().collect();
        assert_eq!((names.len(), distinct.len()), (4, 4), "structure={structure}: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The design's own `Base`, x 0..10, joined with a tool x 5..15, which leaves one body x 0..15
/// and the tool's name on its feature only. Returns that name: `Block`, or the one it is given.
fn join_a_tool(host: &mut Session, named: bool) -> String {
    let mut base = json!({"length": 10, "width": 2, "height": 2, "operation": "new"});
    let mut tool = json!({"length": 10, "width": 2, "height": 2, "corner": [5, 0, 0], "operation": "new"});
    if named {
        base["body_name"] = json!("Base");
        tool["body_name"] = json!("Block");
    }
    let base = run(host, "solid.box", base);
    let tool = run(host, "solid.box", tool);
    let (base, tool) = (stored_names(host, &base).remove(0), stored_names(host, &tool).remove(0));
    run(host, "solid.combine", json!({"target": base, "tools": [tool], "operation": "join"}));
    tool
}

/// A link that keeps its design's components records each body's component by name, which an
/// older body of that name with no record would follow. The new body takes another name: past a
/// tool a join consumed (named by the user or not), past the design's own suppressed body, and
/// past a suppressed flat link's.
#[test]
fn a_structured_link_takes_no_name_an_older_body_has_without_a_record() {
    let dir = scratch("unrecorded-name");
    let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
    for named in [true, false] {
        let mut host = Session::default();
        let tool = join_a_tool(&mut host, named);
        save_child(&second, &tool, 10);
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [100, 0, 0], "structure": true}));
        assert_eq!(boxes(&host), mm(&[[0, 0, 0, 15, 2, 2], [100, 0, 0, 110, 2, 2]]), "named={named}");
        assert_eq!(stored_names(&host, &two), [format!("{tool} (2)")], "named={named}");
    }

    save_child(&first, "Block", 5);
    save_child(&second, "Block", 10);
    for flat_link in [false, true] {
        let mut host = Session::default();
        let (held, held_box) = if flat_link {
            let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": false}));
            (one, [-20, 0, 0, -15, 2, 2])
        } else {
            let own = run(&mut host, "solid.box", json!({"body_name": "Block", "length": 5, "width": 2, "height": 2}));
            (own, [0, 0, 0, 5, 2, 2])
        };
        run(&mut host, "timeline.suppress", json!({"feature": held["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": held["feature"], "suppressed": false}));
        assert_eq!(boxes(&host), mm(&[held_box, [40, 0, 0, 50, 2, 2]]), "flat_link={flat_link}");
        assert_eq!(stored_names(&host, &two), ["Block (2)"], "flat_link={flat_link}");
    }

    let name = save_mesh_part(&second, Some(10)).unwrap();
    let mut host = Session::default();
    let own = run(&mut host, "solid.box", json!({"body_name": name, "length": 5, "width": 2, "height": 2}));
    run(&mut host, "timeline.suppress", json!({"feature": own["feature"], "suppressed": true}));
    let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
    run(&mut host, "timeline.suppress", json!({"feature": own["feature"], "suppressed": false}));
    assert_eq!(mesh_and_solid_boxes(&host), [[0, 0, 0, 5, 2, 2], [40, 0, -20, 45, 5, -15], [40, 0, 0, 50, 10, 10]]);
    assert_eq!(mesh_names(&host, &two), [format!("{name} (2)")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A source with a body `Block` and one already called `Block (2)`, linked where `Block` is held:
/// the host's names cross the source's, and Update Links still pairs each body with its own.
#[test]
fn update_links_pairs_bodies_whose_new_names_cross_the_sources() {
    for delete_plain in [true, false] {
        let dir = scratch(&format!("held-crossed-{delete_plain}"));
        let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
        save_child(&first, "Block", 5);
        let mut src = Session::default();
        run(&mut src, "component.create", json!({"name": "Child"}));
        let plain = run(&mut src, "solid.box", json!({"body_name": "Block", "length": 5, "width": 2, "height": 2, "operation": "new"}));
        let numbered = run(
            &mut src,
            "solid.box",
            json!({"body_name": "Block (2)", "length": 10, "width": 2, "height": 2, "corner": [0, 10, 0], "operation": "new"}),
        );
        run(&mut src, "file.save_as", json!({"path": second}));
        let mut host = Session::default();
        let one = run(&mut host, "component.insert_design", json!({"path": first, "translate": [-20, 0, 0], "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
        let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
        let (plain_box, numbered_box) = ([40, 0, 0, 45, 2, 2], [40, 10, 0, 50, 12, 2]);
        assert_eq!(boxes(&host), mm(&[plain_box, numbered_box]));
        assert_eq!(stored_names(&host, &two), ["Block (2)", "Block (2) (2)"]);
        assert_eq!(source_names(&host, &two), ["Block", "Block (2)"]);

        let (gone, left, name, source) =
            if delete_plain { (&plain, numbered_box, "Block (2) (2)", "Block (2)") } else { (&numbered, plain_box, "Block (2)", "Block") };
        run(&mut src, "timeline.delete", json!({"feature": gone["feature"]}));
        run(&mut src, "file.save_as", json!({"path": second}));
        run(&mut host, "component.update_links", json!({"component": two["component"]}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": false}));
        assert_eq!(boxes(&host), mm(&[[-20, 0, 0, -15, 2, 2], left]), "delete_plain={delete_plain}");
        assert_eq!(stored_names(&host, &two), [name], "delete_plain={delete_plain}");
        assert_eq!(source_names(&host, &two), [source], "delete_plain={delete_plain}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// With no held name in the way a link names its bodies as before: past a body that is there,
/// and as the file has them beside a suppressed link's other names.
#[test]
fn a_new_link_names_its_bodies_as_usual_when_no_suppressed_link_holds_the_name() {
    let dir = scratch("held-name-none");
    let (first, second, other) = (dir.join("first.sc"), dir.join("second.sc"), dir.join("other.sc"));
    save_child(&first, "Block", 5);
    save_child(&second, "Block", 10);
    save_child(&other, "Slab", 10);
    for (path, suppress, name) in [(&second, false, "Block (2)"), (&other, true, "Slab")] {
        let mut host = Session::default();
        let one = run(&mut host, "component.insert_design", json!({"path": first, "structure": true}));
        run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": suppress}));
        let two = run(&mut host, "component.insert_design", json!({"path": path, "translate": [40, 0, 0], "structure": true}));
        assert_eq!(stored_names(&host, &two), [name]);
    }

    // A structured link beside an unrelated body keeps the file's name, and the same design
    // linked twice is numbered once.
    let mut host = Session::default();
    run(&mut host, "solid.box", json!({"body_name": "Base", "length": 5, "width": 2, "height": 2}));
    let one = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
    let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [80, 0, 0], "structure": true}));
    assert_eq!(boxes(&host), mm(&[[0, 0, 0, 5, 2, 2], [40, 0, 0, 50, 2, 2], [80, 0, 0, 90, 2, 2]]));
    assert_eq!(stored_names(&host, &one), ["Block"]);
    assert_eq!(stored_names(&host, &two), ["Block (2)"]);

    // A flat link records no component by name, so a consumed tool's name stays free to it.
    let mut host = Session::default();
    join_a_tool(&mut host, true);
    let flat = run(&mut host, "component.insert_design", json!({"path": second, "translate": [100, 0, 0], "structure": false}));
    assert_eq!(boxes(&host), mm(&[[0, 0, 0, 15, 2, 2], [100, 0, 0, 110, 2, 2]]));
    assert_eq!(stored_names(&host, &flat), ["Block"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved with a new link under a suppressed link's name keeps that name: Update Links
/// does not number the bodies of a link that is already there.
#[test]
fn update_links_leaves_an_older_links_body_under_the_name_it_was_saved_with() {
    let dir = scratch("held-name-older");
    let (first, second) = (dir.join("first.sc"), dir.join("second.sc"));
    save_child(&first, "Block", 5);
    save_child(&second, "Block", 10);
    let mut host = Session::default();
    let one = run(&mut host, "component.insert_design", json!({"path": first, "structure": true}));
    run(&mut host, "timeline.suppress", json!({"feature": one["feature"], "suppressed": true}));
    let two = run(&mut host, "component.insert_design", json!({"path": second, "translate": [40, 0, 0], "structure": true}));
    // As an earlier version left it: the second link's body is "Block" too, and that name is on
    // the second link's component.
    let d = host.doc_mut();
    d.feature_mut(two["feature"].as_u64().unwrap()).unwrap().body_names = vec!["Block".into()];
    if let Some(component) = d.body_components.remove("Block (2)") {
        d.body_components.insert("Block".into(), component);
    }
    host.refresh();

    save_child(&second, "Block", 12);
    run(&mut host, "component.update_links", json!({"component": two["component"]}));
    assert_eq!(boxes(&host), mm(&[[40, 0, 0, 52, 2, 2]]));
    assert_eq!(stored_names(&host, &two), ["Block"]);
    assert_eq!(source_names(&host, &two), ["Block"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An exploded view moves a part of a flexible occurrence from where its pose shows it: the hinge
/// driven to 90 degrees turns the arm up to y 10..40, and a view that lifts it 30 mm shows it
/// there at z 85..89, not turned back to the arm as the design was saved (y 8..12, x 0..30).
#[test]
fn an_exploded_view_lifts_a_flexible_occurrences_part_from_its_pose() {
    let dir = scratch("flexible-explode");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "translate": [0, 0, 50], "structure": true}));
    let top = inserted["component"].as_u64().unwrap();
    run(&mut s, "component.link_mode", json!({"component": top, "flexible": true}));
    let arm = placements(&s, component(&s, "arm"), top)[0];
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let up = mm(&[[0, 0, 50, 40, 20, 55], [-2, 10, 55, 2, 40, 59]]);
    assert_eq!(boxes(&s), up);
    run(&mut s, "explode.create", json!({"name": "Lift", "moves": [{"occurrence": arm, "translate": [0, 0, 30]}]}));
    run(&mut s, "explode.show", json!({"view": "Lift"}));
    assert_eq!(boxes(&s), mm(&[[0, 0, 50, 40, 20, 55], [-2, 10, 85, 2, 40, 89]]), "the arm stays turned up");
    // The design as it is shown has each part there too (#32223).
    for (_, path, shown) in s.placed_document().placements() {
        if !path.is_empty() {
            assert_eq!(shown, s.occurrence_placement(&path).unwrap().world, "placement {path:?}");
        }
    }
    run(&mut s, "explode.show", json!({}));
    assert_eq!(boxes(&s), up);

    // Commands read a pick where the view shows the part: a turn about the arm's top turns it on
    // the spot (z 85..89 to 74..104), and an edge is found.
    run(&mut s, "explode.show", json!({"view": "Lift"}));
    run(&mut s, "solid.move", json!({"bodies": ["Arm"], "axis": [1, 0, 0], "origin": [0, 25, 89], "angle": "90 deg"}));
    assert_eq!(boxes(&s), mm(&[[0, 0, 50, 40, 20, 55], [-2, 25, 74, 2, 29, 104]]));
    run(&mut s, "solid.fillet", json!({"body": "Arm", "edges": [[2, 27, 104]], "radius": 1}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two flexible hinges share their parts: the export has a row for the arm and the base of each,
/// and the second arm, posed or not, only once.
#[test]
fn a_motion_export_lists_each_flexible_copy_once() {
    let dir = scratch("export-copies");
    let (mut s, top, _, second) = two_hinges(&dir);
    let (_, joint) = joint_of(&s, top, second);
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 2, "keys": [{"joint": joint, "points": [[0, 0], [2, 30]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Turn", "samples": 3}));
    let last = &e["samples"][2]["positions"];
    let names: Vec<&str> = last.as_array().unwrap().iter().filter_map(|p| p["occurrence"].as_str()).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    // `arm:1` and `base:1` are the first hinge's; the second's are named under it. The posed
    // copies of the arms were listed already, and are not listed again.
    for row in ["base:1", "hinge:2/base:1", "arm:1", "hinge:1/arm:1", "hinge:2/arm:1"] {
        assert_eq!(names.iter().filter(|n| **n == row).count(), 1, "{row}: {names:?}");
    }
    assert_eq!(names.len(), 7, "{names:?}");
}

/// Two placements of a sub-assembly that stand in the same place hold one flexible hinge: each
/// has its own row for the arm, told apart by which placement it is and not by where it stands.
#[test]
fn a_motion_export_lists_coincident_flexible_copies() {
    let dir = scratch("export-coincident");
    let hinge = save_hinge(&dir);
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Unit", "activate": true}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": hinge, "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let unit = s.doc.find_component("Unit").unwrap();
    let placed = s.doc.occurrence_of(unit).unwrap().id;
    run(&mut s, "occurrence.copy", json!({"occurrence": placed, "translate": [0, 0, 0]}));
    let (_, joint) = joint_of(&s, top, first);
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 2, "keys": [{"joint": joint, "points": [[0, 0], [2, 30]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Turn", "samples": 3}));
    let rows = e["samples"][2]["positions"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().filter_map(|p| p["occurrence"].as_str()).collect();
    for row in ["Unit:1", "Unit:2", "Unit:2/hinge:1/arm:1", "Unit:2/hinge:1/base:1"] {
        assert_eq!(names.iter().filter(|n| **n == row).count(), 1, "{row}: {names:?}");
    }
}

/// #32461: an envelope of a component a link keeps is refused before it is made, with the words
/// the check after every command gives. Made first, it was evaluated with the design, which was
/// then put back and evaluated again: seconds of a frozen window on a large assembly.
#[test]
fn an_envelope_of_a_kept_component_is_refused_before_anything_is_evaluated() {
    let dir = scratch("kept-envelope");
    let unit = save_unit(&dir);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}));
    let plate = component(&s, "plate");
    let kind = solidcraft_doc::FeatureKind::BoundingSolid {
        bodies: Vec::new(),
        body_features: Vec::new(),
        contents: true,
        margin: "0".into(),
        margins: None,
        placed: false,
    };
    let default_name = s.doc.unique_name(kind.base_name());
    let (design, undo, recomputed) = (serde_json::to_string(&*s.doc).unwrap(), s.undo.len(), s.model.recomputed);
    for (params, name) in [(json!({"component": plate}), default_name.as_str()), (json!({"component": plate, "name": " Hull ", "margin": 2}), "Hull")]
    {
        let refused = s.execute("solid.bounding_solid", &params).expect_err("plate is the unit's").to_string();
        assert_eq!(
            refused,
            format!(
                "invalid parameters for `solid.bounding_solid`: {name} would be in plate, a component of the linked subassembly unit: \
                 change it in that design (Open Linked Design), or use Break Link (component.break_link) first"
            )
        );
        assert_eq!(s.model.recomputed, recomputed, "{params}: nothing evaluated, on the way in or back");
    }
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), design, "the design is as it was");
    assert_eq!(s.undo.len(), undo);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The warnings of an Update Links reply that say a linked design holds older bodies of a design
/// it links itself.
fn older_nested_notes(reply: &Value) -> Vec<String> {
    reply["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|w| w.contains("holds older bodies"))
        .map(str::to_string)
        .collect()
}

/// A part changed on disk after the subassembly that links it was saved with its bodies: the
/// assembly that links the subassembly takes it as saved, and its Update Links says, every time,
/// that the subassembly holds older bodies of the part, until the subassembly is updated and saved.
#[test]
fn update_links_names_a_nested_part_newer_than_the_linked_subassembly_holds() {
    let dir = scratch("nested-older");
    let (part, sub) = (dir.join("bracket.sc"), dir.join("frame.sc"));
    save_part(&part, [40.0, 20.0, 5.0], "Bracket", "BR-1");
    let mut frame = Session::default();
    run(&mut frame, "solid.box", json!({"length": 40, "width": 2, "height": 2, "corner": [0, 22, 0], "body_name": "Rail"}));
    run(&mut frame, "component.insert_design", json!({"path": part, "structure": true}));
    run(&mut frame, "file.save", json!({"path": sub}));

    let mut top = Session::default();
    run(&mut top, "component.insert_design", json!({"path": sub, "name": "Frame", "structure": true}));
    assert!((volume(&mut top) - 4160.0).abs() < 1e-6, "{}", volume(&mut top));
    let reply = run(&mut top, "component.update_links", json!({}));
    assert!(older_nested_notes(&reply).is_empty(), "{reply}");

    // The part gets thicker; the subassembly is not opened.
    save_part(&part, [40.0, 20.0, 8.0], "Bracket", "BR-1");
    for _ in 0..2 {
        let reply = run(&mut top, "component.update_links", json!({}));
        assert_eq!(reply["unchanged"], json!(["Frame"]), "{reply}");
        let notes = older_nested_notes(&reply);
        assert_eq!(notes.len(), 1, "{reply}");
        assert!(notes[0].starts_with("Frame: ") && notes[0].contains("frame.sc") && notes[0].contains("bracket.sc"), "{reply}");
        assert!((volume(&mut top) - 4160.0).abs() < 1e-6, "the assembly keeps what the subassembly holds: {}", volume(&mut top));
    }

    // The subassembly takes the new part and is saved: the assembly reads it, with nothing to say.
    let mut frame = open(&sub);
    run(&mut frame, "component.update_links", json!({}));
    run(&mut frame, "file.save", json!({}));
    let reply = run(&mut top, "component.update_links", json!({}));
    assert_eq!(reply["updated"], json!(["Frame"]), "{reply}");
    assert!(older_nested_notes(&reply).is_empty(), "{reply}");
    assert!((volume(&mut top) - 6560.0).abs() < 1e-6, "{}", volume(&mut top));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A subassembly saved without its linked bodies reads its part again as it opens: the assembly
/// takes the new part and has no older bodies to name.
#[test]
fn update_links_names_no_older_part_of_a_subassembly_saved_without_linked_bodies() {
    let dir = scratch("nested-left-out");
    let (part, sub) = (dir.join("bracket.sc"), dir.join("frame.sc"));
    save_part(&part, [40.0, 20.0, 5.0], "Bracket", "BR-1");
    let mut frame = Session::default();
    run(&mut frame, "solid.box", json!({"length": 40, "width": 2, "height": 2, "corner": [0, 22, 0], "body_name": "Rail"}));
    run(&mut frame, "component.insert_design", json!({"path": part}));
    run(&mut frame, "file.save", json!({"path": sub, "linked_bodies": false}));

    let mut top = Session::default();
    run(&mut top, "component.insert_design", json!({"path": sub, "name": "Frame"}));
    save_part(&part, [40.0, 20.0, 8.0], "Bracket", "BR-1");
    let reply = run(&mut top, "component.update_links", json!({}));
    assert!(older_nested_notes(&reply).is_empty(), "{reply}");
    assert!((volume(&mut top) - 6560.0).abs() < 1e-6, "{}", volume(&mut top));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part's quantity and part number may be built from its design's parameters. The design that
/// links it has other parameters, so it takes the values: 2 x 500 + 50 = 1050 mm and `CAB-500`,
/// then 2 x 700 + 50 = 1450 mm once the source says 700.
#[test]
fn a_linked_parts_quantity_and_part_number_are_worked_out_with_its_own_designs_parameters() {
    let dir = scratch("part-expressions");
    let unit = dir.join("unit.sc");
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut source, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "document.metadata.set", json!({"values": {"part_number_expression": "'UNIT-' + number(span, 0)"}}));
    run(&mut source, "file.save", json!({"path": unit}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": unit, "structure": true}));
    let listed = |host: &mut Session| {
        let bom = run(host, "assembly.bom", json!({"levels": "all"}));
        let rows = bom["rows"].as_array().unwrap();
        let row = |name: &str| rows.iter().find(|r| r["definition"] == name).unwrap_or_else(|| panic!("{name}: {bom}")).clone();
        let (top, cable) = (row("unit"), row("Cable"));
        (top["part_number"].clone(), cable["part_number"].clone(), cable["quantity"].clone(), cable["quantity_unit"].clone())
    };
    let at_500 = (json!("UNIT-500"), json!("CAB-500"), json!(1050.0), json!("mm"));
    assert_eq!(listed(&mut host), at_500);
    // A parameter of the same name here is another size.
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    assert_eq!(listed(&mut host), at_500);

    run(&mut source, "parameters.change", json!({"name": "span", "expression": "700 mm"}));
    run(&mut source, "file.save", json!({"path": unit}));
    run(&mut host, "component.update_links", json!({}));
    assert_eq!(listed(&mut host), (json!("UNIT-700"), json!("CAB-700"), json!(1450.0), json!("mm")));

    // The link's own value for the parameter is what the part is built with.
    run(&mut host, "component.set_link_parameters", json!({"component": "unit", "parameters": {"span": "900 mm"}}));
    assert_eq!(listed(&mut host), (json!("UNIT-900"), json!("CAB-900"), json!(1850.0), json!("mm")));
}

/// A link made before the values were taken from the source kept the expression, and a parameter
/// of the same name here rebuilt the part number. Update Links takes the source's number: the
/// rebuilt one was never set by hand.
#[test]
fn update_links_replaces_a_part_number_an_old_link_rebuilt_from_this_designs_parameters() {
    let dir = scratch("old-part-expressions");
    let unit = dir.join("unit.sc");
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "document.metadata.set", json!({"values": {"part_number_expression": "'UNIT-' + number(span, 0)"}}));
    run(&mut source, "file.save", json!({"path": unit}));

    let mut host = Session::default();
    let made = run(&mut host, "component.insert_design", json!({"path": unit, "name": "Unit"}));
    let top = made["component"].as_u64().unwrap();
    // As the link was left before: the expression taken along, on the component and the record.
    let expression = json!("'UNIT-' + number(span, 0)");
    let doc = host.doc_mut();
    doc.links.get_mut(&top).unwrap().inherited_metadata.0.insert("part_number_expression".into(), expression.clone());
    doc.components.iter_mut().find(|c| c.id == top).unwrap().metadata.0.insert("part_number_expression".into(), expression);
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    let number = |host: &mut Session| run(host, "component.metadata", json!({"component": top}))["part_number"].clone();
    assert_eq!(number(&mut host), json!("UNIT-3000"), "the old state");

    run(&mut source, "parameters.change", json!({"name": "span", "expression": "700 mm"}));
    run(&mut source, "file.save", json!({"path": unit}));
    let updated = run(&mut host, "component.update_links", json!({}));
    assert_eq!(number(&mut host), json!("UNIT-700"), "{updated}");
    assert!(!updated.to_string().contains("set in this design"), "{updated}");

    // A number set by hand stays.
    run(&mut host, "component.metadata.set", json!({"component": top, "part_number": "MINE-1"}));
    run(&mut source, "parameters.change", json!({"name": "span", "expression": "800 mm"}));
    run(&mut source, "file.save", json!({"path": unit}));
    run(&mut host, "component.update_links", json!({}));
    assert_eq!(number(&mut host), json!("MINE-1"));
}

/// A driven dimension measures the sketch as the link's parameters solve it: 3-4-5 rectangles,
/// 30 x 40 as saved (diagonal 50) and 90 x 40 with the link's `w` (diagonal 98.489).
#[test]
fn a_linked_quantity_reads_driven_dimensions_as_the_links_parameters_solve_them() {
    let dir = scratch("driven-quantity");
    let unit = dir.join("unit.sc");
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "w", "expression": "30 mm"}));
    run(&mut source, "sketch.create", json!({"plane": "XY"}));
    run(&mut source, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]}));
    run(&mut source, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut source, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut source, "sketch.dimension", json!({"entities": ["l2"], "value": "40 mm"}));
    run(&mut source, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "solid.extrude", json!({"distance": "5 mm"}));
    run(&mut source, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "diag"}));
    run(&mut source, "file.save", json!({"path": unit}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": unit, "structure": true, "parameters": {"w": "90 mm"}}));
    let bom = run(&mut host, "assembly.bom", json!({"levels": "all"}));
    let cable = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").unwrap().clone();
    let length = cable["quantity"].as_f64().unwrap_or_else(|| panic!("{bom}"));
    assert!((length - 9700.0_f64.sqrt()).abs() < 1e-3, "{length}");
}

/// A design saved with a link made before the values were taken holds the expressions of the
/// linked design's parts, which this design's parameters work out. The source file has not
/// changed, and Update Links still settles them: 2 x 500 + 50 = 1050 mm and CAB-500.
#[test]
fn opening_settles_the_expressions_of_a_saved_old_link_and_update_links_keeps_them() {
    let dir = scratch("old-saved-link");
    let (unit, saved) = (dir.join("unit.sc"), dir.join("host.sc"));
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut source, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut source, "file.save", json!({"path": unit}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": unit, "structure": true}));
    // As such a link was saved: the expressions on the part, and a parameter of this design.
    let cable = host.doc.components.iter().find(|c| c.name == "Cable").map(|c| c.id).unwrap();
    let doc = host.doc_mut();
    let part = &mut doc.components.iter_mut().find(|c| c.id == cable).unwrap().metadata.0;
    part.insert("bom_quantity".into(), json!("2 * span + 50 mm"));
    part.insert("part_number_expression".into(), json!("'CAB-' + number(span, 0)"));
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    run(&mut host, "file.save", json!({"path": saved}));

    let mut reopened = open(&saved);
    let listed = |s: &mut Session| {
        let bom = run(s, "assembly.bom", json!({"levels": "all"}));
        let row = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").unwrap().clone();
        (row["part_number"].clone(), row["quantity"].clone())
    };
    assert_eq!(listed(&mut reopened), (json!("CAB-500"), json!(1050.0)), "settled as the design opens");
    assert!(!reopened.is_dirty(), "opening is no unsaved change");
    run(&mut reopened, "component.update_links", json!({}));
    assert_eq!(listed(&mut reopened), (json!("CAB-500"), json!(1050.0)));
}

/// When the source file of a saved old link changed on disk, opening keeps the bodies the design
/// was saved with and reports `changed: true` without marking the design dirty. Update Links then
/// brings in the new bodies, settles the expressions from the linked design's parameters, marks
/// the design dirty, and can be undone.
#[test]
fn opening_keeps_changed_old_link_until_update_links_and_allows_undo() {
    let dir = scratch("old-saved-link-changed");
    let (child, parent) = (dir.join("child.sc"), dir.join("parent.sc"));
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut source, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut source, "file.save", json!({"path": child}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": child, "structure": true}));
    let cable = host.doc.components.iter().find(|c| c.name == "Cable").map(|c| c.id).unwrap();
    let part = &mut host.doc_mut().components.iter_mut().find(|c| c.id == cable).unwrap().metadata.0;
    part.insert("bom_quantity".into(), json!("2 * span + 50 mm"));
    part.insert("part_number_expression".into(), json!("'CAB-' + number(span, 0)"));
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    run(&mut host, "file.save", json!({"path": parent, "linked_bodies": true}));

    // Edit and save the linked design: 1 -> 2 bodies, 1000 -> 3000 mm3, span 500 -> 600 mm.
    let mut edited = Session::default();
    run(&mut edited, "parameters.add", json!({"name": "span", "expression": "600 mm"}));
    run(&mut edited, "solid.box", json!({"length": 20, "width": 10, "height": 10}));
    run(&mut edited, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut edited, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut edited, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut edited, "file.save", json!({"path": child}));

    let mut reopened = open(&parent);
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 1, "original saved body is preserved");
    assert!((volume(&mut reopened) - 1000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));
    let links = run(&mut reopened, "component.links", json!({}));
    assert_eq!(links["links"][0]["changed"], json!(true), "{links}");
    assert!(!reopened.is_dirty(), "opening a design with a changed old link stays clean");

    let listed = |s: &mut Session| {
        let bom = run(s, "assembly.bom", json!({"levels": "all"}));
        let row = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").unwrap().clone();
        (row["part_number"].clone(), row["quantity"].clone())
    };
    run(&mut reopened, "component.update_links", json!({}));
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 2, "update_links brings in the new bodies");
    assert!((volume(&mut reopened) - 3000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));
    assert_eq!(listed(&mut reopened), (json!("CAB-600"), json!(1250.0)), "update_links settles the expressions");
    let links = run(&mut reopened, "component.links", json!({}));
    assert_eq!(links["links"][0]["changed"], json!(false), "{links}");
    assert!(reopened.is_dirty(), "update_links marks the design dirty");

    run(&mut reopened, "edit.undo", json!({}));
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 1, "undo restores the saved body");
    assert!((volume(&mut reopened) - 1000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));
    let links = run(&mut reopened, "component.links", json!({}));
    assert_eq!(links["links"][0]["changed"], json!(true), "{links}");
    assert!(!reopened.is_dirty(), "undo returns to the clean opened state");
}

/// With two saved old links, opening settles only the unchanged one silently and leaves the
/// changed sibling with its saved bodies and `changed: true`, while keeping the design clean.
#[test]
fn opening_settles_unchanged_old_link_while_leaving_changed_sibling_untouched() {
    let dir = scratch("old-saved-link-mixed");
    let (part_a, part_b, parent) = (dir.join("part_a.sc"), dir.join("part_b.sc"), dir.join("parent.sc"));

    let mut a = Session::default();
    run(&mut a, "parameters.add", json!({"name": "span", "expression": "400 mm"}));
    run(&mut a, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut a, "component.create", json!({"name": "CableA", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut a, "component.metadata.set", json!({"component": "CableA", "part_number_expression": "'CABA-' + number(span, 0)"}));
    run(&mut a, "file.save", json!({"path": part_a}));

    let mut b = Session::default();
    run(&mut b, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut b, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut b, "component.create", json!({"name": "CableB", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut b, "component.metadata.set", json!({"component": "CableB", "part_number_expression": "'CABB-' + number(span, 0)"}));
    run(&mut b, "file.save", json!({"path": part_b}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": part_a, "name": "LinkA", "structure": true}));
    run(&mut host, "component.insert_design", json!({"path": part_b, "name": "LinkB", "structure": true, "translate": [50, 0, 0]}));
    for (name, expr) in [("CableA", "'CABA-' + number(span, 0)"), ("CableB", "'CABB-' + number(span, 0)")] {
        let id = host.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
        let part = &mut host.doc_mut().components.iter_mut().find(|c| c.id == id).unwrap().metadata.0;
        part.insert("bom_quantity".into(), json!("2 * span + 50 mm"));
        part.insert("part_number_expression".into(), json!(expr));
    }
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    run(&mut host, "file.save", json!({"path": parent, "linked_bodies": true}));

    // Modify only LinkB on disk (1 -> 2 bodies, 1000 -> 3000 mm3); LinkA stays unchanged.
    let mut b_edited = Session::default();
    run(&mut b_edited, "parameters.add", json!({"name": "span", "expression": "600 mm"}));
    run(&mut b_edited, "solid.box", json!({"length": 20, "width": 10, "height": 10}));
    run(&mut b_edited, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut b_edited, "component.create", json!({"name": "CableB", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut b_edited, "component.metadata.set", json!({"component": "CableB", "part_number_expression": "'CABB-' + number(span, 0)"}));
    run(&mut b_edited, "file.save", json!({"path": part_b}));

    let mut reopened = open(&parent);
    assert!(!reopened.is_dirty(), "settling the unchanged link keeps the design clean");
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 2, "LinkB keeps its single saved body");
    assert!((volume(&mut reopened) - 2000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));

    let bom = run(&mut reopened, "assembly.bom", json!({"levels": "all"}));
    let row = |name: &str| {
        let r = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == name).unwrap();
        (r["part_number"].clone(), r["quantity"].clone())
    };
    assert_eq!(row("CableA"), (json!("CABA-400"), json!(850.0)), "unchanged LinkA is settled on open");
    assert_eq!(row("CableB"), (json!("CABB-3000"), json!(6050.0)), "changed LinkB stays untouched on open");

    let links = run(&mut reopened, "component.links", json!({}));
    let changed_of = |name: &str| links["links"].as_array().unwrap().iter().find(|l| l["name"] == name).unwrap()["changed"].clone();
    assert_eq!(changed_of("LinkA"), json!(false), "{links}");
    assert_eq!(changed_of("LinkB"), json!(true), "{links}");
}

/// Replacing the source file (or a nested left-out dependency) between `settle_old_links`'s
/// upfront digest check and `update_links`'s actual read must never silently pull the new geometry
/// into the opened assembly: the saved bodies, unsettled values, and `changed: true` stay intact,
/// while an explicit `component.update_links` still applies the update normally.
#[test]
fn opening_does_not_settle_link_replaced_between_digest_check_and_update_links_reread() {
    let dir = scratch("old-saved-link-toctou");
    let (child, child_v2, parent) = (dir.join("child.sc"), dir.join("child_v2.sc"), dir.join("parent.sc"));

    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "span", "expression": "500 mm"}));
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut source, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut source, "file.save", json!({"path": child}));

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": child, "structure": true}));
    let cable = host.doc.components.iter().find(|c| c.name == "Cable").map(|c| c.id).unwrap();
    let part = &mut host.doc_mut().components.iter_mut().find(|c| c.id == cable).unwrap().metadata.0;
    part.insert("bom_quantity".into(), json!("2 * span + 50 mm"));
    part.insert("part_number_expression".into(), json!("'CAB-' + number(span, 0)"));
    run(&mut host, "parameters.add", json!({"name": "span", "expression": "3000 mm"}));
    run(&mut host, "file.save", json!({"path": parent, "linked_bodies": true}));

    // Build replacement child v2 offline (2 bodies, 3000 mm3, span 600 mm) so disk still holds v1 during settle pre-check.
    let mut edited = Session::default();
    run(&mut edited, "parameters.add", json!({"name": "span", "expression": "600 mm"}));
    run(&mut edited, "solid.box", json!({"length": 20, "width": 10, "height": 10}));
    run(&mut edited, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut edited, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut edited, "component.metadata.set", json!({"component": "Cable", "part_number_expression": "'CAB-' + number(span, 0)"}));
    run(&mut edited, "file.save", json!({"path": child_v2}));
    let v2_bytes = std::fs::read(&child_v2).unwrap();

    let mut reopened = super::with_before_settle_reread(
        {
            let child = child.clone();
            move || std::fs::write(&child, &v2_bytes).unwrap()
        },
        || open(&parent),
    );
    assert_eq!(
        reopened.world_state().unwrap().bodies.len(),
        1,
        "BUG-33952-TOCTOU: settle_old_links must keep saved bodies when source changes between digest check and update_links reread"
    );
    assert!((volume(&mut reopened) - 1000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));
    assert!(!reopened.is_dirty(), "skipping raced settle leaves assembly clean");

    let listed = |s: &mut Session| {
        let bom = run(s, "assembly.bom", json!({"levels": "all"}));
        let row = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").unwrap().clone();
        (row["part_number"].clone(), row["quantity"].clone())
    };
    assert_eq!(listed(&mut reopened), (json!("CAB-3000"), json!(6050.0)), "saved expression stays untouched until Update Links");
    let links = run(&mut reopened, "component.links", json!({}));
    assert_eq!(links["links"][0]["changed"], json!(true), "{links}");

    // Ordinary explicit Update Links still reads and applies v2 normally.
    run(&mut reopened, "component.update_links", json!({}));
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 2);
    assert!((volume(&mut reopened) - 3000.0).abs() < 1e-3, "volume={}", volume(&mut reopened));
    assert_eq!(listed(&mut reopened), (json!("CAB-600"), json!(1250.0)));
    assert!(reopened.is_dirty());

    // Nested left-out dependency replaced between pre-check and nested read also leaves parent untouched.
    let (grand, grand_v2, sub, top) = (dir.join("grand.sc"), dir.join("grand_v2.sc"), dir.join("sub.sc"), dir.join("top.sc"));
    let mut g = Session::default();
    run(&mut g, "parameters.add", json!({"name": "span", "expression": "400 mm"}));
    run(&mut g, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut g, "component.create", json!({"name": "CableNested", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut g, "component.metadata.set", json!({"component": "CableNested", "part_number_expression": "'CABN-' + number(span, 0)"}));
    run(&mut g, "file.save", json!({"path": grand}));

    let mut s_sub = Session::default();
    run(&mut s_sub, "component.insert_design", json!({"path": grand, "structure": true}));
    run(&mut s_sub, "file.save", json!({"path": sub, "linked_bodies": false}));

    let mut s_top = Session::default();
    run(&mut s_top, "component.insert_design", json!({"path": sub, "structure": true}));
    let cid = s_top.doc.components.iter().find(|c| c.name == "CableNested").map(|c| c.id).unwrap();
    let md = &mut s_top.doc_mut().components.iter_mut().find(|c| c.id == cid).unwrap().metadata.0;
    md.insert("bom_quantity".into(), json!("2 * span + 50 mm"));
    md.insert("part_number_expression".into(), json!("'CABN-' + number(span, 0)"));
    run(&mut s_top, "parameters.add", json!({"name": "span", "expression": "2000 mm"}));
    run(&mut s_top, "file.save", json!({"path": top, "linked_bodies": true}));

    let mut g2 = Session::default();
    run(&mut g2, "parameters.add", json!({"name": "span", "expression": "700 mm"}));
    run(&mut g2, "solid.box", json!({"length": 20, "width": 10, "height": 10}));
    run(&mut g2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut g2, "component.create", json!({"name": "CableNested", "virtual": true, "bom_quantity": "2 * span + 50 mm"}));
    run(&mut g2, "component.metadata.set", json!({"component": "CableNested", "part_number_expression": "'CABN-' + number(span, 0)"}));
    run(&mut g2, "file.save", json!({"path": grand_v2}));
    let grand_v2_bytes = std::fs::read(&grand_v2).unwrap();

    let mut reopened_top = super::with_before_settle_reread(
        {
            let grand = grand.clone();
            move || std::fs::write(&grand, &grand_v2_bytes).unwrap()
        },
        || open(&top),
    );
    assert_eq!(
        reopened_top.world_state().unwrap().bodies.len(),
        1,
        "BUG-33952-NESTED-TOCTOU: settle_old_links must not pull changed nested left-out link into parent"
    );
    assert!((volume(&mut reopened_top) - 1000.0).abs() < 1e-3);
    assert!(!reopened_top.is_dirty());
}

/// A part of a test assembly: its component's name, its box (length, width, height), the box's
/// corner and how far along Y each further placement of it goes.
type StepPart = (&'static str, [f64; 3], [f64; 2], &'static [f64]);

/// Write `parts` to `path` as a STEP assembly.
fn export_step_parts(path: &Path, parts: &[StepPart]) {
    let mut source = Session::default();
    for (name, size, at, further) in parts {
        run(
            &mut source,
            "solid.box",
            json!({"length": size[0], "width": size[1], "height": size[2], "corner": [at[0], at[1], 0], "body_name": name}),
        );
        run(&mut source, "component.create", json!({"name": name, "parent": "root", "activate": false}));
        run(&mut source, "component.move_bodies", json!({"bodies": [name], "component": name}));
        for y in *further {
            run(&mut source, "occurrence.copy", json!({"occurrence": format!("{name}:1"), "translate": [0, y, 0]}));
        }
    }
    run(&mut source, "file.export", json!({"path": path}));
}

/// Two test points (12 mm3 each) and two capacitors (8 mm3 each), each pair one part placed twice.
const STEP_V1: &[StepPart] = &[("TP", [2.0, 2.0, 3.0], [0.0, 0.0], &[15.0]), ("C", [4.0, 2.0, 1.0], [20.0, 0.0], &[15.0])];
/// The second test point is another part (9 mm3), and so is the second capacitor (24 mm3).
const STEP_V2: &[StepPart] = &[
    ("TP", [2.0, 2.0, 3.0], [0.0, 0.0], &[]),
    ("TPbig", [3.0, 3.0, 1.0], [0.0, 15.0], &[]),
    ("C", [4.0, 2.0, 1.0], [20.0, 0.0], &[]),
    ("Cbig", [4.0, 3.0, 2.0], [20.0, 15.0], &[]),
];

fn step_v1_boxes() -> Vec<[i64; 6]> {
    mm(&[[0, 0, 0, 2, 2, 3], [0, 15, 0, 2, 17, 3], [20, 0, 0, 24, 2, 1], [20, 15, 0, 24, 17, 1]])
}

fn step_v2_boxes() -> Vec<[i64; 6]> {
    mm(&[[0, 0, 0, 2, 2, 3], [0, 15, 0, 3, 18, 1], [20, 0, 0, 24, 2, 1], [20, 15, 0, 24, 18, 2]])
}

/// The names of the components that are placed, one for each placement, sorted.
fn placed_names(s: &Session) -> Vec<String> {
    let mut names: Vec<String> =
        s.doc.occurrences.iter().filter_map(|o| s.doc.components.iter().find(|c| c.id == o.component)).map(|c| c.name.clone()).collect();
    names.sort();
    names
}

#[test]
fn update_links_keeps_each_step_copy_when_two_repeated_products_exchange_order() {
    let dir = tempfile::tempdir().unwrap();
    let step = dir.path().join("board.step");
    export_step_parts(&step, STEP_V1);
    let mut s = Session::default();
    let top = run(&mut s, "file.insert_step", json!({"path": step, "flatten": false}))["component"].as_u64().unwrap();
    let tp = component(&s, "TP");
    let c = component(&s, "C");
    // Swapping the two copies' transforms leaves the sorted boxes and the list of ids unchanged.
    let copies = |s: &Session, component: u64| {
        s.doc.occurrences.iter().filter(|o| o.component == component && o.parent == top).map(|o| (o.id, o.transform)).collect::<Vec<_>>()
    };
    let pins = copies(&s, tp);
    let capacitors = copies(&s, c);
    assert_eq!((pins.len(), capacitors.len()), (2, 2));
    let mut reversed = STEP_V1.to_vec();
    reversed.reverse();
    for order in [reversed.as_slice(), STEP_V1] {
        export_step_parts(&step, order);
        run(&mut s, "component.update_links", json!({}));
        assert_eq!(boxes(&s), step_v1_boxes());
        assert_eq!(copies(&s, tp), pins);
        assert_eq!(copies(&s, c), capacitors);
    }
}

/// Update Links on a STEP file in which a part placed twice is now placed once, beside a new
/// part, gives what a new insert of the file gives (#37184).
#[test]
fn update_links_drops_the_step_placements_and_parts_the_file_no_longer_has() {
    for flatten in [false, true] {
        let dir = scratch(if flatten { "step-places-flat" } else { "step-places" });
        let step = dir.join("board.step");
        export_step_parts(&step, STEP_V1);
        let mut s = Session::default();
        let comp = run(&mut s, "file.insert_step", json!({"path": step, "flatten": flatten}))["component"].as_u64().unwrap();
        assert_eq!(boxes(&s), step_v1_boxes(), "flatten {flatten}");
        let first = placed_names(&s);
        let kept = (!flatten).then(|| (component(&s, "TP"), component(&s, "C")));
        let kept_places = kept.map(|(tp, c)| (placements(&s, tp, comp)[0], placements(&s, c, comp)[0]));

        export_step_parts(&step, STEP_V2);
        let reply = run(&mut s, "component.update_links", json!({}));
        let mut fresh = Session::default();
        run(&mut fresh, "file.insert_step", json!({"path": step, "flatten": flatten}));
        assert_eq!(boxes(&s), step_v2_boxes(), "flatten {flatten}: {reply}");
        assert_eq!(boxes(&s), boxes(&fresh), "flatten {flatten}: {reply}");
        assert_eq!(placed_names(&s), placed_names(&fresh), "flatten {flatten}: {reply}");
        assert!((volume(&mut s) - 53.0).abs() < 1e-6, "flatten {flatten}: {}", volume(&mut s));
        if let (Some((tp, c)), Some(places)) = (kept, kept_places) {
            assert_eq!((component(&s, "TP"), component(&s, "C")), (tp, c));
            assert_eq!((placements(&s, tp, comp), placements(&s, c, comp)), (vec![places.0], vec![places.1]));
            assert!(reply["warnings"].to_string().contains("no longer has these placements"), "{reply}");
        }

        // Back again: the new parts go, with their components, and the second placements return.
        export_step_parts(&step, STEP_V1);
        let reply = run(&mut s, "component.update_links", json!({}));
        assert_eq!(boxes(&s), step_v1_boxes(), "flatten {flatten}: {reply}");
        assert_eq!(placed_names(&s), first, "flatten {flatten}: {reply}");
        assert!((volume(&mut s) - 40.0).abs() < 1e-6, "flatten {flatten}: {}", volume(&mut s));
        if !flatten {
            assert!(reply["warnings"].to_string().contains("no longer has these parts"), "{reply}");
            assert!(!s.doc.components.iter().any(|c| c.name == "TPbig" || c.name == "Cbig"), "{reply}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A feature on a part the new file still has stays on it through Update Links, and a design
/// that links the part then gets what the part now holds (#37184).
#[test]
fn update_links_keeps_a_feature_on_a_step_part_that_stays() {
    let dir = scratch("step-kept-feature");
    let (step, part, top) = (dir.join("board.step"), dir.join("part.sc"), dir.join("top.sc"));
    export_step_parts(&step, STEP_V1);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    // A 1 x 1 x 3 notch out of the first test point's corner: 9 mm3 of 12 stay in each placement.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 3, "corner": [0, 0, 0], "operation": "cut", "targets": ["TP"]}));
    assert!((volume(&mut s) - 34.0).abs() < 1e-6, "{}", volume(&mut s));
    run(&mut s, "file.save", json!({"path": part}));
    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": part, "structure": true}));
    run(&mut host, "file.save", json!({"path": top}));

    export_step_parts(&step, STEP_V2);
    let reply = run(&mut s, "component.update_links", json!({}));
    assert!((volume(&mut s) - 50.0).abs() < 1e-6, "{} {reply}", volume(&mut s));
    assert_eq!(boxes(&s), step_v2_boxes(), "{reply}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{reply}");
    run(&mut s, "file.save", json!({}));

    let mut host = open(&top);
    let reply = run(&mut host, "component.update_links", json!({}));
    assert_eq!(boxes(&host), step_v2_boxes(), "{reply}");
    assert!((volume(&mut host) - 50.0).abs() < 1e-6, "{} {reply}", volume(&mut host));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body a later feature removes keeps its place in the order the linked file's bodies are
/// read in, so each body left goes to its own part's component on Update Links (#37184).
#[test]
fn update_links_keeps_step_bodies_with_their_parts_after_one_is_removed() {
    let dir = scratch("step-removed-body");
    let step = dir.join("board.step");
    export_step_parts(&step, &[("A", [2.0, 2.0, 3.0], [0.0, 0.0], &[]), ("B", [4.0, 2.0, 1.0], [20.0, 0.0], &[15.0])]);
    let mut s = Session::default();
    let comp = run(&mut s, "file.insert_step", json!({"path": step}))["component"].as_u64().unwrap();
    run(&mut s, "solid.remove", json!({"bodies": ["A"]}));
    let b = component(&s, "B");

    export_step_parts(&step, &[("A", [2.0, 2.0, 3.0], [0.0, 0.0], &[]), ("B", [4.0, 2.0, 2.0], [20.0, 0.0], &[15.0])]);
    let reply = run(&mut s, "component.update_links", json!({}));
    assert_eq!(boxes(&s), mm(&[[20, 0, 0, 24, 2, 2], [20, 15, 0, 24, 17, 2]]), "{reply}");
    assert_eq!((component(&s, "B"), placements(&s, b, comp).len()), (b, 2), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body the linked file no longer has leaves the records of this design's own body of that name,
/// the piece of a suppressed join, alone, for a linked design and a STEP file (#40991).
#[test]
fn update_links_keeps_the_material_of_a_suppressed_join_piece_with_a_vanished_bodys_name() {
    for step in [false, true] {
        let dir = scratch(if step { "vanished-name-step" } else { "vanished-name-design" });
        let file = dir.join(if step { "part.step" } else { "part.sc" });
        let save = |bodies: &[(&str, i32)]| {
            let mut p = Session::default();
            for (name, x) in bodies {
                run(&mut p, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 50, 0], "operation": "new", "body_name": name}));
            }
            run(&mut p, if step { "file.export_step" } else { "file.save" }, json!({"path": file}));
        };
        save(&[("Plate", 0), ("Lug", 20)]);
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "operation": "new", "name": "Bar", "body_name": "Body1"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "name": "Second", "targets": ["Body1"]}),
        );
        run(&mut s, "body.rename", json!({"body": "Body1 (1)", "name": "Lug"}));
        run(&mut s, "material.assign", json!({"bodies": ["Lug"], "material": "Steel"}));
        run(&mut s, "timeline.suppress", json!({"feature": "Second", "suppressed": true}));
        run(&mut s, if step { "file.insert_step" } else { "component.insert_design" }, json!({"path": file}));
        save(&[("Plate", 0)]);
        let reply = run(&mut s, "component.update_links", json!({}));
        assert_eq!(reply["updated"].as_array().map(Vec::len), Some(1), "{reply}");
        run(&mut s, "timeline.suppress", json!({"feature": "Second", "suppressed": false}));
        assert!(s.model.state().bodies.iter().any(|b| b.name == "Lug"), "step {step}");
        assert_eq!(s.doc.materials.get("Lug").map(String::as_str), Some("Steel"), "step {step}: {reply}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A placement the design deleted stays deleted through Update Links, when another part changed
/// and when the file moved the part's placements and added one, and through a second update
/// (#37184).
///
/// "B" is 4 x 2 x 1 at x = 20 and placed along Y. First it is placed at y = 0, 15 and 30, and the
/// second placement is deleted: y = 0 and 30 stay. Where only "A" grows, B stays there. Where the
/// file moves B's box to y = 5 and places it 0, 20, 40 and 60 further on (y = 5, 25, 45, 65), the
/// deleted second placement (25) stays out: the first is at 5, the third at 45 and the new fourth
/// at 65.
#[test]
fn update_links_keeps_a_deleted_step_placement_deleted() {
    let file = |height: f64, y: f64, further: &'static [f64]| -> [StepPart; 3] {
        [("A", [2.0, 2.0, height], [0.0, 0.0], &[]), ("B", [4.0, 2.0, 1.0], [20.0, y], further), ("D", [1.0, 1.0, 1.0], [40.0, 0.0], &[])]
    };
    let design = |height: i64, ys: &[i64]| {
        let mut boxes = vec![[0, 0, 0, 2, 2, height], [40, 0, 0, 41, 1, 1]];
        boxes.extend(ys.iter().map(|y| [20, *y, 0, 24, *y + 2, 1]));
        mm(&boxes)
    };
    let cases: [(&str, f64, &'static [f64], &[i64]); 2] =
        [("step-deleted-place", 0.0, &[15.0, 30.0], &[0, 30]), ("step-deleted-place-moved", 5.0, &[20.0, 40.0, 60.0], &[5, 45, 65])];
    for (label, y, further, ys) in cases {
        let dir = scratch(label);
        let step = dir.join("board.step");
        export_step_parts(&step, &file(3.0, 0.0, &[15.0, 30.0]));
        let mut s = Session::default();
        let comp = run(&mut s, "file.insert_step", json!({"path": step}))["component"].as_u64().unwrap();
        run(&mut s, "component.unlock", json!({"component": comp}));
        run(&mut s, "selection.delete", json!({"occurrences": ["B:2"]}));
        assert_eq!(boxes(&s), design(3, &[0, 30]), "{label}");

        for (height, grown) in [(4, 4.0), (5, 5.0)] {
            export_step_parts(&step, &file(grown, y, further));
            let reply = run(&mut s, "component.update_links", json!({}));
            assert_eq!(boxes(&s), design(height, ys), "{label}: {reply}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Parts whose components the design deleted come back, with their components, while the
/// changed file still has them (#37184).
#[test]
fn update_links_restores_step_parts_after_every_component_was_deleted() {
    let dir = scratch("step-all-deleted");
    let step = dir.join("board.step");
    export_step_parts(&step, STEP_V1);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    run(&mut s, "component.delete", json!({"component": "TP"}));
    run(&mut s, "component.delete", json!({"component": "C"}));
    assert_eq!(boxes(&s), mm(&[]));

    export_step_parts(&step, STEP_V2);
    let reply = run(&mut s, "component.update_links", json!({}));
    let mut fresh = Session::default();
    run(&mut fresh, "file.insert_step", json!({"path": step}));
    assert_eq!(boxes(&s), step_v2_boxes(), "{reply}");
    assert_eq!(placed_names(&s), placed_names(&fresh), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Write an assembly of a 2 x 2 x 3 box "A" at the origin and a 1 x 1 x 1 box "B" at x = 10,
/// the component of `inner` inside the component of `outer`.
fn export_step_nest(path: &Path, outer: &str, inner: &str) {
    let mut source = Session::default();
    for (name, size, x) in [("A", [2, 2, 3], 0), ("B", [1, 1, 1], 10)] {
        run(&mut source, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": [x, 0, 0], "body_name": name}));
    }
    run(&mut source, "component.create", json!({"name": outer, "parent": "root", "activate": false}));
    run(&mut source, "component.create", json!({"name": inner, "parent": outer, "activate": false}));
    for name in [outer, inner] {
        run(&mut source, "component.move_bodies", json!({"bodies": [name], "component": name}));
    }
    run(&mut source, "file.export", json!({"path": path}));
}

/// A file that nests two parts the other way round updates: the old placement goes before the
/// new one is made (#37184).
#[test]
fn update_links_reverses_the_nesting_of_two_step_parts() {
    let dir = scratch("step-nesting");
    let step = dir.join("board.step");
    export_step_nest(&step, "A", "B");
    let mut s = Session::default();
    let comp = run(&mut s, "file.insert_step", json!({"path": step}))["component"].as_u64().unwrap();
    let (a, b) = (component(&s, "A"), component(&s, "B"));

    export_step_nest(&step, "B", "A");
    let reply = run(&mut s, "component.update_links", json!({}));
    assert_eq!(boxes(&s), mm(&[[0, 0, 0, 2, 2, 3], [10, 0, 0, 11, 1, 1]]), "{reply}");
    assert_eq!((component(&s, "A"), component(&s, "B")), (a, b), "{reply}");
    assert_eq!((placements(&s, b, comp).len(), placements(&s, a, b).len()), (1, 1), "{reply}");
    assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == a || o.component == b).count(), 2, "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A placement the user moved to where the file now puts another one is not taken for that one
/// (#37184).
#[test]
fn update_links_does_not_take_a_moved_step_placement_by_its_place() {
    let dir = scratch("step-moved-place");
    let step = dir.join("board.step");
    export_step_parts(&step, &[("P", [2.0, 2.0, 3.0], [0.0, 0.0], &[10.0])]);
    let mut s = Session::default();
    let comp = run(&mut s, "file.insert_step", json!({"path": step}))["component"].as_u64().unwrap();
    run(&mut s, "component.unlock", json!({"component": comp}));
    run(&mut s, "occurrence.move", json!({"occurrence": "P:1", "translate": [0, 20, 0]}));

    export_step_parts(&step, &[("P", [2.0, 2.0, 3.0], [0.0, 0.0], &[20.0])]);
    let reply = run(&mut s, "component.update_links", json!({}));
    let p = component(&s, "P");
    let y: Vec<(&str, i64)> = s
        .doc
        .occurrences
        .iter()
        .filter(|o| o.component == p && o.parent == comp)
        .map(|o| (o.name.as_str(), (o.transform[3][1] * 1e3).round() as i64))
        .collect();
    assert_eq!(y, [("P:1", 20_000), ("P:2", 20_000)], "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part the file no longer has stays placed while the design has a body of its own in it
/// (#37184).
#[test]
fn update_links_keeps_a_removed_step_part_placed_while_it_holds_design_content() {
    let dir = scratch("step-removed-with-content");
    let step = dir.join("board.step");
    let a: StepPart = ("A", [2.0, 2.0, 3.0], [0.0, 0.0], &[]);
    export_step_parts(&step, &[a, ("B", [4.0, 2.0, 1.0], [20.0, 0.0], &[15.0])]);
    let mut s = Session::default();
    let comp = run(&mut s, "file.insert_step", json!({"path": step}))["component"].as_u64().unwrap();
    let b = component(&s, "B");
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    export_step_parts(&step, &[a]);
    let reply = run(&mut s, "component.update_links", json!({}));
    assert_eq!(boxes(&s), mm(&[[0, 0, 0, 2, 2, 3], [40, 0, 0, 41, 1, 1]]), "{reply}");
    assert_eq!(placements(&s, b, comp).len(), 1, "{reply}");
    assert!(reply["warnings"].to_string().contains("components stay"), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `text`, a STEP file, with every instance number raised by `by`: its data lines.
fn step_data_from(text: &str, by: u64) -> String {
    let data = text.split_once("DATA;").and_then(|(_, rest)| rest.rsplit_once("ENDSEC;")).map(|(data, _)| data).unwrap();
    let mut parts = data.split('#');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let end = part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len());
        let (digits, rest) = part.split_at(end);
        out.push('#');
        if !digits.is_empty() {
            out.push_str(&(digits.parse::<u64>().unwrap() + by).to_string());
        }
        out.push_str(rest);
    }
    out
}

/// Write a STEP file of two roots: an assembly holding the part "B" (2 x 2 x `height`, the
/// file's first body) and a lone box.
fn export_step_two_roots(path: &Path, height: f64) {
    export_step_parts(path, &[("B", [2.0, 2.0, height], [0.0, 0.0], &[])]);
    let first = std::fs::read_to_string(path).unwrap();
    let mut other = Session::default();
    run(&mut other, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [10, 0, 0]}));
    run(&mut other, "file.export", json!({"path": path}));
    let second = step_data_from(&std::fs::read_to_string(path).unwrap(), 1_000_000);
    let at = first.rfind("ENDSEC;").unwrap();
    std::fs::write(path, format!("{}{second}{}", &first[..at], &first[at..])).unwrap();
}

/// A selected body of a file with several roots keeps its root's component on Update Links, and
/// no second one is made (#37184).
#[test]
fn update_links_keeps_the_root_component_of_a_selected_step_body() {
    let dir = scratch("step-selected-root");
    let step = dir.join("board.step");
    export_step_two_roots(&step, 3.0);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step, "body_index": 0}));
    assert!((volume(&mut s) - 12.0).abs() < 1e-6, "{}", volume(&mut s));
    let components = |s: &Session| s.doc.components.iter().map(|c| (c.id, c.parent)).collect::<Vec<_>>();
    let (before, placed) = (components(&s), placed_names(&s));

    export_step_two_roots(&step, 4.0);
    let reply = run(&mut s, "component.update_links", json!({}));
    assert!((volume(&mut s) - 16.0).abs() < 1e-6, "{} {reply}", volume(&mut s));
    assert_eq!((components(&s), placed_names(&s)), (before, placed), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #42025: `component.update_links` names each uncarried joint (id, name, linked component, and
/// exact reason) instead of collapsing them into one generic sentence.
#[test]
fn update_links_names_each_uncarried_joint_component_and_reason() {
    use solidcraft_doc::joints::{Joint, JointOrigin};

    let dir = scratch("uncarried-joints-update");
    let (alpha_dir, beta_dir) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha_dir).unwrap();
    std::fs::create_dir_all(&beta_dir).unwrap();
    let alpha_path = save_hinge(&alpha_dir);
    let beta_path = save_hinge(&beta_dir);

    let mut host = Session::default();
    let alpha_comp =
        run(&mut host, "component.insert_design", json!({"path": alpha_path, "name": "Alpha", "flexible": true}))["component"].as_u64().unwrap();
    let beta_comp =
        run(&mut host, "component.insert_design", json!({"path": beta_path, "name": "Beta", "flexible": true}))["component"].as_u64().unwrap();

    // Add two uncarried joints to Alpha while keeping `Hinge` so Alpha stays flexible.
    let mut alpha = open(&alpha_path);
    let alpha_hinge = alpha.doc.assembly.joints[0].clone();
    let both_id = alpha.doc_mut().allocate_id().unwrap();
    let missing_id = alpha.doc_mut().allocate_id().unwrap();
    alpha.doc_mut().assembly.joints.push(Joint {
        id: both_id,
        name: "BothSame".into(),
        a: alpha_hinge.a.clone(),
        b: alpha_hinge.a.clone(),
        ..alpha_hinge.clone()
    });
    alpha.doc_mut().assembly.joints.push(Joint {
        id: missing_id,
        name: "MissingSide".into(),
        a: alpha_hinge.a.clone(),
        b: JointOrigin { occurrence: 999_999, ..alpha_hinge.b.clone() },
        ..alpha_hinge
    });
    run(&mut alpha, "file.save", json!({"path": alpha_path}));

    // Add one uncarried joint (missing side a) to Beta while keeping `Hinge`.
    let mut beta = open(&beta_path);
    let beta_hinge = beta.doc.assembly.joints[0].clone();
    let lost_id = beta.doc_mut().allocate_id().unwrap();
    beta.doc_mut().assembly.joints.push(Joint {
        id: lost_id,
        name: "LostOriginA".into(),
        a: JointOrigin { occurrence: 888_888, ..beta_hinge.a.clone() },
        b: beta_hinge.b.clone(),
        ..beta_hinge
    });
    run(&mut beta, "file.save", json!({"path": beta_path}));

    let updated = run(&mut host, "component.update_links", json!({"components": [alpha_comp, beta_comp]}));
    let warnings: Vec<&str> = updated["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let want_both = format!("Alpha (component {alpha_comp}): joint BothSame (id {both_id}) is not carried: both sides are on what moves as one");
    let want_missing = format!("Alpha (component {alpha_comp}): joint MissingSide (id {missing_id}) is not carried: side b can't be found");
    let want_lost = format!("Beta (component {beta_comp}): joint LostOriginA (id {lost_id}) is not carried: side a can't be found");
    assert!(warnings.contains(&want_both.as_str()), "{warnings:?}");
    assert!(warnings.contains(&want_missing.as_str()), "{warnings:?}");
    assert!(warnings.contains(&want_lost.as_str()), "{warnings:?}");
    assert!(warnings.iter().all(|w| !w.contains("of the linked design's joints are not carried")), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #42025: when the linked design's only joint loses a side, nothing is left to carry and the
/// occurrence turns rigid; Update Links still names the joint. One made rigid before stays quiet.
#[test]
fn update_links_names_the_only_joint_when_it_can_no_longer_be_carried() {
    let dir = scratch("uncarried-only-joint");
    for rigid in [false, true] {
        let dir = dir.join(if rigid { "rigid" } else { "flexible" });
        std::fs::create_dir_all(&dir).unwrap();
        let path = save_hinge(&dir);
        let mut host = Session::default();
        let rig = run(&mut host, "component.insert_design", json!({"path": path, "name": "Rig", "flexible": true}))["component"].as_u64().unwrap();
        assert_eq!(host.doc.assembly.joints.len(), 1);
        if rigid {
            run(&mut host, "component.link_mode", json!({"component": rig, "flexible": false}));
        }

        let mut hinge = open(&path);
        let joint = &mut hinge.doc_mut().assembly.joints[0];
        joint.b.occurrence = 999_999;
        let id = joint.id;
        run(&mut hinge, "file.save", json!({"path": path}));

        let updated = run(&mut host, "component.update_links", json!({"components": [rig]}));
        let said = format!("Rig (component {rig}): joint Hinge (id {id}) is not carried: side b can't be found");
        let lines = updated["warnings"].as_array().into_iter().flatten().filter(|w| w.as_str().is_some_and(|w| w.contains("is not carried")));
        let lines: Vec<&str> = lines.filter_map(Value::as_str).collect();
        assert_eq!(lines, if rigid { vec![] } else { vec![said.as_str()] }, "rigid {rigid}: {updated}");
        assert!(host.doc.assembly.joints.is_empty() && host.doc.links[&rig].tree.as_ref().is_some_and(|tree| tree.flexible.is_empty()));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #42025: `SourceTree::with_joints` and `tree::sync_doc` distinguish a second-place side from a
/// missing side (including when one joint has both problems) and from both sides moving as one.
#[test]
fn source_tree_names_second_place_joint_and_keeps_it_separate_from_not_found() {
    use std::collections::{BTreeMap, BTreeSet};

    use cad_values::Vec3;
    use solidcraft_doc::joints::{Joint, JointKind, JointOrigin, Snap};
    use solidcraft_doc::{Component, DesignLink, Document, IDENTITY, LinkTree, ModelState, Occurrence};

    let occ = |id: u64, component: u64, parent: u64, x: f64, grounded: bool| {
        let mut transform = IDENTITY;
        transform[3][0] = x;
        Occurrence {
            id,
            component,
            parent,
            name: format!("c{component}:{id}"),
            transform,
            base_transform: None,
            grounded,
            bom_type: None,
            expressed_moves: Vec::new(),
        }
    };
    let comp = |id: u64, name: &str, parent: u64| Component { id, name: name.into(), parent, ..Component::default() };
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |top: u64, inside: &[u64]| JointOrigin { occurrence: top, inside: inside.to_vec(), snap: frame() };
    let slider = |id: u64, name: &str, a: JointOrigin, b: JointOrigin| Joint {
        id,
        name: name.into(),
        kind: JointKind::Slider,
        a,
        b,
        values: vec![0.0],
        limits: vec![None],
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        dynamics: Vec::new(),
        reverse: false,
        center_faces: false,
    };

    let mut source_doc = Document {
        components: vec![comp(1, "unit", 0), comp(2, "base", 1), comp(3, "arm", 1), comp(4, "carrier", 1), comp(5, "pin", 4)].into(),
        occurrences: vec![
            occ(10, 1, 0, 100.0, true),
            occ(11, 1, 0, 200.0, true),
            occ(20, 2, 1, 5.0, false),
            occ(21, 3, 1, 5.0, false),
            occ(30, 4, 1, 0.0, false),
            occ(31, 4, 1, 50.0, false),
            occ(40, 5, 4, 1.0, false),
        ],
        next_id: 200,
        ..Document::default()
    };
    source_doc.links.insert(
        1,
        DesignLink {
            path: "unit.sc".into(),
            feature: 0,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(LinkTree {
                occurrences: BTreeMap::from([(1, 20), (2, 21), (3, 30), (4, 31), (5, 40)]),
                fixed: BTreeSet::from([20]),
                flexible: BTreeMap::from([(10, BTreeMap::from([(7, 100), (8, 102)])), (11, BTreeMap::from([(7, 101)]))]),
                ..LinkTree::default()
            }),
        },
    );
    source_doc.assembly.joints = vec![
        slider(100, "J100", side(10, &[20]), side(10, &[21])),
        slider(101, "J101", side(11, &[20]), side(11, &[21])),
        slider(102, "J102", side(10, &[20]), side(10, &[30, 40])),
        slider(103, "SameRigid", side(11, &[20]), side(11, &[30, 40])),
        slider(104, "SecondPin", side(10, &[20]), side(10, &[31, 40])),
        slider(105, "Mixed", side(999, &[]), side(10, &[31, 40])),
    ];

    let source = super::tree::SourceTree::of(&source_doc).with_joints(&source_doc, &ModelState::default());
    assert_eq!(source.joints.len(), 3, "{:?}", source.joints);
    assert_eq!(source.uncarried.len(), 3, "{:?}", source.uncarried);

    let mut host_doc = Document {
        components: vec![comp(100, "Rig", 0)].into(),
        occurrences: vec![occ(300, 100, 0, 0.0, false)],
        next_id: 400,
        ..Document::default()
    };
    host_doc.links.insert(
        100,
        DesignLink {
            path: "rig.sc".into(),
            feature: 200,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(LinkTree { flexible: BTreeMap::from([(300, BTreeMap::new())]), ..LinkTree::default() }),
        },
    );
    let mut warnings = Vec::new();
    super::tree::sync_doc(&mut host_doc, &ModelState::default(), 100, 200, &source, super::tree::Keep::STRUCTURE, None, &mut warnings).unwrap();
    assert_eq!(
        warnings,
        vec![
            "Rig (component 100): joint SameRigid (id 103) is not carried: both sides are on what moves as one",
            "Rig (component 100): joint SecondPin (id 104) is not carried: side b is on a second place of what a flexible occurrence's joints move",
            "Rig (component 100): joint Mixed (id 105) is not carried: side a can't be found; side b is on a second place of what a flexible occurrence's joints move",
        ]
    );
}

#[test]
fn an_unchanged_link_shares_its_components_and_a_moved_part_keeps_both_placements() {
    use super::tree::{Keep, SourceComponent, SourceOccurrence, SourceTree, sync_doc};
    use solidcraft_doc::{Component, DesignLink, Document, IDENTITY, LinkTree, ModelState};

    let part =
        |id, parent, name: &str| SourceComponent { id, parent, name: name.into(), metadata: Default::default(), properties: Default::default() };
    let place = |id, component, parent| SourceOccurrence { id, component, parent, transform: IDENTITY, bom_type: None };
    let mut source = SourceTree {
        components: vec![part(1, 0, "Rail"), part(2, 1, "Pin")],
        occurrences: vec![place(10, 1, 0), place(11, 2, 1), place(12, 2, 1)],
        ..SourceTree::default()
    };
    let mut host =
        Document { components: vec![Component { id: 100, name: "Unit".into(), ..Component::default() }].into(), next_id: 300, ..Document::default() };
    host.links.insert(100, DesignLink { path: "unit.sc".into(), feature: 200, tree: Some(LinkTree::default()), ..DesignLink::default() });
    let update = |d: &mut Document, source: &SourceTree| {
        sync_doc(d, &ModelState::default(), 100, 200, source, Keep::STRUCTURE, None, &mut Vec::new()).unwrap().synced.changed
    };
    assert!(update(&mut host, &source));
    let before = host.components.clone();
    let kept = host.links[&100].tree.clone().unwrap();
    assert!(!update(&mut host, &source));
    assert!(host.components.shared_with(&before));

    source.components.push(part(3, 0, "Plate"));
    source.occurrences.push(place(13, 3, 0));
    source.components[1].parent = 3;
    source.components[1].name = "Dowel".into();
    source.components[1].properties.insert("grade".into(), "A".into());
    source.occurrences[1].parent = 3;
    source.occurrences[2].parent = 3;
    assert!(update(&mut host, &source));
    let now = host.links[&100].tree.as_ref().unwrap();
    assert_eq!(now.components[&2], kept.components[&2]);
    let pin = host.components.iter().find(|c| c.id == kept.components[&2]).unwrap();
    assert_eq!((pin.name.as_str(), pin.parent, pin.properties["grade"].as_str()), ("Dowel", now.components[&3], "A"));
    for id in [11, 12] {
        assert_eq!(now.occurrences[&id], kept.occurrences[&id]);
        let o = host.occurrences.iter().find(|o| o.id == kept.occurrences[&id]).unwrap();
        assert_eq!((o.component, o.parent), (pin.id, pin.parent));
    }
    assert!(!update(&mut host, &source));
}
