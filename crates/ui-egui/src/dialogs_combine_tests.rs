use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;

use super::*;
use crate::Services;
use crate::dialogs::{Kind, apply_commands};

/// A 100 × 60 × 10 plate with a 4 mm pilot hole at (30, 20), and a 10 mm pin 30 tall standing far
/// off at (200, 200).
fn plate_and_pin() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run("solid.cylinder", json!({"radius": 2, "height": 12, "base": [30, 20, -1], "operation": "cut", "targets": ["Plate"], "name": "Pilot"}));
    run("solid.cylinder", json!({"radius": 5, "height": 30, "base": [200, 200, 0], "body_name": "Pin"}));
    SolveApp::new(s, Services::default())
}

/// A pick of the face a point of the exact geometry lies on (the nearest face of any body).
fn face(app: &SolveApp, p: Vec3) -> Sel {
    let st = app.session.world_state().unwrap();
    let mut best: Option<(f64, Sel)> = None;
    for b in &st.bodies {
        let m = b.mesh();
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([a, bb, c]) = m.tri(t) else { continue };
            let d = crate::preview::point_triangle_dist(p, a, bb, c);
            if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, Sel::Face { body: b.name.clone(), index: *f as usize, point: p }));
            }
        }
    }
    best.map(|x| x.1).unwrap()
}

/// Draw the dialog twice (the second frame sees the inputs the first one added).
fn shown(app: &mut SolveApp) -> Vec<String> {
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp| {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        crate::test_support::frame(&ctx, input, |ui| crate::dialogs::show(app, ui.ctx()))
    };
    frame(app);
    let out = frame(app);
    crate::test_support::text_shapes(&out).map(|t| t.galley.text().to_string()).collect()
}

fn form(app: &mut SolveApp) -> &mut PlacementForm {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Combine { placement, .. }) => placement,
        _ => panic!("the Combine dialog is not open"),
    }
}

/// Pick `at` in the input labelled `label`.
fn pick(app: &mut SolveApp, label: &str, at: Vec3) {
    let sel = face(app, at);
    let mut d = app.dialog.take().unwrap();
    d.active = d.inputs.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no {label} input"));
    d.pick(&app.session, sel);
    app.dialog = Some(d);
}

/// The Combine dialog on the plate and the pin, a cut keeping the pin, with Place ticked.
fn placing(app: &mut SolveApp, tools: &[&str]) {
    app.start("solid.combine");
    let d = app.dialog.as_mut().unwrap();
    if let Kind::Combine { operation, keep_tools, .. } = &mut d.kind {
        *operation = 2;
        *keep_tools = true;
    }
    d.inputs.get_mut(0).unwrap().items = vec![Sel::Body { name: "Plate".into() }];
    d.inputs.get_mut(1).unwrap().items = tools.iter().map(|n| Sel::Body { name: n.to_string() }).collect();
    form(app).on = true;
    shown(app);
}

fn plate_volume(app: &SolveApp) -> f64 {
    solidcraft_kernel::measure(&app.session.model.state().body("Plate").unwrap().body).unwrap().volume
}

/// With Place ticked, the tool and target reference inputs come in; a pin wall and the pilot wall
/// picked offer Concentric first. OK sends the rules added and the one picked, and the cut lands
/// round the pilot hole: π·5²·10 out of the 60000 mm³ plate.
#[test]
fn picked_references_place_the_tool() {
    let mut app = plate_and_pin();
    placing(&mut app, &["Pin"]);
    let labels: Vec<&str> = app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect();
    assert!(labels.contains(&TOOL_REFERENCE) && labels.contains(&TARGET_REFERENCE), "{labels:?}");
    // The first pick goes to the tool's reference, as the hint asks.
    let d = app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.get(d.active).map(|i| i.label), Some(TOOL_REFERENCE), "{labels:?}");
    let text = shown(&mut app);
    assert!(text.iter().any(|t| t == tr!("ui.combine_placement_hint")), "{text:?}");
    // A rule already added (the pin's top flush with the plate's top), and one picked.
    form(&mut app).rules.push(json!({"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}));
    pick(&mut app, TOOL_REFERENCE, Vec3::new(205.0, 200.0, 15.0));
    pick(&mut app, TARGET_REFERENCE, Vec3::new(32.0, 20.0, 5.0));
    let text = shown(&mut app);
    let concentric = crate::dialogs_constrain::label(Constraint::Concentric);
    assert!(text.iter().any(|t| t == concentric), "{text:?}");
    assert!(text.iter().any(|t| t.starts_with("1. ")), "the added rule is listed: {text:?}");
    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    let (id, p) = cmds.last().unwrap();
    assert_eq!(id, "solid.combine");
    let target = app.session.body_id_for_selection("Plate").unwrap();
    let tool = app.session.body_id_for_selection("Pin").unwrap();
    assert_eq!(p["target"], json!(target));
    assert_eq!(p["tools"], json!([tool]));
    let rules = p["placement"].as_array().unwrap();
    assert_eq!(rules.len(), 2, "{p}");
    assert_eq!(rules[1]["type"], "concentric", "{p}");
    app.run(id, p.clone()).unwrap();
    let feature = app.session.doc.features.last().unwrap().id;
    assert_eq!(app.session.doc.combine_body_ids[&feature], solidcraft_engine::doc::CombineBodyIds { target, tools: vec![tool] });
    let want = 60000.0 - std::f64::consts::PI * 25.0 * 10.0;
    assert!((plate_volume(&app) - want).abs() < 1e-6 * want, "{} vs {want}", plate_volume(&app));
}

/// Opened again to change it, the feature's rules are listed and sent back as they were saved:
/// the command takes them and the plate comes out the same.
#[test]
fn a_placed_combine_opens_with_its_rules() {
    let mut app = plate_and_pin();
    placing(&mut app, &["Pin"]);
    form(&mut app).rules = vec![
        json!({"type": "concentric", "target": {"circle": [32, 20, 5]}, "tool": {"circle": [205, 200, 15]}}),
        json!({"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}),
    ];
    let (id, p) = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap().pop().unwrap();
    app.run(&id, p).unwrap();
    app.dialog = None;
    let before = plate_volume(&app);
    let feature = app.session.doc.features.last().unwrap().id;
    app.dialog = crate::dialogs::for_feature(&app, feature, None);
    let f = form(&mut app).clone();
    assert!(f.on, "a placed Combine opens with Place ticked");
    assert_eq!(f.rules.len(), 2);
    assert!(f.rules.iter().all(|r| r["tool"].get("snap").is_some()), "saved references: {:?}", f.rules);
    let text = shown(&mut app);
    assert!(text.iter().any(|t| t.starts_with("2. ")), "{text:?}");
    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    let (id, p) = cmds.last().unwrap();
    // A Redefine: the Combine's own params, saved references included, go in `params`.
    assert_eq!(id, "timeline.redefine", "{p}");
    assert_eq!(p["params"]["placement"].as_array().map(Vec::len), Some(2), "{p}");
    app.run(id, p.clone()).unwrap();
    assert!((plate_volume(&app) - before).abs() < 1e-6 * before, "{} vs {before}", plate_volume(&app));
}

/// More than one tool: Place can't be ticked on, the section says why, and a form left ticked is
/// refused at OK. Ticked with nothing added or picked, OK asks for a rule.
#[test]
fn editing_a_typed_combine_requires_reselection_when_a_body_id_is_missing() {
    let mut app = plate_and_pin();
    for (name, x) in [("First", 10), ("Second", 50)] {
        app.run("solid.cylinder", json!({"base":[x,30,-1],"radius":2,"height":12,"body_name":name})).unwrap();
    }
    let target = app.session.body_id_for_selection("Plate").unwrap();
    let first = app.session.body_id_for_selection("First").unwrap();
    let second = app.session.body_id_for_selection("Second").unwrap();
    let made = app.run("solid.combine", json!({"target":target,"tools":[first,second],"operation":"cut","keep_tools":true})).unwrap();
    let feature = made["feature"].as_u64().unwrap();

    // Both old names still exist even though one of the saved tool IDs is stale.
    app.session.doc_mut().combine_body_ids.get_mut(&feature).unwrap().tools[0].output = u64::MAX;
    let mut edit = crate::dialogs::for_feature(&app, feature, None).unwrap();
    assert_eq!(edit.inputs[0].items, vec![Sel::Body { name: "Plate".into() }]);
    assert!(edit.inputs[1].items.is_empty(), "the stale tool must neither be restored by name nor silently dropped");
    assert_eq!(apply_commands(&app, &edit).unwrap_err(), "select tool bodies first");
    edit.active = 1;
    for name in ["First", "Second"] {
        edit.pick(&app.session, Sel::Body { name: name.into() });
    }
    let (cmd, params) = apply_commands(&app, &edit).unwrap().pop().unwrap();
    assert_eq!(cmd, "timeline.redefine");
    assert_eq!(params["params"]["tools"], json!([first, second]));

    let binding = app.session.doc_mut().combine_body_ids.get_mut(&feature).unwrap();
    binding.tools[0] = first;
    binding.target.output = u64::MAX;
    let edit = crate::dialogs::for_feature(&app, feature, None).unwrap();
    assert!(edit.inputs[0].items.is_empty(), "the stale target must be selected by hand");
    assert_eq!(edit.inputs[1].items.len(), 2);
    assert_eq!(apply_commands(&app, &edit).unwrap_err(), "select the target body first");
}

#[test]
fn placement_needs_one_tool_and_a_rule() {
    let mut app = plate_and_pin();
    app.session.execute("solid.box", &json!({"corner": [300, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Other"})).unwrap();
    placing(&mut app, &["Pin", "Other"]);
    let text = shown(&mut app);
    assert!(text.iter().any(|t| t == tr!("ui.combine_placement_one_tool")), "{text:?}");
    let labels: Vec<&str> = app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect();
    assert!(!labels.contains(&TOOL_REFERENCE), "no reference inputs with two tools: {labels:?}");
    let e = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, tr!("ui.combine_placement_one_tool"));
    let mut app = plate_and_pin();
    placing(&mut app, &["Pin"]);
    let e = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, tr!("ui.combine_placement_empty"));
}

/// The preview says how free the rules leave the tool, and the section says it in the Constrain
/// dialog's words with the tool's name: concentric with the pilot leaves the pin free to slide and
/// turn, flush with the plate's top as well only to turn.
#[test]
fn the_section_says_how_free_the_tool_is() {
    let mut app = plate_and_pin();
    placing(&mut app, &["Pin"]);
    let concentric = json!({"type": "concentric", "target": {"circle": [32, 20, 5]}, "tool": {"circle": [205, 200, 15]}});
    let flush = json!({"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}});
    for (rules, dof, want) in [
        (vec![concentric.clone()], 2, tr!("constrain.dof", part = "Pin", count = "2")),
        (vec![concentric, flush], 1, tr!("constrain.dof_one", part = "Pin")),
    ] {
        form(&mut app).rules = rules;
        let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        let built = crate::preview::compute(&app.session, &cmds, crate::preview::colors(&app)).unwrap();
        assert_eq!(built.placed, Some(json!({"dof": dof})), "{cmds:?}");
        app.preview.placed = built.placed;
        let text = shown(&mut app);
        assert!(text.contains(&want), "{want:?} in {text:?}");
    }
    // Rules that can't be met together: the solver's reason, as a warning.
    app.preview.placed = Some(json!({"error": "the placement's constraints disagree"}));
    assert!(shown(&mut app).iter().any(|t| t == "the placement's constraints disagree"));
}

/// Ctrl+Z after picking bodies into Combine undid the design under the open window and left the
/// picks (#24385). It takes back the last pick first, Ctrl+Y picks it again, and with no pick left
/// Ctrl+Z undoes the design as before.
#[test]
fn undo_takes_back_the_last_body_picked_before_the_design() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    for (name, corner, size) in [("Plate", [0, 0, 0], [40, 40, 10]), ("PegA", [5, 5, 10], [10, 10, 10]), ("PegB", [25, 25, 10], [10, 10, 10])] {
        let box_ = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name});
        h.app.run("solid.box", box_).unwrap();
    }
    h.call("ui.view", json!({"view": "iso"}));
    h.app.fit_view();
    h.settle();
    let depth = h.app.session.undo.len();
    h.step(&json!({"start": "solid.combine"})).unwrap();
    for at in [[20, 20, 10], [10, 5, 15], [30, 25, 15]] {
        h.step(&json!({"click": {"world": at}})).unwrap();
        h.frames(2);
    }
    let picks = |h: &crate::scenario::Harness| -> Vec<Vec<Sel>> {
        h.app.dialog.as_ref().map(|d| d.inputs.iter().map(|i| i.items.clone()).collect()).unwrap_or_default()
    };
    let body = |name: &str| Sel::Body { name: name.into() };
    let key = |h: &mut crate::scenario::Harness, key: &str| {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.frames(4);
    };
    assert_eq!(picks(&h), vec![vec![body("Plate")], vec![body("PegA"), body("PegB")]]);
    key(&mut h, "Z");
    assert_eq!(picks(&h), vec![vec![body("Plate")], vec![body("PegA")]], "the last pick goes");
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");
    assert_eq!(h.app.session.doc.features.len(), 3);
    key(&mut h, "Z");
    key(&mut h, "Z");
    assert_eq!(picks(&h), vec![vec![], vec![]], "each Undo takes back one pick");
    assert_eq!(h.app.dialog.as_ref().map(|d| d.active), Some(0), "Target Body waits for its pick again");
    key(&mut h, "Y");
    assert_eq!(picks(&h), vec![vec![body("Plate")], vec![]], "Redo picks it again");
    key(&mut h, "Z");
    assert_eq!(h.app.session.undo.len(), depth);
    key(&mut h, "Z");
    assert_eq!(h.app.session.undo.len(), depth - 1, "no pick left: the design's Undo, as before");
}

/// Pick the body `name` in the input labelled `label`.
fn pick_body(app: &mut SolveApp, label: &str, name: &str) {
    let mut d = app.dialog.take().unwrap();
    d.active = d.inputs.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no {label} input"));
    d.pick(&app.session, Sel::Body { name: name.into() });
    app.dialog = Some(d);
}

/// A Cut's Target Body pick asks for the Tool Bodies next: the optional Offset field must not take
/// the keyboard while a required pick is missing (#25925). Once the tools are in, it may.
#[test]
fn a_target_pick_asks_for_the_tool_bodies_before_any_value_field() {
    let mut app = plate_and_pin();
    app.start("solid.combine");
    if let Some(Kind::Combine { operation, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 2;
    }
    pick_body(&mut app, "Target Body", "Plate");
    let d = app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.get(d.active).map(|i| i.label), Some("Tool Bodies"));
    assert!(d.awaits_required_pick(), "Tool Bodies is still empty: no value field takes the keyboard");
    pick_body(&mut app, "Tool Bodies", "Pin");
    assert!(!app.dialog.as_ref().unwrap().awaits_required_pick(), "both picks are in");
}

/// The same, clicked in the view frame by frame: the press of the Target Body click asked to give
/// the keyboard back to a value field, and once the pointer was idle the Offset field took it, so
/// a typed 7 went there (#25925). Only after the Tool Bodies pick may a value field take it.
#[test]
fn a_clicked_target_pick_leaves_the_keyboard_for_the_tool_bodies() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    for (name, size) in [("Body1", [40, 40, 20]), ("Body2", [20, 20, 40])] {
        h.app.run("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name})).unwrap();
    }
    h.call("ui.view", json!({"view": "iso"}));
    h.app.fit_view();
    h.settle();
    h.step(&json!({"start": "solid.combine"})).unwrap();
    if let Some(Kind::Combine { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 2;
    }
    h.frames(4);
    let focused = |h: &crate::scenario::Harness| h.ctx.memory(|m| m.focused());
    assert_eq!(focused(&h), None, "nothing picked yet: no field has the keyboard");
    // Body1's top, clear of Body2.
    h.step(&json!({"click": {"world": [35, 10, 20]}})).unwrap();
    h.frames(6);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.first().map(|i| i.items.clone()), Some(vec![Sel::Body { name: "Body1".into() }]));
    assert_eq!(d.inputs.get(d.active).map(|i| i.label), Some("Tool Bodies"));
    assert_eq!(focused(&h), None, "the Tool Bodies pick is still missing: no value field has the keyboard");
    // Body2's top.
    h.step(&json!({"click": {"world": [10, 10, 40]}})).unwrap();
    h.frames(6);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.get(1).map(|i| i.items.clone()), Some(vec![Sel::Body { name: "Body2".into() }]));
    assert!(focused(&h).is_some(), "both picks are in: a value field may take the keyboard");
}
