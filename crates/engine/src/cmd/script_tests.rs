//! `timeline.export_script` and `timeline.add` (#886): a design's script replays into the same
//! design, and a recorded feature that does not fit the design is refused, changing nothing.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

#[test]
fn secondary_alignment_script_replays_persistent_axis_and_planar_references() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 30)] {
        run(&mut s, "component.activate", json!({"component":"root"}));
        run(&mut s, "component.create", json!({"name":name}));
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]}));
    }
    run(&mut s, "component.activate", json!({"component":"A"}));
    let axis = run(&mut s, "construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[20,0,0]},"name":"Clocking"}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(
        &mut s,
        "joint.create",
        json!({"type":"rigid","name":"Aligned","angle":0,
        "a":{"occurrence":"A:1","face":[10,10,10]},"b":{"occurrence":"B:1","face":[40,10,0]},
        "a_alignment":{"reference":{"type":"construction","feature":axis},"reverse":true}}),
    );
    let t = replay(&script(&mut s));
    assert_eq!(t.doc.assembly.joints[0].a.snap, s.doc.assembly.joints[0].a.snap);
    let st = s.model.state();
    let a = s.doc.find_component("A").unwrap();
    let face = solidcraft_doc::joints::face_name_at(&s.doc, &st, a, cad_values::Vec3::new(20.0, 10.0, 5.0), false).unwrap();
    run(&mut s, "joint.edit", json!({"joint":"Aligned","a_alignment":{"face":face,"reverse":true}}));
    let t = replay(&script(&mut s));
    assert_eq!(t.doc.assembly.joints[0].a.snap, s.doc.assembly.joints[0].a.snap);
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn script(s: &mut Session) -> Value {
    let r = run(s, "timeline.export_script", json!({}));
    // Through text, as a script file carries it.
    serde_json::from_str(&r["script"].to_string()).unwrap()
}

fn replay(script: &Value) -> Session {
    let mut t = Session::default();
    if let Err(e) = t.run_script(script) {
        panic!("replay: {e}\n{script:#}");
    }
    t
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn params(s: &Session) -> Vec<solidcraft_doc::Param> {
    let mut v = s.doc.params.clone();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn errors(s: &Session) -> Vec<(u64, Option<String>)> {
    s.model.results.iter().map(|r| (r.id, r.error.clone())).collect()
}

fn same(a: &mut Session, b: &mut Session) {
    assert_eq!(a.doc.features, b.doc.features, "timeline");
    assert_eq!(params(a), params(b), "parameters");
    assert_eq!(a.doc.marker, b.doc.marker, "marker");
    assert_eq!(a.doc.favorites, b.doc.favorites, "favourites");
    assert_eq!(a.doc.param_comments, b.doc.param_comments, "comments");
    assert_eq!(a.doc.materials, b.doc.materials, "materials");
    assert_eq!(a.doc.user_materials, b.doc.user_materials, "user materials");
    assert_eq!(errors(a), errors(b), "feature results");
    assert_eq!(volume(a), volume(b), "volume");
    assert_eq!(a.doc.components, b.doc.components, "components");
    assert_eq!(a.doc.assembly.joints, b.doc.assembly.joints, "joints");
    assert_eq!(a.doc.occurrences, b.doc.occurrences, "occurrences");
    assert_eq!(a.doc.assembly.origins, b.doc.assembly.origins, "named joint origins");
    assert_eq!(a.doc.assembly.links, b.doc.assembly.links, "motion links");
    assert_eq!(a.doc.parts, b.doc.parts, "standard parts");
    assert_eq!(a.doc.links, b.doc.links, "linked designs");
}

fn commands(script: &Value) -> Vec<&str> {
    script["commands"].as_array().into_iter().flatten().filter_map(|c| c["command"].as_str()).collect()
}

/// A plate from a dimensioned sketch, with a user parameter driving a dimension.
fn plate(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "w", "expression": "40 mm", "comment": "plate width", "favorite": true}));
    run(s, "parameters.add", json!({"name": "count", "expression": "3", "unit": ""}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(s, "sketch.dimension", json!({"entities": ["l2"], "value": "w * 0.75"}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Base", "distance": "10 mm"}));
}

#[test]
fn parameter_group_namespaces_precede_the_parameters_that_drive_a_sketch() {
    let mut s = Session::default();
    let root = run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}));
    run(&mut s, "parameters.group.create", json!({"name":"mounting","parent":root["group"]["id"]}));
    plate(&mut s);
    run(&mut s, "parameters.rename", json!({"name":"w","new_name":"servo.mounting.width"}));
    let sc = script(&mut s);
    assert_eq!(commands(&sc).first(), Some(&"parameters.group.create"));
    let mut t = replay(&sc);
    same(&mut s, &mut t);
    assert_eq!(s.doc.user_parameter_groups, t.doc.user_parameter_groups);
}

#[test]
fn namespaces_added_after_features_and_empty_namespaces_export_cleanly() {
    // 1. Box created first (id 1), then empty namespace added afterward: export omits unused
    //    empty namespace instead of failing on sim_next == 1.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 15, "height": 10}));
    run(&mut s, "parameters.group.create", json!({"name": "unused", "namespace": true}));
    let exported = run(&mut s, "timeline.export_script", json!({}));
    let omitted: Vec<&str> = exported["omitted"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(omitted.contains(&"user parameter groups"), "{omitted:?}");
    let mut t = replay(&serde_json::from_str(&exported["script"].to_string()).unwrap());
    same(&mut s, &mut t);

    // 2. Box created first (id 1), then namespace + nested subgroup + parameter added afterward
    //    and used by a second box: recorded feature IDs are preserved and replay matches.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 15, "height": 10}));
    let root = run(&mut s, "parameters.group.create", json!({"name": "servo", "namespace": true}));
    run(&mut s, "parameters.group.create", json!({"name": "mount", "parent": root["group"]["id"]}));
    run(&mut s, "parameters.add", json!({"name": "servo.mount.span", "expression": "12 mm"}));
    run(&mut s, "solid.box", json!({"length": "servo.mount.span", "width": 8, "height": 6, "corner": [30, 0, 0]}));
    let sc = script(&mut s);
    let mut t = replay(&sc);
    same(&mut s, &mut t);
    assert_eq!(s.doc.user_parameter_groups, t.doc.user_parameter_groups);

    // 3. Dimensioned part created first (ids 1, 2), then namespace created afterward (id 3) and
    //    the earlier sketch's parameter renamed into the namespace: namespace precedes the
    //    parameter with a non-colliding replay id and feature ids 1, 2 are preserved.
    let mut s = Session::default();
    plate(&mut s);
    let root = run(&mut s, "parameters.group.create", json!({"name": "servo", "namespace": true}));
    run(&mut s, "parameters.group.create", json!({"name": "mount", "parent": root["group"]["id"]}));
    run(&mut s, "parameters.rename", json!({"name": "w", "new_name": "servo.mount.width"}));
    let sc = script(&mut s);
    let mut t = replay(&sc);
    same(&mut s, &mut t);
    assert_eq!(s.doc.user_parameter_groups, t.doc.user_parameter_groups);
}

#[test]
fn late_namespace_replay_preserves_component_and_standard_part_allocations() {
    for part in [false, true] {
        let mut s = Session::default();
        plate(&mut s);
        if part {
            run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20,"point":[60,10,5]}));
        } else {
            run(&mut s, "component.create", json!({"name":"Bracket","activate":false,"grounded":false}));
        }
        run(&mut s, "parameters.group.create", json!({"name":"servo","namespace":true}));
        run(&mut s, "parameters.rename", json!({"name":"w","new_name":"servo.width"}));
        run(&mut s, "parameters.group.create", json!({"name":"mount","namespace":true}));
        run(&mut s, "parameters.rename", json!({"name":"count","new_name":"mount.count"}));
        let sc = script(&mut s);
        let mut t = replay(&sc);
        same(&mut s, &mut t);
        assert_eq!(s.doc.user_parameter_groups, t.doc.user_parameter_groups);
    }
}

#[test]
fn a_dimensioned_part_replays_into_the_same_design() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": "2 mm"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 30, 10]], "distance": "1 mm"}));
    let sc = script(&mut s);
    let cmds = commands(&sc);
    assert_eq!(cmds.iter().filter(|c| **c == "timeline.add").count(), 4, "{cmds:?}");
    assert_eq!(cmds.first(), Some(&"parameters.add"), "user parameters come first: {cmds:?}");
    let mut t = replay(&sc);
    same(&mut s, &mut t);
    // Replayed parameters still drive the part.
    run(&mut t, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    same(&mut s, &mut t);
}

#[test]
fn ids_names_suppression_marker_and_failures_survive() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "name": "Gone"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0], "name": "Kept box"}));
    // A gap in the ids, a renamed feature, a suppressed one.
    run(&mut s, "timeline.delete", json!({"features": ["Gone"]}));
    plate(&mut s);
    run(&mut s, "timeline.suppress", json!({"feature": "Kept box", "suppressed": true}));
    // A feature input named by a user parameter that refers back to it.
    let extrude = s.doc.features.last().unwrap().clone();
    let depth = extrude.param_names.first().cloned().unwrap();
    run(&mut s, "parameters.add", json!({"name": "twice_depth", "expression": format!("{depth} * 2")}));
    run(&mut s, "parameters.comment", json!({"name": depth, "comment": "plate depth"}));
    run(&mut s, "parameters.favorite", json!({"name": depth}));
    // A fillet that a parameter change makes impossible (a radius below zero) fails, and the
    // design keeps it. (A convex round wider than its faces is built now, by subtraction.)
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "1 mm"}));
    // Pick only the plate's edge, clear of the overlapping box's edge.
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": "r"}));
    let fillet = s.doc.features.last().unwrap().id;
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "-1 mm"}));
    assert!(s.model.result(fillet).and_then(|r| r.error.clone()).is_some(), "the fillet fails");
    run(&mut s, "timeline.rollback", json!({"position": 3}));
    let mut t = replay(&script(&mut s));
    same(&mut s, &mut t);
    // The script up to a feature is the design rolled back to just after it.
    let full = script(&mut s);
    let cmds = full["commands"].as_array().unwrap();
    let cut = cmds.iter().position(|c| c["params"]["feature"]["type"] == "extrude").unwrap();
    let mut part = replay(&json!({"commands": cmds[..=cut].to_vec()}));
    let ids: Vec<u64> = part.doc.features.iter().map(|f| f.id).collect();
    assert_eq!(ids, s.doc.features.iter().map(|f| f.id).take(ids.len()).collect::<Vec<_>>());
    run(&mut s, "timeline.rollback", json!({"position": ids.len()}));
    assert_eq!(volume(&mut part), volume(&mut s));
}

#[test]
fn units_materials_and_rules_come_back() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "material.create", json!({"name": "Test resin", "density_g_cm3": 1.3, "color": "#336699", "opacity": 0.5}));
    run(&mut s, "solid.box", json!({"length": "1 in", "width": "1 in", "height": "1 in", "body_name": "Cube"}));
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Test resin"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "0.8 mm", "active": true}));
    let mut t = replay(&script(&mut s));
    same(&mut s, &mut t);
    assert_eq!(t.doc.units, "in");
    assert_eq!(t.doc.sheet, s.doc.sheet);
    let a = run(&mut s, "inspect.measure", json!({}))["total"].clone();
    let b = run(&mut t, "inspect.measure", json!({}))["total"].clone();
    assert_eq!(a, b, "mass comes from the replayed material");
}

/// A design material's look keeps its surface response (`pbr`), a look with a label no library of
/// the app has (one `library.apply` leaves) replays as its colour and response, and the engineering
/// card comes back. The script used to carry the colour and opacity alone, and its replay stopped
/// at a look with an unknown label.
#[test]
fn a_materials_surface_response_look_name_and_card_come_back() {
    use solidcraft_doc::pbr_appearance::PbrParameters;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(
        &mut s,
        "material.create",
        json!({"name": "Glossy", "density_g_cm3": 2.0, "color": "#805030", "pbr": {"metallic": 0.5, "roughness": 0.4, "dielectric_ior": 1.5}}),
    );
    run(&mut s, "material.create", json!({"name": "Timber", "density_g_cm3": 0.8, "color": "#b47846"}));
    // As `library.apply` leaves a material: its look keeps the label the library entry gave it.
    if let Some(look) = s.doc_mut().user_materials.get_mut(1).and_then(|m| m.appearance.as_mut()) {
        look.name = "Timber tint".into();
        look.pbr = PbrParameters::new(0.0, 0.65, 1.4).ok();
    }
    let card = json!({"schema_version": 1, "designation": "Original synthetic candidate", "family": "other",
        "sources": [{"id": "fixture", "title": "Original invented density", "kind": "illustrative", "license": "MIT"}],
        "properties": [{"source_id": "fixture", "conditions": {"temperature_k": 293.15, "state": "synthetic"}, "data": {"kind": "density", "kg_m3": 700.0}}]});
    run(&mut s, "material.create", json!({"name": "Carded", "density_g_cm3": 0.7, "physical_card": card}));
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Timber"}));
    let exported = run(&mut s, "timeline.export_script", json!({}));
    let t = replay(&serde_json::from_str(&exported["script"].to_string()).unwrap());
    assert_eq!(t.doc.user_materials.len(), 3);
    for (a, b) in s.doc.user_materials.iter().zip(&t.doc.user_materials) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.density, b.density, "{}", a.name);
        assert_eq!(a.physical_card, b.physical_card, "{}", a.name);
        let values = |m: &solidcraft_doc::UserMaterial| m.appearance.as_ref().map(|l| (l.color, l.opacity, l.pbr));
        assert_eq!(values(a), values(b), "{}", a.name);
    }
    assert_eq!(t.doc.materials, s.doc.materials);
    // The one thing a replay cannot give back is a look's label, and the reply says so.
    let omitted: Vec<&str> = exported["omitted"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert_eq!(omitted, ["look name `Timber tint` of material `Timber`"]);
}

#[test]
fn design_properties_come_back_and_odd_keys_are_listed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "document.metadata.set", json!({"values": {"author": "Jane", "description": "two\nlines", "com.acme.tool": {"id": [1, 2]}}}));
    // Keys another tool wrote that the command would refuse.
    s.doc_mut().metadata.0.insert("revision".into(), json!(3));
    s.doc_mut().metadata.0.insert("org.other".into(), json!("text"));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert!(r["omitted"].to_string().contains("(org.other, revision)"), "{r}");
    let t = replay(&script(&mut s));
    assert_eq!(
        serde_json::to_value(&t.doc.metadata).unwrap(),
        json!({"author": "Jane", "description": "two\nlines", "com.acme.tool": {"id": [1, 2]}})
    );
}

#[test]
fn what_the_script_leaves_out_is_listed_and_components_are_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["B"], "color": "#ff0000"}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert!(r["omitted"].to_string().contains("appearances"), "{r}");
    // A component is no longer refused: it exports and replays.
    run(&mut s, "component.create", json!({"name": "Sub"}));
    let script = script(&mut s);
    let steps = commands(&script);
    assert!(steps.contains(&"component.create"), "{steps:?}");
    assert!(steps.contains(&"occurrence.move"), "{steps:?}");
    assert!(steps.contains(&"occurrence.ground"), "{steps:?}");
    let mut t = replay(&script);
    same(&mut s, &mut t);
}

#[test]
fn nested_components_are_still_refused() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Outer", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Inner", "parent": "Outer"}));
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("nested components"), "{e}");
}

/// A surface change made from the root on a sheet of a moved part keeps the points it stored in the
/// sheet's frame through an export and a replay: the replay does not map them again.
#[test]
fn a_surface_change_on_a_moved_sheet_replays_with_its_stored_points() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[120, 5, 0]], "distance": 5}));
    let mut t = replay(&script(&mut s));
    same(&mut s, &mut t);
    assert!(errors(&t).iter().all(|(_, e)| e.is_none()), "{:?}", errors(&t));
    let area = |s: &mut Session| run(s, "inspect.measure", json!({"body": "Sheet"}))["total"]["area_mm2"].as_f64();
    assert_eq!(area(&mut s), area(&mut t));
}

/// A Surface Offset made with corners extended (the new default, #32027) keeps them through a
/// command script: the step says `"corners": "extended"`, and the replay joins the block's top
/// and side by +5 into one sheet of (105 + 25) · 60 = 7800 mm², not apart's 7200.
#[test]
fn a_surface_offset_keeps_its_extended_corners_through_a_script() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Block"}));
    run(&mut s, "surface.offset", json!({"faces": [[50, 30, 20], [100, 30, 10]], "distance": 5, "body": "Block", "body_name": "Joined"}));
    let script = script(&mut s);
    assert!(script.to_string().contains(r#""corners":"extended""#), "{script:#}");
    let mut t = replay(&script);
    let area = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Joined"]}))["total"]["area_mm2"].as_f64().unwrap();
    assert!((area(&mut t) - 7800.0).abs() < 1e-9, "{}", area(&mut t));
}

#[test]
fn placement_order_survives_rebuild_and_is_reported_once_when_exporting_a_script() {
    use solidcraft_doc::placement_order::Order;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    for name in ["Washer", "Bolt"] {
        run(&mut s, "component.create", json!({"name":name,"activate":false}));
    }
    let baseline = run(&mut s, "timeline.export_script", json!({}));
    let report = |r: &Value| r["omitted"].as_array().unwrap().iter().filter(|v| v.as_str() == Some("Browser folders and order")).count();
    assert_eq!(report(&baseline), 0);
    run(&mut s, "browser.name_order", json!({"path":[],"direction":"ascending"}));
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(s.visibility.placement_orders.get(&[]), Order::Ascending);
    let exported = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(report(&exported), 1);
    assert_eq!(exported["script"]["commands"], baseline["script"]["commands"]);
    assert_eq!(s.visibility.placement_orders.get(&[]), Order::Ascending);
    let saved = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).into_owned();
    let (_, omitted) = super::script::script_steps(&saved, &Default::default(), &|_| true, None).unwrap();
    assert_eq!(omitted.iter().filter(|v| v.as_str() == "Browser folders and order").count(), 1);
    let opened = Session::new(saved);
    assert_eq!(opened.visibility.placement_orders.get(&[]), Order::Ascending);
    let mut rebuilt = replay(&exported["script"]);
    assert!(rebuilt.visibility.placement_orders.is_empty());
    same(&mut s, &mut rebuilt);
    run(&mut s, "browser.name_order", json!({"path":[],"direction":"manual"}));
    assert_eq!(report(&run(&mut s, "timeline.export_script", json!({}))), 0);
}

#[test]
fn export_reports_kept_measurements_alongside_mass_and_contact_properties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Block"}));
    run(&mut s, "body.mass", json!({"body": "Block", "mass": 0.25}));
    run(&mut s, "material.contact", json!({"material": "Steel", "static_friction": 0.8, "dynamic_friction": 0.6}));
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Block"}]}));
    let before = s.doc.clone();
    let export = run(&mut s, "timeline.export_script", json!({}));
    for what in ["masses given to bodies (body.mass)", "material contact properties (material.contact)", "kept measurements (measurement.add)"] {
        assert!(export["omitted"].as_array().unwrap().iter().any(|entry| entry == what), "{export}");
    }
    assert_eq!(s.doc, before);
    assert!(replay(&export["script"]).doc.measurements.is_empty());
}

#[test]
fn omitted_print_faces_are_reported_without_changing_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Block"}));
    assert_eq!(run(&mut s, "timeline.export_script", json!({}))["omitted"], json!([]));

    run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 0]}));
    let before = (*s.doc).clone();
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!(["print-face assignments (body.print_face)"]));
    assert_eq!(*s.doc, before, "export must keep the saved print-face assignment");
    let mut t = replay(&r["script"]);
    assert!(t.doc.print_faces.is_empty(), "the reported omission matches the replay");
    same(&mut s, &mut t);

    run(&mut s, "body.print_face", json!({"body": "Block"}));
    assert_eq!(run(&mut s, "timeline.export_script", json!({}))["omitted"], json!([]));
}

/// A design with a configuration table: a parameter, a suppression and a material column,
/// two rows, a rule, and the second row active (#15441).
fn configured(s: &mut Session) {
    plate(s);
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Tab"}));
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Boss"}));
    let boss = s.doc.features.last().unwrap().name.clone();
    run(s, "material.create", json!({"name": "Test resin", "density_g_cm3": 1.3}));
    run(s, "config.configure", json!({"params": ["w"], "features": [boss.clone()], "materials": ["Tab"]}));
    let mut values = serde_json::Map::new();
    values.insert("param:w".into(), json!("60 mm"));
    values.insert(format!("suppress:{boss}"), json!("true"));
    values.insert("material:Tab".into(), json!("Test resin"));
    run(s, "config.row", json!({"name": "Wide", "values": values}));
    let rule = json!({"id": "span", "name": "Width range", "condition": {"type": "always"},
        "effect": {"type": "parameter_range", "parameter": "w", "minimum": "10 mm", "maximum": "100 mm"}});
    run(s, "config.rule", json!({"rules": [rule]}));
    run(s, "config.activate", json!({"row": "Wide"}));
}

/// A table by what a replay keeps: row ids are new, everything else is the same.
fn table(s: &Session) -> (Vec<solidcraft_doc::config::Column>, Vec<(String, Vec<String>)>, Vec<solidcraft_doc::config::ConfigRule>, Option<String>) {
    let t = &s.doc.configs;
    (t.columns.clone(), t.rows.iter().map(|r| (r.name.clone(), r.cells.clone())).collect(), t.rules.clone(), t.active.clone())
}

#[test]
fn a_configuration_table_comes_back() {
    let mut s = Session::default();
    configured(&mut s);
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!([]), "{r}");
    let mut t = replay(&r["script"]);
    assert_eq!(table(&t), table(&s));
    assert!(t.doc.configuration_matches(), "the active row still describes the design");
    same(&mut s, &mut t);
    // The replayed rows switch the design as the originals do.
    run(&mut s, "config.activate", json!({"row": "Default"}));
    run(&mut t, "config.activate", json!({"row": "Default"}));
    same(&mut s, &mut t);
}

#[test]
fn a_design_that_moved_off_its_active_row_keeps_the_table_and_reports_the_row() {
    let mut s = Session::default();
    configured(&mut s);
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "45 mm"}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!(["the active configuration (the design no longer matches its row)"]), "{r}");
    let mut t = replay(&r["script"]);
    let (theirs, mut ours) = (table(&t), table(&s));
    // The replay has no active row; everything else in the table is the same.
    assert_eq!(theirs.3, None);
    ours.3 = None;
    assert_eq!(theirs, ours);
    same(&mut s, &mut t);
}

/// What no script step makes is named in `omitted`, not dropped without a word.
#[test]
fn what_no_step_makes_is_listed_as_left_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "drawing.create", json!({}));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "note.add", json!({"text": "deburr", "anchor": [0, 0, 10]}));
    // a weld must be placed: on a T joint of its own, clear of the box
    let weld = crate::tests::tee_weld(&mut s, 1, json!({}));
    run(&mut s, "weld.create", weld);
    run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}));
    run(&mut s, "body.collision", json!({"body": "Body1", "shape": "box"}));
    run(&mut s, "material.contact", json!({"material": "Steel", "static_friction": 0.8, "dynamic_friction": 0.6}));
    run(&mut s, "body.edge_lines", json!({"body": "Body1", "show": false}));
    let mut camera = solidcraft_viewport::Camera::default();
    camera.set_view(solidcraft_viewport::StandardView::Right);
    run(&mut s, "view.frame", json!({"set": "front", "camera": camera}));
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20}));
    // Stored data that no command here makes.
    s.doc_mut().named_selections.push(solidcraft_doc::NamedSelection { name: "Top".into(), items: Vec::new(), generated: false });
    s.doc_mut().plane_extents.insert(1, [0.0, 0.0, 10.0, 10.0]);
    s.doc_mut().plugin_data.insert("acme.tool/state.json".into(), Vec::from(*b"{}").into());
    s.doc_mut().bend_notes.push(solidcraft_doc::bend_notes::BendNote {
        id: solidcraft_doc::ids::ObjectId::numbered(90),
        component: 0,
        face: solidcraft_doc::model_ref::ModelFace { body: "Body1".into(), origin_feature: 1, name: "F1:+z".into(), path: Vec::new() },
        plane: None,
        at: None,
        hidden: false,
    });
    s.doc_mut().plugin_screens.insert(
        "acme.screen".into(),
        solidcraft_doc::config::ConfigFaceTarget {
            body: "Body1".into(),
            origin_feature: 1,
            name: "F1:+z".into(),
            point: cad_values::Vec3::new(0.0, 0.0, 10.0),
            certificate: None,
        },
    );
    s.doc_mut().file_materials.insert("Body1".into(), "Steel".into());
    let r = run(&mut s, "timeline.export_script", json!({}));
    let omitted = r["omitted"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>();
    for what in [
        "drawings",
        "notes (note.add)",
        "model annotations",
        "welds",
        "named selections",
        "spur gear settings (gear.edit)",
        "collision shapes",
        "material contact properties (material.contact)",
        "edge display of bodies (body.edge_lines, body.triangle_edges)",
        "construction plane sizes",
        "the design's Front and Top",
        "plugin data",
        "bend notes (sheet.bend_notes.add)",
        "live-canvas plugin screens (plugin.screen)",
        "materials the imported files gave their bodies",
    ] {
        assert!(omitted.contains(&what), "`{what}` is not listed: {r}");
    }
}

/// Each setting alone warrants its own warning, even with no welds or contact sets.
#[test]
fn what_no_step_makes_is_listed_as_left_out_for_parts_and_joints() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Arm", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Bar"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "cylindrical", "name": "Pivot",
            "a": {"occurrence": "Base:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}},
            "b": {"occurrence": "Arm:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}}}),
    );
    assert_eq!(run(&mut s, "timeline.export_script", json!({}))["omitted"], json!([]));
    for (command, params, what) in [
        ("appearance.identification_color", json!({"body": "Block", "color": "#ff0000"}), "identification colours"),
        ("body.visual_style", json!({"body": "Block", "style": "wireframe"}), "body visual styles"),
        ("body.mass", json!({"body": "Block", "include": false}), "bodies excluded from mass"),
        ("body.mass", json!({"body": "Block", "mass": 0.25}), "masses given to bodies"),
        ("component.physical_override", json!({"component": "Arm", "mass": 2.5}), "component mass overrides"),
        ("joint.dynamics", json!({"joint": "Pivot", "index": 1, "damping": 0.5}), "joint dynamics"),
        ("parameters.name_joint_value", json!({"joint": "Pivot", "name": "lift"}), "names of joint values"),
        ("occurrence.bom_type", json!({"occurrence": "Arm:1", "bom_type": "reference"}), "BOM types of placed parts"),
        ("assembly.bom.item.set", json!({"row": 1, "item": 7, "locked": true}), "saved BOM item numbers"),
        ("assembly.intended_contact.add", json!({"a": "Base:1", "b": "Arm:1", "reason": "bearing"}), "intended contacts"),
        ("component.mirror", json!({"components": ["Arm"], "plane": "YZ", "follow": true}), "links from mirrored parts to their sources"),
        ("design_notes.record", json!({"on": true}), "design notes"),
        ("weld.standard", json!({"standard": "aws_a2_4_2020"}), "weld standard"),
        ("weld.symbol.look", json!({"look": {"line_width": 2}}), "weld symbol appearance"),
    ] {
        run(&mut s, command, params);
        let r = run(&mut s, "timeline.export_script", json!({}));
        assert_eq!(r["omitted"], json!([format!("{what} ({command})")]), "{command}");
        run(&mut s, "edit.undo", json!({}));
    }
    // A one-time mirror needs only the copy and its placement.
    run(&mut s, "component.mirror", json!({"components": ["Arm"], "plane": "YZ", "follow": false}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert!(commands(&r["script"]).contains(&"occurrence.copy"));
    assert_eq!(r["omitted"], json!([]));
}

/// The script can't name a joint's value, so a design where something reads such a name is refused,
/// naming it: a replay would stop at what reads it. A name nothing reads is only left out.
#[test]
fn a_design_that_reads_a_joint_value_by_its_name_is_refused_by_that_name() {
    let mut s = Session::default();
    for (name, x) in [("Base", 0), ("Arm", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Rail",
            "a": {"occurrence": "Base:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}},
            "b": {"occurrence": "Arm:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}}}),
    );
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "lift"}));
    let listed = json!(["names of joint values (parameters.name_joint_value)"]);
    assert_eq!(run(&mut s, "timeline.export_script", json!({}))["omitted"], listed);
    for (command, params) in [
        ("solid.box", json!({"length": 5, "width": 5, "height": "lift + 5 mm", "corner": [100, 0, 0]})),
        ("parameters.add", json!({"name": "twice", "expression": "2 * lift"})),
    ] {
        run(&mut s, command, params);
        let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
        assert!(e.contains("not supported yet") && e.contains("a joint's value by its name (`lift`, used by "), "{command}: {e}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "timeline.export_script", json!({}))["omitted"], listed, "{command}, undone");
    }
}

/// The script leaves a joint value's name out, so it sets no comment or favourite on it either.
#[test]
fn a_joint_values_comment_and_favourite_are_left_out_with_its_name() {
    let mut s = Session::default();
    for (name, x) in [("Base", 0), ("Arm", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Rail",
            "a": {"occurrence": "Base:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}},
            "b": {"occurrence": "Arm:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}}}),
    );
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Rail", "name": "lift"}));
    run(&mut s, "parameters.comment", json!({"name": "lift", "comment": "how high"}));
    run(&mut s, "parameters.favorite", json!({"name": "lift", "favorite": true}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    let made = commands(&r["script"]);
    assert!(!made.contains(&"parameters.comment") && !made.contains(&"parameters.favorite"), "{made:?}");
}

/// The export leaves the whole table out and says why, and the rest of the script replays
/// without it (#15441).
fn left_out(s: &mut Session, reason: &str) {
    let r = run(s, "timeline.export_script", json!({}));
    let omitted = r["omitted"].to_string();
    assert!(omitted.contains("configurations (") && omitted.contains(reason), "{r}");
    let t = replay(&r["script"]);
    assert!(t.doc.configs.is_empty(), "the table is left out whole");
}

/// A text parameter the export leaves out (it reads a parameter the script does not create) is no
/// column for the replay to configure: the table is left out whole, as for any such column.
#[test]
fn a_column_for_a_text_parameter_the_script_leaves_out_leaves_the_table_out() {
    let mut s = Session::default();
    plate(&mut s);
    s.doc_mut().text_params.push(solidcraft_doc::text_params::TextParam {
        name: "Full".into(),
        text: "'x' + number(ghost, 0)".into(),
        comment: String::new(),
        built: true,
    });
    run(&mut s, "config.configure", json!({"params": ["Full"]}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    let omitted = r["omitted"].to_string();
    assert!(omitted.contains("text parameters built from a parameter the script does not create (Full)"), "{r}");
    assert!(omitted.contains("configurations (") && omitted.contains("parameter `Full`"), "{r}");
    let t = replay(&r["script"]);
    assert!(t.doc.configs.is_empty(), "the table is left out whole");
}

/// Text parameters replay as `parameters.add` steps: their text (quoted, built from a number and
/// another text), comment and favourite, the sketch text that reads one, and a configuration
/// column that sets one. A favourite text parameter used to break the replay at its
/// `parameters.favorite` step ("unknown parameter"), and a column for one left the table out.
#[test]
fn text_parameters_replay() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "parameters.add", json!({"name": "Label", "expression": "TAG-1", "unit": "text", "comment": "tag", "favorite": true}));
    run(&mut s, "parameters.add", json!({"name": "Quoted", "expression": "' spaced '", "unit": "text"}));
    run(&mut s, "parameters.add", json!({"name": "Full", "expression": "Label + '-' + number(w, 0)", "unit": "text"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Words"}));
    run(&mut s, "sketch.text", json!({"text_expression": "Full", "at": [0, 0], "height": "5 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "config.configure", json!({"params": ["Label"]}));
    run(&mut s, "config.row", json!({"name": "A", "values": {"param:Label": "TAG-2"}}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!([]), "{r}");
    let mut t = replay(&r["script"]);
    assert_eq!(t.doc.text_params, s.doc.text_params);
    assert_eq!(t.doc.favorites, s.doc.favorites);
    assert_eq!(t.doc.features, s.doc.features);
    assert_eq!(t.doc.configs.columns, s.doc.configs.columns);
    assert_eq!(t.doc.configs.rows.iter().map(|r| &r.name).collect::<Vec<_>>(), s.doc.configs.rows.iter().map(|r| &r.name).collect::<Vec<_>>());
    run(&mut t, "config.activate", json!({"row": "A"}));
    run(&mut s, "config.activate", json!({"row": "A"}));
    assert_eq!(t.doc.text_params, s.doc.text_params);
    assert_eq!(t.doc.features, s.doc.features);
}

/// Replays `s`'s script and checks that nothing was left out and the parameters came back.
#[track_caller]
fn replays_its_parameters(s: &mut Session) {
    let r = run(s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!([]), "{r}");
    let t = replay(&r["script"]);
    assert_eq!(t.doc.text_params, s.doc.text_params);
    assert_eq!(t.doc.favorites, s.doc.favorites);
    assert_eq!(t.doc.user_parameter_groups, s.doc.user_parameter_groups);
    assert_eq!(t.doc.features, s.doc.features);
}

#[test]
fn a_text_parameter_in_a_namespace_replays_after_its_namespace() {
    // The namespace holds nothing but the text parameter.
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "parameters.group.create", json!({"name": "Board", "namespace": true}));
    run(&mut s, "parameters.add", json!({"name": "Board.tag", "expression": "A-1", "unit": "text", "favorite": true}));
    replays_its_parameters(&mut s);

    // It holds a number and a built text that reads it, and a sketch text reads that one.
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "parameters.group.create", json!({"name": "Board", "namespace": true}));
    run(&mut s, "parameters.add", json!({"name": "Board.pins", "expression": "8", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "Board.tag", "expression": "'P' + number(Board.pins, 0)", "unit": "text"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Words"}));
    run(&mut s, "sketch.text", json!({"text_expression": "Board.tag", "at": [0, 0], "height": "5 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    replays_its_parameters(&mut s);
}

#[test]
fn a_body_column_whose_body_is_not_there_leaves_the_table_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Tab"}));
    let tab = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "config.configure", json!({"materials": ["Tab"]}));
    // The feature that makes `Tab` is suppressed, so a replay builds no `Tab` to put a column on.
    run(&mut s, "timeline.suppress", json!({"feature": tab, "suppressed": true}));
    left_out(&mut s, "body `Tab`");
}

#[test]
fn a_row_the_rules_refuse_leaves_the_table_out() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "parameters.add", json!({"name": "cap", "expression": "100 mm"}));
    run(&mut s, "config.configure", json!({"params": ["w"]}));
    run(&mut s, "config.row", json!({"name": "Wide", "values": {"param:w": "60 mm"}}));
    let rule = json!({"id": "span", "name": "Width range", "condition": {"type": "always"},
        "effect": {"type": "parameter_range", "parameter": "w", "minimum": "10 mm", "maximum": "cap"}});
    run(&mut s, "config.rule", json!({"rules": [rule]}));
    // Lowering the cap leaves the stored row outside the range; `config.rule` would refuse it.
    run(&mut s, "parameters.change", json!({"name": "cap", "expression": "50 mm"}));
    left_out(&mut s, "row `Wide`");
}

#[test]
fn a_recorded_feature_that_does_not_fit_is_refused_and_changes_nothing() {
    let mut s = Session::default();
    plate(&mut s);
    let sc = script(&mut s);
    let sketch = sc["commands"].as_array().unwrap().iter().find(|c| c["params"]["feature"]["type"] == "sketch").unwrap()["params"].clone();
    let extrude = sc["commands"].as_array().unwrap().iter().find(|c| c["params"]["feature"]["type"] == "extrude").unwrap()["params"].clone();
    let before = (*s.doc).clone();
    let with = |base: &Value, path: &[&str], v: Value| {
        let mut p = base.clone();
        let mut at = &mut p;
        for k in &path[..path.len() - 1] {
            at = &mut at[*k];
        }
        at[path[path.len() - 1]] = v;
        p
    };
    let refused = [
        ("id taken", with(&extrude, &["feature", "name"], json!("Other"))),
        ("id out of range", with(&with(&extrude, &["feature", "id"], json!(1u64 << 60)), &["feature", "name"], json!("X"))),
        ("parameter taken", with(&with(&sketch, &["feature", "id"], json!(0)), &["feature", "name"], json!("S2"))),
        (
            "bad parameter name",
            with(
                &json!({"feature": {"type": "box", "length": "1", "width": "1", "height": "1"}}),
                &["params"],
                json!([{"name": "1x", "expression": "1"}]),
            ),
        ),
        (
            "unknown unit",
            with(
                &json!({"feature": {"type": "box", "length": "1", "width": "1", "height": "1"}}),
                &["params"],
                json!([{"name": "q", "expression": "1", "unit": "parsec"}]),
            ),
        ),
        ("bad input names", with(&extrude, &["feature", "param_names"], json!([1, 2]))),
        ("unknown type", json!({"feature": {"type": "warp_drive"}})),
        ("huge number", json!({"feature": {"type": "box", "length": "1", "width": "1", "height": "1", "corner": [1e300, 0, 0]}})),
        ("unknown component", json!({"feature": {"type": "box", "length": "1", "width": "1", "height": "1", "component": 9}})),
        ("not an object", json!({"feature": [1, 2, 3]})),
    ];
    for (what, p) in refused {
        assert!(s.execute("timeline.add", &p).is_err(), "{what}: {p}");
        assert_eq!(*s.doc, before, "{what}: nothing changed");
    }
    // A hand-written step needs only the feature's own fields.
    let r = run(&mut s, "timeline.add", json!({"feature": {"type": "box", "length": "5", "width": "5", "height": "5", "corner": [100, 0, 0]}}));
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(r["name"], "Box1");
    assert!(s.doc.feature(r["feature"].as_u64().unwrap()).is_some_and(|f| !f.param_names.is_empty()), "its inputs get parameter names");
}

/// #10748: `timeline.inspect` reports a feature's design variant name in `type` and display name
/// in `type_name`; `timeline.add` accepts `timeline.inspect` results and inspect type names.
#[test]
fn timeline_add_accepts_inspect_result_and_type_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Block"}));
    let mut inspected = run(&mut s, "timeline.inspect", json!({"feature": "Block"}));
    assert_eq!(inspected["type"], "box", "inspect type is the design file variant name");
    assert_eq!(inspected["type_name"], "BoxFeature", "inspect type_name is the display type");

    // 1. timeline.add accepts the full inspected object directly in a new session
    let mut s2 = Session::default();
    let added = run(&mut s2, "timeline.add", json!({"feature": inspected.clone()}));
    assert!(added["error"].is_null(), "{added}");
    assert_eq!(s2.doc.features.len(), 1);

    // 2. timeline.add with id 0 allocates a new id in the current session
    inspected["id"] = json!(0);
    let added2 = run(&mut s, "timeline.add", json!({"feature": inspected}));
    assert!(added2["error"].is_null(), "{added2}");
    assert_eq!(s.doc.features.len(), 2);

    // 3. timeline.add accepts the inspect type name (e.g. BoxFeature, HoleFeature)
    let added_by_type_name =
        run(&mut s, "timeline.add", json!({"feature": {"type": "BoxFeature", "length": "5", "width": "5", "height": "5", "corner": [50, 0, 0]}}));
    assert!(added_by_type_name["error"].is_null(), "{added_by_type_name}");
}

/// `timeline.inspect` gives a hole's face names and a fillet's edge names in `pick_names`
/// (#32268). A hole has a field of its own named `references`, so the new key has another name,
/// and `timeline.add` still builds both from their inspect results.
#[test]
fn timeline_add_builds_a_hole_and_a_fillet_from_inspect_results_with_pick_names() {
    let block = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    };
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 4, "name": "Bore"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
    let bore = run(&mut s, "timeline.inspect", json!({"feature": "Bore"}));
    let round = run(&mut s, "timeline.inspect", json!({"feature": "Round"}));
    assert!(bore["pick_names"]["face_names"].is_array() && round["pick_names"]["edge_names"].is_array(), "{bore}\n{round}");

    let mut t = Session::default();
    block(&mut t);
    for inspected in [bore, round] {
        let added = run(&mut t, "timeline.add", json!({"feature": inspected}));
        assert!(added["error"].is_null(), "{added}");
    }
    assert_eq!(t.doc.features.len(), s.doc.features.len());
    let (a, b) = (volume(&mut s), volume(&mut t));
    assert!((a - b).abs() < 1e-9 * a, "{a} vs {b}");
}

/// #24962: a Form keeps its cage in its own field `definition`, the key `timeline.inspect` nests
/// a feature's fields under. The Form's script step and its `timeline.inspect` result both add it.
#[test]
fn a_form_replays_from_its_script_and_its_inspect_result() {
    let mut s = Session::default();
    run(&mut s, "form.prototype.create", json!({"primitive": "box", "dimensions": [40, 40, 40], "segments": [1, 1, 1]}));
    run(&mut s, "form.prototype.commit", json!({"tolerance": 0.02}));
    assert!(volume(&mut s) > 0.0, "the Form makes a body");
    let sc = script(&mut s);
    let mut t = replay(&sc);
    same(&mut s, &mut t);

    // A Form step without its cage is still refused, and adds nothing.
    let step = sc["commands"].as_array().unwrap().iter().find(|c| c["command"] == "timeline.add").unwrap();
    let mut broken = step["params"]["feature"].clone();
    broken["definition"] = json!({});
    let mut v = Session::default();
    assert!(v.execute("timeline.add", &json!({"feature": broken})).is_err());
    assert!(v.doc.features.is_empty());

    let name = s.doc.features[0].name.clone();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": name}));
    let mut u = Session::default();
    let added = run(&mut u, "timeline.add", json!({"feature": inspected}));
    assert!(added["error"].is_null(), "{added}");
    same(&mut s, &mut u);
}

#[test]
fn the_script_is_written_to_a_file_that_replays() {
    let mut s = Session::default();
    plate(&mut s);
    let dir = std::env::temp_dir().join(format!("solidcraft-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("repro.json");
    let r = run(&mut s, "timeline.export_script", json!({"path": path.to_string_lossy()}));
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let written: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(written, r["script"]);
    let mut t = replay(&written);
    same(&mut s, &mut t);
    assert!(s.execute("timeline.export_script", &json!({"path": 7})).is_err(), "a path is text");
}

#[test]
fn replayed_features_claiming_the_same_body_name_do_not_crash() {
    let mut s = Session::default();
    let boxed = |name: &str, x: f64| json!({"feature": {"type": "box", "name": name, "length": "5", "width": "5", "height": "5", "corner": [x, 0, 0], "body_names": ["Twin"]}});
    run(&mut s, "timeline.add", boxed("A", 0.0));
    let r = s.execute("timeline.add", &boxed("B", 20.0));
    assert!(!matches!(r, Err(crate::EngineError::Internal(..))), "{r:?}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(m["body_count"].as_u64().is_some_and(|n| n >= 1), "{m}");
}

/// #1990: a sketch and the extrude built from it may share a name, as the sample and oracle
/// designs do; the design's script replays into the same design, names included.
#[test]
fn a_design_naming_a_sketch_and_its_extrude_alike_replays() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Block"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5", "name": "Block"}));
    let names = |t: &Session| t.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Block", "Block"]);
    let written = script(&mut s);
    assert_eq!(commands(&written), ["timeline.add", "timeline.add"]);
    let mut t = replay(&written);
    same(&mut s, &mut t);
    assert_eq!(names(&t), ["Block", "Block"], "the replay keeps both names");
    assert_eq!(volume(&mut t), 1000.0);
    // The replay's own script is the same script.
    assert_eq!(script(&mut t), written);
}

/// #1990: `timeline.add` keeps a recorded name another feature has, as `solid.extrude` does.
#[test]
fn a_replayed_feature_keeps_a_name_another_feature_has() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": "5", "width": "5", "height": "5", "name": "Twin"}));
    let r = run(
        &mut s,
        "timeline.add",
        json!({"feature": {"type": "box", "name": "Twin", "length": "5", "width": "5", "height": "5", "corner": [20, 0, 0]}}),
    );
    assert_eq!(r["name"], "Twin");
    assert_eq!(s.doc.features.iter().filter(|f| f.name == "Twin").count(), 2);
    // A blank recorded name still gets a fresh one.
    let r = run(
        &mut s,
        "timeline.add",
        json!({"feature": {"type": "box", "name": " ", "length": "5", "width": "5", "height": "5", "corner": [40, 0, 0]}}),
    );
    assert_eq!(r["name"], "Box1");
}

/// #1134: a script recorded before pattern and mirror seeds and construction planes were
/// keyed by id names them by name; timeline.add resolves the names to ids exactly the way
/// opening a saved design migrates them, and a name that finds no feature keeps id 0, which
/// dangles at evaluation with the same error it always gave.
#[test]
fn add_resolves_legacy_seed_and_plane_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": "5", "width": "5", "height": "5", "name": "Base"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"}));
    let base = s.doc.find_feature("Base").unwrap().id;
    let shelf = s.doc.find_feature("Shelf").unwrap().id;
    let r = run(
        &mut s,
        "timeline.add",
        json!({"feature": {"type": "mirror", "name": "Copied", "features": ["Base"], "plane": {"type": "construction", "name": "Shelf"}}}),
    );
    assert!(r["error"].is_null(), "{r}");
    let kind = serde_json::to_value(&s.doc.find_feature("Copied").unwrap().kind).unwrap();
    assert_eq!(kind["features"], json!([base]), "{kind}");
    assert_eq!(kind["plane"], json!({"type": "construction", "feature": shelf}), "{kind}");
    // A name that finds no feature keeps id 0: the mirror fails at evaluation, as a design
    // migrated with a dangling seed does.
    let r = run(
        &mut s,
        "timeline.add",
        json!({"feature": {"type": "mirror", "name": "Lost", "features": ["Nope"], "plane": {"type": "construction", "name": "Gone"}}}),
    );
    assert!(!r["error"].is_null(), "a dangling seed fails at evaluation: {r}");
    let kind = serde_json::to_value(&s.doc.find_feature("Lost").unwrap().kind).unwrap();
    assert_eq!(kind["features"], json!([0]), "{kind}");
    assert_eq!(kind["plane"], json!({"type": "construction", "feature": 0}), "{kind}");
}

/// A script recorded before the point stored with a To construction point stopped naming a face
/// (#8527) holds a name for that point before the From face's. Replay takes the point's name out,
/// as opening a saved design does, so the From face keeps its own name; a step this build records
/// replays unchanged. A script that says it is of a format before the change (84), or of the
/// change's own format written while it was pending without it (85 with an empty
/// `format_pending`), gets the format's own step instead, and the name is taken out once; one of
/// that format that has the change, or of a later format that still runs other steps (86), has it
/// taken out as a script of this build's has (#34235).
#[test]
fn add_takes_out_the_names_an_older_script_gave_reference_points() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let plate =
        run(&mut s, "solid.box", json!({"corner": [60, 60, 0], "length": 10, "width": 10, "height": 5, "body_name": "Plate"}))["feature"].clone();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 50, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 50, "name": "PY"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "PZ"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "PZ", "name": "End"}));
    let p = json!({"sketch": "Base", "from": [65, 65, 5], "to": {"construct_point": "End"}, "body_name": "Post", "name": "Post"});
    run(&mut s, "solid.extrude", p);
    let names = s.doc.find_feature("Post").unwrap().face_names.clone();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with(&format!("F{plate}:")), "{names:?}");
    let recorded = script(&mut s);
    use solidcraft_doc::format::format_string;
    let (older, own, later) = (format_string(84), format_string(85), format_string(86));
    let (without, with) = (json!([]), json!(["extrude-reference-points-name-no-face"]));
    let cases = [
        (json!(["F2:x0", names[0]]), &names, None, None),
        (json!(names), &names, None, None),
        (json!(["F2:x0", names[0]]), &names, Some(&older), None),
        (json!(["F2:x0", names[0]]), &names, Some(&own), Some(&without)),
        (json!(["F2:x0", names[0]]), &names, Some(&own), Some(&with)),
        (json!(["F2:x0", names[0]]), &names, Some(&later), None),
    ];
    for (old, kept, format, pending) in cases {
        let mut script = recorded.clone();
        if let Some(format) = format {
            script["about"]["format"] = json!(format);
            script["about"].as_object_mut().unwrap().remove("format_pending");
        }
        if let Some(pending) = pending {
            script["about"]["format_pending"] = pending.clone();
        }
        let step = script["commands"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["command"] == "timeline.add" && c["params"]["feature"]["name"] == "Post")
            .unwrap();
        step["params"]["feature"]["face_names"] = old;
        let t = replay(&script);
        let post = t.doc.find_feature("Post").unwrap();
        assert_eq!(&post.face_names, kept, "{format:?} {pending:?}");
        assert!(t.model.result(post.id).is_some_and(|r| r.error.is_none()));
    }
}

#[test]
fn a_3d_sketch_with_dimensions_and_constraints_replays() {
    // #10608: a 3D path whose run is dimensioned by parameter `run`, the rise held along Z.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 60]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    run(&mut s, "sketch.dimension", json!({"entities": [a], "value": "run = 120"}));
    run(&mut s, "sketch.finish", json!({}));
    let mut t = replay(&script(&mut s));
    let sketch = |s: &Session| {
        s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch.clone()),
            _ => None,
        })
    };
    let (was, now) = (sketch(&s).unwrap(), sketch(&t).unwrap());
    assert_eq!(now.wire_constraints, was.wire_constraints);
    assert_eq!(now.wires, was.wires);
    // The parameter still drives the replayed path.
    run(&mut t, "parameters.change", json!({"name": "run", "expression": "150 mm"}));
    let end = sketch(&t).unwrap().wires.iter().find(|w| w.id == a).unwrap().fit[1];
    assert!((end.x - 150.0).abs() < 1e-6, "{end:?}");
}

/// Two components with placements, grounding, a revolute joint with values and
/// limits, and a motion link: the script replays into the same design, ids
/// included (both sessions allocate in the same order).
#[test]
fn an_assembly_with_a_joint_and_a_motion_link_replays() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
    run(&mut s, "component.create", json!({"name": "Arm", "activate": false}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": "Arm:1", "space": "local",
        "to_matrix": [1, 0, 0, 10, 0, 1, 0, 0, 0, 0, 1, 0]}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Pivot",
        "a": {"occurrence": "Base:1", "frame": {"origin": [10, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}},
        "b": {"occurrence": "Arm:1", "frame": {"origin": [10, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}},
        "values": [30]}),
    );
    run(&mut s, "joint.limits", json!({"joint": "Pivot", "min": -10, "max": 45}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Slide",
        "a": {"occurrence": "Base:1", "frame": {"origin": [0, 0, 0], "z": [1, 0, 0]}},
        "b": {"occurrence": "Arm:1", "frame": {"origin": [0, 0, 0], "z": [1, 0, 0]}}}),
    );
    run(&mut s, "joint.motion_link", json!({"a": "Pivot", "b": "Slide", "ratio": 2.0}));

    let script = script(&mut s);
    let steps = commands(&script);
    assert_eq!(steps.iter().filter(|c| **c == "component.create").count(), 2);
    assert!(steps.contains(&"occurrence.move"));
    assert!(steps.contains(&"occurrence.ground"));
    assert!(steps.contains(&"joint.create"));
    assert!(steps.contains(&"joint.motion_link"));
    // Values travel explicitly in degrees (a joint's values are anchored at
    // its snap mate, so re-creating it where the parts are keeps them);
    // limits travel as their own steps in degrees.
    let pivot = script["commands"].as_array().unwrap().iter().find(|c| c["command"] == "joint.create" && c["params"]["name"] == "Pivot").unwrap();
    let values = pivot["params"]["values"].as_array().unwrap();
    assert_eq!(values.len(), 1, "{pivot}");
    assert!((values[0].as_f64().unwrap() - 30.0).abs() < 1e-9, "values travel explicitly in degrees: {pivot}");
    // The rest angle and the offset travel too, zero included: a value left
    // out would be re-inferred at creation from wherever the parts sit.
    assert_eq!(pivot["params"]["angle"], json!(0.0), "{pivot}");
    assert_eq!(pivot["params"]["offset"], json!(0.0), "{pivot}");
    let limits = script["commands"].as_array().unwrap().iter().find(|c| c["command"] == "joint.limits" && c["params"]["joint"] == "Pivot").unwrap();
    assert!((limits["params"]["min"].as_f64().unwrap() + 10.0).abs() < 1e-9);
    assert!((limits["params"]["max"].as_f64().unwrap() - 45.0).abs() < 1e-9);

    let mut t = replay(&script);
    same(&mut s, &mut t);
}

/// A motion link's offset typed as an expression is written as it was typed, and the replayed
/// link still follows the parameter (#36412): between two sliders (mm) and between two revolute
/// joints (stored in radians, typed in degrees), one that comes to 0 now included. An offset
/// given as a number is written as a number, in degrees between revolute joints.
#[test]
fn a_motion_link_offset_keeps_its_expression_through_the_replay() {
    for (kind, value, zero, changed, typed) in [("slider", "10 mm", "0 mm", "25 mm", 7.0), ("revolute", "10 deg", "0 deg", "25 deg", 7.0)] {
        for (offset, now, after) in [(json!("Phase"), 10.0, 25.0), (json!("Rest"), 0.0, 25.0), (json!(typed), typed, typed)] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "Phase", "expression": value}));
            run(&mut s, "parameters.add", json!({"name": "Rest", "expression": zero}));
            run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
            // The parts before the joints, as the script makes them, so the ids come out the same.
            for part in ["Driver", "Follower"] {
                run(&mut s, "component.create", json!({"name": part, "activate": false}));
            }
            for part in ["Driver", "Follower"] {
                let frame = json!({"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
                run(
                    &mut s,
                    "joint.create",
                    json!({"type": kind, "name": format!("{part} joint"), "a": {"occurrence": "Base:1", "frame": frame},
                    "b": {"occurrence": format!("{part}:1"), "frame": frame}}),
                );
            }
            run(&mut s, "joint.motion_link", json!({"a": "Driver joint", "b": "Follower joint", "ratio": 1, "offset": offset}));

            let script = script(&mut s);
            let link = script["commands"].as_array().unwrap().iter().find(|c| c["command"] == "joint.motion_link").unwrap();
            match offset.as_str() {
                Some(_) => assert_eq!(link["params"]["offset"], offset, "{kind}: {link}"),
                None => assert!((link["params"]["offset"].as_f64().unwrap() - typed).abs() < 1e-9, "{kind}: {link}"),
            }
            // The links alone: a part turned by the link comes back with its frame a rounding off.
            let mut t = replay(&script);
            assert_eq!(t.doc.assembly.links, s.doc.assembly.links, "{kind} {offset}");
            // Where the follower goes when the driver is driven to `at`, in mm or degrees.
            let follower = |t: &mut Session, at: f64| {
                run(t, "joint.drive", json!({"joint": "Driver joint", "value": at}));
                let l = run(t, "joint.list", json!({}));
                let j = l["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Follower joint").unwrap();
                j["values"][0]["value"].as_f64().unwrap_or(f64::NAN)
            };
            let at = follower(&mut t, 5.0);
            assert!((at - 5.0 - now).abs() < 1e-6, "{kind} {offset}: {at}");
            for name in ["Phase", "Rest"] {
                run(&mut t, "parameters.change", json!({"name": name, "expression": changed}));
            }
            let at = follower(&mut t, 6.0);
            assert!((at - 6.0 - after).abs() < 1e-6, "{kind} {offset} changed: {at}");
        }
    }
}

/// Feature ownership follows the replayed components even when creation
/// interleaves and ids leave gaps.
#[test]
fn features_keep_their_component_through_the_replay_ids() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Chassis", "activate": true}));
    plate(&mut s);
    run(&mut s, "component.create", json!({"name": "Lid", "parent": "root", "activate": true}));
    let script = script(&mut s);
    let mut t = replay(&script);
    same(&mut s, &mut t);
    for (a, b) in s.doc.features.iter().zip(t.doc.features.iter()) {
        assert_eq!(a.component, b.component, "ownership of {}", a.name);
    }
}

/// Occurrence copies replay with their placements and names.
#[test]
fn occurrence_copies_replay() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Cap", "activate": false}));
    run(&mut s, "occurrence.copy", json!({"occurrence": "Cap:1", "translate": [5, 0, 0]}));
    let script = script(&mut s);
    let mut t = replay(&script);
    same(&mut s, &mut t);
    assert_eq!(s.doc.occurrences.len(), 2);
}

/// A revolute joint whose value and offset follow parameters, a rigid joint
/// and a suppressed joint: the script replays into the same design,
/// expressions verbatim, and the replayed expressions still drive the
/// assembly as the parameters change.
#[test]
fn expressions_a_rigid_joint_and_a_suppressed_joint_replay() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "30 deg"}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "2 mm"}));
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
    run(&mut s, "component.create", json!({"name": "Arm", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Block", "activate": false}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": "Arm:1", "space": "local",
        "to_matrix": [1, 0, 0, 10, 0, 1, 0, 0, 0, 0, 1, 0]}),
    );
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": "Block:1", "space": "local",
        "to_matrix": [1, 0, 0, 0, 0, 1, 0, 20, 0, 0, 1, 0]}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Pivot",
        "a": {"occurrence": "Base:1", "frame": {"origin": [10, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}},
        "b": {"occurrence": "Arm:1", "frame": {"origin": [10, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}},
        "values": ["turn"], "offset": "gap", "limits": [[-10, 45]]}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Weld",
        "a": {"occurrence": "Base:1", "frame": {"origin": [0, 20, 0], "z": [0, 0, 1]}},
        "b": {"occurrence": "Block:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}}}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Slide",
        "a": {"occurrence": "Base:1", "frame": {"origin": [0, 0, 0], "z": [1, 0, 0]}},
        "b": {"occurrence": "Arm:1", "frame": {"origin": [0, 0, 0], "z": [1, 0, 0]}}}),
    );
    run(&mut s, "joint.edit", json!({"joint": "Slide", "suppressed": true}));

    let script = script(&mut s);
    let pivot = script["commands"].as_array().unwrap().iter().find(|c| c["command"] == "joint.create" && c["params"]["name"] == "Pivot").unwrap();
    assert_eq!(pivot["params"]["values"], json!(["turn"]), "{pivot}");
    assert_eq!(pivot["params"]["offset"], json!("gap"), "{pivot}");
    let mut t = replay(&script);
    same(&mut s, &mut t);
    // The replayed expressions still drive the assembly.
    for (name, value) in [("turn", "45 deg"), ("gap", "3 mm")] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
        run(&mut t, "parameters.change", json!({"name": name, "expression": value}));
    }
    same(&mut s, &mut t);
}

/// A joint made as an assembly constraint carries the rule it was made as,
/// and no script step restores that tag: the export refuses it with its own
/// message rather than replaying it as a plain joint.
#[test]
fn a_joint_made_as_an_assembly_constraint_is_refused() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Stand"}));
    run(&mut s, "component.create", json!({"name": "Lid", "parent": "root", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Top"}));
    run(
        &mut s,
        "assembly.constraint.create",
        json!({"type": "mate", "name": "Seat",
        "a": {"occurrence": "Base:1", "face": [5, 5, 10]},
        "b": {"occurrence": "Lid:1", "face": [25, 5, 0]}}),
    );
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("assembly constraint"), "{e}");
}

#[test]
fn a_flat_fastener_seat_replays_with_the_wall_and_chamfer_walk() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": true}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Plate", "name": "Blank"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 6.6}));
    run(&mut s, "solid.chamfer", json!({"edges": [[23.3, 15, 20]], "distance": 1, "name": "Mouth"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.3, 15, 18]}));
    let exported = script(&mut s);
    let seat = exported["commands"].as_array().unwrap().iter().find(|c| c["command"] == "joint.create").unwrap();
    assert_eq!(seat["params"]["a"]["past_chamfer"], true, "{seat}");
    assert!(seat["params"]["a"]["circle"].is_string(), "the wall's name survives replay: {seat}");
    let mut t = replay(&exported);
    let host = t.doc.assembly.joints[0].a.clone();
    assert!(matches!(host.snap, solidcraft_doc::joints::Snap::CircleCenter { past_chamfer: true, .. }));
    let frame = t.doc.origin_world(&t.model.state(), &host).unwrap();
    // The flat support is the plate's z=20 top; the 1 mm chamfer's foot is z=19.
    assert!((frame[3][2] - 20.0).abs() < 1e-6);
    run(&mut t, "timeline.suppress", json!({"feature": "Mouth", "suppressed": true}));
    run(&mut t, "timeline.edit", json!({"feature": "Blank", "set": {"height": "28 mm"}}));
    let frame = t.doc.origin_world(&t.model.state(), &host).unwrap();
    // With no chamfer, the same bore opens directly on the new z=28 top face.
    assert!((frame[3][2] - 28.0).abs() < 1e-6);
}

/// A standard part replays through parts.insert at its own ids: the library
/// rebuilds its features, its seat joint travels through the joint pass (not
/// as picks), and the part properties the design edited come back.
#[test]
fn a_standard_part_replays_with_its_seat_joint() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": true}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [10, 10, 5]}));
    run(&mut s, "component.metadata.set", json!({"component": "SHCS M6x20", "description": "cover screw"}));
    // A user parameter may refer to the names the part's builder gives its
    // inputs; they come back with the part.
    let comp = s.doc.components.iter().find(|c| c.name.starts_with("SHCS")).unwrap().id;
    let input = s.doc.features.iter().find(|f| f.component == comp && !f.param_names.is_empty()).unwrap().param_names[0].clone();
    run(&mut s, "parameters.add", json!({"name": "grip", "expression": format!("{input} * 2")}));

    let script = script(&mut s);
    let steps = commands(&script);
    assert!(steps.contains(&"parts.insert"), "{steps:?}");
    assert!(steps.contains(&"joint.create"), "{steps:?}");
    let insert = script["commands"].as_array().unwrap().iter().find(|c| c["command"] == "parts.insert").unwrap();
    assert_eq!(insert["params"]["family"], "socket_head_cap_screw", "{insert}");
    assert_eq!(insert["params"]["size"], "M6", "{insert}");
    assert_eq!(insert["params"]["name"], "SHCS M6x20", "{insert}");
    assert!(insert["params"].get("at").is_none(), "the seat joint travels through the joint pass, not as picks: {insert}");
    let mut t = replay(&script);
    same(&mut s, &mut t);
}

/// #45023: a standard part whose body was named keeps that name in the script; one the design
/// named itself is counted again by the replay.
#[test]
fn a_standard_part_replays_with_its_bodys_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5}));
    run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [10, 10, 5], "body_name": "Lock nut"}));
    run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [30, 10, 5]}));
    // Asked for, a name that looks counted, and one that another body has.
    run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [10, 30, 5], "body_name": "Body42"}));
    run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [30, 30, 5], "body_name": "Lock nut"}));
    let script = script(&mut s);
    let inserts: Vec<&Value> = script["commands"].as_array().unwrap().iter().filter(|c| c["command"] == "parts.insert").collect();
    let names: Vec<Option<&str>> = inserts.iter().map(|c| c["params"]["body_name"].as_str()).collect();
    assert_eq!(names, [Some("Lock nut"), None, Some("Body42"), Some("Lock nut")], "{script:#}");
    let mut t = replay(&script);
    same(&mut s, &mut t);
}

#[test]
fn a_component_name_split_replays_with_its_authored_properties() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "C2600101::Housing", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 4}));
    run(
        &mut s,
        "component.metadata.set",
        json!({
            "component": "C2600101::Housing",
            "properties": {"Num": "manual"},
            "name_split": {"separator": "::", "left_property": "Num", "right_property": "Name"}
        }),
    );
    let script = script(&mut s);
    let mut back = replay(&script);
    same(&mut s, &mut back);
}

/// A standard part whose builder output someone changed is refused with its
/// own message per kind of change: the replay would silently replace the
/// changes with the library's.
#[test]
fn a_changed_standard_part_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate"}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [10, 10, 5]}));
    let comp = s.doc.components.iter().find(|c| c.name.starts_with("SHCS")).unwrap().id;
    let built: Vec<u64> = s.doc.features.iter().filter(|f| f.component == comp).map(|f| f.id).collect();
    assert!(built.len() >= 2, "{built:?}");
    let target = *built.last().unwrap();
    let name = s.doc.feature(target).unwrap().name.clone();

    // Hand-edited: a renamed builder feature comes back under the library's name.
    s.doc_mut().feature_mut(target).unwrap().name = "Renamed".to_string();
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("hand-edited"), "{e}");
    s.doc_mut().feature_mut(target).unwrap().name = name.clone();

    // Suppressed.
    run(&mut s, "timeline.suppress", json!({"feature": name, "suppressed": true}));
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("suppressed"), "{e}");
    run(&mut s, "timeline.suppress", json!({"feature": name, "suppressed": false}));

    // Deleted.
    run(&mut s, "timeline.delete", json!({"features": [name]}));
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("deleted"), "{e}");
}

/// A linked design replays through component.insert_design: the constructor
/// reads the file again and rebuilds the Import feature, the report says the
/// file must be present at replay, and the design copies the link again like
/// any component.
#[test]
fn a_linked_design_replays_and_copies() {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("part.solidcraft");
    let mut u = Session::default();
    run(&mut u, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut u, "file.save", json!({"path": source.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source.to_string_lossy(), "name": "Cube"}));
    run(&mut s, "occurrence.copy", json!({"occurrence": "Cube:1", "translate": [30, 0, 0]}));

    let r = run(&mut s, "timeline.export_script", json!({}));
    assert!(r["omitted"].to_string().contains("must be present at replay"), "{r}");
    let steps = commands(&r["script"]);
    assert!(steps.contains(&"component.insert_design"), "{steps:?}");
    assert!(steps.contains(&"occurrence.copy"), "{steps:?}");
    let mut t = replay(&r["script"]);
    same(&mut s, &mut t);

    // A parameter that acquired its namespace after the link must not shift
    // either the implicit import feature or the subsequent copy.
    let mut assembly = Session::default();
    plate(&mut assembly);
    run(&mut assembly, "component.insert_design", json!({"path": source.to_string_lossy(), "name": "Cube"}));
    run(&mut assembly, "occurrence.copy", json!({"occurrence": "Cube:1", "translate": [60, 0, 0]}));
    run(&mut assembly, "parameters.group.create", json!({"name":"servo","namespace":true}));
    run(&mut assembly, "parameters.rename", json!({"name":"w","new_name":"servo.width"}));
    let mut rebuilt = replay(&script(&mut assembly));
    same(&mut assembly, &mut rebuilt);
    assert_eq!(assembly.doc.user_parameter_groups, rebuilt.doc.user_parameter_groups);

    // A suppressed Import feature is refused: the constructor would bring back
    // the linked geometry the design keeps out.
    run(&mut s, "timeline.suppress", json!({"feature": "Cube", "suppressed": true}));
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("suppressed"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A features-only design with a reordered timeline keeps exporting: the
/// script replays the features in timeline order with their stored ids.
#[test]
fn a_reordered_features_only_timeline_still_exports() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "First", "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "name": "Second", "body_name": "Cube"}));
    run(&mut s, "timeline.reorder", json!({"feature": "Second", "position": 0}));
    let script = script(&mut s);
    let mut t = replay(&script);
    same(&mut s, &mut t);
}

/// A design with a component walks its features in id order between the
/// component steps, so a timeline reordered against creation order is
/// refused, and the design is not changed.
#[test]
fn a_reordered_timeline_with_a_component_is_refused() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "First", "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "name": "Second", "body_name": "Cube"}));
    run(&mut s, "timeline.reorder", json!({"feature": "Second", "position": 0}));
    let before = (*s.doc).clone();
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("not supported yet") && e.contains("a timeline reordered relative to creation order"), "{e}");
    assert_eq!(*s.doc, before);
}

/// A linked file is named as the replay resolves it: a design saved beside its
/// part keeps the path relative to its own folder, and the script writes the
/// file's place so a replay from another folder reads the same file.
#[test]
fn a_linked_design_names_its_file_by_its_place() {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-place-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("part.solidcraft");
    let mut u = Session::default();
    run(&mut u, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut u, "file.save", json!({"path": source.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source.to_string_lossy(), "name": "Cube"}));
    run(&mut s, "file.save", json!({"path": dir.join("assembly.solidcraft").to_string_lossy()}));
    // The saved file keeps the link relative to its own folder; the design in
    // memory keeps the file's place. A link read as the file keeps it would
    // resolve against wherever the replay runs.
    s.doc_mut().links.values_mut().next().unwrap().path = "part.solidcraft".to_string();

    let r = run(&mut s, "timeline.export_script", json!({}));
    let insert = r["script"]["commands"].as_array().unwrap().iter().find(|c| c["command"] == "component.insert_design").unwrap();
    let named = insert["params"]["path"].as_str().unwrap().to_string();
    assert!(std::path::Path::new(&named).is_absolute(), "the script names the file by its place: {named}");

    let t = replay(&r["script"]);
    assert_eq!(t.doc.links.values().next().unwrap().path, named);
    assert_eq!(std::fs::read(&named).unwrap(), std::fs::read(&source).unwrap(), "the replay reads the file the design named");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30666: a design linked twice, each in another configuration row, replays with both rows,
/// though its two components share a name.
#[test]
fn a_design_linked_twice_replays_each_links_configuration() {
    let dir = std::env::temp_dir().join(format!("solidcraft-script-link-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("wheel.sc");
    let mut u = Session::default();
    run(&mut u, "parameters.add", json!({"name": "diameter", "expression": "40 mm"}));
    run(&mut u, "solid.cylinder", json!({"diameter": "diameter", "height": 10, "operation": "new", "body_name": "Wheel"}));
    run(&mut u, "config.configure", json!({"params": ["diameter"]}));
    run(&mut u, "config.row", json!({"name": "Default", "rename": "Small"}));
    run(&mut u, "config.row", json!({"name": "Large", "values": {"param:diameter": "60 mm"}}));
    run(&mut u, "file.save", json!({"path": source.to_string_lossy()}));

    let mut s = Session::default();
    let path = source.to_string_lossy();
    run(&mut s, "component.insert_design", json!({"path": path, "configuration": "Large"}));
    run(&mut s, "component.insert_design", json!({"path": path, "configuration": "Small", "translate": [100, 0, 0]}));
    let rows = |s: &Session| s.doc.links.values().map(|l| l.configuration).collect::<Vec<_>>();

    let r = run(&mut s, "timeline.export_script", json!({}));
    let t = replay(&r["script"]);
    assert_eq!(rows(&t), rows(&s));
    let steps = r["script"].to_string();
    assert!(steps.contains("configuration_identity"), "{steps}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link left with more parameters than one command takes still replays with all of them.
#[test]
fn a_link_with_more_than_64_parameters_replays_them_all() {
    let dir = std::env::temp_dir().join(format!("solidcraft-script-link-params-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("block.sc");
    let mut u = Session::default();
    for i in 0..70 {
        run(&mut u, "parameters.add", json!({"name": format!("p{i}"), "expression": "10 mm"}));
    }
    run(&mut u, "solid.box", json!({"length": "p0", "width": "p69", "height": 10}));
    run(&mut u, "file.save", json!({"path": source.to_string_lossy()}));

    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": source.to_string_lossy()}))["component"].as_u64().unwrap();
    for range in [0..64, 64..70] {
        let values: serde_json::Map<String, Value> = range.map(|i| (format!("p{i}"), Value::from("20 mm"))).collect();
        run(&mut s, "component.set_link_parameters", json!({"component": comp, "parameters": values, "merge": true}));
    }
    let t = replay(&script(&mut s));
    let values = |s: &Session| s.doc.links.values().map(|l| l.parameters.clone()).collect::<Vec<_>>();
    assert_eq!(values(&t), values(&s));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same design read through the places its items sit in: a replay gives
/// components, occurrences and joints fresh ids wherever deleted steps left
/// gaps, so identity compares by place and every reference by the place it
/// names. Features keep their ids and their contents.
fn same_rebuilt(a: &mut Session, b: &mut Session) {
    fn places(s: &Session) -> (BTreeMap<u64, u64>, BTreeMap<u64, u64>, BTreeMap<u64, u64>) {
        let by = |ids: Vec<u64>| ids.into_iter().enumerate().map(|(i, id)| (id, i as u64)).collect();
        (
            by(s.doc.components.iter().map(|c| c.id).collect()),
            by(s.doc.occurrences.iter().map(|o| o.id).collect()),
            by(s.doc.assembly.joints.iter().map(|j| j.id).collect()),
        )
    }
    let (ca, oa, ja) = places(a);
    let (cb, ob, jb) = places(b);
    let features = |s: &Session, c: &BTreeMap<u64, u64>, o: &BTreeMap<u64, u64>| -> Vec<Value> {
        s.doc
            .features
            .iter()
            .map(|f| {
                let mut v = serde_json::to_value(f).unwrap();
                super::script::remap_replay_refs(&mut v, c, o).unwrap();
                v
            })
            .collect()
    };
    assert_eq!(features(a, &ca, &oa), features(b, &cb, &ob), "timeline");
    assert_eq!(a.doc.components.len(), b.doc.components.len(), "components");
    for (x, y) in a.doc.components.iter().zip(&b.doc.components) {
        assert_eq!(x.name, y.name);
        assert_eq!(x.metadata, y.metadata);
        assert_eq!(x.properties, y.properties);
    }
    assert_eq!(a.doc.occurrences.len(), b.doc.occurrences.len(), "occurrences");
    for (x, y) in a.doc.occurrences.iter().zip(&b.doc.occurrences) {
        assert_eq!(x.name, y.name);
        assert_eq!(x.transform, y.transform);
        assert_eq!(x.grounded, y.grounded);
        assert_eq!(ca[&x.component], cb[&y.component], "placement of {}", x.name);
    }
    assert_eq!(a.doc.assembly.joints.len(), b.doc.assembly.joints.len(), "joints");
    for (x, y) in a.doc.assembly.joints.iter().zip(&b.doc.assembly.joints) {
        assert_eq!(x.name, y.name);
        assert_eq!(x.kind, y.kind);
        assert_eq!(x.values, y.values);
        assert_eq!(x.limits, y.limits);
        assert_eq!(oa[&x.a.occurrence], ob[&y.a.occurrence], "a side of {}", x.name);
        assert_eq!(oa[&x.b.occurrence], ob[&y.b.occurrence], "b side of {}", x.name);
    }
    assert_eq!(a.doc.assembly.links.len(), b.doc.assembly.links.len(), "motion links");
    for (x, y) in a.doc.assembly.links.iter().zip(&b.doc.assembly.links) {
        assert_eq!(ja[&x.a], jb[&y.a]);
        assert_eq!(ja[&x.b], jb[&y.b]);
        assert_eq!(x.ratio, y.ratio);
    }
    assert_eq!(volume(a), volume(b), "volume");
}

/// Deleted steps leave gaps the replay's allocator does not cross: items
/// created after one come back under fresh ids, and ownership, placements,
/// grounding and assembly behaviour survive the renumbering. A joint created
/// before a later feature has an id of its own to spare.
#[test]
fn items_renumbered_past_a_gap_keep_ownership_and_behaviour() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "First"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "name": "Gone"}));
    run(&mut s, "timeline.delete", json!({"features": ["Gone"]}));
    run(&mut s, "component.create", json!({"name": "Holder", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 20, 0], "body_name": "Held"}));
    run(&mut s, "component.create", json!({"name": "Tail", "parent": "root", "activate": false}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Weld",
        "a": {"occurrence": "Holder:1", "frame": {"origin": [0, 20, 0], "z": [0, 0, 1]}},
        "b": {"occurrence": "Tail:1", "frame": {"origin": [0, 0, 0], "z": [0, 0, 1]}}}),
    );
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 20], "body_name": "Late"}));

    let mut t = replay(&script(&mut s));
    // The replay numbers past the gap differently; everything else holds.
    assert_ne!(s.doc.components.first().unwrap().id, t.doc.components.first().unwrap().id);
    same_rebuilt(&mut s, &mut t);
    for (x, y) in s.doc.features.iter().zip(t.doc.features.iter()) {
        let owners = |f: &solidcraft_doc::Feature, s: &Session| s.doc.components.iter().position(|c| c.id == f.component);
        assert_eq!(owners(x, &s), owners(y, &t), "ownership of {}", x.name);
    }
}

/// A sketch placed on an occurrence's datum follows the occurrence to the id
/// the replay gives it; a path through more than one occurrence cannot be
/// predicted and is refused with its own message, apart from the one for
/// bodies moved between components.
#[test]
fn datum_paths_follow_their_place_and_nested_ones_refuse() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "First"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "name": "Gone"}));
    run(&mut s, "timeline.delete", json!({"features": ["Gone"]}));
    run(&mut s, "component.create", json!({"name": "Holder", "activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Placed"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let holder = s.doc.occurrences.iter().find(|o| o.name == "Holder:1").unwrap().id;
    let sketch = s.doc.features.iter().find(|f| f.name == "Placed").unwrap().id;
    let datum = |path: Vec<u64>| solidcraft_doc::PlaneRef::Datum {
        datum: solidcraft_doc::construct::DatumRef { path, item: solidcraft_doc::construct::DatumItem::XY },
    };
    let place_on = |s: &mut Session, path: Vec<u64>| {
        if let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &mut s.doc_mut().feature_mut(sketch).unwrap().kind {
            *plane = datum(path);
        }
    };
    place_on(&mut s, vec![holder]);

    // The exported step names the datum by the replay's place for it, and the
    // rebuilt design comes back the same read through the places.
    let r = run(&mut s, "timeline.export_script", json!({}));
    let text = r["script"].to_string();
    assert!(!text.contains(&format!("o:{holder}/origin/XY")), "the path is rewritten: {text}");
    let mut t = replay(&r["script"]);
    same_rebuilt(&mut s, &mut t);

    // A nested path cannot be predicted.
    place_on(&mut s, vec![holder, 99]);
    let nested = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(nested.contains("nested occurrence path"), "{nested}");

    // Its own message, apart from the one for moved bodies.
    let mut m = Session::default();
    run(&mut m, "component.create", json!({"name": "From", "activate": true}));
    run(&mut m, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Mover"}));
    run(&mut m, "component.create", json!({"name": "To", "parent": "root", "activate": true}));
    run(&mut m, "component.move_bodies", json!({"bodies": ["Mover"], "component": "To"}));
    let moved = m.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(moved.contains("bodies moved between components"), "{moved}");
    assert!(!moved.contains("nested occurrence path"), "{moved}");
    assert!(!nested.contains("bodies moved between components"), "{nested}");
}

/// A renamed occurrence and an identification colour the palette cannot reach
/// are said out loud: the first refuses (the script names occurrences by the
/// naming rule), the second is listed as left out.
#[test]
fn renamed_occurrences_refuse_and_odd_identification_colours_are_listed() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Cap", "activate": false}));
    let first = s.doc.occurrences[0].id;
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == first).unwrap().name = "Cap:7".to_string();
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("name differently"), "{e}");
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == first).unwrap().name = "Cap:1".to_string();

    run(&mut s, "component.cycle_color", json!({"component": "Cap"}));
    run(&mut s, "component.cycle_color", json!({"component": "Cap"}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert!(r["omitted"].to_string().contains("identification colour"), "{r}");
}

#[test]
fn explicit_body_requests_and_unnamed_pins_survive_script_replay() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
    run(
        &mut s,
        "solid.box",
        json!({"name": "Second", "body_name": "Nut", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
    );
    run(&mut s, "solid.box", json!({"name": "Unnamed", "corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}));
    assert_eq!(s.doc.find_feature("Second").unwrap().requested_body_names, vec!["Nut"]);
    assert!(s.doc.find_feature("Unnamed").unwrap().requested_body_names.is_empty());
    let exported = run(&mut s, "timeline.export_script", json!({}));
    let mut t = replay(&exported["script"]);
    assert_eq!(s.doc.features, t.doc.features);
    same(&mut s, &mut t);
}

/// The bounding box of every body, rounded to 1e-6 mm: what a replay must give back.
fn boxes(s: &mut Session) -> Vec<Value> {
    let m = run(s, "inspect.measure", json!({}));
    let round = |v: &Value| -> Vec<f64> { (0..3).map(|i| (v[i].as_f64().unwrap_or(f64::NAN) * 1e6).round() / 1e6).collect() };
    m["bodies"].as_array().unwrap().iter().map(|b| json!([round(&b["bbox"]["min"]), round(&b["bbox"]["max"])])).collect()
}

/// An inch design built with bare numbers in the three families that read them differently
/// (#23215: feature lengths in the design's unit, sketch numbers in mm and sketch text in the
/// design's unit, primitive points in mm) exports a script that builds the same bodies, replayed
/// on its own or after a mm design's `document.units`. The script records each feature as stored
/// (`timeline.add`): lengths with their unit (`"1 in"`), points as plain numbers in mm (the box's
/// `corner`). A units rule that read bare points in the design's unit would move those points on
/// replay, and this test would show it.
#[test]
fn an_inch_design_built_from_bare_numbers_replays_from_its_script() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    // A 1 in cube: bare feature lengths (in), a bare primitive corner (mm).
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [5, 0, 0], "body_name": "Cube"}));
    // Sketch numbers are mm: a 3 mm circle at x = 40 mm, extruded a bare 1 (in).
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 1, "body_name": "Pin"}));
    // Sketch text is in inches: a 1/4 in circle at x = 3 in, extruded a bare "0.5" (in).
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": ["3", "0"], "radius": "0.25"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "0.5", "body_name": "Disc"}));
    let built = boxes(&mut s);
    assert_eq!(
        built,
        vec![
            json!([[5.0, 0.0, 0.0], [30.4, 25.4, 25.4]]),
            json!([[37.0, -3.0, 0.0], [43.0, 3.0, 25.4]]),
            json!([[69.85, -6.35, 0.0], [82.55, 6.35, 12.7]]),
        ],
        "what the bare numbers built"
    );
    let script = script(&mut s);
    let mut t = replay(&script);
    assert_eq!(boxes(&mut t), built, "replayed on its own:\n{script:#}");
    assert_eq!(t.doc.units, s.doc.units, "the script sets the design's unit");
    let mut u = Session::default();
    run(&mut u, "document.units", json!({"units": "mm"}));
    if let Err(e) = u.run_script(&script) {
        panic!("replay into a mm design: {e}\n{script:#}");
    }
    assert_eq!(boxes(&mut u), built, "replayed after a mm design's units:\n{script:#}");
}

/// #28744: a shell or fillet added with `timeline.add` from a recorded or `timeline.inspect`
/// definition (which omits `face_names`/`edge_names`/`edge_refs`) captures the picked faces'
/// and edges' persistent names from the model at the marker, so parameter changes that move
/// those faces or edges rebuild cleanly, matching `solid.shell` and `solid.fillet`. Explicit
/// `face_names` in a recorded step are preserved verbatim.
#[test]
fn timeline_add_captures_persistent_face_and_edge_picks_when_omitted() {
    // 1. Exact #28744 repro: hand-written shell added via timeline.add survives height change.
    let mut added = Session::default();
    run(&mut added, "parameters.add", json!({"name": "h", "expression": "30"}));
    run(&mut added, "solid.box", json!({"length": 80, "width": 50, "height": "h", "body_name": "B"}));
    let r = run(
        &mut added,
        "timeline.add",
        json!({"feature": {"type": "shell", "name": "Shell", "body": "B", "faces": [[12.375, 1.333, 30]], "thickness": "2"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    run(&mut added, "parameters.change", json!({"name": "h", "expression": "33"}));
    let info = run(&mut added, "timeline.inspect", json!({"feature": "Shell"}));
    assert!(info["error"].is_null(), "shell should follow moved top face: {info}");
    assert!((volume(&mut added) - 23624.0).abs() < 1e-3, "expected 23624 mm³, got {}", volume(&mut added));

    // 2. Round-trip via `timeline.inspect` -> `timeline.add` for both Shell (face) and Fillet (edge).
    let mut orig = Session::default();
    run(&mut orig, "parameters.add", json!({"name": "h", "expression": "30"}));
    run(&mut orig, "solid.box", json!({"length": 80, "width": 50, "height": "h", "body_name": "B"}));
    run(&mut orig, "solid.shell", json!({"faces": [[12.375, 1.333, 30]], "thickness": 2, "body": "B", "name": "Shell"}));
    run(&mut orig, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 1, "body": "B", "name": "Round"}));
    let shell_def = run(&mut orig, "timeline.inspect", json!({"feature": "Shell"}));
    let round_def = run(&mut orig, "timeline.inspect", json!({"feature": "Round"}));

    let mut copy = Session::default();
    run(&mut copy, "parameters.add", json!({"name": "h", "expression": "30"}));
    run(&mut copy, "solid.box", json!({"length": 80, "width": 50, "height": "h", "body_name": "B"}));
    let r1 = run(&mut copy, "timeline.add", json!({"feature": shell_def}));
    assert!(r1["error"].is_null(), "{r1}");
    let r2 = run(&mut copy, "timeline.add", json!({"feature": round_def}));
    assert!(r2["error"].is_null(), "{r2}");

    run(&mut orig, "parameters.change", json!({"name": "h", "expression": "33"}));
    run(&mut copy, "parameters.change", json!({"name": "h", "expression": "33"}));
    assert!(run(&mut copy, "timeline.inspect", json!({"feature": "Shell"}))["error"].is_null());
    assert!(run(&mut copy, "timeline.inspect", json!({"feature": "Round"}))["error"].is_null());
    same(&mut orig, &mut copy);

    // 3. Explicit `face_names` in a recorded step (e.g., `[""]` from a legacy script) are kept verbatim.
    let mut legacy = Session::default();
    run(&mut legacy, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "B"}));
    let r3 = run(
        &mut legacy,
        "timeline.add",
        json!({"feature": {"type": "shell", "name": "Shell", "body": "B", "faces": [[12.375, 1.333, 30]], "face_names": [""], "thickness": "2"}}),
    );
    assert!(r3["error"].is_null(), "{r3}");
    let id = r3["feature"].as_u64().unwrap();
    assert_eq!(legacy.doc.feature(id).unwrap().face_names, vec![String::new()]);

    // 4. Explicit `edge_names` with omitted `edge_refs` must not recapture current body bounds,
    //    so a named edge whose recorded pick point sits outside the resized box still resolves.
    let mut named_edge = Session::default();
    run(&mut named_edge, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "B"}));
    run(&mut named_edge, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 1, "body": "B", "name": "Round"}));
    let edge_name = named_edge.doc.find_feature("Round").unwrap().edge_names[0].clone();

    let mut shorter = Session::default();
    run(&mut shorter, "solid.box", json!({"length": 80, "width": 50, "height": 10, "body_name": "B"}));
    let r4 = run(
        &mut shorter,
        "timeline.add",
        json!({"feature": {"type": "fillet", "name": "Round", "body": "B", "edges": [[40, 0, 30]], "edge_names": [edge_name], "radius": "1"}}),
    );
    assert!(r4["error"].is_null(), "explicit edge_names with omitted edge_refs must resolve on resized box: {r4}");
    let round_id = r4["feature"].as_u64().unwrap();
    assert!(shorter.doc.feature(round_id).unwrap().edge_refs.is_empty());
}

/// A rule saved in a millimetre design holds bare millimetres. After a switch to inches, the script
/// must still replay them as millimetres: the rule commands read a bare length in the design's unit.
#[test]
fn rule_lengths_keep_their_size_through_a_script_export_after_a_units_switch() {
    let mut s = Session::default();
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "thickness": "0.1", "draft": 2}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "0.05", "bend_radius": "0.05", "active": true}));
    run(&mut s, "document.units", json!({"units": "in"}));
    assert_eq!(s.doc.plastic.rules[0].thickness, "0.1", "the rule text is still bare millimetres");
    let t = replay(&script(&mut s));
    let mm = |t: &Session, text: &str| t.doc.eval(text, solidcraft_doc::expr::Kind::Length).unwrap_or(f64::NAN);
    let (plastic, sheet) = (&t.doc.plastic.rules[0], &t.doc.sheet.rules[0]);
    assert!((mm(&t, &plastic.thickness) - 0.1).abs() < 1e-9, "plastic thickness {:?}", plastic.thickness);
    assert!((mm(&t, &sheet.thickness) - 0.05).abs() < 1e-9, "sheet thickness {:?}", sheet.thickness);
    assert!((mm(&t, &sheet.bend_radius) - 0.05).abs() < 1e-9, "sheet bend radius {:?}", sheet.bend_radius);
    assert_eq!(t.doc.plastic.rules[0].draft, s.doc.plastic.rules[0].draft, "an angle is left as stored");
    assert_eq!(sheet.k_factor, s.doc.sheet.rules[0].k_factor, "a unitless field is left as stored");
}

/// Two circles, radius 4 mm at z 0 and 8 mm at z 12, lofted as a surface `Sheet` with a `g1`
/// start, as this build lofts it (square ends, #20545), and the script it exports (#34235).
fn g1_loft() -> (Session, Value) {
    let mut s = Session::default();
    for (name, z, radius) in [("A", 0, 4), ("B", 12, 8)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "A", "profiles": [0]}, {"sketch": "B", "profiles": [0]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Sheet", "continuity": ["g1", "g0"], "name": "Loft"}));
    let script = script(&mut s);
    (s, script)
}

/// `script` with its `about.format` set to `format`, or left out with `None`.
fn at_format(script: &Value, format: Option<Value>) -> Value {
    let mut script = script.clone();
    let about = script["about"].as_object_mut().unwrap();
    about.remove("format_pending");
    match format {
        Some(f) => about.insert("format".into(), f),
        None => about.remove("format"),
    };
    script
}

/// Whether the loft keeps the ends it was saved with before #20545 (`sampled_ends`).
fn sampled_ends(s: &Session) -> bool {
    matches!(s.doc.find_feature("Loft").unwrap().kind, solidcraft_doc::FeatureKind::SurfaceLoft { sampled_ends: true, .. })
}

/// The volume the loft encloses with flat caps on both sections, stitched into one solid.
fn closed_volume(s: &mut Session) -> f64 {
    for sketch in ["A", "B"] {
        run(s, "surface.patch", json!({"sketch": sketch, "profiles": [0], "body_name": format!("Cap{sketch}")}));
    }
    run(s, "surface.stitch", json!({"bodies": ["Sheet", "CapA", "CapB"]}));
    volume(s)
}

/// A script exported before #20545 (format 80) replays its `g1` surface loft with the sampled
/// ends that build gave it, as opening a design of that format does (#34235); on main the replay
/// built the square ends instead.
///
/// The sampled `g1` start from the small rim, with crown 0, is r(u) = 4 + 4u² and
/// z(u) = 12u² + 4u(1 − u) = 8u² + 4u (`surface_loft_crown_scales_only_the_g1_end`), so the capped
/// volume is π∫₀¹ r² z′ du = 16π∫₀¹ (1 + u²)²(16u + 4) du = 16π · 392/15 = 6272π/15 mm³.
#[test]
fn a_loft_from_an_older_script_keeps_the_ends_it_was_recorded_with() {
    let (s, script) = g1_loft();
    assert!(!sampled_ends(&s), "this build lofts square ends");
    let old = solidcraft_doc::format::format_string(80);
    let mut t = replay(&at_format(&script, Some(json!(old))));
    assert!(sampled_ends(&t), "the format step marks the replayed loft");
    let replayed = closed_volume(&mut t);
    let expected = 6272.0 * std::f64::consts::PI / 15.0;
    assert!((replayed - expected).abs() < 1e-6, "{replayed} vs {expected}");
    // The same design saved at that format opens to the same loft and the same volume.
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    file["format"] = json!(old);
    file.as_object_mut().unwrap().remove("format_pending");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    assert_eq!(t.doc.find_feature("Loft").unwrap().kind, opened.doc.find_feature("Loft").unwrap().kind);
    assert!((closed_volume(&mut opened) - replayed).abs() < 1e-9);
}

/// A script at this build's format replays unchanged, and so does one that says no format (a
/// hand-written one, or one whose `about` names none), one whose `about.format` is no design
/// format, and one a newer build wrote, which this build has no steps for: each is read as this
/// build's own, as every script was before #34235.
#[test]
fn a_script_at_this_or_no_format_replays_as_before() {
    use solidcraft_doc::format::{FORMAT, format_string, pending_names};
    let (mut s, script) = g1_loft();
    let pending = pending_names();
    assert_eq!(script["about"]["format"], json!(format_string(FORMAT)));
    assert_eq!(script["about"].get("format_pending").cloned().unwrap_or(json!([])), json!(pending), "the export names the pending changes");
    let built = closed_volume(&mut s);
    for script in [
        script.clone(),
        at_format(&script, None),
        at_format(&script, Some(json!("not a format"))),
        at_format(&script, Some(json!(42))),
        at_format(&script, Some(json!(format_string(FORMAT + 1)))),
    ] {
        let mut t = replay(&script);
        assert!(!sampled_ends(&t), "{}", script["about"]);
        assert_eq!(t.doc.find_feature("Loft").unwrap().kind, s.doc.find_feature("Loft").unwrap().kind);
        assert!((closed_volume(&mut t) - built).abs() < 1e-9, "{}", script["about"]);
    }
}

/// A script's `about.format_pending` reaches each `timeline.add` step that names no format of its
/// own as the changes this build has, each once, so a long list costs each step no more than this
/// build's history (#34235). A list naming a change this build doesn't have is a newer build's:
/// the step is left without a format, which it is read as anyway. Beside a format that isn't made
/// of changes (10, written by hand) the list means nothing and is left out; other steps are left
/// as written.
#[test]
fn a_script_gives_its_steps_the_changes_it_has_once_each() {
    use solidcraft_doc::format::format_string;
    let known = "extrude-reference-points-name-no-face";
    let step = json!({"command": "timeline.add", "params": {"feature": {}}});
    let at = |format: u32, pending: Value, step: &Value| {
        crate::script_step_params(&json!({"about": {"format": format_string(format), "format_pending": pending}}), step).unwrap()
    };
    let long = Value::Array(vec![json!(known); 5000]);
    assert_eq!(at(85, long.clone(), &step), json!({"feature": {}, "format": format_string(85), "format_pending": [known]}));
    assert_eq!(at(85, json!([known, "not-a-change-anyone-made"]), &step), json!({"feature": {}}));
    assert_eq!(at(10, long.clone(), &step), json!({"feature": {}, "format": format_string(10)}));
    let other = json!({"command": "solid.box", "params": {"length": 1}});
    assert_eq!(at(85, long, &other), json!({"length": 1}));
}

/// A `timeline.add` step's own `format` wins over the script's `about.format`; a damaged one, or
/// `format_pending` without the format it belongs to, is refused and changes nothing.
#[test]
fn a_step_names_its_own_format() {
    use solidcraft_doc::format::{FORMAT, format_string};
    let (_, script) = g1_loft();
    let mut own = at_format(&script, Some(json!(format_string(80))));
    let step = own["commands"].as_array_mut().unwrap().iter_mut().find(|c| c["params"]["feature"]["name"] == "Loft").unwrap();
    step["params"]["format"] = json!(format_string(FORMAT));
    assert!(!sampled_ends(&replay(&own)), "the step's own format is this build's");
    let add = |format: Value| {
        let mut wrong = at_format(&script, None);
        let commands = wrong["commands"].as_array_mut().unwrap();
        let at = commands.iter().position(|c| c["params"]["feature"]["name"] == "Loft").unwrap();
        commands.truncate(at + 1);
        commands[at]["params"].as_object_mut().unwrap().extend(format.as_object().unwrap().clone());
        let mut t = Session::default();
        let e = t.run_script(&wrong).unwrap_err().to_string();
        assert!(t.doc.find_feature("Loft").is_none(), "{e}");
        e
    };
    for format in [json!({"format": 42}), json!({"format": "solidcraft-drawing/2"}), json!({"format": "solidcraft/0"})] {
        assert!(add(format.clone()).contains("must name a design format"), "{format}");
    }
    assert!(add(json!({"format_pending": ["a"]})).contains("`format_pending` needs the `format`"));
    assert!(add(json!({"format": format_string(80), "format_pending": 7})).contains("format_pending"));
}

/// A name an older format kept where this one keeps a feature id (a revolve's construction axis,
/// before #28953) has no design to resolve against in a replayed step. The step is read as this
/// build's format, as before #34235, rather than given an id another feature of the replayed
/// design may have: this build refuses a revolve axis by name, at either format. The revolved
/// circle (radius 2 about x = 10) lies wholly off the Y axis, so the revolve itself is valid.
#[test]
fn a_step_with_a_name_only_the_recorded_design_could_resolve_is_read_as_before() {
    use solidcraft_doc::format::{FORMAT, format_string};
    let (mut s, _) = g1_loft();
    run(&mut s, "sketch.create", json!({"name": "Ring", "plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Ring", "axis": "Y", "angle": "90 deg", "body_name": "Turned", "name": "Turn"}));
    let mut turn = serde_json::to_value(s.doc.find_feature("Turn").unwrap()).unwrap();
    turn["axis"] = json!({"type": "construction", "name": "Spine"});
    turn["id"] = json!(0);
    for format in [format_string(84), format_string(FORMAT)] {
        let before = s.doc.features.len();
        let e = s.execute("timeline.add", &json!({"feature": turn, "format": format})).unwrap_err().to_string();
        assert_eq!(s.doc.features.len(), before, "{e}");
        let now = s.execute("timeline.add", &json!({"feature": turn})).unwrap_err().to_string();
        assert_eq!(e, now, "refused as a step that says no format is");
    }
}

/// A script has no step that makes a saved cable route: the reply says the routes are left out, and
/// a design whose Cable body follows one is refused instead of replaying into a failed feature.
#[test]
fn cable_routes_are_listed_as_left_out_and_a_cable_body_is_refused() {
    let mut s = Session::default();
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": [], "point": [0, 0, 0]}, {"occurrence": [], "point": [100, 0, 0]}], "od": 5}));
    let r = run(&mut s, "timeline.export_script", json!({}));
    assert_eq!(r["omitted"], json!(["cable routes (route.create)"]), "{r}");

    run(&mut s, "route.body", json!({"route": "Route1"}));
    let e = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
    assert!(e.contains("not supported yet") && e.contains("a Cable body"), "{e}");
}

/// A design in `units` with a parameter `w` of 10 mm.
fn design_in(units: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": units}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    s
}

/// The size of the design's first body, along x, y and z.
fn size(s: &Session) -> [f64; 3] {
    let size = s.model.state().bodies[0].body.exact_bounds().unwrap().size();
    [size.x, size.y, size.z]
}

fn near(got: [f64; 3], want: [f64; 3]) -> bool {
    got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// #43131: a feature read with `timeline.inspect` and added to a design with other units keeps the lengths typed as
/// arithmetic without a unit, its parameters read in the design it is added to.
#[test]
fn a_feature_copied_to_a_design_with_other_units_keeps_its_size() {
    for (from, to, typed, want) in [
        // The issue's box, and the one of its comment.
        ("in", "mm", ["1/4", "0.5", "1 in"], [6.35, 12.7, 25.4]),
        ("in", "mm", ["3/8", "0.75", "2 in"], [9.525, 19.05, 50.8]),
        ("in", "cm", ["1/4", "0.5", "1 in"], [6.35, 12.7, 25.4]),
        ("in", "in", ["1/4", "0.5", "1 in"], [6.35, 12.7, 25.4]),
        ("mm", "in", ["10/2", "3", "=1+1"], [5.0, 3.0, 2.0]),
        ("in", "mm", ["w+1", "2*w", "w/2"], [35.4, 20.0, 5.0]),
        // A number that is a length inside a product, a function or a branch.
        ("in", "mm", ["w + 2*3", "max(w, 1)", "if(gt(w, 1), w, 2)"], [162.4, 25.4, 50.8]),
    ] {
        let mut source = design_in(from);
        let [length, width, height] = typed;
        run(&mut source, "solid.box", json!({"length": length, "width": width, "height": height, "name": "Box", "body_name": "B"}));
        assert!(near(size(&source), want), "{from} {typed:?}: {:?}", size(&source));
        let one = run(&mut source, "timeline.inspect", json!({"feature": "Box"}));
        assert_eq!(one["design_units"], from);
        let listed = run(&mut source, "timeline.inspect", json!({"features": "all"}))["features"][0].clone();
        for feature in [one, listed] {
            let mut target = design_in(to);
            run(&mut target, "timeline.add", json!({"feature": feature}));
            assert!(near(size(&target), want), "{from} to {to} {typed:?}: {:?}", size(&target));
            let reopened = Session::new(solidcraft_doc::Document::from_json(&target.doc.to_json()).unwrap());
            assert!(near(size(&reopened), want), "reopened");
            if from == to {
                assert_eq!(target.doc.features[0].kind, source.doc.features[0].kind, "nothing is written into it");
            }
            run(&mut target, "edit.undo", json!({}));
            assert!(target.doc.features.is_empty(), "one undo step");
        }
    }
}

/// #43131: a length that no unit can be written into is added as it is, and the reply names it: here one that rounds
/// a length to the design's unit.
#[test]
fn a_length_that_cannot_keep_its_size_is_named_in_the_reply() {
    let mut source = design_in("in");
    run(&mut source, "solid.box", json!({"length": "round(3*w)", "width": "1/4", "height": "1 in", "name": "Box", "body_name": "B"}));
    let feature = run(&mut source, "timeline.inspect", json!({"feature": "Box"}));
    let mut target = design_in("mm");
    let r = run(&mut target, "timeline.add", json!({"feature": feature}));
    assert_eq!(r["error"], Value::Null, "{r}");
    assert!(
        r["warning"].as_str().is_some_and(|w| w.starts_with("`round(3*w)` was typed in a design whose unit is in, and is read in mm here")),
        "{r}"
    );
    assert!(near(size(&target), [30.0, 6.35, 25.4]), "the other lengths keep their size: {:?}", size(&target));
    // In the same units there is nothing to say.
    let mut target = design_in("in");
    let r = run(&mut target, "timeline.add", json!({"feature": feature}));
    assert_eq!((&r["error"], &r["warning"]), (&Value::Null, &Value::Null), "{r}");
}

/// #43131: a length nested as deeply as an expression may be keeps its size, with no parentheses written around it.
#[test]
fn a_length_nested_to_the_limit_keeps_its_size() {
    let nested = |n: usize| format!("{}1/4{}", "(".repeat(n), ")".repeat(n));
    let none = |name: &str| Err(solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")));
    let deepest = (1..200).take_while(|n| solidcraft_doc::expr::eval_with(&nested(*n), &none).is_ok()).last().unwrap();
    let mut source = design_in("in");
    run(&mut source, "solid.box", json!({"length": nested(deepest), "width": "1 in", "height": "1 in", "name": "Box", "body_name": "B"}));
    let feature = run(&mut source, "timeline.inspect", json!({"feature": "Box"}));
    let mut target = design_in("mm");
    let r = run(&mut target, "timeline.add", json!({"feature": feature}));
    assert_eq!((&r["error"], &r["warning"]), (&Value::Null, &Value::Null), "{r}");
    assert!(near(size(&target), [6.35, 25.4, 25.4]), "{:?}", size(&target));
}

/// #43131: only lengths keep their unit: a count and an angle typed as arithmetic are the same in every design.
#[test]
fn counts_and_angles_of_a_copied_feature_are_not_lengths() {
    let mut source = design_in("in");
    let mut target = design_in("mm");
    run(&mut source, "solid.box", json!({"length": "1/4", "width": "1/4", "height": "1/4", "name": "Box", "body_name": "B"}));
    let row = json!({"bodies": ["B"], "dir1": [1, 0, 0], "count1": "1+2", "spacing1": "1/2", "name": "Row"});
    run(&mut source, "solid.pattern.rectangular", row);
    let ring = json!({"bodies": ["B"], "axis": "Z", "count": "4/2", "angle": "180/2", "name": "Ring"});
    run(&mut source, "solid.pattern.circular", ring);
    for name in ["Box", "Row", "Ring"] {
        let feature = run(&mut source, "timeline.inspect", json!({"feature": name}));
        run(&mut target, "timeline.add", json!({"feature": feature}));
    }
    let places = |s: &Session| -> Vec<[i64; 3]> {
        let low = |b: &solidcraft_doc::ModelBody| b.body.exact_bounds().unwrap().min;
        s.model.state().bodies.iter().map(low).map(|p| [p.x, p.y, p.z].map(|v| (v * 1e4).round() as i64)).collect()
    };
    assert_eq!(places(&source).len(), 4);
    assert_eq!(places(&target), places(&source));
    let texts = |s: &Session, name: &str| -> Vec<String> { s.doc.find_feature(name).unwrap().kind.inputs().into_iter().map(|i| i.1).collect() };
    assert_eq!(texts(&target, "Ring"), texts(&source, "Ring"), "a count and an angle stay as typed");
}

/// #43131: a feature that names no units is read in this design's, as before, and one that names a unit no design
/// has is refused.
#[test]
fn a_recorded_feature_without_units_is_read_as_before() {
    let mut source = design_in("in");
    run(&mut source, "solid.box", json!({"length": "1/4", "width": "0.5", "height": "1 in", "name": "Box", "body_name": "B"}));
    let mut feature = run(&mut source, "timeline.inspect", json!({"feature": "Box"}));
    feature.as_object_mut().unwrap().remove("design_units");
    let mut target = design_in("mm");
    run(&mut target, "timeline.add", json!({"feature": feature}));
    assert!(near(size(&target), [0.25, 12.7, 25.4]), "{:?}", size(&target));
    let mut target = design_in("mm");
    for wrong in [json!("inch"), json!("deg"), json!(1)] {
        feature["design_units"] = wrong.clone();
        let error = target.execute("timeline.add", &json!({"feature": feature})).unwrap_err().to_string();
        assert!(error.contains("`feature.design_units` must be"), "{wrong}: {error}");
        assert!(target.doc.features.is_empty(), "{wrong}");
    }
}
