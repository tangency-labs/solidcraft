//! #630: the Box, Cylinder, Sphere, Torus and Coil dialogs show the unit of their sizes, as the
//! other dialogs do ("10 mm"), in the design's units. OK makes what the bare numbers made before,
//! and a bare number typed into a field still means the design's units. #5638: the Box dialog
//! places the box by its corner or centre, the Cylinder and Cone dialogs by their base and the
//! Sphere and Torus dialogs by their centre, typed or picked.

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::Session;

use crate::dialogs::{Kind, apply_commands};
use crate::scenario::Harness;

/// The primitives with their sizes as a bare number reads them: the command and fields.
const PRIMITIVES: [(&str, &[(&str, &str)]); 5] = [
    ("solid.box", &[("length", "20"), ("width", "20"), ("height", "20")]),
    ("solid.cylinder", &[("diameter", "20"), ("height", "20")]),
    ("solid.sphere", &[("diameter", "20")]),
    ("solid.torus", &[("major", "20"), ("minor", "5")]),
    ("solid.coil", &[("diameter", "40"), ("revolutions", "4"), ("pitch", "8"), ("section_size", "3")]),
];

/// #12418: the radius a new Solid Fillet opens at, per design unit: the 2 mm the tool ships
/// with, shown in the design's units.
const FILLET_RADII: &[(&str, &str)] = &[("mm", "2 mm"), ("cm", "0.2 cm"), ("m", "0.002 m"), ("in", "0.07874 in"), ("ft", "0.006562 ft")];

/// A design in `units`, with nothing in it.
fn design(units: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    if units != "mm" {
        h.app.run("document.units", json!({ "units": units })).unwrap();
    }
    h.frames(2);
    h
}

/// The open dialog's fields.
fn fields(h: &Harness) -> Vec<(&'static str, String)> {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Primitive { fields, .. }) => fields.clone(),
        other => panic!("no primitive dialog: {other:?}"),
    }
}

/// Every field shows its text in its row, as a person sees it, under a label in words
/// ("Section size"), not the command's parameter name.
fn assert_shown(h: &Harness, fields: &[(&str, String)]) {
    for (key, text) in fields {
        let label = solidcraft_ui_text::tr_by_id(crate::dialogs::primitive_label(key));
        assert!(label.starts_with(char::is_uppercase) && !label.contains('_'), "the {key} row is labelled {label:?}");
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        assert!(
            nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some(label) && n.value() == Some(text)),
            "the {label} editor shows {text:?}"
        );
    }
}

/// Replace a field's text by typing, as a person does.
fn type_into(h: &mut Harness, key: &str, text: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:{}", crate::dialogs::primitive_label(key))}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
}

fn tool_form_tree(h: &Harness) -> Value {
    let view = h
        .app
        .describe_modules(&h.ctx, crate::module_host::Describe { module: Some(crate::ui_intent::ModuleId::new("tool").unwrap()), all: false })
        .unwrap();
    let panel = &view["modules"][0];
    assert_eq!(panel["role"], "tool_panel", "{view}");
    assert_eq!(panel["visible"], true);
    panel.clone()
}

// Check every text slot, including nested groups, choice labels and deferred placeholders.
fn assert_resolved_tool_text(cmd: &str, value: &Value) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| assert_resolved_tool_text(cmd, item)),
        Value::Object(object) => {
            if let Some(text) = object.get("user").and_then(Value::as_str) {
                assert!(!text.starts_with("ui."), "{cmd} exposed a message id: {text}");
            }
            object.values().for_each(|item| assert_resolved_tool_text(cmd, item));
        }
        _ => {}
    }
}

#[test]
fn tool_form_describes_open_tool_families() {
    for cmd in ["solid.box", "solid.fillet", "solid.hole", "weld.create", "sketch.mirror"] {
        let mut h = design("mm");
        if cmd.starts_with("sketch.") {
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        }
        h.app.start(cmd);
        h.frames(3);
        let view = tool_form_tree(&h);
        let root = &view["root"];
        assert_eq!(root["id"], "tool", "{cmd}");
        assert!(
            root["kind"]["group"]["children"].as_array().unwrap().iter().any(|n| !n["id"].as_str().unwrap().contains("footer:")),
            "{cmd}: {view}"
        );
        assert_resolved_tool_text(cmd, root);
        let node: crate::ui_intent::Node = serde_json::from_value(root.clone()).unwrap();
        // Tree validation checks ID uniqueness, including nested groups.
        if let Err(errors) = crate::ui_intent::validate(&node) {
            panic!("{cmd}: {errors:?}");
        }
        let children = root["kind"]["group"]["children"].as_array().unwrap();
        if cmd == "solid.box" {
            for name in ["length", "width", "height", "body_name"] {
                let id = format!("tool/{name}");
                let field = children.iter().find(|n| n["id"] == id).unwrap();
                assert_eq!(field["kind"]["value"]["label"]["user"], solidcraft_ui_text::tr_by_id(&format!("ui.{name}")));
            }
        }
        let expected: &[&str] = match cmd {
            "solid.box" => &["Point"],
            "solid.fillet" => &["Edges"],
            "solid.hole" => &["Face", "Reference 1", "Reference 2", "Target Bodies"],
            _ => continue,
        };
        let picks: Vec<_> = children.iter().filter(|n| n["id"].as_str().unwrap().starts_with("tool/pick")).collect();
        assert_eq!(picks.len(), expected.len(), "{cmd}: {picks:?}");
        for (i, label) in expected.iter().enumerate() {
            assert_eq!(picks[i]["id"], format!("tool/pick_{i}"));
            assert_eq!(picks[i]["kind"]["deferred"]["placeholder"]["user"], solidcraft_ui_text::tr_label(label));
        }
    }
}

fn tool_form_set(h: &mut Harness, instance: &Value, phase: &str, set: Value) -> Value {
    tool_form_set_field(h, instance, "width", phase, set)
}

fn tool_form_set_field(h: &mut Harness, instance: &Value, field: &str, phase: &str, set: Value) -> Value {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = json!({"node":format!("tool/{field}"),"instance":instance,"act":{"set":set},"phase":phase});
    h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
    h.frames(2);
    h.app.finish_module_replies();
    rx.try_recv().unwrap()["result"]["results"][0]["outcome"].clone()
}

#[test]
fn tool_form_whole_value_edit_matches_typing_and_cancel_restores() {
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    let instance = tool_form_tree(&h)["instance"].clone();
    let before = fields(&h);
    for value in [json!({"expression":"NaN"}), json!({"expression":"1e300"}), json!({"expression":"1".repeat(65537)}), json!({"bool":true})] {
        assert_eq!(tool_form_set(&mut h, &instance, "commit", value), "invalid");
    }
    assert_eq!(fields(&h), before);
    let set = json!({"expression":"32 mm"});
    assert_eq!(tool_form_set(&mut h, &instance, "live", set.clone()), "handled");
    assert_eq!(fields(&h)[1].1, "32 mm");
    assert_eq!(tool_form_set(&mut h, &instance, "cancel", set.clone()), "handled");
    assert_eq!(fields(&h), before);
    assert_eq!(tool_form_set(&mut h, &instance, "live", set.clone()), "handled");
    assert_eq!(tool_form_set(&mut h, &instance, "commit", set.clone()), "handled");
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.step(&json!({"key":"Z","cmd":true})).unwrap();
    assert_eq!(fields(&h), before);
    h.call("ui.key", json!({"key":"Escape"}));
    h.app.start("solid.box");
    h.frames(3);
    assert_eq!(tool_form_set(&mut h, &instance, "commit", set), "stale");
    assert_eq!(fields(&h), before);
    type_into(&mut h, "width", "32 mm");
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), command);
}

#[test]
fn tool_form_applies_each_set_in_one_request() {
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    let instance = tool_form_tree(&h)["instance"].clone();
    let (tx, rx) = std::sync::mpsc::channel();
    // Width draws after length, so the second Set must wait for another pass.
    let p = json!({"intents":[
        {"node":"tool/width","instance":instance,"act":{"set":{"expression":"40 mm"}},"phase":"commit"},
        {"node":"tool/length","instance":instance,"act":{"set":{"expression":"30 mm"}},"phase":"commit"}
    ]});
    h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
    // These can occur during logic-only ticks, before the next panel presentation.
    for _ in 0..4 {
        h.app.finish_module_replies();
    }
    assert!(matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
    h.frames(3);
    let result = rx.try_recv().unwrap();
    assert_eq!(
        result["result"]["results"],
        json!([
            {"node":"tool/width","outcome":"handled"}, {"node":"tool/length","outcome":"handled"}
        ])
    );
    assert_eq!(fields(&h)[0].1, "30 mm");
    assert_eq!(fields(&h)[1].1, "40 mm");
    h.step(&json!({"key":"Z","cmd":true})).unwrap();
    assert_eq!(fields(&h)[0].1, "20 mm");
    assert_eq!(fields(&h)[1].1, "40 mm");
}

#[test]
fn tool_form_queued_set_expires_when_panel_stops_drawing() {
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    let instance = tool_form_tree(&h)["instance"].clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let p = json!({"node":"tool/width","instance":instance,"act":{"set":{"expression":"40 mm"}},"phase":"commit"});
    h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
    h.app.dialog = None;
    h.frames(2);
    assert_eq!(rx.try_recv().unwrap()["result"]["results"][0]["outcome"], "stale");
}

#[test]
fn tool_form_cancel_keeps_other_live_undo_baseline() {
    for order in [[("width", "40 mm"), ("length", "30 mm")], [("length", "30 mm"), ("width", "40 mm")]] {
        let mut h = design("mm");
        h.app.start("solid.box");
        h.frames(3);
        let instance = tool_form_tree(&h)["instance"].clone();
        let before = fields(&h);
        for (field, value) in order {
            assert_eq!(tool_form_set_field(&mut h, &instance, field, "live", json!({"expression":value})), "handled");
        }
        assert_eq!(tool_form_set_field(&mut h, &instance, "length", "cancel", json!({"expression":"30 mm"})), "handled");
        assert_eq!(fields(&h)[0].1, before[0].1);
        assert_eq!(fields(&h)[1].1, "40 mm");
        assert_eq!(tool_form_set_field(&mut h, &instance, "width", "commit", json!({"expression":"40 mm"})), "handled");
        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        assert_eq!(fields(&h), before);
    }
}

fn ok(h: &mut Harness) {
    // The preview computes off the window thread and the window's height changes while it says
    // so: wait for it, as a person does, so the click lands where OK now is.
    for _ in 0..3000 {
        if !h.app.preview.busy && h.app.applying.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "OK closes the dialog: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

/// The volume of everything in the design (mm³).
fn volume(s: &mut Session) -> f64 {
    s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

/// The size of the design's only body (mm).
fn size(s: &mut Session) -> [f64; 3] {
    let r = s.execute("inspect.measure", &json!({})).unwrap();
    let b = &r["bodies"][0]["bbox"];
    std::array::from_fn(|i| b["max"][i].as_f64().unwrap() - b["min"][i].as_f64().unwrap())
}

fn assert_size(s: &mut Session, want: [f64; 3]) {
    let got = size(s);
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{got:?}, want {want:?}");
}

/// The volume the command makes from the bare numbers in a design in `units` (what the dialog
/// made before its fields showed units).
fn bare_volume(units: &str, cmd: &str, sizes: &[(&str, &str)]) -> f64 {
    let mut s = Session::default();
    s.execute("document.units", &json!({ "units": units })).unwrap();
    let params: serde_json::Map<String, Value> = sizes.iter().map(|(k, v)| ((*k).to_string(), json!(v))).collect();
    s.execute(cmd, &Value::Object(params)).unwrap();
    volume(&mut s)
}

#[test]
fn primitive_dialogs_show_millimetres_and_make_the_same_sizes() {
    for (cmd, sizes) in PRIMITIVES {
        let mut h = design("mm");
        h.app.start(cmd);
        h.frames(3);
        let shown = fields(&h);
        let want: Vec<(&str, String)> =
            sizes.iter().map(|(k, v)| (*k, if *k == "revolutions" { (*v).to_string() } else { format!("{v} mm") })).collect();
        assert_eq!(shown, want, "{cmd}");
        assert_shown(&h, &shown);
        // OK sends the fields' texts, units and all.
        let (id, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert_eq!(id, cmd);
        for (k, v) in &want {
            assert_eq!(params[*k], json!(v), "{cmd} {k}");
        }
        ok(&mut h);
        let made = volume(&mut h.app.session);
        let before = bare_volume("mm", cmd, sizes);
        assert!(made > 0.0 && (made - before).abs() < 1e-6 * before, "{cmd}: {made} mm³, the bare numbers made {before} mm³");
    }
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    ok(&mut h);
    assert_size(&mut h.app.session, [20.0, 20.0, 20.0]);
}

#[test]
fn in_an_inch_design_primitive_dialogs_show_inches_and_read_bare_numbers_as_inches() {
    for (cmd, sizes) in PRIMITIVES {
        let mut h = design("in");
        h.app.start(cmd);
        h.frames(3);
        let shown = fields(&h);
        let want: Vec<(&str, String)> =
            sizes.iter().map(|(k, v)| (*k, if *k == "revolutions" { (*v).to_string() } else { format!("{v} in") })).collect();
        assert_eq!(shown, want, "{cmd}");
        assert_shown(&h, &shown);
        ok(&mut h);
        // The same size the bare numbers made in an inch design.
        let made = volume(&mut h.app.session);
        let before = bare_volume("in", cmd, sizes);
        assert!(made > 0.0 && (made - before).abs() < 1e-6 * before, "{cmd}: {made} mm³, the bare numbers made {before} mm³");
    }
    // A bare number typed into a field is in the design's units; a typed unit is honoured.
    let mut h = design("in");
    h.app.start("solid.box");
    h.frames(3);
    type_into(&mut h, "width", "2");
    type_into(&mut h, "height", "10 mm");
    h.frames(2);
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((&params["length"], &params["width"], &params["height"]), (&json!("20 in"), &json!("2 in"), &json!("10 mm")));
    ok(&mut h);
    assert_size(&mut h.app.session, [508.0, 50.8, 10.0]);
}

#[test]
fn a_centimetre_design_shows_centimetres() {
    let mut h = design("cm");
    h.app.start("solid.sphere");
    h.frames(3);
    assert_eq!(fields(&h), vec![("diameter", "20 cm".to_string())]);
    ok(&mut h);
    assert_size(&mut h.app.session, [200.0, 200.0, 200.0]);
}

/// The sizes a primitive feature keeps, as stored.
fn stored(h: &Harness, id: u64) -> Vec<String> {
    use solidcraft_engine::doc::FeatureKind;
    match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Box { length, width, height, .. }) => vec![length.to_string(), width.to_string(), height.to_string()],
        Some(FeatureKind::Cylinder { radius, height, .. }) => vec![radius.to_string(), height.to_string()],
        Some(FeatureKind::Sphere { radius, .. }) => vec![radius.to_string()],
        Some(FeatureKind::Torus { major, minor, .. }) => vec![major.to_string(), minor.to_string()],
        other => panic!("not a primitive: {other:?}"),
    }
}

#[test]
fn editing_a_primitive_after_the_design_goes_to_inches_keeps_its_millimetres() {
    // Made by a script in a millimetre design, then the design goes to inches: bare sizes are
    // still millimetres, and Edit shows them so; OK without a change keeps the part. Sizes with
    // a unit, expressions and parameters show as they are kept.
    let mut h = design("mm");
    h.app.run("parameters.add", json!({"name": "w", "expression": "6 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": "w", "height": 20})).unwrap();
    h.app.run("solid.cylinder", json!({"diameter": "10 mm", "height": 12, "base": [60, 0, 0], "operation": "new"})).unwrap();
    h.app.run("solid.sphere", json!({"radius": 4, "center": [0, 60, 0], "operation": "new"})).unwrap();
    h.app.run("solid.torus", json!({"major": 10, "minor": "2 mm", "center": [60, 60, 0], "operation": "new"})).unwrap();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.frames(2);
    let before = volume(&mut h.app.session);
    let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
    // What OK keeps: the cylinder's diameter is kept as the radius `(10 mm) / 2`, and Edit shows
    // the diameter it was typed as (#6609).
    let want: [(&[(&str, &str)], &[&str]); 4] = [
        (&[("length", "40 mm"), ("width", "w"), ("height", "20 mm")], &["40 mm", "w", "20 mm"]),
        (&[("diameter", "10 mm"), ("height", "12 mm")], &["(10 mm) / 2", "12 mm"]),
        (&[("radius", "4 mm")], &["4 mm"]),
        (&[("major", "10 mm"), ("minor", "2 mm")], &["10 mm", "2 mm"]),
    ];
    assert_eq!(ids.len(), want.len());
    for (id, (want, kept)) in ids.into_iter().zip(want) {
        h.app.edit_feature(id);
        h.frames(3);
        let shown = fields(&h);
        assert_eq!(shown, want.iter().map(|(k, v)| (*k, (*v).to_string())).collect::<Vec<_>>());
        assert_shown(&h, &shown);
        ok(&mut h);
        assert_eq!(stored(&h, id), kept);
        let after = volume(&mut h.app.session);
        assert!((after - before).abs() < 1e-6 * before, "the part is unchanged: {after} mm³, was {before} mm³");
    }
    // A size typed bare in the edit is in the design's units, as anywhere else.
    let first = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    h.app.edit_feature(first);
    h.frames(3);
    type_into(&mut h, "height", "1");
    h.frames(2);
    ok(&mut h);
    let r = h.app.session.execute("inspect.measure", &json!({})).unwrap();
    let height = r["bodies"].as_array().unwrap().iter().map(|b| b["bbox"]["max"][2].as_f64().unwrap()).fold(f64::MIN, f64::max);
    assert!((height - 25.4).abs() < 1e-6, "1 in tall: {height}");
}

#[test]
fn editing_in_a_millimetre_design_keeps_the_sizes_as_they_are_kept() {
    // A bare number already means millimetres here: Edit shows and sends it as kept, so OK
    // without a change leaves the feature (and the active configuration's match) alone.
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let (id, length) = h.app.session.doc.features.first().map(|f| (f.id, f.param_names[0].clone())).unwrap();
    h.app.run("config.configure", json!({ "params": [length] })).unwrap();
    h.app.run("config.activate", json!({"row": "Default"})).unwrap();
    assert!(h.app.session.doc.configuration_matches());
    h.app.edit_feature(id);
    h.frames(3);
    let shown = fields(&h);
    assert_eq!(shown, vec![("length", "40".to_string()), ("width", "30".to_string()), ("height", "20".to_string())]);
    ok(&mut h);
    assert_eq!(stored(&h, id), ["40", "30", "20"]);
    assert!(h.app.session.doc.configuration_matches(), "an edit without a change keeps the configuration matched");
    assert_size(&mut h.app.session, [40.0, 30.0, 20.0]);
}

/// Click one choice of the dialog's Size row (Diameter | Radius), as a person does.
fn size_choice(h: &mut Harness, choice: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:Size:{choice}")}})).unwrap();
    h.frames(2);
}

#[test]
fn editing_a_cylinder_or_sphere_made_from_a_diameter_shows_that_diameter() {
    // #6609: a diameter given to Cylinder or Sphere is kept as the radius `(D) / 2`. Edit Feature
    // shows the diameter, as the window that made it asked, on Diameter; OK without a change keeps
    // the feature and the part. Small, typical and large sizes.
    for d in ["0.2", "20", "5000"] {
        let mut h = design("mm");
        h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10})).unwrap();
        h.app.run("solid.cylinder", json!({"diameter": d, "height": 20, "base": [40, 25, 10], "operation": "join", "name": "Pin"})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": d, "center": [0, 0, 6000], "operation": "new", "name": "Ball"})).unwrap();
        let before = volume(&mut h.app.session);
        let ids: Vec<u64> = h.app.session.doc.features.iter().skip(1).map(|f| f.id).collect();
        let want: [&[(&str, String)]; 2] = [&[("diameter", format!("{d} mm")), ("height", "20".into())], &[("diameter", format!("{d} mm"))]];
        for (id, want) in ids.into_iter().zip(want) {
            let kept = stored(&h, id);
            assert_eq!(kept[0], format!("({d} mm) / 2"));
            h.app.edit_feature(id);
            h.frames(3);
            assert_eq!(fields(&h), want, "{d}");
            assert_shown(&h, want);
            ok(&mut h);
            assert_eq!(stored(&h, id), kept, "an unchanged edit keeps the radius as it was");
        }
        let after = volume(&mut h.app.session);
        assert!((after - before).abs() <= 1e-9 * before, "{d}: the part is unchanged: {after} mm³, was {before} mm³");
    }
}

#[test]
fn a_saved_design_that_keeps_a_radius_opens_and_edits_it_as_made() {
    // A Cylinder made from a radius (a script's `radius`) opens on Radius. A Sphere's diameter
    // saved before #779 as `(20) / 2` opens as the diameter 20 in the design's units, as an
    // expression's bare number reads: 20 in once the design is in inches. OK keeps both sizes,
    // and a new diameter typed into the Cylinder after switching it to Diameter makes it.
    let mut h = design("mm");
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "name": "Pin"})).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 20, "center": [50, 0, 0], "operation": "new", "name": "Ball"})).unwrap();
    let saved = h.app.session.doc.to_json().replace("(20 mm) / 2", "(20) / 2");
    assert!(saved.contains("\"(20) / 2\""), "the design keeps the older text");
    h.app.session = Session::new(solidcraft_engine::doc::Document::from_json(&saved).unwrap());
    h.app.session.refresh();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.frames(2);
    let before = volume(&mut h.app.session);
    let pi = std::f64::consts::PI;
    let ball_volume = 4.0 / 3.0 * pi * 254.0_f64.det_powi(3);
    assert!((before - (pi * 25.0 * 10.0 + ball_volume)).abs() < 1e-3 * before, "{before}");
    let [pin, ball] = [0, 1].map(|i| h.app.session.doc.features[i].id);
    for (id, want, kept) in
        [(pin, vec![("radius", "5 mm"), ("height", "10 mm")], ["5 mm", "10 mm"].as_slice()), (ball, vec![("diameter", "20 in")], &["(20 in) / 2"])]
    {
        let want: Vec<_> = want.into_iter().map(|(k, v)| (k, v.to_string())).collect();
        h.app.edit_feature(id);
        h.frames(3);
        assert_eq!(fields(&h), want);
        assert_shown(&h, &want);
        ok(&mut h);
        assert_eq!(stored(&h, id), kept);
    }
    let after = volume(&mut h.app.session);
    assert!((after - before).abs() <= 1e-9 * before, "the part is unchanged: {after} mm³, was {before} mm³");
    h.app.edit_feature(pin);
    h.frames(3);
    size_choice(&mut h, "Diameter");
    assert_eq!(fields(&h), [("diameter", "10 mm".to_string()), ("height", "10 mm".to_string())]);
    type_into(&mut h, "diameter", "30 mm");
    h.frames(2);
    ok(&mut h);
    assert_eq!(stored(&h, pin)[0], "(30 mm) / 2");
    let after = volume(&mut h.app.session);
    assert!(((after - before) - pi * (225.0 - 25.0) * 10.0).abs() < 1e-6 * before, "the cylinder is 30 mm across: {after}, was {before}");
}

#[test]
fn the_size_switches_between_diameter_and_radius_and_ok_sends_the_one_shown() {
    // #6609: a new Cylinder asks for a diameter; Radius turns the size into the radius of the same
    // part and OK sends `radius`. Back on Diameter the size is the diameter again, and an
    // expression is wrapped rather than worked out.
    let mut h = design("mm");
    h.app.run("parameters.add", json!({"name": "w", "expression": "12 mm"})).unwrap();
    h.app.start("solid.cylinder");
    h.frames(3);
    assert_eq!(fields(&h), [("diameter", "20 mm".to_string()), ("height", "20 mm".to_string())]);
    size_choice(&mut h, "Radius");
    assert_eq!(fields(&h)[0], ("radius", "10 mm".to_string()));
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["radius"], "10 mm");
    size_choice(&mut h, "Diameter");
    assert_eq!(fields(&h)[0], ("diameter", "20 mm".to_string()));
    type_into(&mut h, "diameter", "w");
    h.frames(2);
    size_choice(&mut h, "Radius");
    assert_eq!(fields(&h)[0], ("radius", "(w) / 2".to_string()));
    size_choice(&mut h, "Diameter");
    assert_eq!(fields(&h)[0], ("diameter", "w".to_string()));
    size_choice(&mut h, "Radius");
    type_into(&mut h, "radius", "7");
    h.frames(2);
    ok(&mut h);
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    assert_eq!(stored(&h, id)[0], "7");
    let v = volume(&mut h.app.session);
    assert!((v - std::f64::consts::PI * 49.0 * 20.0).abs() < 1e-3 * v, "radius 7, height 20: {v}");
    // Edit opens a radius on Radius; Diameter doubles it and keeps the part.
    h.app.edit_feature(id);
    h.frames(3);
    assert_eq!(fields(&h)[0], ("radius", "7".to_string()));
    size_choice(&mut h, "Diameter");
    assert_eq!(fields(&h)[0], ("diameter", "14".to_string()));
    ok(&mut h);
    assert_eq!(stored(&h, id)[0], "(14 mm) / 2");
    assert!((volume(&mut h.app.session) - v).abs() < 1e-9 * v);
    // The Sphere window has the same choice.
    h.app.start("solid.sphere");
    h.frames(3);
    size_choice(&mut h, "Radius");
    assert_eq!(fields(&h), [("radius", "10 mm".to_string())]);
}

#[test]
fn a_size_switched_between_diameter_and_radius_keeps_its_unit_and_its_text() {
    use crate::length_input::{diameter_of, scaled};
    assert_eq!(diameter_of("(20 mm) / 2"), Some("20 mm"));
    assert_eq!(diameter_of("(w + (2 mm)) / 2"), Some("w + (2 mm)"));
    for other in ["10 mm", "(a) / (b) / 2", "(a) + (b) / 2", "() / 2", "w / 2"] {
        assert_eq!(diameter_of(other), None, "{other}");
    }
    for (diameter, radius) in
        [("0.2 mm", "0.1 mm"), ("20 mm", "10 mm"), ("5000 mm", "2500 mm"), ("1 in", "0.5 in"), ("3", "1.5"), ("1e3 mm", "500 mm")]
    {
        assert_eq!(scaled(diameter, false), radius);
    }
    assert_eq!(scaled("7 mm", true), "14 mm");
    assert_eq!(scaled("1,5 mm", true), "3 mm");
    assert_eq!(scaled("w", false), "(w) / 2");
    assert_eq!(scaled("(w) / 2", true), "w");
    assert_eq!(scaled("r + 1 mm", true), "2 * (r + 1 mm)");
    assert_eq!(scaled("2 * (r + 1 mm)", false), "r + 1 mm");
    assert_eq!(scaled("", true), "");
}

#[test]
fn editing_a_coil_reopens_its_dialog_filled_in_and_ok_redefines_it() {
    // #3862: Edit Feature on a coil opens the Coil dialog with every setting it was made with,
    // not the command line; OK changes what was edited and keeps the rest.
    use cad_values::Vec3;
    use solidcraft_engine::doc::{CoilSection, FeatureKind};
    use solidcraft_engine::geom::prelude::*;
    let mut h = design("mm");
    h.app
        .run(
            "solid.coil",
            json!({"diameter": 40, "revolutions": 4, "pitch": 8, "section_size": 3, "section_position": "outside",
                   "clockwise": true, "reversed": true, "start_angle": "30 deg", "base": [5, 0, 0], "axis": [1, 2, 3], "operation": "new"}),
        )
        .unwrap();
    let id = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let shown = fields(&h);
    let want = [("diameter", "40"), ("revolutions", "4"), ("pitch", "8"), ("section_size", "3")];
    assert_eq!(shown, want.iter().map(|(k, v)| (*k, (*v).to_string())).collect::<Vec<_>>());
    assert_shown(&h, &shown);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(d.editing.is_some_and(|(edited, _)| edited == id));
    assert_eq!((&d.extra["section_position"], &d.extra["clockwise"], &d.extra["start_angle"]), (&json!("outside"), &json!(true), &json!("30 deg")));
    assert!(!d.extra.contains_key("section"), "a circular section is the default");
    d.extra.insert("section".into(), json!("square"));
    type_into(&mut h, "pitch", "10");
    h.frames(2);
    ok(&mut h);
    assert_eq!(h.app.session.doc.features.len(), 1, "OK redefines the coil instead of adding one");
    match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Coil { base, axis, reversed, pitch, turns, section, position, clockwise, start_angle, .. }) => {
            assert!(*reversed);
            assert!(
                solidcraft_engine::doc::literal_dir(axis).is_some_and(|a| a.dist(Vec3::new(1.0, 2.0, 3.0).normalized().unwrap()) < 1e-9),
                "{axis:?}"
            );
            assert_eq!((pitch.to_string(), turns.to_string()), ("10".to_string(), "4".to_string()));
            assert_eq!((*section, *position, *clockwise), (CoilSection::Square, 1, true));
            assert_eq!(start_angle.as_ref().map(|a| a.to_string()).as_deref(), Some("30 deg"));
            assert_eq!(base.iter().map(|e| e.to_string()).collect::<Vec<_>>(), ["5", "0", "0"]);
        }
        other => panic!("not a coil: {other:?}"),
    }
}

#[test]
fn editing_a_coil_keeps_an_explicit_axis_origin_expression() {
    let mut h = design("mm");
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[6,1]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("parameters.add", json!({"name":"axis_x","expression":"30 mm"})).unwrap();
    let made = h
        .app
        .run("solid.coil", json!({"axis":{"origin":["axis_x",0,0],"dir":[0,0,1]},"diameter":20,"section_size":1,"revolutions":1,"pitch":8}))
        .unwrap();
    let id = made["feature"].as_u64().unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: sketch }, solidcraft_engine::Sel::Axis { name: "Y".into(), feature: None }];
    h.app.edit_feature(id);
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs.iter().all(|input| input.items.is_empty()));
    type_into(&mut h, "pitch", "10");
    ok(&mut h);
    match &h.app.session.doc.feature(id).unwrap().kind {
        solidcraft_engine::doc::FeatureKind::Coil { axis_ref: Some(solidcraft_engine::doc::AxisRef::Line { origin, .. }), .. } => {
            assert_eq!(origin[0].to_string(), "axis_x");
        }
        other => panic!("expected explicit coil axis: {other:?}"),
    }
}

#[test]
fn editing_a_coil_preserves_its_axis_reference_and_reverse_option() {
    let mut h = design("mm");
    let spin = h.app.run("construct.axis.two_points", json!({"a":{"point":[30,0,0]},"b":{"point":[30,0,10]},"name":"Spin"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    h.app.run("parameters.add", json!({"name":"offset","expression":"40 mm"})).unwrap();
    let reply = h
        .app
        .run(
            "solid.coil",
            json!({
                "axis":"Spin","base":["offset",0,0],"diameter":20,"section_size":1,"revolutions":1,"pitch":8,"reversed":true
            }),
        )
        .unwrap();
    let id = reply["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items, vec![solidcraft_engine::Sel::Axis { name: "Spin".into(), feature: Some(spin) }]);
    assert_eq!(d.extra["reversed"], true);
    assert_eq!(d.extra["axis"], spin.to_string());
    type_into(&mut h, "pitch", "10");
    ok(&mut h);
    match &h.app.session.doc.feature(id).unwrap().kind {
        solidcraft_engine::doc::FeatureKind::Coil { base, axis_ref, reversed, .. } => {
            assert_eq!(base[0].as_str(), "offset");
            assert!(matches!(axis_ref, Some(solidcraft_engine::doc::AxisRef::Construction { feature }) if *feature == spin));
            assert!(*reversed);
        }
        other => panic!("expected coil: {other:?}"),
    }
}

#[test]
fn editing_a_coil_keeps_its_explicit_world_axis_and_saved_base() {
    let mut h = design("mm");
    h.app.run("parameters.add", json!({"name":"offset","expression":"15 mm"})).unwrap();
    let world = json!({"type":"world","axis":"Z"});
    let feature = h
        .app
        .run(
            "solid.coil",
            json!({
                "axis":world,"base":["offset",0,0],"diameter":20,"section_size":1,"revolutions":1,"pitch":8
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    h.app.edit_feature(feature);
    let mut d = h.app.dialog.take().unwrap();
    let command = |d: &crate::dialogs::Dialog| crate::dialogs::apply_commands(&h.app, d).unwrap()[0].1["params"].clone();
    assert_eq!(command(&d)["axis"], world);
    assert_eq!(command(&d)["base"], json!(["offset", 0.0, 0.0]));

    d.active = 1;
    d.pick(&h.app.session, solidcraft_engine::Sel::Axis { name: "Y".into(), feature: None });
    assert_eq!(command(&d)["axis"], json!({"type":"world","axis":"Y"}));
    assert_eq!(command(&d)["base"], json!([0.0, 0.0, 0.0]));
}

#[test]
fn editing_a_coil_keeps_a_saved_sketch_coordinate_axis() {
    use solidcraft_engine::doc::{AxisRef, FeatureKind};

    for (axis, world) in [("x", "Y"), ("y", "Z")] {
        let mut h = design("mm");
        let sketch = h.app.run("sketch.create", json!({"plane":"YZ"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,2],"p1":[12,4]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let id = h.app.run("solid.coil", json!({"sketch":sketch,"axis":world,"revolutions":1,"pitch":8})).unwrap()["feature"].as_u64().unwrap();
        match &mut h.app.session.doc_mut().feature_mut(id).unwrap().kind {
            FeatureKind::Coil { axis_ref, .. } => *axis_ref = Some(AxisRef::SketchAxis { axis: axis.into() }),
            other => panic!("expected a coil: {other:?}"),
        }
        h.app.session.refresh();

        h.app.edit_feature(id);
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[1].items, vec![solidcraft_engine::Sel::Axis { name: axis.into(), feature: None }]);
        let commands = apply_commands(&h.app, d).unwrap();
        assert_eq!(commands[0].1["params"]["axis"], json!({"type":"sketch_axis","axis":axis}));
        type_into(&mut h, "pitch", "10");
        ok(&mut h);
        assert!(matches!(
            &h.app.session.doc.feature(id).unwrap().kind,
            FeatureKind::Coil { axis_ref: Some(AxisRef::SketchAxis { axis: stored }), pitch, .. }
            if stored == axis && pitch.as_str() == "10"
        ));
    }
}

#[test]
fn editing_a_coil_keeps_its_sketch_axis_when_the_profile_owner_changes() {
    use solidcraft_engine::Sel;

    let mut h = design("mm");
    let mut add_sketch = |axis_x| {
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points":[[axis_x,0],[axis_x,10]],"construction":true})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[20,-1],"p1":[22,1]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        sketch
    };
    let original = add_sketch(0);
    let replacement = add_sketch(5);
    let id = h.app.run("solid.coil", json!({"sketch":original,"axis":"l1","revolutions":1,"pitch":8})).unwrap()["feature"].as_u64().unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let params = |d: &crate::dialogs::Dialog| -> serde_json::Value { apply_commands(&h.app, d).unwrap()[0].1["params"].clone() };
    assert_eq!(params(&d)["axis"], json!({"curve":"l1"}));
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { sketch: Some(original), id: "l1".into() }]);

    d.active = 0;
    d.pick(&h.app.session, Sel::Profile { sketch: replacement, index: 0 });
    assert_eq!(params(&d)["sketch"], replacement);
    assert_eq!(params(&d)["axis"], json!({"sketch":original,"curve":"l1"}));

    d.active = 1;
    d.pick(&h.app.session, Sel::SketchCurve { sketch: Some(replacement), id: "l1".into() });
    assert_eq!(params(&d)["axis"], "l1");
}

#[test]
fn editing_a_coil_can_replace_a_deleted_sketch_axis() {
    let mut h = design("mm");
    let sketch = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[30,0],[30,10]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let saved_axis = json!({"sketch":sketch,"curve":"l1"});
    let id = h.app.run("solid.coil", json!({"axis":saved_axis,"diameter":20,"section_size":1,"revolutions":1,"pitch":8})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(d.inputs[1].items, vec![solidcraft_engine::Sel::SketchCurve { id: "l1".into(), sketch: Some(sketch) }]);

    h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
    h.app.run("sketch.delete", json!({"entities":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    assert_eq!(crate::scenario::count_of("dialog:selection:Axis:filled"), Some(0.0));
    assert!(h.widget(&saved_axis.to_string()).is_none());
    let mut d = h.app.dialog.take().expect("Edit Coil opens with a broken axis");
    assert!(d.inputs[1].items.is_empty());
    assert_eq!(d.extra["axis"], saved_axis);
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["params"]["axis"], saved_axis);

    d.active = 1;
    d.pick(&h.app.session, solidcraft_engine::Sel::Axis { name: "Z".into(), feature: None });
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["params"]["axis"], json!({"type":"world","axis":"Z"}));
    h.app.dialog = Some(d);
    h.frames(2);
    ok(&mut h);
    assert!(matches!(
        &h.app.session.doc.feature(id).unwrap().kind,
        solidcraft_engine::doc::FeatureKind::Coil {
            axis_ref: Some(solidcraft_engine::doc::AxisRef::World { axis }), ..
        } if axis == "Z"
    ));
}

/// #3271: cover secondary and optional lengths as well as each tool's primary canvas value.
#[test]
fn operation_length_defaults_follow_every_design_unit() {
    const CASES: &[(&str, &[&str])] = &[
        // The blank before the two walls is the Profile Offset (#36512).
        ("solid.extrude", &["10", "10", "", "", "", "", "2", "1"]),
        ("solid.chamfer", &["1", "1"]),
        ("solid.shell", &["2"]),
        // The last field is the Allowance, blank until the user gives one (#36051).
        ("solid.hole", &["5", "10", "9", "3", "10", "", "", "", "10", "3", ""]),
        ("solid.rib", &["2", "", "", "", ""]),
        ("solid.web", &["2", "", "", "", ""]),
        ("solid.emboss", &["1", "", ""]),
        ("solid.offset_face", &["2"]),
        ("solid.pattern.rectangular", &["20", "20", "100", "100"]),
        ("solid.pattern.path", &["20", ""]),
        ("solid.pipe", &["5", ""]),
        ("solid.bounding_solid", &["2"]),
        ("solid.move", &["0", "0", "0"]),
        ("construct.plane.offset", &["0"]),
        ("inspect.section", &["0"]),
        // The distance, the second distance and the start offset.
        ("surface.extrude", &["10", "", ""]),
        ("surface.offset", &["2"]),
        ("surface.ruled", &["10"]),
        ("surface.thicken", &["2"]),
        ("surface.extend", &["10"]),
        ("surface.stitch", &[""]),
        ("sheet.flange", &["10", "", "20", "", "", "", "", "", ""]),
        ("sheet.hem", &["5", ""]),
        ("sheet.fold", &[""]),
        ("plastic.boss", &["6", "10", "3", "", "", "1", "3", "1"]),
        ("plastic.lip", &["1.5", "2", ""]),
        ("plastic.snap_fit", &["10", "1.5", "5", "1", "2", ""]),
        // Round diameter and rectangular width retain separate drafts across shape changes.
        ("plastic.rest", &["10", "10", "15", "2", ""]),
        ("joint.create", &["0", "0", "0"]),
        ("joint.gear", &["10", "20"]),
        ("joint.rack_pinion", &["10", ""]),
        ("joint.screw", &["1.5", ""]),
        ("joint.cam", &["5"]),
        ("sketch.offset", &["2", "2"]),
        ("sketch.move", &["0", "0"]),
        // Spacing and Spacing 2, then the Extent of each direction (#23878).
        ("sketch.pattern.rectangular", &["20", "20", "40", "40"]),
        ("sketch.fillet", &["2", "2"]),
        ("sketch.chamfer.two_distance", &["2", "2"]),
    ];
    for units in ["mm", "cm", "m", "in", "ft"] {
        let h = design(units);
        for &(command, numbers) in CASES {
            let mut d = crate::dialogs::Dialog::for_command(&h.app, command).unwrap_or_else(|| panic!("no dialog for {command}"));
            let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
            let mut expected: Vec<_> = numbers.iter().map(|n| if n.is_empty() { String::new() } else { format!("{n} {units}") }).collect();
            // Both Extrude distances start at 10 mm, snapped to a round number of the unit (#7407).
            if command == "solid.extrude" {
                let d = match units {
                    "mm" => "10 mm",
                    "cm" => "1 cm",
                    "m" => "0.01 m",
                    "in" => "0.5 in",
                    _ => "0.02 ft",
                };
                expected[0] = d.to_string();
                expected[1] = d.to_string();
            }
            assert_eq!(values, expected, "{command} in {units}");
        }
        // The Solid Fillet's radius is the size the tool ships with (2 mm), shown in the
        // design's units: a radius is bound by the faces beside its edges, and the number 2
        // read in an inch design (50.8 mm) never fits the part (#12418).
        let radius = FILLET_RADII.iter().find_map(|entry| (entry.0 == units).then_some(entry.1)).expect("a design unit");
        let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.fillet").unwrap_or_else(|| panic!("no dialog for solid.fillet"));
        let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
        assert_eq!(values, vec![radius.to_string(), radius.to_string()], "solid.fillet in {units}");
    }
}

/// #12418: a new Solid Fillet opens at the radius the tool ships with, in the design's units.
#[test]
fn operation_length_defaults_keep_the_fillet_radius_at_the_shipped_size() {
    let h = design("in");
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.fillet").unwrap_or_else(|| panic!("no dialog for solid.fillet"));
    let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(values, vec!["0.07874 in".to_string(), "0.07874 in".to_string()], "a new Solid Fillet in an inch design");
}

/// #12418: only the Solid Fillet's radius changes that way. Every other operation keeps the number
/// the design's unit reads, except the Extrude distance, which starts at 10 mm snapped to a round
/// inch number (#7407). The preference brings the old Fillet default back.
#[test]
fn operation_length_defaults_keep_every_other_operation_on_the_design_unit() {
    let h = design("in");
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.extrude").unwrap_or_else(|| panic!("no dialog for solid.extrude"));
    let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(values[0], "0.5 in", "a new Extrude in an inch design starts at 10 mm, snapped");

    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.chamfer").unwrap_or_else(|| panic!("no dialog for solid.chamfer"));
    let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(values[0], "1 in", "a new Chamfer in an inch design");

    // The preference keeps the old default: the number 2 read in the design's units.
    let mut h = design("in");
    h.app.preferences.fillet_legacy_radius = true;
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.fillet").unwrap_or_else(|| panic!("no dialog for solid.fillet"));
    let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(values, vec!["2 in".to_string(), "2 in".to_string()], "the preference keeps the old Fillet default");
}

/// A new Extrude's distance (`extrude_start`): 10 mm by default, shown in the design's unit
/// snapped to a round number of it (#7407); the last new extrude's distance or a typed length
/// when asked for; and the 10 mm again where that value isn't a usable length. The remembered
/// distance is kept with the preferences.
#[test]
fn new_extrude_starts_at_ten_mm_unless_the_preference_asks_for_the_last_or_a_typed_distance() {
    let opened = |h: &Harness| match crate::dialogs::Dialog::for_command(&h.app, "solid.extrude").map(|d| d.kind) {
        Some(Kind::Extrude { distance, .. }) => distance,
        _ => panic!("no dialog for solid.extrude"),
    };
    let mut h = design("in");
    assert_eq!(h.app.preferences.extrude_start, crate::prefs::ExtrudeStart::Fixed);
    assert_eq!(opened(&h), "0.5 in", "the default is 10 mm, snapped to a round inch number");
    // Fixed ignores whatever was applied or typed.
    h.call("ui.prefs", json!({"extrude_custom_distance": "25 mm", "extrude_last_distance": "7 mm"}));
    assert_eq!(opened(&h), "0.5 in");
    h.call("ui.prefs", json!({"extrude_start": "custom"}));
    assert_eq!(opened(&h), "25 mm");
    h.call("ui.prefs", json!({"extrude_custom_distance": "0 mm"}));
    assert_eq!(opened(&h), "0 mm", "custom start distance accepts 0 mm (#32393)");
    h.call("ui.prefs", json!({"extrude_custom_distance": "0"}));
    assert_eq!(opened(&h), "0", "custom start distance accepts bare 0 (#32393)");
    h.call("ui.prefs", json!({"extrude_custom_distance": ""}));
    assert_eq!(opened(&h), "0.5 in", "an empty custom value still falls back to the fixed 10 mm");
    h.call("ui.prefs", json!({"extrude_custom_distance": "nonsense"}));
    assert_eq!(opened(&h), "0.5 in", "a custom value that isn't a length gives the fixed 10 mm");
    h.call("ui.prefs", json!({"extrude_start": "last_used", "extrude_last_distance": "0 mm"}));
    assert_eq!(opened(&h), "0.5 in", "last_used ignores zero distance");
    h.call("ui.prefs", json!({"extrude_start": "last_used", "extrude_last_distance": ""}));
    assert_eq!(opened(&h), "0.5 in", "no extrude applied yet");
    h.call("ui.prefs", json!({"extrude_last_distance": "7 mm"}));
    assert_eq!(opened(&h), "7 mm");
    let mut other = design("in");
    other.app.load_prefs(&h.app.prefs());
    assert_eq!(opened(&other), "7 mm", "kept with the preferences");
    // A saved Custom 0 mm persists across restart / load_prefs, while confirming a zero-thickness
    // extrusion remains prohibited (#32393).
    h.call("ui.prefs", json!({"extrude_start": "custom", "extrude_custom_distance": "0 mm"}));
    let mut restarted = design("mm");
    restarted.app.load_prefs(&h.app.prefs());
    assert_eq!(opened(&restarted), "0 mm", "custom 0 mm survives restart");
    restarted.app.run("sketch.create", json!({"plane":"XY", "name": "Base"})).unwrap();
    restarted.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
    restarted.app.run("sketch.finish", json!({})).unwrap();
    restarted.app.start("solid.extrude");
    restarted.frames(2);
    let sketch = restarted.app.session.doc.find_feature("Base").unwrap().id;
    let d = restarted.app.dialog.as_mut().unwrap();
    assert!(matches!(&d.kind, Kind::Extrude { distance, .. } if distance == "0 mm"));
    d.inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    let d = restarted.app.dialog.as_ref().unwrap();
    let cmds = crate::dialogs::apply_commands(&restarted.app, d).unwrap();
    assert!(restarted.app.run(&cmds[0].0, cmds[0].1.clone()).is_err(), "confirming a zero-thickness extrusion stays refused");
    assert_eq!(
        serde_json::from_value::<crate::prefs::Prefs>(json!({"extrude_start": "later"})).unwrap().extrude_start,
        crate::prefs::ExtrudeStart::Fixed
    );
    assert!(crate::prefs::set(&mut h.app, &json!({"extrude_start": "later"})).is_err(), "asked for by name, an unknown choice is refused");
}

/// "Last used" remembers the distance of a new extrude applied from its dialog, not an edited
/// one's, nor a Through All extent.
#[test]
fn last_used_extrude_distance_comes_from_new_extrudes_applied_in_the_dialog() {
    let mut h = design("mm");
    h.call("ui.prefs", json!({"extrude_start": "last_used"}));
    h.app.run("sketch.create", json!({"plane":"XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    if let Kind::Extrude { distance, .. } = &mut d.kind {
        *distance = "12.5 mm".into();
    }
    h.frames(3);
    ok(&mut h);
    assert!((volume(&mut h.app.session) - 40.0 * 30.0 * 12.5).abs() < 1e-6);
    assert_eq!(h.app.preferences.extrude_last_distance, "12.5 mm");
    let d = crate::dialogs::Dialog::for_command(&h.app, "solid.extrude").unwrap();
    assert!(matches!(&d.kind, Kind::Extrude { distance, .. } if distance == "12.5 mm"), "the next new Extrude starts there");
    let mut edited = d.clone();
    if let Kind::Extrude { distance, .. } = &mut edited.kind {
        *distance = "3 mm".into();
    }
    edited.editing = Some((1, None));
    assert_eq!(crate::dialogs::remembered_extrude_distance(&h.app, &edited), None, "an edited extrude doesn't count");
    let mut through = d.clone();
    if let Kind::Extrude { distance, all, .. } = &mut through.kind {
        *distance = "3 mm".into();
        *all = true;
    }
    assert_eq!(crate::dialogs::remembered_extrude_distance(&h.app, &through), None, "Through All has no distance");
}

#[test]
fn length_input_expressions_and_computed_values_round_trip_without_display_rounding() {
    use solidcraft_engine::doc::expr::Kind as K;
    for (units, scale) in [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)] {
        let mut h = design(units);
        h.app.run("parameters.add", json!({"name":"span","expression":"12 mm"})).unwrap();
        for (text, expected) in [
            ("0.25", 0.25 * scale),
            ("1 / 4", 0.25 * scale),
            ("0,25", 0.25 * scale),
            ("0,25 + max(1,2)", 2.25 * scale),
            ("2 mm", 2.0),
            ("span / 2", 6.0),
            ("span + 2 mm", 14.0),
        ] {
            let value = crate::length_input::eval(&h.app.session.doc, text, K::Length).unwrap();
            assert!((value - expected).abs() < 1e-9, "{units}: {text} -> {value}");
        }
        for mm in [0.0, -12.3456789123, 0.0000123456789, 25.4, 123456.789123] {
            let text = crate::length_input::model(&h.app.session.doc, mm);
            assert!(text.ends_with(units), "{text}");
            let value = crate::length_input::eval(&h.app.session.doc, &text, K::Length).unwrap();
            assert!((value - mm).abs() < 1e-10 * mm.abs().max(1.0), "{text} -> {value}, wanted {mm}");
        }
        for text in ["", "NaN", "1e400", "2 deg", "missing_parameter"] {
            assert!(crate::length_input::eval(&h.app.session.doc, text, K::Length).is_err(), "{text}");
        }
        assert_eq!(crate::length_input::expression(&h.app.session.doc, "45", K::Angle), "45");
        assert_eq!(crate::length_input::expression(&h.app.session.doc, "3", K::Unitless), "3");
        assert_eq!(crate::length_input::expression(&h.app.session.doc, "span / 2", K::Length), "span / 2");
    }
}

#[test]
fn inch_extrude_secondary_lengths_and_unchanged_edit_keep_their_physical_sizes() {
    let mut h = design("mm");
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("solid.extrude", json!({"distance":10,"distance2":5})).unwrap();
    let feature = h.app.session.doc.features.last().unwrap().id;
    let before = volume(&mut h.app.session);
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.edit_feature(feature);
    h.frames(3);
    let Kind::Extrude { distance, distance2, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("no extrude") };
    assert_eq!((distance.as_str(), distance2.as_str()), ("10 mm", "5 mm"));
    ok(&mut h);
    assert!((volume(&mut h.app.session) - before).abs() < 1e-6);
    h.app.edit_feature(feature);
    if let Kind::Extrude { distance, distance2, start, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *distance = "0.25".into();
        *distance2 = "2 mm".into();
        *start = "0.125".into();
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let p = &commands[0].1["params"];
    assert_eq!((&p["distance"], &p["distance2"], &p["start_offset"]), (&json!("0.25 in"), &json!("2 mm"), &json!("0.125 in")));
    h.frames(3);
    ok(&mut h);
    let measurements = h.app.session.execute("inspect.measure", &json!({})).unwrap();
    let bbox = &measurements["bodies"][0]["bbox"];
    assert!((bbox["max"][2].as_f64().unwrap() - 9.525).abs() < 1e-6);
    let reopened = Session::new(solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap());
    assert_eq!(reopened.doc.length_inputs(), h.app.session.doc.length_inputs());
}

/// The Cone dialog (#5641) shows its three sizes in the design's units with a full cone by
/// default, makes what the bare numbers make, and its Edit shows the typed diameters (#37527); a top
/// diameter typed there makes a frustum, and the operation is sent as chosen.
#[test]
fn cone_dialog_makes_a_cone_and_edits_it_into_a_frustum() {
    let sizes: &[(&str, &str)] = &[("diameter", "20"), ("top_diameter", "0"), ("height", "20")];
    let mut h = design("mm");
    h.app.start("solid.cone");
    h.frames(3);
    let shown = fields(&h);
    let want: Vec<(&str, String)> = sizes.iter().map(|(k, v)| (*k, format!("{v} mm"))).collect();
    assert_eq!(shown, want);
    assert_shown(&h, &shown);
    ok(&mut h);
    let made = volume(&mut h.app.session);
    let before = bare_volume("mm", "solid.cone", sizes);
    assert!((made - before).abs() < 1e-6 * before, "{made} mm³, the bare numbers made {before} mm³");
    let full = std::f64::consts::PI * 100.0 * 20.0 / 3.0;
    assert!((made - full).abs() < 2e-3 * full, "{made} vs {full}");
    // (The round base is measured on its facets: within a micrometre or so of 20 mm across.)
    let got = size(&mut h.app.session);
    assert!(got.iter().all(|g| (g - 20.0).abs() < 1e-3), "{got:?}");
    // Edit shows the diameters that were typed; a top diameter makes a frustum.
    let id = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let shown = fields(&h);
    assert_eq!(shown, want);
    assert_shown(&h, &shown);
    type_into(&mut h, "top_diameter", "8");
    h.frames(2);
    ok(&mut h);
    let frustum = std::f64::consts::PI * 20.0 * (100.0 + 40.0 + 16.0) / 3.0;
    let got = volume(&mut h.app.session);
    assert!((got - frustum).abs() < 2e-3 * frustum, "{got} vs {frustum}");
    assert_eq!(h.app.session.doc.features.len(), 1, "the edit changed the cone in place");
    // The operation choice reaches the command.
    h.app.start("solid.cone");
    h.frames(3);
    if let Some(Kind::Primitive { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 2;
    }
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(params["operation"], json!("cut"));
}

/// A cone's two sizes are both diameters or both radii (#37527). One made with a radius and a top
/// diameter opens on Radius with plain numbers; the Size row switches both and the cone stays as it is.
#[test]
fn a_cones_size_row_switches_both_of_its_sizes() {
    let mut h = design("mm");
    h.app.run("solid.cone", json!({"radius": 75, "top_diameter": 50, "height": 350})).unwrap();
    let before = volume(&mut h.app.session);
    let id = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let sizes = |h: &Harness| fields(h).into_iter().take(2).collect::<Vec<_>>();
    assert_eq!(sizes(&h), [("radius", "75".to_string()), ("top_radius", "25 mm".to_string())]);
    size_choice(&mut h, "Diameter");
    assert_eq!(sizes(&h), [("diameter", "150".to_string()), ("top_diameter", "50 mm".to_string())]);
    size_choice(&mut h, "Radius");
    assert_eq!(sizes(&h), [("radius", "75".to_string()), ("top_radius", "25 mm".to_string())]);
    size_choice(&mut h, "Diameter");
    ok(&mut h);
    let after = volume(&mut h.app.session);
    assert!((after - before).abs() <= 1e-9 * before, "the cone is unchanged: {after} mm³, was {before} mm³");
    h.app.edit_feature(id);
    h.frames(3);
    assert_eq!(sizes(&h), [("diameter", "150 mm".to_string()), ("top_diameter", "50 mm".to_string())]);
}

/// The Wedge dialog (#28992) shows its seven sizes in the design's units with a right-triangular
/// wedge by default, builds the exact wedge, edits it in place into a general prismatoid, picks a
/// corner point, and sends the chosen operation.
#[test]
fn wedge_dialog_makes_a_wedge_and_edits_it_into_a_prismatoid() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let sizes: &[(&str, &str)] =
        &[("length", "20"), ("width", "20"), ("height", "20"), ("top_x_min", "0"), ("top_x_max", "20"), ("top_z_min", "0"), ("top_z_max", "0")];
    let mut h = design("mm");
    h.app.start("solid.wedge");
    h.frames(3);
    let shown = fields(&h);
    let want: Vec<(&str, String)> = sizes.iter().map(|(k, v)| (*k, format!("{v} mm"))).collect();
    assert_eq!(shown, want);
    assert_shown(&h, &shown);
    ok(&mut h);
    let made = volume(&mut h.app.session);
    let before = bare_volume("mm", "solid.wedge", sizes);
    assert!((made - before).abs() < 1e-6 * before, "{made} mm³, the bare numbers made {before} mm³");
    assert!((made - 4000.0).abs() < 1e-6, "default wedge volume: {made}");
    let got = size(&mut h.app.session);
    assert!(got.iter().all(|g| (g - 20.0).abs() < 1e-6), "{got:?}");

    // Edit refills all seven fields and updates the wedge in place into a 6-face prismatoid.
    let id = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let refilled = fields(&h);
    assert_eq!(refilled, want);
    assert_shown(&h, &refilled);
    type_into(&mut h, "top_x_min", "5");
    type_into(&mut h, "top_x_max", "15");
    type_into(&mut h, "top_z_max", "10");
    h.frames(2);
    ok(&mut h);
    // Prismatoid volume: dy / 6 * (A0 + 4*Am + A1) = 20 / 6 * (20*20 + (20+10)*(20+10) + 10*10)
    let expected = 20.0 / 6.0 * (400.0 + 900.0 + 100.0);
    let got = volume(&mut h.app.session);
    assert!((got - expected).abs() < 1e-6 * expected, "{got} vs {expected}");
    assert_eq!(h.app.session.doc.features.len(), 1, "the edit changed the wedge in place");

    // Picking a vertex fills Corner X/Y/Z and sends `corner`; operation choice reaches the command.
    h.app.start("solid.wedge");
    h.frames(3);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Vertex { body: "Wedge1".into(), point: Vec3::new(10.0, 20.0, 30.0) });
    if let Kind::Primitive { operation, .. } = &mut d.kind {
        *operation = 2;
    }
    h.app.dialog = Some(d);
    h.frames(2);
    assert_shown(&h, &[("X", "10 mm".into()), ("Y", "20 mm".into()), ("Z", "30 mm".into())]);
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(params["corner"], json!(["10 mm", "20 mm", "30 mm"]));
    assert_eq!(params["operation"], json!("cut"));

    // Picking a vertex still fills Corner X/Y/Z when Cut (and its Target Bodies input) is already
    // shown before the pick, even though single-pick auto-advances past Point.
    h.app.dialog = None;
    h.app.start("solid.wedge");
    if let Some(d) = h.app.dialog.as_mut()
        && let Kind::Primitive { operation, .. } = &mut d.kind
    {
        *operation = 2;
    }
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    assert!(d.inputs.iter().any(|i| i.label == "Target Bodies"), "Cut shows Target Bodies before pick");
    d.active = 0;
    d.pick(&h.app.session, Sel::Vertex { body: "Wedge1".into(), point: Vec3::new(12.0, 22.0, 32.0) });
    h.app.dialog = Some(d);
    h.frames(2);
    assert_shown(&h, &[("X", "12 mm".into()), ("Y", "22 mm".into()), ("Z", "32 mm".into())]);
}

/// A Wedge started in an inch design shows and submits inches, and a pre-selected planar face
/// places its `corner` on that face (never `center`).
#[test]
fn wedge_dialog_follows_design_units_and_preselected_face() {
    use cad_values::Vec3;
    let mut h = design("in");
    h.app.start("solid.wedge");
    h.frames(3);
    let shown = fields(&h);
    assert_eq!(
        shown,
        vec![
            ("length", "20 in".into()),
            ("width", "20 in".into()),
            ("height", "20 in".into()),
            ("top_x_min", "0 in".into()),
            ("top_x_max", "20 in".into()),
            ("top_z_min", "0 in".into()),
            ("top_z_max", "0 in".into()),
        ]
    );
    ok(&mut h);
    let expected_mm3 = 4000.0 * 25.4_f64.det_powi(3);
    let got = volume(&mut h.app.session);
    assert!((got - expected_mm3).abs() < 1e-6 * expected_mm3, "{got} vs {expected_mm3}");

    // Pre-selected top face of a 40x40x10 mm box places the wedge standing on z = 10.
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Base"})).unwrap();
    h.frames(2);
    let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(20.0, 20.0, 10.0)).expect("top face");
    h.app.session.selection = vec![face];
    h.app.start("solid.wedge");
    h.frames(3);
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(params.get("center").is_none(), "wedge takes corner, never center: {params}");
    assert_eq!(params["corner"], json!([10.0, 10.0, 10.0]));
}

/// The bounding boxes of the design's bodies, in order: (min, max) in mm.
fn bounds(s: &mut Session) -> Vec<([f64; 3], [f64; 3])> {
    let r = s.execute("inspect.measure", &json!({})).unwrap();
    let corner = |v: &Value| -> [f64; 3] { std::array::from_fn(|i| v[i].as_f64().unwrap()) };
    r["bodies"].as_array().unwrap().iter().map(|b| (corner(&b["bbox"]["min"]), corner(&b["bbox"]["max"]))).collect()
}

/// Within a micron.
fn assert_near(got: [f64; 3], want: [f64; 3]) {
    assert_within(got, want, 1e-6);
}

fn assert_within(got: [f64; 3], want: [f64; 3], tol: f64) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < tol), "{got:?}, want {want:?}");
}

/// The open dialog's command parameters.
fn sent(h: &Harness) -> Value {
    apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1
}

/// Choose a dropdown option, as a person does.
fn choose(h: &mut Harness, row: &str, option: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:{row}")}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("dialog:{row}:{option}")}})).unwrap();
    h.frames(2);
}

#[test]
fn the_box_dialog_places_the_box_by_its_corner_or_its_centre() {
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    let origin: Vec<(&str, String)> = ["X", "Y", "Z"].iter().map(|k| (*k, "0 mm".to_string())).collect();
    assert_shown(&h, &origin);
    // Left alone it sends no placement: the box at the origin, as before.
    let p = sent(&h);
    assert!(p.get("corner").is_none() && p.get("center").is_none(), "{p}");
    // The corner, typed: a bare number, a unit, an expression.
    type_into(&mut h, "X", "10");
    type_into(&mut h, "Y", "-5 mm");
    type_into(&mut h, "Z", "2 * 5 mm");
    h.frames(2);
    assert_eq!(sent(&h)["corner"], json!(["10", "-5 mm", "2 * 5 mm"]));
    choose(&mut h, "Placement", "Center");
    assert_eq!(sent(&h)["center"], json!(["0 mm", "0 mm", "0 mm"]));
    type_into(&mut h, "X", "50");
    choose(&mut h, "Placement", "Corner");
    assert_eq!(sent(&h)["corner"], json!(["10", "-5 mm", "2 * 5 mm"]));
    choose(&mut h, "Placement", "Center");
    assert_eq!(sent(&h)["center"], json!(["50", "0 mm", "0 mm"]));
    choose(&mut h, "Placement", "Corner");
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_near(made[0].0, [10.0, -5.0, 10.0]);
    assert_near(made[0].1, [30.0, 15.0, 30.0]);
    // The centre instead.
    h.app.start("solid.box");
    h.frames(3);
    choose(&mut h, "Placement", "Center");
    type_into(&mut h, "X", "50");
    h.frames(2);
    let p = sent(&h);
    assert_eq!(p["center"], json!(["50", "0 mm", "0 mm"]), "{p}");
    assert!(p.get("corner").is_none(), "{p}");
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_near(made[1].0, [40.0, -10.0, -10.0]);
    assert_near(made[1].1, [60.0, 10.0, 10.0]);
}

#[test]
fn a_bare_placement_number_is_in_the_designs_units_and_negative_sizes_go_the_other_way() {
    let mut h = design("in");
    h.app.start("solid.box");
    h.frames(3);
    type_into(&mut h, "X", "1");
    type_into(&mut h, "length", "-1");
    h.frames(2);
    let p = sent(&h);
    assert_eq!((&p["corner"][0], &p["length"]), (&json!("1 in"), &json!("-1 in")), "{p}");
    ok(&mut h);
    // From the corner at x = 1 in back to x = 0.
    let made = bounds(&mut h.app.session);
    assert_near(made[0].0, [0.0, 0.0, 0.0]);
    assert_near(made[0].1, [25.4, 508.0, 508.0]);
}

#[test]
fn editing_a_box_or_cylinder_shows_its_placement_and_keeps_it() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = design("mm");
    h.app.run("parameters.add", json!({"name": "w", "expression": "15 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": ["w", 0, 5]})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [60, 0, 0], "operation": "new"})).unwrap();
    h.frames(2);
    let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
    let stored = |h: &Harness, id: u64| match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Box { corner, .. }) => corner.iter().map(ToString::to_string).collect::<Vec<_>>(),
        Some(FeatureKind::Cylinder { base, .. }) => base.iter().map(ToString::to_string).collect(),
        other => panic!("not a box or cylinder: {other:?}"),
    };
    let (box_id, cylinder_id) = (ids[0], ids[1]);
    let box_corner = stored(&h, box_id);
    h.app.edit_feature(box_id);
    h.frames(3);
    assert_shown(&h, &[("X", "w".into()), ("Y", "0".into()), ("Z", "5".into())]);
    ok(&mut h);
    assert_eq!(stored(&h, box_id), box_corner, "OK without a change keeps the corner");
    // A changed coordinate moves it.
    h.app.edit_feature(box_id);
    h.frames(3);
    type_into(&mut h, "Z", "8");
    h.frames(2);
    ok(&mut h);
    assert_eq!(stored(&h, box_id), ["w", "0", "8"]);
    assert_near(bounds(&mut h.app.session)[0].0, [15.0, 0.0, 8.0]);
    // The cylinder's base.
    let base = stored(&h, cylinder_id);
    h.app.edit_feature(cylinder_id);
    h.frames(3);
    assert_shown(&h, &[("X", "60".into()), ("Y", "0".into()), ("Z", "0".into())]);
    ok(&mut h);
    assert_eq!(stored(&h, cylinder_id), base);
}

/// A box placed by its centre opens for editing with Center chosen and its centre in the fields,
/// and a new length grows it on both sides (#14487).
#[test]
fn editing_a_box_placed_by_its_centre_keeps_it_centred() {
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 10, "center": [50, 0, 0]})).unwrap();
    h.frames(2);
    let id = h.app.session.doc.features[0].id;
    h.app.edit_feature(id);
    h.frames(3);
    assert_shown(&h, &[("X", "50".into()), ("Y", "0".into()), ("Z", "0".into())]);
    type_into(&mut h, "length", "30");
    h.frames(2);
    let sent = sent(&h);
    let p = sent.get("params").unwrap_or(&sent);
    assert!(p.get("center").is_some() && p.get("corner").is_none(), "{sent}");
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_near(made[0].0, [35.0, -5.0, -5.0]);
    assert_near(made[0].1, [65.0, 5.0, 5.0]);
}

#[test]
fn the_cylinder_dialog_takes_its_base_point() {
    let mut h = design("mm");
    h.app.start("solid.cylinder");
    h.frames(3);
    assert!(sent(&h).get("base").is_none(), "left alone, at the origin as before");
    type_into(&mut h, "X", "30");
    type_into(&mut h, "Z", "-4");
    h.frames(2);
    assert_eq!(sent(&h)["base"], json!(["30", "0 mm", "-4"]));
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_within(made[0].0, [20.0, -10.0, -4.0], 1e-2);
    assert_within(made[0].1, [40.0, 10.0, 16.0], 1e-2);
}

#[test]
fn a_point_picked_in_the_box_dialog_becomes_its_corner_or_centre() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    // The box made here overlaps Base, which the window would join or cut (#6901): this test is
    // about where it goes, so the window keeps its New Body.
    h.app.preferences.auto_operation = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"})).unwrap();
    h.frames(2);
    // A face picked before the command: the box stands on it, as before (no typed placement).
    h.app.session.selection = vec![Sel::Face { body: "Base".into(), index: 0, point: Vec3::new(20.0, 15.0, 20.0) }];
    h.app.start("solid.box");
    h.frames(3);
    let pick = |h: &mut Harness, sel: Sel| {
        let mut d = h.app.dialog.take().unwrap();
        let hit = crate::viewport::Hit::Vertex { body: "Base".into(), point: Vec3::ZERO };
        assert!(d.active_input().is_some_and(|i| i.accepts(&hit, None, |_, _| true).is_some()), "the Box dialog takes a vertex");
        d.pick(&h.app.session, sel);
        h.app.dialog = Some(d);
        h.frames(2);
    };
    let placed = |h: &Harness| matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Primitive { at: Some(_), .. }));
    assert!(placed(&h), "the pre-selected face places it");
    // A vertex picked in the dialog: the corner there, in the fields, instead of the face.
    pick(&mut h, Sel::Vertex { body: "Base".into(), point: Vec3::new(40.0, 30.0, 20.0) });
    assert!(!placed(&h));
    assert_shown(&h, &[("X", "40 mm".into()), ("Y", "30 mm".into()), ("Z", "20 mm".into())]);
    assert_eq!(sent(&h)["corner"], json!(["40 mm", "30 mm", "20 mm"]));
    // With Center chosen, the pick is the centre.
    choose(&mut h, "Placement", "Center");
    pick(&mut h, Sel::Vertex { body: "Base".into(), point: Vec3::new(0.0, 0.0, 0.0) });
    let p = sent(&h);
    assert_eq!(p["center"], json!(["0 mm", "0 mm", "0 mm"]), "{p}");
    assert!(p.get("corner").is_none(), "{p}");
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_near(made[1].0, [-10.0, -10.0, -10.0]);
}

#[test]
fn a_point_picked_in_the_box_dialog_reads_in_the_design_unit() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = design("in");
    h.app.preferences.auto_operation = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"})).unwrap();
    h.frames(2);
    h.app.start("solid.box");
    h.frames(3);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Face { body: "Base".into(), index: 0, point: Vec3::new(25.4, 38.1, 12.7) });
    h.app.dialog = Some(d);
    h.frames(2);
    // 38.1 / 25.4 is 1.5000000000000002 in floating point: the field reads 1.5 in.
    assert_shown(&h, &[("X", "1 in".into()), ("Y", "1.5 in".into()), ("Z", "0.5 in".into())]);
    assert_eq!(sent(&h)["corner"], json!(["1 in", "1.5 in", "0.5 in"]));
    ok(&mut h);
    assert_near(bounds(&mut h.app.session)[1].0, [25.4, 38.1, 12.7]);
    // The Sphere and Torus centre take the point the same way.
    for cmd in ["solid.sphere", "solid.torus"] {
        h.app.start(cmd);
        h.frames(3);
        let mut d = h.app.dialog.take().unwrap();
        d.pick(&h.app.session, Sel::Vertex { body: "Base".into(), point: Vec3::new(25.4, 38.1, 12.7) });
        h.app.dialog = Some(d);
        h.frames(2);
        assert_shown(&h, &[("X", "1 in".into()), ("Y", "1.5 in".into()), ("Z", "0.5 in".into())]);
        assert_eq!(sent(&h)["center"], json!(["1 in", "1.5 in", "0.5 in"]), "{cmd}");
        h.app.dialog = None;
    }
    // In a metre design the text keeps the micrometre: a point that is not round in mm lands
    // where it was picked, not rounded to a millionth of a metre (a millimetre).
    let mut h = design("m");
    h.app.preferences.auto_operation = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"})).unwrap();
    h.frames(2);
    h.app.start("solid.box");
    h.frames(3);
    let at = [12.345678, -23.456789, 5.000123];
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Face { body: "Base".into(), index: 0, point: Vec3::new(at[0], at[1], at[2]) });
    h.app.dialog = Some(d);
    h.frames(2);
    assert_eq!(sent(&h)["corner"], json!(["0.012345678 m", "-0.023456789 m", "0.005000123 m"]));
    ok(&mut h);
    assert_near(bounds(&mut h.app.session)[1].0, at);
}

#[test]
fn the_sphere_torus_and_cone_dialogs_take_their_placement() {
    let mut h = design("mm");
    // The sphere by its centre: left alone at the origin, as before.
    h.app.start("solid.sphere");
    h.frames(3);
    assert!(sent(&h).get("center").is_none(), "left alone, at the origin as before");
    type_into(&mut h, "X", "30");
    type_into(&mut h, "Z", "-4");
    h.frames(2);
    assert_eq!(sent(&h)["center"], json!(["30", "0 mm", "-4"]));
    ok(&mut h);
    // The torus by its centre.
    h.app.start("solid.torus");
    h.frames(3);
    type_into(&mut h, "Y", "60");
    h.frames(2);
    assert_eq!(sent(&h)["center"], json!(["0 mm", "60", "0 mm"]));
    ok(&mut h);
    // The cone by the centre of its base.
    h.app.start("solid.cone");
    h.frames(3);
    assert!(sent(&h).get("base").is_none(), "left alone, at the origin as before");
    type_into(&mut h, "X", "-50");
    h.frames(2);
    assert_eq!(sent(&h)["base"], json!(["-50", "0 mm", "0 mm"]));
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    // The round faces are measured on their facets: within a hundredth of a millimetre.
    assert_within(made[0].0, [20.0, -10.0, -14.0], 1e-2);
    assert_within(made[0].1, [40.0, 10.0, 6.0], 1e-2);
    assert_within(made[1].0, [-25.0, 35.0, -5.0], 1e-2);
    assert_within(made[1].1, [25.0, 85.0, 5.0], 1e-2);
    assert_within(made[2].0, [-60.0, -10.0, 0.0], 1e-2);
    assert_within(made[2].1, [-40.0, 10.0, 20.0], 1e-2);
}

#[test]
fn editing_a_sphere_torus_or_cone_shows_its_placement_and_keeps_it() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = design("mm");
    h.app.run("parameters.add", json!({"name": "off", "expression": "15 mm"})).unwrap();
    h.app.run("solid.sphere", json!({"radius": 4, "center": ["-off", 0, 5], "operation": "new"})).unwrap();
    h.app.run("solid.torus", json!({"major": 10, "minor": 2, "center": [60, 60, 0], "operation": "new"})).unwrap();
    h.app.run("solid.cone", json!({"radius": 5, "height": 10, "base": [0, "off", 0], "operation": "new"})).unwrap();
    h.frames(2);
    let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
    let stored = |h: &Harness, id: u64| match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Sphere { center, .. } | FeatureKind::Torus { center, .. }) => center.iter().map(ToString::to_string).collect::<Vec<_>>(),
        Some(FeatureKind::Cone { base, .. }) => base.iter().map(ToString::to_string).collect(),
        other => panic!("not a sphere, torus or cone: {other:?}"),
    };
    let (sphere_id, torus_id, cone_id) = (ids[0], ids[1], ids[2]);
    // The sphere's centre, an expression, shown and kept.
    let centre = stored(&h, sphere_id);
    h.app.edit_feature(sphere_id);
    h.frames(3);
    assert_shown(&h, &[("X", "-off".into()), ("Y", "0".into()), ("Z", "5".into())]);
    ok(&mut h);
    assert_eq!(stored(&h, sphere_id), centre, "OK without a change keeps the centre");
    // A changed coordinate moves it.
    h.app.edit_feature(sphere_id);
    h.frames(3);
    type_into(&mut h, "Z", "8");
    h.frames(2);
    ok(&mut h);
    assert_eq!(stored(&h, sphere_id), ["-off", "0", "8"]);
    assert_within(bounds(&mut h.app.session)[0].0, [-19.0, -4.0, 4.0], 1e-2);
    // The torus's centre and the cone's base.
    for (id, shown) in [(torus_id, ["60", "60", "0"]), (cone_id, ["0", "off", "0"])] {
        let before = stored(&h, id);
        h.app.edit_feature(id);
        h.frames(3);
        assert_shown(&h, &[("X", shown[0].into()), ("Y", shown[1].into()), ("Z", shown[2].into())]);
        ok(&mut h);
        assert_eq!(stored(&h, id), before);
    }
}

#[test]
fn a_point_picked_in_the_sphere_or_torus_dialog_becomes_its_centre() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"})).unwrap();
    h.frames(2);
    for cmd in ["solid.sphere", "solid.torus"] {
        h.app.start(cmd);
        h.frames(3);
        let mut d = h.app.dialog.take().unwrap();
        let hit = crate::viewport::Hit::Vertex { body: "Base".into(), point: Vec3::ZERO };
        assert!(d.active_input().is_some_and(|i| i.accepts(&hit, None, |_, _| true).is_some()), "the {cmd} dialog takes a vertex");
        d.pick(&h.app.session, Sel::Vertex { body: "Base".into(), point: Vec3::new(40.0, 30.0, 20.0) });
        h.app.dialog = Some(d);
        h.frames(2);
        assert_shown(&h, &[("X", "40 mm".into()), ("Y", "30 mm".into()), ("Z", "20 mm".into())]);
        assert_eq!(sent(&h)["center"], json!(["40 mm", "30 mm", "20 mm"]), "{cmd}");
        h.app.dialog = None;
    }
}

#[test]
fn a_round_edge_clicked_in_the_box_sphere_torus_or_wedge_dialog_is_its_centre() {
    // #39319: wherever a rim is clicked, the primitive goes to the centre of its circle, as in the
    // other tools that take a point. Before, it went to one fixed point of the rim.
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    let mut h = design("mm");
    h.app.preferences.auto_operation = false;
    // The top rim: 12 mm above the base, on the axis.
    h.app.run("solid.cylinder", json!({"base": [40, 0, 0], "radius": 8, "height": 12, "body_name": "Shaft"})).unwrap();
    // A ball of radius 13 cut flat 5 mm above its centre: the rim there has a radius of 12
    // (5² + 12² = 13²) and its centre straight above the ball's.
    h.app.run("solid.sphere", json!({"center": [-30, 0, 13], "radius": 13, "body_name": "Ball", "operation": "new"})).unwrap();
    h.app.run("solid.box", json!({"corner": [-50, -20, 18], "length": 40, "width": 40, "height": 20, "operation": "cut"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
    h.frames(40);
    for (cmd, key) in [("solid.sphere", "center"), ("solid.torus", "center"), ("solid.box", "corner"), ("solid.wedge", "corner")] {
        for (centre, radius) in [(Vec3::new(40.0, 0.0, 12.0), 8.0), (Vec3::new(-30.0, 0.0, 18.0), 12.0)] {
            // Two places on the side of the rim that faces the view.
            for degrees in [-20.0_f64, -65.0] {
                h.app.start(cmd);
                h.frames(3);
                let (sin, cos) = degrees.to_radians().det_sin_cos();
                let on_rim = [centre.x + radius * cos, centre.y + radius * sin, centre.z];
                h.step(&json!({"move": {"world": on_rim}})).unwrap();
                let shown = crate::viewport::round_pick_feedback(&h.app).1;
                assert!(shown.len() == 1 && shown[0].dist(centre) < 1e-6, "{cmd}: hovering the rim marks its centre: {shown:?}");
                h.step(&json!({"click": {"world": on_rim}})).unwrap();
                h.frames(2);
                let want = [centre.x, centre.y, centre.z].map(|v| format!("{v} mm"));
                assert_eq!(sent(&h)[key], json!(want), "{cmd}, clicked at {on_rim:?}");
                h.app.dialog = None;
                h.frames(1);
            }
        }
    }
    // Made there: a ball of 20 mm about the rim's centre.
    h.app.start("solid.sphere");
    h.frames(3);
    h.step(&json!({"click": {"world": [40.0, -8.0, 12.0]}})).unwrap();
    h.frames(2);
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    let (low, high) = made.last().unwrap();
    // Round faces are measured on their facets: within a hundredth of a millimetre.
    assert_within(*low, [30.0, -10.0, 2.0], 1e-2);
    assert_within(*high, [50.0, 10.0, 22.0], 1e-2);
}

#[test]
fn an_edge_selected_first_places_the_box_sphere_torus_and_wedge_as_a_click_on_it_does() {
    // #40243: the edge filled the Point field, and the primitive stayed at the origin. The end of a
    // rod along X has its centre at (40, 0, 20). A straight edge places it at its middle, as a click
    // on the edge does: (70, 0, 6) on the block. The first pick is the one the field shows, also
    // with a face picked after it.
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    h.app.preferences.auto_operation = false;
    h.app.run("solid.cylinder", json!({"base": [0, 0, 20], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Rod"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [60, 0, 0], "body_name": "Block", "operation": "new"})).unwrap();
    h.frames(2);
    let edge = |h: &Harness, on: [f64; 3]| crate::dialogs::edge_sel(&h.app.session, Vec3::from(on)).unwrap();
    let (rim, straight) = (edge(&h, [40.0, 0.0, 30.0]), edge(&h, [70.0, 0.0, 6.0]));
    let face = Sel::Face { body: "Block".into(), index: 0, point: Vec3::new(70.0, 5.0, 6.0) };
    for (cmd, key) in [("solid.sphere", "center"), ("solid.torus", "center"), ("solid.box", "corner"), ("solid.wedge", "corner")] {
        for (picked, place) in [
            (vec![rim.clone()], ["40 mm", "0 mm", "20 mm"]),
            (vec![rim.clone(), face.clone()], ["40 mm", "0 mm", "20 mm"]),
            (vec![straight.clone()], ["70 mm", "0 mm", "6 mm"]),
        ] {
            h.app.session.selection = picked;
            h.app.start(cmd);
            h.frames(3);
            assert_shown(&h, &[("X", place[0].into()), ("Y", place[1].into()), ("Z", place[2].into())]);
            assert_eq!(sent(&h)[key], json!(place), "{cmd}");
            h.app.dialog = None;
            h.frames(1);
        }
    }
    // Made there: a ball of 20 mm about the end's centre.
    h.app.session.selection = vec![rim];
    h.app.start("solid.sphere");
    h.frames(3);
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    let (low, high) = made.last().unwrap();
    assert_within(*low, [30.0, -10.0, 10.0], 1e-2);
    assert_within(*high, [50.0, 10.0, 30.0], 1e-2);
}

#[test]
fn an_edited_box_sphere_torus_or_wedge_keeps_its_place_whatever_is_selected() {
    // #40243: Edit Feature opened with an edge selected took the edge's place for the new body. A box
    // saved by its centre then had both a corner and a centre, and an unchanged OK was refused. The
    // saved place is the one shown, sent and kept, with nothing in the Point field, whichever of the
    // rod's rim (its centre at (40, 0, 20)), end face, wall and the block's straight edge is selected.
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    h.app.preferences.auto_operation = false;
    h.app.run("solid.cylinder", json!({"base": [0, 0, 20], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Rod"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [60, 0, 0], "body_name": "Block", "operation": "new"})).unwrap();
    h.frames(2);
    let s = &h.app.session;
    let edge = |on: [f64; 3]| crate::dialogs::edge_sel(s, Vec3::from(on)).unwrap();
    let face = |on: [f64; 3]| crate::dialogs::face_sel(s, Vec3::from(on)).unwrap();
    let corner = Sel::Vertex { body: "Block".into(), point: Vec3::new(60.0, 0.0, 6.0) };
    let selections = [edge([40.0, 0.0, 30.0]), edge([70.0, 0.0, 6.0]), face([40.0, 2.0, 21.0]), face([20.0, 0.0, 30.0]), corner];
    for (cmd, key, size) in [
        ("solid.box", "center", json!({"length": 4, "width": 6, "height": 8})),
        ("solid.box", "corner", json!({"length": 4, "width": 6, "height": 8})),
        ("solid.sphere", "center", json!({"radius": 5})),
        ("solid.torus", "center", json!({"major": 9, "minor": 2})),
        ("solid.wedge", "corner", json!({"length": 4, "width": 6, "height": 8, "top_x_min": 0, "top_x_max": 4, "top_z_min": 0, "top_z_max": 0})),
    ] {
        let mut params = size;
        params[key] = json!([5, 60, 7]);
        params["operation"] = json!("new");
        let id = h.app.run(cmd, params).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        let placed = bounds(&mut h.app.session);
        h.app.session.selection.clear();
        h.app.edit_feature(id);
        h.frames(3);
        let unselected = sent(&h);
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        for selected in &selections {
            let what = format!("{cmd} by its {key}, {selected:?} selected");
            h.app.session.selection = vec![selected.clone()];
            h.app.edit_feature(id);
            h.frames(3);
            assert_shown(&h, &[("X", "5".into()), ("Y", "60".into()), ("Z", "7".into())]);
            assert_eq!(sent(&h), unselected, "{what}");
            assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "{what}: the Point field shows a point the body is not at");
            ok(&mut h);
            assert!(h.app.dialog.is_none(), "{what}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            assert_eq!(bounds(&mut h.app.session), placed, "{what}");
        }
        h.app.run("timeline.delete", json!({"feature": id})).unwrap();
    }
}

#[test]
fn a_sketch_point_places_the_box_sphere_and_torus() {
    // #9403: a point of a sketch, clicked in the window or selected before it opens, is where the
    // primitive goes, where the sketch puts it in the world (here 20 mm up, on an offset plane).
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 20, "name": "Marks"})).unwrap();
    h.app.run("sketch.point", json!({"point": [12, 7], "id": "m"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(3);
    for (cmd, key) in [("solid.sphere", "center"), ("solid.torus", "center"), ("solid.box", "corner")] {
        h.app.start(cmd);
        h.frames(3);
        h.step(&json!({"click": {"world": [12, 7, 20]}})).unwrap();
        h.frames(2);
        assert_shown(&h, &[("X", "12 mm".into()), ("Y", "7 mm".into()), ("Z", "20 mm".into())]);
        assert_eq!(sent(&h)[key], json!(["12 mm", "7 mm", "20 mm"]), "{cmd}");
        let d = h.app.dialog.as_ref().unwrap();
        let chip = crate::dialogs::selection_label(&h.app.session, crate::prefs::OriginPlaneNames::Xyz, d, &d.inputs[0], &d.inputs[0].items[0]);
        // Numbered as Select Other numbers it: the sketch's origin is point 1.
        assert_eq!(chip, "Point 2 · Marks", "the chip names the point and its sketch");
        h.app.dialog = None;
    }
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Marks").map(|f| f.id).unwrap();
    h.app.session.selection = vec![Sel::ExternalSketchPoint { sketch, id: "m".into() }];
    h.app.start("solid.sphere");
    h.frames(3);
    assert_eq!(sent(&h)["center"], json!([12.0, 7.0, 20.0]));
    ok(&mut h);
    let made = bounds(&mut h.app.session);
    assert_within(made[0].0, [2.0, -3.0, 10.0], 0.05);
    assert_within(made[0].1, [22.0, 17.0, 30.0], 0.05);
}

#[test]
fn a_click_along_a_sketch_line_places_the_box_sphere_torus_and_wedge() {
    // #37017: the place on the line or arc that is clicked, and its middle when the click is near
    // it (here 20 mm up, on an offset plane).
    let mut h = design("mm");
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 20, "name": "Path"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 10], [40, 10]]})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center": [20, 20], "start": [35, 20], "end": [5, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(3);
    let place = |h: &Harness, key: &str| {
        let sent = sent(h)[key].as_array().unwrap_or_else(|| panic!("nothing placed")).clone();
        [0, 1, 2].map(|i: usize| sent[i].as_str().unwrap().trim_end_matches(" mm").parse::<f64>().unwrap())
    };
    for (cmd, key) in [("solid.sphere", "center"), ("solid.torus", "center"), ("solid.box", "corner"), ("solid.wedge", "corner")] {
        h.app.start(cmd);
        h.frames(3);
        h.step(&json!({"click": {"world": [9, 10, 20]}})).unwrap();
        h.frames(2);
        assert_within(place(&h, key), [9.0, 10.0, 20.0], 0.5);
        assert!((place(&h, key)[1] - 10.0).abs() < 1e-6 && (place(&h, key)[2] - 20.0).abs() < 1e-6, "{cmd}: on the line");
        // Clicked again elsewhere, it moves; near the middle it takes the middle.
        h.step(&json!({"click": {"world": [20, 10, 20]}})).unwrap();
        h.frames(2);
        assert_within(place(&h, key), [20.0, 10.0, 20.0], 1e-6);
        // Along the arc, on the arc and not on the chords it is drawn with.
        let (x, y) = (20.0 + 15.0 * 0.6, 20.0 + 15.0 * 0.8);
        h.step(&json!({"click": {"world": [x, y, 20]}})).unwrap();
        h.frames(2);
        let at = place(&h, key);
        assert_within(at, [x, y, 20.0], 0.5);
        assert!(((at[0] - 20.0).det_hypot(at[1] - 20.0) - 15.0).abs() < 1e-5, "{cmd}: on the arc, {at:?}");
        h.app.dialog = None;
        h.frames(1);
    }
}

#[test]
fn a_point_selected_in_the_open_sketch_still_places_the_sphere_when_the_sketch_ends() {
    // Starting the sphere finishes the sketch; the point picked in it is then the finished
    // sketch's, and still where the sphere goes.
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 20, "name": "Marks"})).unwrap();
    h.app.run("sketch.point", json!({"point": [12, 7], "id": "m"})).unwrap();
    assert!(h.app.session.active_sketch.is_some());
    h.app.session.selection = vec![Sel::SketchPoint { id: "m".into() }];
    h.app.start("solid.sphere");
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none(), "the sphere ends the sketch");
    assert_eq!(sent(&h)["center"], json!([12.0, 7.0, 20.0]));
}

#[test]
fn a_point_kept_from_a_finished_sketch_is_not_taken_for_the_open_sketchs() {
    // Finish Sketch leaves the picked point named with its sketch. Started from the next sketch,
    // which has a point of the same id, the sphere goes to the picked point.
    use solidcraft_engine::Sel;
    let mut h = design("mm");
    let marks = h.app.run("sketch.create", json!({"plane": "XY", "offset": 20, "name": "Marks"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point": [12, 7], "id": "m"})).unwrap();
    h.app.session.selection = vec![Sel::SketchPoint { id: "m".into() }];
    h.app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::SketchPoint { id: format!("{marks}:m") }]);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Other"})).unwrap();
    h.app.run("sketch.point", json!({"point": [40, 40], "id": "m"})).unwrap();
    h.app.session.selection = vec![Sel::SketchPoint { id: format!("{marks}:m") }];
    h.app.start("solid.sphere");
    h.frames(3);
    assert_eq!(sent(&h)["center"], json!([12.0, 7.0, 20.0]));
}

#[test]
fn a_selected_point_with_a_colon_in_its_id_places_box_sphere_torus_and_wedge() {
    // The open sketch's own point is taken, though its id reads like a point of the first sketch,
    // which has one of that name. A box and a wedge are 20 mm wide with their middle on the point.
    use solidcraft_engine::Sel;
    for (cmd, key, want) in [
        ("solid.sphere", "center", json!([12.0, 7.0, 20.0])),
        ("solid.torus", "center", json!([12.0, 7.0, 20.0])),
        ("solid.box", "corner", json!([2.0, -3.0, 10.0])),
        ("solid.wedge", "corner", json!([2.0, -3.0, 10.0])),
    ] {
        let mut h = design("mm");
        let first = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.point", json!({"point": [40, 40], "id": "centre"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 20})).unwrap();
        let id = format!("{first}:centre");
        h.app.run("sketch.point", json!({"point": [12, 7], "id": id})).unwrap();
        h.app.session.selection = vec![Sel::SketchPoint { id }];
        h.app.start(cmd);
        h.frames(3);
        assert_eq!(sent(&h)[key], want, "{cmd}");
    }
}

#[test]
fn a_point_selected_in_a_reopened_sketch_places_box_sphere_torus_and_wedge() {
    // Reopening an earlier sketch sets a restore marker, so finishing it clears the selection;
    // the selected sketch point is kept to place the started primitive.
    use solidcraft_engine::Sel;
    for (cmd, key, want) in [
        ("solid.sphere", "center", json!([12.0, 7.0, 20.0])),
        ("solid.torus", "center", json!([12.0, 7.0, 20.0])),
        ("solid.box", "corner", json!([2.0, -3.0, 10.0])),
        ("solid.wedge", "corner", json!([2.0, -3.0, 10.0])),
    ] {
        let mut h = design("mm");
        let sketch = h.app.run("sketch.create", json!({"plane": "XY", "offset": 20, "name": "Marks"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.point", json!({"point": [12, 7], "id": "m"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]})).unwrap();
        h.app.edit_sketch(sketch);
        assert_eq!(h.app.session.active_sketch, Some(sketch));
        h.app.session.selection = vec![Sel::SketchPoint { id: "m".into() }];
        h.app.start(cmd);
        h.frames(3);
        assert!(h.app.session.active_sketch.is_none(), "{cmd} ends the reopened sketch");
        assert_eq!(sent(&h)[key], want, "{cmd}");
    }
}

#[test]
fn the_point_input_of_the_box_sphere_and_torus_takes_snap_points() {
    // #11230: the Point input wakes snap points (a hole's centre, an edge's middle, a face's
    // centre), and a snapped point fills the placement fields.
    for cmd in ["solid.box", "solid.sphere", "solid.torus"] {
        let mut h = design("mm");
        h.app.start(cmd);
        h.frames(3);
        assert!(crate::snap_wake::wanted(&h.app), "{cmd}");
        let point = cad_values::Vec3::new(5.0, 7.5, 0.0);
        let hit = crate::viewport::Hit::Vertex { body: String::new(), point };
        let sel = h.app.dialog.as_ref().and_then(|d| d.active_input()).and_then(|i| i.accepts(&hit, None, |_, _| false));
        let Some(sel) = sel else { panic!("{cmd}: the snap point is not taken") };
        crate::viewport::dialog_pick(&mut h.app, &hit, sel);
        h.frames(2);
        let want: Vec<(&str, String)> = [("X", "5 mm"), ("Y", "7.5 mm"), ("Z", "0 mm")].iter().map(|(k, v)| (*k, v.to_string())).collect();
        assert_shown(&h, &want);
        // Off in Preferences, nothing wakes.
        h.app.preferences.snap_points = false;
        assert!(!crate::snap_wake::wanted(&h.app), "{cmd}");
    }
}

/// Whether the open dialog's Body Name row can be typed in (#20776): it is always there for a
/// feature that can make a body, greyed out unless the operation is New Body.
fn shows_body_name(h: &Harness) -> bool {
    let label = tr!("ui.body_name");
    h.output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some(label) && !n.is_disabled())
}

/// The name in the open dialog's Body Name row, if any.
fn shown_body_name(h: &Harness) -> Option<String> {
    crate::dialogs::typed_body_name(h.app.dialog.as_ref().unwrap()).map(str::to_string)
}

/// The `body_name` the open dialog's OK sends, if any.
fn sent_body_name(h: &Harness) -> Option<String> {
    // A refusal (a Cut with nothing to cut) sends nothing, so no name either.
    let (cmd, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).ok()?.into_iter().next()?;
    // An edit is a `timeline.redefine` with the feature's parameters under `params`.
    let params = if cmd == "timeline.redefine" { params.get("params")?.clone() } else { params };
    params.get("body_name").and_then(Value::as_str).map(str::to_string)
}

#[test]
fn the_body_name_row_shows_for_new_body_only_and_a_typed_name_names_the_body() {
    for (cmd, _) in PRIMITIVES {
        let mut h = design("mm");
        h.app.start(cmd);
        h.frames(3);
        assert!(shows_body_name(&h), "{cmd}: New Body shows Body Name");
        assert_eq!(sent_body_name(&h), None, "{cmd}: empty sends no body_name");
        for operation in [1, 2] {
            if let Some(Kind::Primitive { operation: op, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                *op = operation;
            }
            h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("Ignored"));
            h.frames(2);
            assert!(!shows_body_name(&h), "{cmd}: operation {operation} greys Body Name out");
            assert_eq!(sent_body_name(&h), None, "{cmd}: operation {operation} sends no body_name");
        }
        if let Some(Kind::Primitive { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *operation = 0;
        }
        h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("  Lid "));
        h.frames(2);
        assert!(shows_body_name(&h), "{cmd}: back to New Body shows it again");
        assert_eq!(sent_body_name(&h).as_deref(), Some("Lid"), "{cmd}: a typed name is sent");
    }
    let mut h = design("mm");
    h.app.start("solid.box");
    h.frames(3);
    h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("Lid"));
    h.frames(2);
    ok(&mut h);
    assert!(h.app.session.world_state().unwrap().body("Lid").is_some(), "the box's body is named Lid");
}

#[test]
fn editing_a_primitive_shows_the_name_its_body_was_given() {
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Frame"})).unwrap();
    h.frames(2);
    let id = h.app.session.doc.features[0].id;
    h.app.edit_feature(id);
    h.frames(3);
    assert!(shows_body_name(&h));
    assert_eq!(shown_body_name(&h).as_deref(), Some("Frame"));
    assert_eq!(sent_body_name(&h), None, "an unchanged name is not sent: the box keeps its own");
    ok(&mut h);
    assert!(h.app.session.world_state().unwrap().body("Frame").is_some());
}

/// #29701: Pipe, Thicken and Boundary Fill have the Body Name row too, and a typed name names
/// the body; an edit shows the name and keeps the names of a feature that made several bodies.
#[test]
fn pipe_thicken_and_boundary_fill_name_their_new_body() {
    for command in ["solid.pipe", "surface.thicken", "solid.boundary_fill"] {
        let mut h = design("mm");
        h.app.start(command);
        h.frames(3);
        assert!(shows_body_name(&h), "{command}: New Body shows Body Name");
    }
    let mut h = design("mm");
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Path"})),
        ("sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]})),
        ("sketch.finish", json!({})),
        ("solid.pipe", json!({"path_sketch": "Path", "path": ["l1"], "diameter": 4, "name": "Tube", "operation": "new"})),
        ("surface.extrude", json!({"sketch": "Path", "curves": ["l1"], "distance": 10, "body_name": "Sheet"})),
        ("surface.extrude", json!({"sketch": "Path", "curves": ["l1"], "distance": -10, "body_name": "Sheet below"})),
        ("surface.thicken", json!({"bodies": ["Sheet"], "thickness": 2, "name": "Slab", "operation": "new"})),
        (
            "surface.thicken",
            json!({"bodies": ["Sheet", "Sheet below"], "thickness": -2, "name": "Pair", "body_names": ["Upper", "Lower"], "operation": "new"}),
        ),
        ("solid.box", json!({"corner": [0, 50, 0], "length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "A"})),
        ("solid.box", json!({"corner": [10, 50, 0], "length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "B"})),
        ("solid.boundary_fill", json!({"tools": ["A", "B"], "cells": [[15, 60, 10]], "name": "Lens", "operation": "new"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    let made = |h: &Harness, feature: &str| h.app.session.doc.find_feature(feature).unwrap().body_names.clone();
    for (feature, name) in [("Tube", "Handle"), ("Slab", "Cover"), ("Lens", "Core")] {
        let id = h.app.session.doc.find_feature(feature).unwrap().id;
        h.app.edit_feature(id);
        h.frames(3);
        assert!(shows_body_name(&h), "{feature}: an edit shows Body Name");
        h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!(name));
        h.frames(2);
        assert_eq!(sent_body_name(&h).as_deref(), Some(name), "{feature}");
        ok(&mut h);
        assert!(h.app.session.world_state().unwrap().body(name).is_some(), "{feature}'s body is named {name}: {:?}", made(&h, feature));
        h.app.edit_feature(id);
        h.frames(3);
        assert_eq!(shown_body_name(&h).as_deref(), Some(name), "{feature}: the next edit shows the name");
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(
                Kind::Pipe { operation, .. }
                | Kind::BoundaryFill { operation, .. }
                | Kind::Surface(crate::dialogs_surface::Surf::Thicken { operation, .. }),
            ) => *operation = 1,
            other => panic!("{feature}: {other:?}"),
        }
        h.frames(2);
        assert!(!shows_body_name(&h), "{feature}: Join greys Body Name out");
        assert_eq!(sent_body_name(&h), None, "{feature}: Join sends no body_name");
        crate::dialogs::cancel(&mut h.app);
    }
    let id = h.app.session.doc.find_feature("Pair").unwrap().id;
    h.app.edit_feature(id);
    h.frames(3);
    ok(&mut h);
    assert_eq!(made(&h, "Pair"), ["Upper", "Lower"], "OK without a change keeps both names");
    h.app.edit_feature(id);
    h.frames(3);
    h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("Top"));
    h.frames(2);
    ok(&mut h);
    assert_eq!(made(&h, "Pair"), ["Top", "Lower"], "a new name for the first body keeps the second's");
}

/// An edit of an extrude that made two bodies keeps the second one's name too (#29701).
#[test]
fn editing_an_extrude_of_two_bodies_keeps_both_names() {
    let mut h = design("mm");
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Two"})),
        ("sketch.circle.center", json!({"center": [0, 0], "diameter": 10})),
        ("sketch.circle.center", json!({"center": [30, 0], "diameter": 10})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Two", "distance": 5, "name": "Pins", "body_names": ["Left", "Right"], "operation": "new"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    let id = h.app.session.doc.find_feature("Pins").unwrap().id;
    h.app.edit_feature(id);
    h.frames(3);
    ok(&mut h);
    let state = h.app.session.world_state().unwrap();
    let names: Vec<_> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Left", "Right"]);
}

/// OK on an edit that leaves Body Name alone keeps the name that was asked for, not only the one
/// the body got because another body had it, and takes a numbered name longer than one can type
/// (#29701).
#[test]
fn an_edit_that_leaves_body_name_alone_keeps_what_was_asked_for() {
    let mut h = design("mm");
    let long = "N".repeat(128);
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Path"})),
        ("sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch": "Path", "curves": ["l1"], "distance": 10, "body_name": "Sheet"})),
        ("surface.extrude", json!({"sketch": "Path", "curves": ["l1"], "distance": -10, "body_name": "Sheet below"})),
        ("solid.box", json!({"corner": [0, 50, 0], "length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "Nut"})),
        ("surface.thicken", json!({"bodies": ["Sheet"], "thickness": 2, "name": "Slab", "body_name": "Nut", "operation": "new"})),
        ("surface.thicken", json!({"bodies": ["Sheet", "Sheet below"], "thickness": -2, "name": "Pair", "body_name": long, "operation": "new"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    let names = |h: &Harness, feature: &str| {
        let f = h.app.session.doc.find_feature(feature).unwrap();
        (f.id, f.body_names.clone(), f.requested_body_names.clone())
    };
    let slab = names(&h, "Slab");
    assert_ne!(slab.1, ["Nut"], "the box has the name");
    assert_eq!(slab.2, ["Nut"]);
    let pair = names(&h, "Pair");
    assert!(pair.1[1].chars().count() > 128, "{:?}", pair.1);
    for before in [&slab, &pair] {
        h.app.edit_feature(before.0);
        h.frames(3);
        ok(&mut h);
        let f = h.app.session.doc.feature(before.0).unwrap();
        assert_eq!((f.id, f.body_names.clone(), f.requested_body_names.clone()), *before);
    }
    // A new name for the first body is taken too: the numbered one is made again.
    h.app.edit_feature(pair.0);
    h.frames(3);
    h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("Top"));
    h.frames(2);
    ok(&mut h);
    let after = names(&h, "Pair").1;
    assert_eq!(after[0], "Top");
    assert!(after[1].chars().count() <= 128, "{after:?}");
}

/// #20674: the Coil dialog sizes the coil by revolutions and pitch (as before), height and pitch,
/// or height and revolutions; the command gets exactly the chosen pair. A height is the centre
/// line's or, chosen beside it, the coil's end to end (#20736).
#[test]
fn coil_dialog_sizes_by_any_two_of_height_pitch_and_revolutions() {
    let mut h = design("mm");
    h.app.dialog = Some(crate::dialogs::Dialog::for_command(&h.app, "solid.coil").unwrap());
    h.frames(3);
    let sent = |h: &Harness| {
        let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        cmds.into_iter().find(|(id, _)| id == "solid.coil").map(|(_, p)| p).unwrap()
    };
    let shows = |h: &Harness, label: &str| {
        let label = solidcraft_ui_text::tr_by_id(label);
        h.output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some(label))
    };
    // Untouched: today's pair.
    let keys = |p: &serde_json::Value| {
        let mut keys: Vec<_> = p.as_object().unwrap().keys().filter(|k| matches!(k.as_str(), "height" | "pitch" | "revolutions")).cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&sent(&h)), ["pitch", "revolutions"]);
    assert!(shows(&h, "ui.revolutions") && shows(&h, "ui.pitch") && !shows(&h, "ui.coil_path_height"));
    // Height and pitch, picked in the Size by dropdown: the Height field starts at 20.
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_height_pitch");
    let p = sent(&h);
    assert_eq!(keys(&p), ["height", "pitch"]);
    assert!(shows(&h, "ui.coil_path_height") && shows(&h, "ui.pitch") && !shows(&h, "ui.revolutions"));
    assert!(p.get("size_by").is_none() && p.get("coil_height").is_none());
    // Back to the default pair: no height is sent.
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_revolutions_pitch");
    assert_eq!(keys(&sent(&h)), ["pitch", "revolutions"]);
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_height_pitch");
    ok(&mut h);
    let by_height = volume(&mut h.app.session);
    // 20 high at pitch 8 is 2.5 turns.
    let mut reference = design("mm");
    reference.app.run("solid.coil", json!({"diameter": 40, "revolutions": 2.5, "pitch": 8, "section_size": 3, "operation": "new"})).unwrap();
    let expected = volume(&mut reference.app.session);
    assert!((by_height - expected).abs() <= expected * 1e-6, "{by_height} vs {expected}");
    // Height and revolutions.
    let mut h = design("mm");
    h.app.dialog = Some(crate::dialogs::Dialog::for_command(&h.app, "solid.coil").unwrap());
    h.frames(3);
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_height_revolutions");
    let p = sent(&h);
    assert_eq!(keys(&p), ["height", "revolutions"]);
    assert!(shows(&h, "ui.coil_path_height") && shows(&h, "ui.revolutions") && !shows(&h, "ui.pitch"));
    ok(&mut h);
    // 20 high in 4 turns is a pitch of 5.
    let mut reference = design("mm");
    reference.app.run("solid.coil", json!({"diameter": 40, "revolutions": 4, "pitch": 5, "section_size": 3, "operation": "new"})).unwrap();
    let (got, expected) = (volume(&mut h.app.session), volume(&mut reference.app.session));
    assert!((got - expected).abs() <= expected * 1e-6, "{got} vs {expected}");
    // #20736: the height measured end to end. The choice is sent only when it is Overall, and the
    // coil then reaches 20 from end to end: its centre line is 17, a 3 mm section short.
    let mut h = design("mm");
    h.app.dialog = Some(crate::dialogs::Dialog::for_command(&h.app, "solid.coil").unwrap());
    h.frames(3);
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_height_pitch");
    assert!(sent(&h).get("height_measure").is_none(), "the centre line is the default");
    choose(&mut h, "ui.coil_height_measure", "ui.coil_overall");
    assert_eq!(sent(&h)["height_measure"], "overall");
    assert!(shows(&h, "ui.coil_overall_height") && !shows(&h, "ui.coil_path_height"));
    ok(&mut h);
    let m = h.app.run("inspect.measure", json!({})).unwrap();
    let span = m["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(f64::NAN) - m["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
    assert!((span - 20.0).abs() < 0.02, "{span}");
}

/// Combine's offset and rounding radius are lengths in the design's unit, as every other
/// length field: in an inch design they are converted when the dialog applies (a bare 0.1 is
/// 0.1 in, not 0.1 mm). Left empty, the radius stays empty, so the command leaves it out.
#[test]
fn combine_offset_and_radius_follow_the_design_unit() {
    let h = design("in");
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.combine").unwrap_or_else(|| panic!("no dialog for solid.combine"));
    if let crate::dialogs::Kind::Combine { operation, offset, radius, round_edges, .. } = &mut d.kind {
        *operation = 2;
        *offset = "0.1".into();
        *round_edges = true;
        *radius = String::new();
    }
    let values: Vec<_> = crate::length_input::fields(&h.app.session.doc, &mut d.kind).into_iter().map(|v| v.clone()).collect();
    assert_eq!(values, vec!["0.1".to_string()], "the offset only, the empty radius left out");
    let mm = crate::length_input::eval(&h.app.session.doc, &values[0], solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((mm - 2.54).abs() < 1e-9, "0.1 in an inch design: {mm} mm");
    if let crate::dialogs::Kind::Combine { radius, .. } = &mut d.kind {
        *radius = "0.05".into();
    }
    assert_eq!(crate::length_input::fields(&h.app.session.doc, &mut d.kind).len(), 2, "a typed radius is converted too");
}

/// Only a plain zero stands for no offset: an expression that is zero now, such as a
/// parameter, is kept so the cut follows it when it changes.
#[test]
fn combine_offset_of_a_parameter_at_zero_is_kept() {
    for zero in ["0", "0 mm", "0.0in", "(0) in", " 0 "] {
        assert!(crate::dialogs::literal_zero(zero), "{zero}");
    }
    for kept in ["gap", "gap * 0", "0.1 mm", "", "1 - 1"] {
        assert!(!crate::dialogs::literal_zero(kept), "{kept}");
    }
}

#[test]
fn coil_start_angle_steps_by_ten_degrees() {
    let mut h = design("mm");
    h.app.start("solid.coil");
    h.frames(3);
    let extra = |h: &Harness| h.app.dialog.as_ref().unwrap().extra["start_angle"].clone();
    h.step(&json!({"click":{"handle":"dialog:Start angle up"}})).unwrap();
    assert_eq!(extra(&h), json!("10 deg"));
    h.step(&json!({"click":{"handle":"dialog:Start angle down"}})).unwrap();
    assert_eq!(extra(&h), json!("0 deg"));
}

/// Owner, 2026-12-17: a mode switch never relabels a value. A centre-line height is not an
/// overall one (they differ by the section's size), so each measure keeps the height typed for
/// it: Overall starts at the dialog's own 20 mm, and switching back finds the 30 mm typed.
#[test]
fn a_coil_height_measure_switch_keeps_each_measures_own_height() {
    let mut h = design("mm");
    h.app.dialog = Some(crate::dialogs::Dialog::for_command(&h.app, "solid.coil").unwrap());
    h.frames(3);
    choose(&mut h, "ui.coil_size_by", "ui.coil_by_height_pitch");
    let height = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.extra.get("coil_height")).cloned();
    h.app.dialog.as_mut().unwrap().extra.insert("coil_height".into(), json!("30 mm"));
    h.frames(2);
    choose(&mut h, "ui.coil_height_measure", "ui.coil_overall");
    assert_eq!(height(&h), Some(json!("20 mm")), "Overall starts at its own height, not the centre line's 30");
    h.app.dialog.as_mut().unwrap().extra.insert("coil_height".into(), json!("26 mm"));
    h.frames(2);
    choose(&mut h, "ui.coil_height_measure", "ui.coil_center_line");
    assert_eq!(height(&h), Some(json!("30 mm")), "back on the centre line");
    choose(&mut h, "ui.coil_height_measure", "ui.coil_overall");
    assert_eq!(height(&h), Some(json!("26 mm")), "and Overall's own again");
    assert_eq!(sent(&h)["height_measure"], "overall");
}

/// #38118: features saved by 0.70.0 with `1 100 mm` (100 mm) and the like open in their dialogs, and
/// OK without a change keeps the text and the part, for a box, a hole and a Tab and Slot.
#[test]
fn ok_keeps_the_values_a_saved_design_has_with_a_thousands_separator() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/thousands-separator-0.70.0.sc");
    let mut h = design("mm");
    h.app.run("doc.open", json!({"path": path})).unwrap();
    h.frames(3);
    let before = volume(&mut h.app.session);
    for (name, texts) in [("Block", &["1 100 mm"][..]), ("Hole", &["1 050 mm"]), ("Joints", &["1 020 mm", "1 007"])] {
        let id = h.app.session.doc.features.iter().find(|f| f.name == name).unwrap().id;
        h.app.edit_feature(id);
        h.frames(3);
        assert!(h.app.dialog.is_some(), "{name} opens in its dialog");
        ok(&mut h);
        assert!(h.app.dialog.is_none(), "{name}: OK closes the dialog");
        let kept = serde_json::to_string(&h.app.session.doc.feature(id).unwrap().kind).unwrap();
        for text in texts {
            assert!(kept.contains(text), "{name} keeps `{text}`: {kept}");
        }
        let after = volume(&mut h.app.session);
        assert!((after - before).abs() <= 1e-9 * before, "{name}: {after} mm³, was {before} mm³");
    }
}

/// "Last used" keeps the size of a distance typed without a unit: 0.3 in an inch design is 0.3 in,
/// not the preference's own 0.3 mm, nor 7.619999999999999 mm.
#[test]
fn last_used_extrude_distance_typed_without_a_unit_keeps_the_designs_unit() {
    let mut h = design("in");
    h.call("ui.prefs", json!({"extrude_start": "last_used"}));
    h.app.run("sketch.create", json!({"plane":"XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,1]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    if let Kind::Extrude { distance, .. } = &mut d.kind {
        *distance = "0.3".into();
    }
    h.frames(3);
    ok(&mut h);
    assert_eq!(h.app.preferences.extrude_last_distance, "0.3 in");
}

/// The radius a new Fillet starts at, with no preference set, keeps its size in a design with
/// another unit.
#[test]
fn the_last_fillet_radius_typed_without_a_unit_keeps_its_size_in_an_inch_design() {
    let mut h = design("mm");
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.start("solid.fillet");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![solidcraft_engine::Sel::Edge { body: "Body1".into(), index: 0, point: cad_values::Vec3::new(20.0, 0.0, 20.0) }];
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "3".into();
    }
    h.frames(3);
    ok(&mut h);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let next = crate::dialogs::Dialog::for_command(&h.app, "solid.fillet").unwrap();
    let Kind::Fillet { radius, .. } = &next.kind else { panic!("a fillet dialog") };
    assert_eq!(radius, "3 mm");
}

/// The dialogs whose lengths only a remembered value carries to another design's unit (Dome,
/// Perforate, End Cap, Helix, Offset Curve, Frame Member, Section, Path Flange, Cell Grid, Tab and
/// Slot and a Flange's further bends).
#[test]
fn remembered_dome_perforate_frame_and_curve_lengths_keep_their_size() {
    use crate::dialogs::Dialog;
    use crate::dialogs_sheet::Sm;
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::doc::expr::Kind as K;
    fn lengths(kind: &mut Kind) -> Vec<&mut String> {
        match kind {
            Kind::Dome { height, .. } => vec![height],
            Kind::Sheet(Sm::Perforate { diameter, pitch, margin, .. }) => vec![diameter, pitch, margin],
            Kind::Section { thickness, .. } => vec![thickness],
            Kind::Sheet(Sm::Path { radius }) => vec![radius],
            Kind::Sheet(Sm::Flange { then, .. }) => {
                if then.is_empty() {
                    then.push((String::new(), String::new(), false));
                }
                then.iter_mut().map(|bend| &mut bend.1).collect()
            }
            Kind::CellGrid(c) => vec![&mut c.corner_radius],
            Kind::TabSlot(t) => vec![&mut t.thickness_clearance, &mut t.width_jitter],
            Kind::EndCap(c) => vec![&mut c.thickness, &mut c.offset, &mut c.chamfer],
            Kind::Surface(Surf::Helix(o)) => vec![&mut o.pitch],
            Kind::Surface(Surf::OffsetCurve(o)) => vec![&mut o.distance, &mut o.tolerance],
            Kind::Frame(m) => {
                let [a, b] = &mut m.offset;
                let size = m.dims.get_mut(m.kind).and_then(|values| values.first_mut()).expect("a profile dimension");
                vec![a, b, &mut m.gap, size]
            }
            other => panic!("unexpected dialog {other:?}"),
        }
    }
    let commands = [
        "solid.dome",
        "sheet.perforate",
        "frame.end_cap",
        "sketch.helix",
        "surface.offset_curve",
        "frame.member",
        "inspect.section",
        "sheet.path_flange",
        "sheet.flange",
        "solid.cell_grid",
        "solid.tab_slot",
    ];
    let mut h = design("mm");
    h.app.preferences.remember_dialog_values = true;
    for id in commands {
        let mut d = Dialog::for_command(&h.app, id).unwrap();
        lengths(&mut d.kind).into_iter().for_each(|text| *text = "3".into());
        crate::dialogs::remember(&mut h.app, &d);
    }
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    for id in commands {
        let mut next = Dialog::for_command(&h.app, id).unwrap();
        for text in lengths(&mut next.kind) {
            let mm = crate::length_input::eval(&h.app.session.doc, text, K::Length).unwrap();
            assert!((mm - 3.0).abs() < 1e-6, "{id}: {text} is {mm} mm");
        }
    }
}

/// A remembered value that names a parameter the design lacks comes back as what it came to, not
/// as a name that opens the dialog in an error; where the parameter is there, it stays.
#[test]
fn remembered_values_naming_a_missing_parameter_come_back_as_numbers() {
    use crate::dialogs::Dialog;
    let dialog = |h: &Harness, id| Dialog::for_command(&h.app, id).unwrap();
    let mut h = design("mm");
    h.app.preferences.remember_dialog_values = true;
    // `variable` is also a fillet type: the type is an option's name, not a value.
    for (name, expression, unit) in [("w", "7 mm", "mm"), ("a", "12 deg", "deg"), ("n", "3", ""), ("variable", "3", ""), ("s", "0.0000000014", "")] {
        h.app.run("parameters.add", json!({"name": name, "expression": expression, "unit": unit})).unwrap();
    }
    let mut shell = dialog(&h, "solid.shell");
    let Kind::Shell { thickness } = &mut shell.kind else { panic!("a shell dialog") };
    *thickness = "w * 2".into();
    crate::dialogs::remember(&mut h.app, &shell);
    let mut draft = dialog(&h, "solid.draft");
    let Kind::Draft { angle, .. } = &mut draft.kind else { panic!("a draft dialog") };
    *angle = "a".into();
    crate::dialogs::remember(&mut h.app, &draft);
    let mut pattern = dialog(&h, "solid.pattern.circular");
    let Kind::PatternCirc { count, .. } = &mut pattern.kind else { panic!("a pattern dialog") };
    *count = "n".into();
    crate::dialogs::remember(&mut h.app, &pattern);
    let mut fillet = dialog(&h, "solid.fillet");
    fillet.extra.insert("type".into(), json!("variable"));
    fillet.extra.insert("radius2".into(), json!("w / 2"));
    crate::dialogs::remember(&mut h.app, &fillet);
    let mut scale = dialog(&h, "solid.scale");
    let Kind::Scale { factor, .. } = &mut scale.kind else { panic!("a scale dialog") };
    *factor = "s".into();
    crate::dialogs::remember(&mut h.app, &scale);
    let values = |h: &Harness| {
        let Kind::Shell { thickness } = dialog(h, "solid.shell").kind else { panic!("a shell dialog") };
        let Kind::Draft { angle, .. } = dialog(h, "solid.draft").kind else { panic!("a draft dialog") };
        let Kind::PatternCirc { count, .. } = dialog(h, "solid.pattern.circular").kind else { panic!("a pattern dialog") };
        let fillet = dialog(h, "solid.fillet").extra;
        let [radius2, fillet_type] = ["radius2", "type"].map(|key| fillet[key].as_str().unwrap().to_string());
        let Kind::Scale { factor, .. } = dialog(h, "solid.scale").kind else { panic!("a scale dialog") };
        [thickness, angle, count, radius2, fillet_type, factor]
    };
    assert_eq!(values(&h), ["w * 2", "a", "n", "w / 2", "variable", "s"]);
    for name in ["w", "a", "n", "variable", "s"] {
        h.app.run("parameters.delete", json!({"name": name})).unwrap();
    }
    assert_eq!(values(&h), ["14 mm", "12 deg", "3", "3.5 mm", "variable", "0.0000000014"]);

    // In an inch design the 2 of `w + 2` is 2 in, as the feature read it.
    let mut h = design("in");
    h.app.preferences.remember_dialog_values = true;
    h.app.run("parameters.add", json!({"name": "w", "expression": "7 mm", "unit": "mm"})).unwrap();
    let mut shell = dialog(&h, "solid.shell");
    let Kind::Shell { thickness } = &mut shell.kind else { panic!("a shell dialog") };
    *thickness = "w + 2".into();
    crate::dialogs::remember(&mut h.app, &shell);
    h.app.run("parameters.delete", json!({"name": "w"})).unwrap();
    let Kind::Shell { thickness } = dialog(&h, "solid.shell").kind else { panic!("a shell dialog") };
    assert!(thickness.starts_with("2.27559055") && thickness.ends_with(" in"), "{thickness}");
}

/// Remember command dialog values: a length typed without a unit comes back as the same length
/// in the other design's unit, and as typed where the unit is the same.
#[test]
fn remembered_dialog_lengths_typed_without_a_unit_keep_their_size() {
    use crate::dialogs::Dialog;
    use solidcraft_engine::doc::expr::Kind as K;
    let dialog = |h: &Harness, id| Dialog::for_command(&h.app, id).unwrap();
    let mut h = design("mm");
    h.app.preferences.remember_dialog_values = true;
    let mut shell = dialog(&h, "solid.shell");
    let Kind::Shell { thickness } = &mut shell.kind else { panic!("a shell dialog") };
    *thickness = "2".into();
    crate::dialogs::remember(&mut h.app, &shell);
    let mut fillet = dialog(&h, "solid.fillet");
    fillet.extra.insert("type".into(), json!("variable"));
    fillet.extra.insert("radius2".into(), json!("4"));
    fillet.extra.insert("mid".into(), json!([[0.5, "5"]]));
    crate::dialogs::remember(&mut h.app, &fillet);
    let next = dialog(&h, "solid.shell");
    assert!(matches!(&next.kind, Kind::Shell { thickness } if thickness == "2"), "{:?}", next.kind);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let mm = |h: &Harness, text: &str| crate::length_input::eval(&h.app.session.doc, text, K::Length).unwrap();
    let next = dialog(&h, "solid.shell");
    let Kind::Shell { thickness } = &next.kind else { panic!("a shell dialog") };
    assert!((mm(&h, thickness) - 2.0).abs() < 1e-6, "{thickness}");
    let next = dialog(&h, "solid.fillet");
    let end = next.extra["radius2"].as_str().unwrap();
    assert!((mm(&h, end) - 4.0).abs() < 1e-6, "{end}");
    let mid = &next.extra["mid"][0];
    assert_eq!(mid[0], 0.5, "the position is not a length");
    assert!((mm(&h, mid[1].as_str().unwrap()) - 5.0).abs() < 1e-6, "{mid}");
}
