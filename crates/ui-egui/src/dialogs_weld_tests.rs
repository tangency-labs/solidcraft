use super::*;
use crate::{Services, dialogs::Dialog};
use solidcraft_engine::Session;

fn app() -> SolveApp {
    SolveApp::new(Session::default(), Services::default())
}

/// A T joint of its own, `n` x 100 mm along y (a base plate and a web standing on it), and the
/// web's foot on its +x side picked as the panel takes it: a weld needs picks (18 Dec).
pub(crate) fn tee(app: &mut SolveApp, n: u32) -> Vec<Sel> {
    let y = f64::from(n) * 100.0;
    let (base, web, corner) = (format!("Base{n}"), format!("Web{n}"), y - 20.0);
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,corner,-8],"operation":"new","body_name":&base})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,corner,0],"operation":"new","body_name":&web})).unwrap();
    let world = app.session.world_state().unwrap();
    let body = &world.body(&web).unwrap().body;
    let (index, p) = (0..body.edge_count())
        .find_map(|e| {
            let curve = body.edge_curve(e)?;
            let [a, b] = curve.interval();
            let p = curve.point(0.5 * (a + b))?;
            ((p.x - 4.0).abs() < 1e-6 && (p.y - y).abs() < 1e-6 && p.z.abs() < 1e-6).then_some((e, p))
        })
        .expect("the web's foot");
    vec![Sel::Edge { body: web, index, point: cad_values::Vec3::new(p.x, p.y, p.z) }]
}

/// A fillet made through the panel's request on [`tee`]'s joint `n`: its identity.
pub(crate) fn tee_weld(app: &mut SolveApp, n: u32) -> u64 {
    let mut d = Dialog::for_command(app, "weld.create").unwrap();
    d.inputs[0].items = tee(app, n);
    app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap()
}

/// W71: a result entered in Edit Weld is saved with the edit, one undo step for both; a new weld has no results to enter.
#[test]
fn a_test_result_entered_in_the_panel_is_saved_with_the_edit_w71() {
    use solidcraft_engine::doc::weld::TestResult;
    let mut app = SolveApp::new(Session::default(), crate::Services::default());
    let id = tee_weld(&mut app, 0);
    let mut d = opened_on(&app, id).unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    list_made(&app, state);
    state.panel.testing.enter("MT", TestResult::Rejected, "R-12");
    let steps = app.session.undo.len();
    place(&mut app, &mut d).unwrap();
    let kept = app.session.doc.welds[0].tests.clone();
    assert_eq!((kept.len(), kept[0].method.as_str(), kept[0].report.as_deref()), (1, "MT", Some("R-12")));
    assert_eq!(app.session.undo.len(), steps + 1);
    // (read from the design again, and nothing left to save)
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    list_made(&app, state);
    assert!(state.panel.testing.steps().is_empty());
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.welds[0].tests.is_empty());
}

/// H65: the same by the clicks: Edit Weld, "Enter a Test Result", the method and the result out of their lists, today's day
/// to begin with, and taken away again before OK.
#[test]
fn a_test_result_is_entered_by_clicks_in_edit_weld_h65() {
    let mut h = crate::scenario::Harness::new();
    crate::fonts::setup_bundled_fonts(&h.ctx);
    h.call("ui.resize", json!({"width":1400,"height":1100}));
    let id = tee_weld(&mut h.app, 0);
    super::edit(&mut h.app, id);
    h.frames(4);
    // (Testing stands in the Define weld window)
    let Some(Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the Weld panel") };
    state.panel.symbol_open = true;
    h.frames(4);
    let click = |h: &mut crate::scenario::Harness, handle: String| {
        scrolled_to(h, &handle, 550.0);
        h.step(&json!({"click": {"handle": &handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(2);
    };
    click(&mut h, "dialog:action:testing_result_add".into());
    let result = crate::browser::test_label(solidcraft_engine::doc::weld::TestResult::Rejected);
    for (list, option) in [(tr!("ui.weld.testing.results.method"), "MT"), (tr!("ui.weld.testing.results.result"), result)] {
        click(&mut h, format!("dialog:{list}"));
        click(&mut h, format!("dialog:{list}:{option}"));
    }
    let steps = |h: &crate::scenario::Harness| {
        let Some(Kind::Weld(state)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the Weld panel") };
        state.panel.testing.check().map(|()| state.panel.testing.steps())
    };
    let made = steps(&h).unwrap();
    assert_eq!((made.len(), &made[0]["test"]["method"], &made[0]["test"]["result"]), (1, &json!("MT"), &json!("rejected")));
    assert_eq!(made[0]["test"]["date"].as_str().map(str::len), Some(10), "today");
    click(&mut h, "dialog:action:testing_result_take".into());
    assert_eq!(steps(&h), Ok(Vec::new()));
}

/// `handle` scrolled into sight where the panel or window it is in shows a part of its page only, the wheel turned at the height `y`.
fn scrolled_to(h: &mut crate::scenario::Harness, handle: &str, y: f32) {
    for _ in 0..20 {
        let hidden = crate::scenario::rect_of(handle).filter(|_| crate::scenario::handle_at(handle).is_none());
        let Some(at) = hidden.map(|rect| rect.center()) else { break };
        h.call("ui.scroll", json!({"x": at.x, "y": y, "delta": if at.y > y { -150 } else { 150 }}));
        h.frames(30);
    }
}

/// The weld `p` (weld.create's parameters) saved with no picks, as a design made before 18 Dec may
/// hold it (weld.create now refuses a weld placed nowhere): for what the panel sends of a weld
/// type no T joint here builds, and opens again. The symbol is the one sent, or the settings'.
fn saved_unplaced(s: &mut Session, p: &Value) -> u64 {
    use solidcraft_engine::doc::weld::WeldRecord;
    let settings = s.weld_settings(p).unwrap();
    let symbol = p.get("symbol").and_then(|v| serde_json::from_value(v.clone()).ok()).or_else(|| settings.symbol().ok());
    let number = 1 + s.doc.welds.iter().map(|w| w.number).max().unwrap_or(0);
    let doc = s.doc_mut();
    let id = doc.allocate_id().unwrap();
    doc.welds.push(WeldRecord {
        id,
        number,
        label: None,
        settings,
        symbol,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
        review: None,
        tests: Vec::new(),
    });
    id
}

/// #43694: in an inch design a formula typed in the Weld panel is in inches, as a number is: a leg, the
/// weld on the other side, the gap, From/To, and the intermittent lengths, whose keys are in mm. A weld
/// that names a parameter follows it at that size. The panel sends the text as typed and weld.create reads
/// it so: one saved up to 0.77.0 with its bare numbers in mm keeps its size when it is edited.
#[test]
fn formulas_typed_in_the_weld_panel_are_in_the_designs_unit() {
    let mut app = app();
    // (its sizes are in mm, so it is made before the design is in inches)
    let foot = tee(&mut app, 0);
    app.run("document.units", json!({"units":"in"})).unwrap();
    app.run("parameters.add", json!({"name":"w","expression":"1/8"})).unwrap();
    let settings = |app: &SolveApp, d: &Dialog| app.session.weld_settings(&request(d).unwrap()).unwrap();
    let panel = |app: &SolveApp, set: &dyn Fn(&mut WeldPanelState)| {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        set(&mut state.panel);
        d
    };
    let is = |mm: f64, inches: f64, what: &str| assert!((mm - inches * 25.4).abs() < 1e-6, "{what}: {mm} mm is not {inches} in");
    for (text, inches) in [("0.25", 0.25), ("1/4", 0.25), ("w + 1/8", 0.25), ("max(w, 1/4)", 0.25), ("1/4 in", 0.25)] {
        let fillet = |p: &mut WeldPanelState| {
            p.pick_type(WeldType::Fillet);
            p.size_by_leg = true;
            p.size.z = text.into();
            (p.spans, p.span_count, p.span_by_gap) = (true, "2".into(), 1);
            (p.span_length, p.span_gap) = (text.into(), text.into());
            let other = p.clone();
            p.both_sides = true;
            p.other = Some(Box::new(other));
        };
        let s = settings(&app, &panel(&app, &fillet));
        is(s.size["z"], inches, text);
        let (_, other) = s.sides_apart().expect("a weld of its own on the other side");
        is(other.size["z"], inches, &format!("the other side's {text}"));
        let spans = s.spans.as_ref().unwrap();
        is(spans.length_mm, inches, &format!("a length of {text}"));
        is(spans.pitch_mm, 2.0 * inches, &format!("a pitch of {text} and {text}"));
        let part = |p: &mut WeldPanelState| {
            p.pick_type(WeldType::Fillet);
            (p.extent, p.extent_start, p.extent_length) = (true, text.into(), text.into());
        };
        let [from, length] = settings(&app, &panel(&app, &part)).extent.unwrap();
        is(from, inches, &format!("from {text}"));
        is(length, inches, &format!("to {text}"));
        let butt = |p: &mut WeldPanelState| {
            p.pick_type(WeldType::Butt);
            p.root_gap = text.into();
        };
        is(settings(&app, &panel(&app, &butt)).root_gap.unwrap(), inches, &format!("a gap of {text}"));
    }

    // Made on a joint, it keeps the formula and follows `w`.
    let mut d = panel(&app, &|p| {
        p.pick_type(WeldType::Fillet);
        p.size_by_leg = true;
        p.size.z = "w + 1/8".into();
    });
    d.inputs[0].items = foot;
    let id = app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap();
    let weld = |app: &SolveApp| app.session.doc.welds[0].settings.clone();
    is(weld(&app).size["z"], 0.25, "on the joint");
    app.run("parameters.change", json!({"name":"w","expression":"1/4"})).unwrap();
    is(weld(&app).size["z"], 0.375, "after a change of w");

    // The same as 0.77.0 saved it, the 1/8 in mm: Edit Weld sends the formula back as it was, and it stays so.
    let old = &mut app.session.doc_mut().welds[0];
    old.settings.expression_units.clear();
    old.settings.size.insert("z".into(), 6.35 + 0.125);
    old.symbol = old.settings.symbol().ok();
    edit(&mut app, id);
    let d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    assert_eq!(request(&d).unwrap()["size"]["z"], "w + 1/8");
    let kept = settings(&app, &d).size["z"];
    assert!((kept - 6.475).abs() < 1e-6, "{kept} mm, not the 6.475 it was saved with");
}

/// #43694: two joints clicked in an inch design are two rows, and each one's formula is in inches, that of the
/// row not shown too. One Done makes both at that size.
#[test]
fn formulas_typed_in_each_row_of_the_weld_panel_are_in_the_designs_unit() {
    let mut app = app();
    let mut items = tee(&mut app, 0);
    items.extend(tee(&mut app, 1));
    app.run("document.units", json!({"units":"in"})).unwrap();
    app.run("parameters.add", json!({"name":"w","expression":"1/8"})).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = items;
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    assert_eq!((state.mixed.rows.len(), state.mixed.at), (2, 0));
    for (panel, text) in [(&mut state.panel, "1/4"), (&mut state.mixed.rows[1].1, "w + 1/8")] {
        assert_eq!(panel.weld_type, WeldType::Fillet);
        panel.size_by_leg = true;
        panel.size.z = text.into();
    }
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
    let legs: Vec<f64> = app.session.doc.welds.iter().map(|w| w.settings.size["z"]).collect();
    assert!(legs.len() == 2 && legs.iter().all(|z| (z - 6.35).abs() < 1e-6), "{legs:?} mm");
}

#[test]
fn weld_dialog_done_creates_one_graphic_and_undo_removes_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:action:pick_geometry"}})).unwrap();
    h.frames(2);
    let picks = tee(&mut h.app, 0);
    let d = h.app.dialog.as_mut().expect("Weld starts as a real dialog");
    assert_eq!(d.inputs.len(), 1, "the faces, edges and vertices picked in the view are the weld's picks");
    assert!(d.error.is_none(), "clicking the picker must not generate a validation error");

    assert!(matches!(d.kind, Kind::Weld(_)));
    d.inputs[0].items = picks;
    press_ok(&mut h);
    assert_eq!(h.app.session.doc.welds.len(), 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.welds.is_empty());
}

/// The symbol editor is three cards wide. With the Weld dialog in its own window, one card wide
/// and not to be resized, it is drawn in the main window (#34244 review): the window's UI runs in a
/// frame of its own here, as the app's runner runs it, and egui keeps the areas of each window
/// apart. Before, the editor was an area of the dialog's window and did not fit there.
#[test]
fn weld_symbol_editor_opens_in_the_main_window_while_the_dialog_is_in_its_own() {
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        let id = viewport.ids.this;
        let raw = egui::RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, egui::ViewportInfo { native_pixels_per_point: Some(1.0), ..Default::default() })).collect(),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
    });
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.ctx.set_embed_viewports(false);
    h.os_windows.push(crate::dialog_window::viewport());
    h.app.start("weld.create");
    h.frames(2);
    let card = h.app.viewport.dialog_rect.expect("the docked card").width();
    h.app.start("ui.dialog_pop_out");
    h.frames(3);
    let d = h.app.dialog.as_mut().expect("the Weld dialog");
    assert!(crate::dialog_window::shows(&h.app.dialog_window, d), "in its own window");
    assert!(h.app.dialog_window.prompt_focused.is_none(), "nothing to type in the main window yet");
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld dialog") };
    state.panel.symbol_open = true;
    // Its fields are typed in at once: without this the keys still went to the dialog's window.
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 3), [1, 0, 0], "the system's keyboard moves to the main window, once");
    assert!(h.app.dialog_window.prompt_focused.is_some(), "the main window was given the keyboard");
    let editor = h.ctx.memory(|m| m.area_rect(egui::Id::unique("weld_symbol_editor"))).expect("an area of the main window");
    assert!(editor.width() > 2.0 * card, "as wide as three cards: {editor:?}, a card is {card}");
    assert!(h.ctx.content_rect().contains_rect(editor), "and wholly on the screen: {editor:?}");
}

/// (#34244 review) The name of a weld preset is typed in the main window, also while the Weld dialog is in
/// its own: the system's keyboard goes there with the prompt, once, also when Define weld is open there
/// already, whose own time it was given is not the prompt's. Fails when the prompt is not among those
/// that ask for it, and when one prompt's time counts for all.
#[test]
fn naming_a_weld_preset_takes_the_keyboard_from_the_dialogs_own_window() {
    use crate::tool_form::presets::{NamePrompt, PersonalState};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.ctx.set_embed_viewports(false);
    h.os_windows.push(crate::dialog_window::viewport());
    h.app.start("weld.create");
    h.frames(2);
    h.app.start("ui.dialog_pop_out");
    h.frames(3);
    assert!(h.app.dialog.as_ref().is_some_and(|d| crate::dialog_window::shows(&h.app.dialog_window, d)), "in its own window");
    assert!(h.app.dialog_window.prompt_focused.is_none(), "no prompt yet");
    let prompt = |h: &mut crate::scenario::Harness, name: Option<&str>| {
        let prompt = name.map(|name| NamePrompt { name: name.into(), renaming: false, target: None });
        h.app.dialog.as_mut().expect("the Weld dialog").personal_presets = Some(Box::new(PersonalState { prompt, ..Default::default() }));
    };
    let define = |h: &mut crate::scenario::Harness, open: bool| {
        let Kind::Weld(state) = &mut h.app.dialog.as_mut().expect("the Weld dialog").kind else { panic!("the Weld dialog") };
        state.panel.symbol_open = open;
    };
    prompt(&mut h, Some("Row"));
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 3), [1, 0, 0], "the system's keyboard moves to the main window, once");
    prompt(&mut h, None);
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 2), [0, 0]);
    assert!(h.app.dialog_window.prompt_focused.is_none(), "the next prompt asks again");
    define(&mut h, true);
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 2), [1, 0], "Define weld asks for it");
    prompt(&mut h, Some("Corner"));
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 3), [1, 0, 0], "and so does the prompt opened while it is open");
    prompt(&mut h, None);
    assert_eq!(h.focus_asked(egui::ViewportId::ROOT, 2), [0, 0], "the one left had it already");
}

/// W435 (B8-10): an edge clicked 15 mm from its middle is the weld's pick there; Fillet, as every other
/// tool, still takes the edge's middle.
#[test]
fn an_edge_clicked_for_a_weld_is_picked_where_it_was_clicked_w435() {
    let mut app = app();
    let Sel::Edge { body, index, point: mid } = tee(&mut app, 0).remove(0) else { panic!("an edge") };
    let at = cad_values::Vec3::new(mid.x, mid.y + 15.0, mid.z);
    let hit = crate::viewport::Hit::Edge { body, index, mid, point: at };
    for (command, wanted) in [("weld.create", at), ("solid.fillet", mid)] {
        app.start(command);
        let sel = crate::viewport::hit_sel(&hit).unwrap();
        crate::viewport::dialog_pick(&mut app, &hit, sel);
        let items = &app.dialog.as_ref().expect(command).inputs[0].items;
        let [Sel::Edge { index: edge, point, .. }] = &items[..] else { panic!("{command}: {items:?}") };
        assert_eq!(*edge, index, "{command}");
        assert!((point.y - wanted.y).abs() < 1e-6, "{command}: {point:?}");
        crate::dialogs::cancel(&mut app);
    }
}

#[test]
fn weld_picks_in_the_view_are_saved_as_references_and_edit_brings_them_back() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let face = Sel::Face { body: "Body 1".into(), index: 2, point: cad_values::Vec3::new(1.0, 2.0, 3.0) };
    let edge = Sel::Edge { body: "Body 2".into(), index: 5, point: cad_values::Vec3::new(4.0, 5.0, 6.0) };
    d.inputs[0].items = vec![face.clone(), edge];
    chips(&mut d, false);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.picks.line.len(), 2, "a fillet shows its picks as chips, in pick order");
    let p = request(&d).unwrap();
    assert_eq!(p["picks"]["line"][0], json!({"face":[1.0,2.0,3.0],"body":"Body 1","index":2}));
    assert_eq!(p["picks"]["line"][1], json!({"edge":[4.0,5.0,6.0],"body":"Body 2","index":5}));
    assert!(p.get("replace").is_none());
    // A chip removed in the panel drops its pick.
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.picks.line.remove(1);
    chips(&mut d, true);
    assert_eq!(d.inputs[0].items, vec![face.clone()]);
    // Edit Weld opens the panel on the weld with its picks and replaces it on OK.
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"spot","size":{"d":"7 mm"},"density":"7850"}));
    edit(&mut app, id);
    let d = app.dialog.as_ref().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.editing, Some(id));
    assert_eq!(state.panel.weld_type, crate::weld_panel::WeldType::Spot);
    assert_eq!(state.panel.size.d, "7");
    assert_eq!(state.panel.number, "W1");
    let again = request(d).unwrap();
    assert_eq!(again["replace"], id);
    // density is not in the panel: a saved weld's is kept as it is
    assert_eq!(again["density"], "7850");
    // a weld saved on a backing strip (no longer offered, 8a) opens as welded
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"butt","size":{"h":"8 mm"},"root":"backing_permanent"}));
    edit(&mut app, id);
    let d = app.dialog.as_ref().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.root, 0);
}

/// W62 (AlexanderMech, 21 Dec): Both on a T bevelled from one face is the bevel and a fillet behind the stem,
/// on a new weld, in its preview, saved, opened again and saved again; asked of weld.create without
/// naming the fillet too. The web (x -4..4) is cut 5 x 45° at its +x foot: the bevel's bead lies at
/// x -1 and up, the fillet a3 (legs 3√2) behind x -4.
#[test]
fn both_on_a_bevelled_t_lays_a_fillet_behind_the_stem_and_edit_keeps_it() {
    use solidcraft_feature_weld::symbol_drawing::Kind as Sign;
    let mut app = app();
    tee(&mut app, 0);
    app.run("solid.chamfer", json!({"body":"Web0","edges":[[4, 0, 0]],"distance":5})).unwrap();
    let world = app.session.world_state().unwrap();
    let at = |name: &str, p: [f64; 3]| {
        let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let previewed = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.why.is_none(), "{:?}", state.why);
        let held = state.preview.0.lock().unwrap();
        let bounds: Vec<_> = held.beads.iter().map(|b| b.body.exact_bounds().unwrap()).collect();
        let leg = 3.0 * std::f64::consts::SQRT_2;
        let behind = bounds.iter().any(|b| b.max.x <= -4.0 + 1e-6 && (b.min.x + 4.0 + leg).abs() < 1e-6);
        (bounds.iter().any(|b| b.min.x >= -1.0 - 1e-6), behind)
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    d.inputs[0].items = vec![at("Web0", [1.5, 0.0, 2.5]), at("Base0", [15.0, 0.0, 0.0])];
    follow_picks(&mut app, &mut d);
    assert_eq!(previewed(&d), (true, false), "the bevel alone");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert!(state.panel.t_one_face && state.panel.other.is_none());
    // Both clicked
    state.panel.both_sides = true;
    follow_picks(&mut app, &mut d);
    assert_eq!(previewed(&d), (true, true), "the bevel and the fillet behind");
    let asked = request(&d).unwrap();
    let id = app.run("weld.create", asked.clone()).unwrap()["id"].as_u64().unwrap();
    let saved = app.session.doc.welds[0].clone();
    let other = saved.settings.other_side.clone().expect("the fillet behind is saved");
    assert_eq!((other.weld_type.as_str(), other.size.get("a")), ("fillet", Some(&3.0)));
    let symbol = saved.symbol.unwrap();
    let signs = [symbol.arrow_side, symbol.other_side].map(|side| side.map(|side| side.kind));
    assert_eq!(signs, [Some(Sign::SingleBevelButt), Some(Sign::Fillet)]);

    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    follow_picks(&mut app, &mut d);
    assert_eq!(previewed(&d), (true, true), "opened again");
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let again = &app.session.doc.welds;
    assert_eq!((again.len(), again[0].settings.both_sides, again[0].settings.other_side.as_ref()), (1, true, Some(&other)));

    // weld.create with both sides alone: the same fillet, at its own basic size
    let bare = json!({"weld_type":"butt","replace":id,"both_sides":true,"face":"flat","picks":asked["picks"]});
    app.run("weld.create", bare).unwrap();
    let made = app.session.doc.welds[0].settings.clone();
    assert_eq!((made.groove.as_str(), made.other_side), ("bevel", Some(solidcraft_engine::doc::weld::WeldOtherSide::default())));
}

/// w876b: "Fillet on top" on the bevelled T above: offered once its joint is read, a fillet a 4 (legs 4√2) from the web's
/// face x 4 out over the base, told in the symbol's tail, kept by Edit Weld and taken off there.
#[test]
fn a_fillet_on_top_of_a_bevelled_t_is_ticked_kept_and_taken_off_w876b() {
    let mut app = app();
    tee(&mut app, 0);
    app.run("solid.chamfer", json!({"body":"Web0","edges":[[4, 0, 0]],"distance":5})).unwrap();
    let world = app.session.world_state().unwrap();
    let at = |name: &str, p: [f64; 3]| {
        let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let out = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.why.is_none(), "{:?}", state.why);
        let held = state.preview.0.lock().unwrap();
        held.beads.iter().map(|b| b.body.exact_bounds().unwrap().max.x).fold(f64::NEG_INFINITY, f64::max)
    };
    let leg = 4.0 * std::f64::consts::SQRT_2;
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    assert_eq!(state.panel.takes_fillet, None);
    d.inputs[0].items = vec![at("Web0", [1.5, 0.0, 2.5]), at("Base0", [15.0, 0.0, 0.0])];
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!((state.panel.takes_fillet, state.panel.size_letters().contains(&"a")), (Some(true), false));
    (state.panel.add_fillet, state.panel.size.a) = (true, "4".into());
    assert!(state.panel.size_letters().contains(&"a"));
    follow_picks(&mut app, &mut d);
    assert!((out(&d) - 4.0 - leg).abs() < 1e-3, "{}", out(&d));
    let id = app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap();
    let saved = app.session.doc.welds[0].clone();
    assert_eq!((saved.settings.add_fillet, saved.settings.size.get("a")), (true, Some(&4.0)));
    let symbol = saved.symbol.unwrap();
    let fillet = [symbol.arrow_side, symbol.other_side].into_iter().flatten().find_map(|side| side.fillet);
    assert_eq!(fillet, Some(solidcraft_feature_weld::symbol_drawing::Size::Throat(4.0)));

    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert!(state.panel.fillet_on_top());
    // sized by its leg now: the saved throat goes
    (state.panel.size_by_leg, state.panel.size.z) = (true, "6".into());
    let by_leg = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((by_leg.size.get("a"), by_leg.size.get("z")), (None, Some(&6.0)));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.add_fillet = false;
    follow_picks(&mut app, &mut d);
    assert!(out(&d) < 4.0 + leg / 2.0, "{}", out(&d));
    let bare = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((bare.add_fillet, bare.size.get("a"), bare.size.get("z")), (false, None, None));
}

/// B29-U1: a weld of its own behind a web that only touches its plate: the panel is given the types that
/// joint takes. An edge weld set there all the same is not built, and the weld list has one row for it.
#[test]
fn a_weld_of_its_own_behind_a_web_is_offered_as_a_fillet_or_tacks_w455() {
    let mut app = app();
    let picks = tee(&mut app, 0);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = picks;
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(state.panel.other_types, None, "one weld, nothing to choose");
    let own = |weld_type: WeldType| {
        let mut own = WeldPanelState::default();
        own.pick_type(weld_type);
        Some(Box::new(own))
    };
    (state.panel.both_sides, state.panel.other) = (true, own(WeldType::Fillet));
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(state.panel.other_types, Some(vec!["fillet", "tack"]));

    state.panel.other = own(WeldType::Edge);
    follow_picks(&mut app, &mut d);
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let list = app.run("weld.export", json!({})).unwrap();
    let list: Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
    let sides = list["welds"][0]["sides"].as_array().unwrap();
    assert_eq!((sides.len(), &sides[0]["side"]), (1, &json!("arrow")), "{sides:?}");
}

/// W611: a butt weld 2 deep in a bent corner's cutout stays so after its first preview, and with Edit Weld on a saved
/// one, laid on the other side; its depth and its side are asked for. The preview is stood in for by what it tells there.
#[test]
fn a_partial_butt_weld_in_a_bent_corner_keeps_its_depth_in_the_panel_w611() {
    use solidcraft_engine::{doc::weld_build::WeldNotice as Told, weld_beads::WeldPreview};
    let told = || Ok(WeldPreview { notices: vec![Told::NoPath].into(), ..Default::default() });
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    (state.panel.partial_penetration, state.panel.size.s) = (true, "2".into());
    show_preview(state, told());
    assert_eq!((state.panel.size_letters().contains(&"s"), state.panel.fill_is_flush()), (true, None));
    let sent = request(&d).unwrap();
    assert_eq!((&sent["penetration"], sent["size"].get("s").is_some()), (&json!("partial"), true), "{sent}");

    let weld = json!({"weld_type":"butt","groove":"v","penetration":"partial","face":"flat","size":{"s":2},"side":"other"});
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    show_preview(state, told());
    assert!(state.panel.no_groove_behind().is_none(), "the other side is there");
    let kept = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((kept.penetration.as_str(), kept.size.get("s"), kept.side.as_str()), ("partial", Some(&2.0), "other"));
}

/// W62: a saved bevel with its own blended fillet behind keeps it through Edit Weld and Done; and an
/// other side's fillet takes no deep penetration from the arrow side.
#[test]
fn edit_weld_keeps_the_other_side_s_own_weld() {
    let mut app = app();
    let bevel = json!({"weld_type":"butt","groove":"bevel","size":{"h":"1 mm"},"face":"flat","both_sides":true,"overlap":"2 mm",
        "other_side":{"weld_type":"fillet","face":"convex","blend_toes":true,"size":{"a":"4 mm"}}});
    let id = saved_unplaced(&mut app.session, &bevel);
    let saved = app.session.doc.welds[0].settings.clone();
    edit(&mut app, id);
    let d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let kept = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert!(kept.both_sides);
    assert_eq!(kept.other_side, saved.other_side);
    assert_eq!((saved.overlap, kept.overlap), (Some(2.0), Some(2.0)), "the overlap of toes blended on the other side alone");

    let fillet = json!({"weld_type":"fillet","face":"flat","size":{"a":"5 mm","s":"7 mm"},"both_sides":true,
        "other_side":{"weld_type":"fillet","face":"flat","size":{"a":"3 mm"}}});
    let id = saved_unplaced(&mut app.session, &fillet);
    edit(&mut app, id);
    let kept = app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
    assert_eq!(kept.other_side, app.session.doc.welds[1].settings.other_side);
}

/// W478 (W62 Q2): each side's own lengths come back through Edit Weld and Done: continuous in front and
/// 3 x 20 at 40 behind, the other way round, and lengths of its own on both; an other side saved
/// without any (every design until now) keeps following the arrow side. Edited on one side they
/// change there alone, and a length left out goes with its row.
#[test]
fn edit_weld_keeps_each_side_s_own_lengths_w478() {
    let mut app = app();
    let row = |count: u32| json!({"count":count,"length_mm":20,"pitch_mm":40});
    let fillet = |spans: Value, other: Option<Value>| {
        let mut p = json!({"weld_type":"fillet","face":"flat","size":{"a":"5 mm"},"both_sides":true,"spans":spans,
            "other_side":{"weld_type":"fillet","face":"flat","size":{"a":"3 mm"}}});
        if let Some(own) = other {
            p["other_side"]["spans"] = own;
        }
        p
    };
    let cases = [(Value::Null, Some(row(3))), (row(3), Some(Value::Null)), (row(3), Some(row(2))), (row(3), None)];
    for (k, (arrow, other)) in cases.into_iter().enumerate() {
        let id = saved_unplaced(&mut app.session, &fillet(arrow, other));
        let saved = app.session.doc.welds[k].settings.clone();
        edit(&mut app, id);
        let kept = app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!((&kept.spans, &kept.other_side), (&saved.spans, &saved.other_side));
    }
    // the last one: 3 lengths on both. The other side made continuous, one of its lengths left out before
    let mut d = app.dialog.take().unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    state.panel.section_mut(true, 2).skip = true;
    state.panel.other.as_deref_mut().unwrap().spans = false;
    let one = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((one.spans_of(false).map(|r| r.count), one.spans_of(true), one.sections.len()), (Some(3), None, 0));
    // no count typed behind and no path told: the weld whole is asked for, of the arrow side alone
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    let other = state.panel.other.as_deref_mut().unwrap();
    (other.spans, other.span_count) = (true, String::new());
    assert!(state.panel.path_awaited() && request(&d).is_err());
    let whole = app.session.weld_settings(&whole_request(&mut d).unwrap()).unwrap();
    assert_eq!((whole.both_sides, whole.other_side, whole.spans), (false, None, None));
    // told, 100 long: 20 at 40 fits three times
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    assert!(state.panel.both_sides && state.panel.other.is_some());
    state.panel.path_length = Some(100.0);
    state.panel.other_in_step();
    let told = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((told.spans_of(true).map(|r| r.count), told.sections.len()), (Some(3), 1));
}

/// W688: the treatment and the testing note of a saved weld stand in their boxes, and are saved as those are left.
#[test]
fn a_welds_treatment_and_testing_note_are_changed_and_taken_off_in_the_panel_w688() {
    let mut app = app();
    let treatment = json!({"preheat":"min 100 °C","pwht":"580 °C 2 h","low_hydrogen":true});
    let ndt = json!({"methods":{"VT":100.0},"note":"at random"});
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"spot","size":{"d":"7 mm"},"treatment":treatment,"ndt":ndt}));
    let saved = app.session.doc.welds[0].settings.clone();
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    // (the dialog sets this as it is drawn)
    state.panel.editing = true;
    assert_eq!((state.panel.preheat.as_str(), state.panel.pwht.as_str(), state.panel.low_hydrogen), ("min 100 °C", "580 °C 2 h", true));
    let kept = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((&kept.treatment, &kept.ndt), (&saved.treatment, &saved.ndt));

    let Kind::Weld(state) = &mut d.kind else { panic!() };
    (state.panel.preheat, state.panel.pwht) = (" min 150 °C ".into(), String::new());
    state.panel.ndt_note.clear();
    let changed = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    let asked = changed.treatment.unwrap();
    assert_eq!((asked.preheat.as_deref(), asked.pwht, asked.low_hydrogen), (Some("min 150 °C"), None, true));
    assert_eq!(changed.ndt.map(|ndt| (ndt.note, ndt.methods)), Some((None, saved.ndt.unwrap().methods)), "the methods stay");

    // all of it emptied: the saved weld's goes; a new weld says nothing of it
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    (state.panel.preheat, state.panel.low_hydrogen) = (String::new(), false);
    assert_eq!(app.session.weld_settings(&request(&d).unwrap()).unwrap().treatment, None);
    let d = Dialog::for_command(&app, "weld.create").unwrap();
    assert!(request(&d).unwrap().get("treatment").is_none());
}

/// W62: what the Weld panel has no box for stays as saved through Edit Weld and Done, unless a
/// request names it; the stretch and the run of the joint go with the picks they were read from.
#[test]
fn edit_weld_keeps_what_the_panel_has_no_box_for() {
    let mut app = app();
    let elsewhere = tee(&mut app, 0);
    let id = saved_unplaced(
        &mut app.session,
        &json!({"weld_type":"butt","size":{"h":"1 mm","a":"4 mm"},"add_fillet":true,"root_gap":"2 mm","penetration_shown":true,
            "merge_crossing":false,"treatment":{"preheat":"min 100 C"}}),
    );
    let settings = &mut app.session.doc_mut().welds[0].settings;
    settings.tolerances.insert("gap".into(), 6.0);
    settings.all_around_kept_off = true;
    (settings.stretch, settings.contact) = (Some([0.25, 0.75]), Some([0, 2]));
    let saved = settings.clone();
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let kept = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((kept.add_fillet, &kept.size, kept.root_gap), (true, &saved.size, Some(2.0)));
    assert_eq!((kept.penetration_shown, kept.merge_crossing, &kept.treatment), (true, false, &saved.treatment));
    assert_eq!((&kept.tolerances, kept.all_around_kept_off), (&saved.tolerances, true));
    assert_eq!((kept.stretch, kept.contact), (saved.stretch, saved.contact));
    let mut named = request(&d).unwrap();
    named["treatment"] = Value::Null;
    assert_eq!(app.session.weld_settings(&named).unwrap().treatment, None);
    d.inputs[0].items = elsewhere;
    let moved = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((moved.stretch, moved.contact, moved.root_gap), (None, None, Some(2.0)));
    // a seam's nugget depth, and the id a spot came with
    let seam = json!({"weld_type":"seam","size":{"w":"6 mm"},"nugget_depth":0.3});
    let spot = json!({"weld_type":"spot","size":{"d":"5 mm"},"picks":{"point":[{"point":[1.0, 2.0, 3.0],"source":{"id":"S1"}}]}});
    for weld in [seam, spot] {
        let id = saved_unplaced(&mut app.session, &weld);
        let saved = app.session.doc.welds.last().unwrap().settings.clone();
        edit(&mut app, id);
        let kept = app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!((kept.nugget_depth, &kept.picks), (saved.nugget_depth, &saved.picks), "{weld}");
    }
}

/// W645: an own tolerance value typed in the panel of an inch design is saved in mm (1/16 in = 1.5875), a tilt in degrees; Edit Weld
/// shows them, and an emptied box takes its value off. A value that is no length is refused.
#[test]
fn own_tolerance_values_are_typed_saved_and_taken_off_w645() {
    let mut app = app();
    tee(&mut app, 0);
    app.run("document.units", json!({ "units": "in" })).unwrap();
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"edge","size":{"w":"6 mm"},"tolerances":{"tilt":2}}));
    let typed = |app: &mut SolveApp, id: u64, gap: &str, tilt: &str| {
        edit(app, id);
        let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        assert_eq!(state.panel.tolerances.get("tilt").map(String::as_str), Some("2"));
        state.panel.tolerances = [("gap", gap), ("tilt", tilt)].map(|(key, text)| (key.to_owned(), text.to_owned())).into();
        app.session.weld_settings(&request(&d).unwrap()).map(|s| s.tolerances.into_iter().collect::<Vec<(String, f64)>>())
    };
    let both = typed(&mut app, id, "1/16", "3").unwrap();
    assert!(matches!(&both[..], [(gap, mm), (tilt, degrees)] if gap == "gap" && (mm - 1.5875).abs() < 1e-9 && tilt == "tilt" && *degrees == 3.0));
    assert!(typed(&mut app, id, "", "").unwrap().is_empty(), "taken off");
    assert!(typed(&mut app, id, "abc", "").is_err() && typed(&mut app, id, "-1", "").is_err());
}

/// 6c: the start end and the last end are saved apart, the last only where it differs, and Edit
/// Weld brings both back (a weld saved before has one shape for both).
#[test]
fn weld_start_and_last_end_are_saved_apart_and_edit_brings_them_back() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    (state.panel.ends, state.panel.last_end) = (1, 1);
    let p = request(&d).unwrap();
    assert_eq!((&p["ends"], &p["last_end"]), (&json!("tapered"), &Value::Null), "the same shape: no last_end");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.last_end = 2;
    assert_eq!(request(&d).unwrap()["last_end"], "rounded");
    for (saved, want) in [(json!({"ends":"tapered","last_end":"rounded"}), (1, 2)), (json!({"ends":"rounded"}), (2, 2))] {
        let mut params = json!({"weld_type":"fillet"});
        params.as_object_mut().unwrap().extend(saved.as_object().unwrap().clone());
        let id = saved_unplaced(&mut app.session, &params);
        edit(&mut app, id);
        let Kind::Weld(state) = &app.dialog.as_ref().expect("Edit Weld opens the Weld panel").kind else { panic!() };
        assert_eq!((state.panel.ends, state.panel.last_end), want, "{saved}");
    }
}

/// W35: a saved weld's expressions are in the boxes again, on both sides, and go back as typed. The settings are read as
/// saved text: the expressions come with the merge of main.
#[test]
fn a_saved_weld_s_expressions_are_shown_and_sent_again_w950() {
    let mut p = crate::weld_panel::WeldPanelState { both_sides: true, other: Some(Box::default()), ..Default::default() };
    p.size.a = "3".into();
    let saved = json!({"expressions": {"size.a": "plate * 0.3", "other_side.size.a": "plate / 4", "spans.pitch_mm": "plate * 3", "new.field": "x"}});
    expressions_from(&mut p, &saved);
    assert_eq!((p.size.a.as_str(), p.span_pitch.as_str()), ("plate * 0.3", "plate * 3"));
    assert_eq!(p.other.as_deref().map(|other| other.size.a.as_str()), Some("plate / 4"));
    let sent = panel_params(&p).unwrap();
    assert_eq!((&sent["size"]["a"], &sent["other_side"]["size"]["a"]), (&json!("plate * 0.3"), &json!("plate / 4")));
    // none saved: the numbers stay
    p.size.a = "3".into();
    expressions_from(&mut p, &json!({"size": {"a": 3.0}}));
    assert_eq!(p.size.a, "3");
}

/// A fillet made by command with its leg alone keeps it through Edit Weld and Done with nothing
/// changed (it came back as the empty throat box's 3 mm).
#[test]
fn edit_weld_keeps_a_leg_given_alone() {
    let mut app = app();
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"fillet","size":{"z":5},"face":"flat"}));
    edit(&mut app, id);
    let kept = app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
    assert_eq!((&kept.size, kept.size_by_leg), (&app.session.doc.welds[0].settings.size, true));
    assert_eq!((kept.size.get("z"), kept.size.get("a")), (Some(&5.0), None));
}

/// W494: a fillet along a sketched circle, a3 with penetration to s6 and all around, keeps its s, its circle
/// and its sign through Edit Weld and Done with nothing changed.
#[test]
fn edit_weld_keeps_a_sketched_fillet_s_penetration_w494() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut app = app();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let circle = app.run("sketch.circle.center", json!({"center":[0,0],"radius":40})).unwrap()["curves"][0].clone();
    app.run("sketch.finish", json!({})).unwrap();
    let weld = json!({"weld_type":"fillet","size":{"a":3,"s":6},"face":"flat","all_around":true,"path":{"sketch":sketch,"curves":[circle]}});
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
    let kept = |app: &SolveApp| {
        let weld = &app.session.doc.welds[0];
        let symbol = weld.symbol.as_ref().unwrap();
        (weld.settings.size.clone(), weld.settings.all_around, symbol.all_round, symbol.arrow_side.as_ref().unwrap().size)
    };
    let made = kept(&app);
    assert_eq!((made.0.get("s"), made.1, made.3), (Some(&6.0), true, Some(Size::DeepPenetrationThroat { total_mm: 6.0, nominal_mm: 3.0 })));
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    // (as each frame of the panel does)
    collect_for_type(&mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.panel.floating);
    app.run("weld.create", request(&d).unwrap()).unwrap();
    assert_eq!((kept(&app), app.session.doc.welds.len()), (made, 1));
}

/// B38-U1: the web's thickness changed from 8 to 12 mm by its parameter takes the welded foot edge from
/// x = 4 to x = 8. Edit Weld opens on it there, without a warning, and Done saves a changed setting.
#[test]
fn edit_weld_opens_on_an_edge_a_parameter_moved() {
    let mut app = app();
    app.run("parameters.add", json!({"name":"T","expression":"8 mm"})).unwrap();
    for (name, length, width, height, corner) in [("Base", "60", 40, 8, [-30, -20, -8]), ("Web", "T", 40, 30, [-4, -20, 0])] {
        let p = json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name});
        app.run("solid.box", p).unwrap();
    }
    let foot = |app: &SolveApp, x: f64| {
        let world = app.session.world_state().unwrap();
        world.body("Web").unwrap().body.nearest_edge([x, 0.0, 0.0].into(), 1e-6).unwrap().unwrap().0
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![Sel::Edge { body: "Web".into(), index: foot(&app, 4.0), point: cad_values::Vec3::new(4.0, 0.0, 0.0) }];
    let id = app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap();
    app.run("parameters.change", json!({"name":"T","expression":"12 mm"})).unwrap();

    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let [Sel::Edge { index, point, .. }] = d.inputs[0].items.as_slice() else { panic!("{:?}", d.inputs[0].items) };
    assert!(*index == foot(&app, 8.0) && (point.x - 8.0).abs() < 1e-6 && point.z.abs() < 1e-6, "{index} {point:?}");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert!(state.panel.notices.is_empty(), "{:?}", state.panel.notices);
    state.panel.face = Face::Convex;
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let weld = &app.session.doc.welds[0];
    assert_eq!((weld.id, weld.settings.face.as_str(), app.session.doc.welds.len()), (id, "convex", 1));
    assert!((weld.settings.picks["line"][0].edge.unwrap()[0] - 8.0).abs() < 1e-6);
}

/// W479: a fillet opened at a 2 mm sheet's thickness (a 1.41, z 2) keeps that leg where the corner turns out
/// to be 120 degrees: a 1, once; a size typed stays.
#[test]
fn a_sheet_s_leg_keeps_its_thickness_in_a_wide_corner_w479() {
    let mut state = WeldDialog::default();
    open_at_sheet(&mut state.panel, Some(2.0));
    assert_eq!((state.panel.size.a.as_str(), state.panel.size.z.as_str()), ("1.41", "2"));
    state.panel.auto_size = Some((String::new(), "1.41 2".into()));
    state.sheet_seen = Some((Vec::new(), Some(2.0)));
    assert!(!sheet_leg_in_corner(&mut state), "a square corner");
    state.panel.leg_per_throat = 2.0;
    assert!(sheet_leg_in_corner(&mut state) && !sheet_leg_in_corner(&mut state));
    assert_eq!((state.panel.size.a.as_str(), state.panel.size.z.as_str()), ("1", "2"));
    state.panel.size.a = "4".into();
    state.panel.leg_per_throat = std::f64::consts::SQRT_2;
    assert!(!sheet_leg_in_corner(&mut state) && state.panel.size.a == "4");
}

/// Edit Weld after a cut 10 mm wide through the web's foot: both pieces are picked, and Done keeps them
/// under the name of the whole edge, so the weld is one again when the cut goes.
#[test]
fn edit_weld_opens_on_both_pieces_of_a_cut_edge() {
    let mut app = app();
    let id = tee_weld(&mut app, 0);
    let whole = app.session.doc.welds[0].settings.picks["line"][0].name.clone();
    assert!(whole.is_some());
    let cut = json!({"length":10,"width":10,"height":10,"corner":[-5,-5,-1],"operation":"cut","targets":["Web0"]});
    app.run("solid.box", cut).unwrap();
    edit(&mut app, id);
    let d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((d.inputs[0].items.len(), state.panel.notices.len()), (2, 0), "{:?}", d.inputs[0].items);
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let picks = &app.session.doc.welds[0].settings.picks["line"];
    assert!(picks.len() == 2 && picks.iter().all(|pick| pick.name == whole), "{picks:?}");
}

/// Of the two pieces of a cut foot edge one is taken out in Edit Weld: the one left is saved under its own
/// name, and does not bring the other back. The cut in the middle (y -5 to 5, off the place clicked), and
/// beside it (y 5 to 15): the piece left is then the very pick saved.
#[test]
fn a_piece_taken_out_in_edit_weld_stays_out_w490() {
    for y in [-5, 5] {
        let mut app = app();
        let id = tee_weld(&mut app, 0);
        let whole = app.session.doc.welds[0].settings.picks["line"][0].name.clone();
        let cut = json!({"length":10,"width":10,"height":10,"corner":[-5,y,-1],"operation":"cut","targets":["Web0"]});
        app.run("solid.box", cut).unwrap();
        // (its beads on both pieces, as the view has them)
        app.session.with_weld_beads(app.session.world_state().unwrap());
        edit(&mut app, id);
        let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
        assert_eq!(d.inputs[0].items.len(), 2, "{:?}", d.inputs[0].items);
        d.inputs[0].items.retain(|sel| matches!(sel, Sel::Edge { point, .. } if point.y < 5.0));
        assert_eq!(d.inputs[0].items.len(), 1);
        app.run("weld.create", request(&d).unwrap()).unwrap();
        let picks = &app.session.doc.welds[0].settings.picks["line"];
        assert!(picks.len() == 1 && picks[0].name.is_some() && picks[0].name != whole, "cut at {y}: {picks:?}");
        let now = app.session.weld_to_edit(id).unwrap().0;
        assert_eq!(now.picks["line"].len(), 1, "cut at {y}: followed again it is one piece");
    }
}

/// Both or the other side chosen before the plates are clicked: Both stays on a single groove, a backing run
/// (W97), and goes only where the groove before had turned it on, an X. The other side alone is not built
/// there: said, with Done held, and still said once it is built from the arrow side.
#[test]
fn a_side_chosen_before_the_plates_is_kept_or_told_w490() {
    let mut app = app();
    // two pairs of plates 10 thick, 1 apart: cut 8 x 45 degrees from the top, and 4 x 45 from both faces
    for (pair, y, edges) in [("V", 0, vec![(10, 8)]), ("X", 200, vec![(10, 4), (0, 4)])] {
        for (side, x, at) in [("A", -60, 0), ("B", 1, 1)] {
            let name = format!("{pair}{side}");
            app.run("solid.box", json!({"length":60,"width":100,"height":10,"corner":[x,y,0],"operation":"new","body_name":&name})).unwrap();
            for &(z, deep) in &edges {
                app.run("solid.chamfer", json!({"body":&name,"edges":[[at, y + 50, z]],"distance":deep})).unwrap();
            }
        }
    }
    let world = app.session.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    // the middles of the slanted faces open to the top
    let v = [face("VA", [-4.0, 50.0, 6.0]), face("VB", [5.0, 50.0, 6.0])];
    let x = [face("XA", [-2.0, 250.0, 8.0]), face("XB", [3.0, 250.0, 8.0])];
    let mut read = |d: &mut Dialog, items: &[Sel; 2]| {
        d.inputs[0].items = items.to_vec();
        for _ in 0..3 {
            follow_picks(&mut app, d);
        }
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.panel.groove_read, "{:?}", state.why);
        (state.panel.side, state.panel.both_sides, state.side_lost)
    };
    let fresh = |app: &SolveApp, side: usize, both: bool| {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.type_chosen = true;
        state.panel.pick_type(crate::weld_panel::WeldType::Butt);
        (state.panel.side, state.panel.both_sides) = (side, both);
        d
    };
    let blank = self::app();
    let mut chosen = fresh(&blank, 0, true);
    assert_eq!(read(&mut chosen, &v), (0, true, None), "Both on a V");
    assert_eq!(read(&mut chosen, &x), (0, true, None), "then on an X");
    assert_eq!(read(&mut chosen, &v), (0, true, None), "and on the V again");
    let mut by_groove = fresh(&blank, 0, false);
    assert_eq!(read(&mut by_groove, &x), (0, true, None), "an X is welded from both");
    assert_eq!(read(&mut by_groove, &v), (0, false, None), "a V is not");
    let mut other = fresh(&blank, 1, false);
    other.op_auto.ok_waiting = Some(false);
    let (side, both, lost) = read(&mut other, &v);
    assert_eq!((side, both, other.op_auto.ok_waiting), (0, false, None));
    assert!(lost.is_some_and(|why| why.contains("backing run")), "{lost:?}");

    // W507: the X placed so and opened again: Both is still its groove's, and goes with the V's plates, clicked one
    // by one after the X's were taken out
    let mut placed = fresh(&blank, 0, false);
    read(&mut placed, &x);
    let id = app.run("weld.create", request(&placed).unwrap()).unwrap()["id"].as_u64().unwrap();
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let mut shown = |items: &[Sel]| {
        d.inputs[0].items = items.to_vec();
        for _ in 0..3 {
            follow_picks(&mut app, &mut d);
        }
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.groove_name(), state.panel.both_sides)
    };
    assert_eq!(shown(&x), ("x", true), "as saved");
    shown(&v[..1]);
    let (groove, both) = shown(&v);
    assert!(groove != "x" && !both, "{groove}, both sides {both}");
}

/// Edit Weld on a weld whose edge is gone from its part: the panel opens without that pick and says
/// so, and one click on the joint makes Done work. The pick is saved 15 mm up the web's side, off
/// the foot edge its index names.
#[test]
fn edit_weld_lets_go_of_an_edge_that_is_gone() {
    crate::i18n::install();
    let mut app = app();
    let foot = tee(&mut app, 0);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = foot.clone();
    let id = app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap();
    edit(&mut app, id);
    let d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((d.inputs[0].items.len(), state.panel.notices.len()), (1, 0), "an edge still there stays picked");
    for pick in app.session.doc_mut().welds[0].settings.picks.get_mut("line").unwrap() {
        (pick.edge, pick.name) = (Some([4.0, 0.0, 15.0]), None);
    }
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    assert!(d.inputs[0].items.is_empty());
    let Kind::Weld(state) = &d.kind else { panic!() };
    let [notice] = state.panel.notices.as_slice() else { panic!("{:?}", state.panel.notices) };
    assert!(notice.text.as_deref().is_some_and(|text| text.contains("Web0")), "{notice:?}");
    d.inputs[0].items = foot;
    app.run("weld.create", request(&d).unwrap()).unwrap();
    assert_eq!(app.session.doc.welds.len(), 1);
    assert_eq!(app.session.doc.welds[0].settings.picks["line"].len(), 1);
}

/// One layer of three passes stays one through Edit Weld; a 3 typed is still three layers of one.
#[test]
fn edit_weld_keeps_one_layer_of_several_passes() {
    let mut app = app();
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"fillet","size":{"a":5},"passes_shown":true,"passes":[3]}));
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    assert_eq!(request(&d).unwrap()["passes"], json!([3]));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.passes_layout = "3".into();
    assert_eq!(request(&d).unwrap()["passes"], json!([1, 1, 1]));
}

/// pg2 group 5b: Edit Weld brings the Multiple passes section back as saved (the layout, the pass
/// height, the layers side by side), and OK saves them again unchanged.
#[test]
fn edit_weld_brings_the_passes_back() {
    let mut app = app();
    let saved = json!({"weld_type":"butt","size":{"h":"8 mm"},"passes_shown":true,"passes":[1, 2, 3],"pass_height":"2.5","passes_vertical":true});
    let id = saved_unplaced(&mut app.session, &saved);
    edit(&mut app, id);
    let d = app.dialog.as_ref().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    let p = &state.panel;
    assert_eq!((p.passes_shown, p.passes_layout.as_str(), p.pass_height.as_str(), p.passes_vertical), (true, "1, 2, 3", "2.5", 1));
    let again = request(d).unwrap();
    assert_eq!((&again["passes"], &again["pass_height"], &again["passes_vertical"]), (&json!([1, 2, 3]), &json!("2.5"), &json!(true)), "{again}");
}

#[test]
fn weld_picks_go_to_the_group_the_builder_reads_them_from() {
    use crate::weld_panel::WeldType;
    let app = app();
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let face = |body: &str, x: f64| Sel::Face { body: body.into(), index: 1, point: at(x) };
    let edge = |body: &str, x: f64| Sel::Edge { body: body.into(), index: 3, point: at(x) };
    let picks = |kind: WeldType, root: usize, items: Vec<Sel>| {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        state.panel.root = root;
        d.inputs[0].items = items;
        request(&d).unwrap()["picks"].clone()
    };
    // a stud: the stud's foot edge, then the plate's face it stands on
    let p = picks(WeldType::Stud, 0, vec![edge("Stud", 1.0), face("Plate", 2.0)]);
    assert_eq!(p["ring"].as_array().map(Vec::len), Some(1));
    assert_eq!(p["ring"][0]["edge"], json!([1.0, 0.0, 0.0]));
    assert_eq!(p["area"][0]["face"], json!([2.0, 0.0, 0.0]));
    // a butt weld: a third part stays in the groove (no backing strip is offered, 8a)
    for root in [0, 3] {
        let p = picks(WeldType::Butt, root, vec![face("A", 1.0), face("B", 2.0), face("Strip", 3.0)]);
        assert_eq!(p["groove"].as_array().map(Vec::len), Some(3));
        assert!(p.get("backing").is_none());
    }
    // a vertex is a fixed point; a spot's face pick is its place
    let vertex = Sel::Vertex { body: String::new(), point: at(4.0) };
    let p = picks(WeldType::Tack, 0, vec![face("A", 1.0), face("B", 2.0), vertex]);
    assert_eq!(p["line"].as_array().map(Vec::len), Some(2));
    assert_eq!(p["point"][0]["point"], json!([4.0, 0.0, 0.0]));
    let p = picks(WeldType::Spot, 0, vec![face("Top", 1.0)]);
    assert_eq!(p["point"][0]["body"], "Top");
}

/// Two weld-on studs at sketch points, one point dragged to 8 from the other: their feet are 9 wide, and the status line says so as the sketch
/// is finished.
#[test]
fn studs_dragged_over_one_another_are_said_in_the_status_line() {
    let mut h = crate::scenario::Harness::new();
    let mut run = |id: &str, p: Value| h.app.run(id, p).unwrap();
    run("solid.box", json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"}));
    let sketch = run("sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run("sketch.point", json!({"point":[-20,5],"id":"one"}));
    run("sketch.point", json!({"point":[20,5],"id":"two"}));
    run("sketch.finish", json!({}));
    for x in [-20, 20] {
        run("weld.part.place", json!({"kind":"stud_pt","size":"M8","length":20,"at":[[x,5,0]]}));
    }
    run("sketch.edit", json!({"sketch":sketch}));
    run("sketch.drag", json!({"entity":"one","from":[-20,5],"to":[12,5]}));
    run("sketch.finish", json!({}));
    let said = h.app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
    assert!(said.contains("stands over stud"), "{said}");
}

/// W933c: with the Weld panel open for tacks at points, a lone 3D point and the end of a 3D line are clicked in the view, "Select 3D
/// curve points" off: both are the weld's points, on their sketch.
#[test]
fn tacks_are_put_at_3d_points_clicked_in_the_view_w933c() {
    use crate::weld_panel::WeldType;
    let mut h = crate::scenario::Harness::new();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.preferences.select_3d_curve_points = false;
    let sketch = h.app.run("sketch.create3d", json!({})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point3d", json!({"point":[10,30,5]})).unwrap();
    h.app.run("sketch.line3d", json!({"points":[[40,0,0],[60,10,15]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.app.start("weld.create");
    h.frames(2);
    let d = h.app.dialog.as_mut().expect("the Weld panel");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Tack);
    state.panel.tack_mode = 2;
    h.frames(2);
    let clicked = [[10.0, 30.0, 5.0], [60.0, 10.0, 15.0]];
    for at in clicked {
        h.step(&json!({"click":{"world":at}})).unwrap();
        h.frames(2);
    }
    let p = request(h.app.dialog.as_ref().expect("the Weld panel stays open")).unwrap();
    assert_eq!(p["path"]["sketch"], json!(sketch), "{p}");
    let points = p["picks"]["point"].as_array().unwrap_or_else(|| panic!("{p}"));
    assert_eq!(points.len(), 2, "{p}");
    for (got, want) in points.iter().zip(clicked) {
        let off = (0..3).map(|k| (got["point"][k].as_f64().unwrap() - want[k]).abs()).fold(0.0, f64::max);
        assert!(off < 1e-6, "{p}");
    }
}

/// W89: a tack weld at points with sketch points alone picked floats on their sketch, with a curve
/// picked too along that curve; with a part's edge picked it is on the parts. The mode is kept, and
/// a tack weld saved at points opens so.
#[test]
fn weld_tacks_at_sketch_points_float_on_their_sketch() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let point = Sel::Vertex { body: String::new(), point: at(4.0) };
    let asked = |items: Vec<Sel>| {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(WeldType::Tack);
        state.panel.tack_mode = 2;
        state.point_sketch = Some(7);
        d.inputs[0].items = items;
        collect_for_type(&mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        let floating = state.panel.floating;
        (request(&d).unwrap(), floating)
    };
    let (p, floating) = asked(vec![point.clone()]);
    assert!(floating && p["tack_mode"] == "points", "{p}");
    assert_eq!(p["path"], json!({"sketch":7}));
    assert_eq!(p["picks"]["point"][0]["point"], json!([4.0, 0.0, 0.0]));
    let (p, floating) = asked(vec![Sel::ExternalSketchCurve { sketch: 7, id: "c1".into() }, point.clone()]);
    assert!(floating && p["tack_mode"] == "points", "{p}");
    assert_eq!(p["path"]["curves"], json!(["c1"]));
    assert_eq!(p["picks"]["point"].as_array().map(Vec::len), Some(1));
    let (p, floating) = asked(vec![Sel::Edge { body: "A".into(), index: 3, point: at(1.0) }, point]);
    assert!(!floating && p.get("path").is_none(), "{p}");
    let id = saved_unplaced(&mut app.session, &json!({"weld_type":"tack","tack_mode":"points","size":{"l":5}}));
    edit(&mut app, id);
    let Kind::Weld(state) = &app.dialog.as_ref().expect("Edit Weld opens the Weld panel").kind else { panic!() };
    assert_eq!(state.panel.tack_mode, 2);
}

#[test]
fn weld_picks_are_listed_in_a_box_per_part_and_the_second_part_drawn_in_its_colour() {
    use crate::weld_panel::{WeldType, pick_colour};
    let mut app = app();
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let face = |body: &str, x: f64| Sel::Face { body: body.into(), index: 1, point: at(x) };
    let edge = |body: &str, x: f64| Sel::Edge { body: body.into(), index: 3, point: at(x) };
    let mut boxed = |kind: WeldType, root: usize, items: Vec<Sel>| {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        state.panel.root = root;
        d.inputs[0].items = items;
        chips(&mut d, false);
        app.dialog = Some(d);
        let Some(Dialog { kind: Kind::Weld(state), .. }) = &app.dialog else { panic!() };
        (state.panel.pick_roles.clone(), crate::dialogs_weld::coloured_picks(&app))
    };
    // a stud: the stud in the first box, the plate it stands on in the second, in its colour
    let (roles, coloured) = boxed(WeldType::Stud, 0, vec![edge("Stud", 1.0), face("Plate", 2.0)]);
    assert_eq!(roles, [0, 1]);
    assert_eq!(coloured, [(face("Plate", 2.0), pick_colour(1))]);
    // a butt weld: a third part is the joint's too (no backing strip is offered, 8a)
    let (roles, coloured) = boxed(WeldType::Butt, 3, vec![face("A", 1.0), face("B", 2.0), face("Strip", 3.0)]);
    assert_eq!((roles, coloured.len()), (vec![0, 0, 0], 0));
    // a surfacing weld's faces (read as `area` too) and a fillet's picks are all the joint's
    let (roles, coloured) = boxed(WeldType::Surfacing, 0, vec![face("A", 1.0), face("A", 2.0)]);
    assert_eq!((roles, coloured.len()), (vec![0, 0], 0));
    let (roles, coloured) = boxed(WeldType::Fillet, 0, vec![face("A", 1.0), edge("B", 2.0)]);
    assert_eq!((roles, coloured.len()), (vec![0, 0], 0));
    assert_ne!(pick_colour(0), pick_colour(1), "the boxes are told apart by colour");
    assert_ne!(pick_colour(1), pick_colour(2));
}

/// The Weld panel drawn with no window, the x of this row of its pick list clicked.
struct Unpick(Option<usize>);
impl crate::dialogs::tool_body::ToolBody for Unpick {
    fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {}
    fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
        use crate::tool_form::{Accessory, Element};
        for field in fields {
            if field.id == "pick_geometry"
                && let Element::Accessory(Accessory::GeometryPick(_, outcome)) = field.element
            {
                outcome.removed = self.0;
            }
        }
    }
}

/// W40: two spots on one face read alike in the pick list; the x takes out the one clicked.
#[test]
fn weld_pick_list_takes_out_the_spot_clicked_of_two_on_one_face() {
    use crate::weld_panel::WeldType;
    crate::i18n::install();
    let mut app = app();
    let spot = |x: f64| Sel::Face { body: "Top".into(), index: 1, point: cad_values::Vec3::new(x, 0.0, 0.0) };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Spot);
    d.inputs[0].items = vec![spot(-20.0), spot(0.0), spot(20.0)];
    chips(&mut d, false);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    let clicked = crate::weld_panel::show_body(&mut Unpick(Some(1)), &mut state.panel);
    assert!(event(&mut app, &mut d, clicked));
    assert_eq!(d.inputs[0].items, vec![spot(-20.0), spot(20.0)]);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.picks.point.len(), 2, "the list shows the two left");
}

/// W40: "All points of this sketch" adds the sketch's other points and keeps them.
#[test]
fn weld_all_points_of_a_sketch_are_picked() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    for (id, x) in [("a", 10.0), ("b", 20.0), ("c", 30.0)] {
        app.run("sketch.point", json!({"point":[x, 5.0],"id":id})).unwrap();
    }
    app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Spot);
    state.point_sketch = Some(sketch);
    d.inputs[0].items = vec![Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(10.0, 5.0, 0.0) }];
    chips(&mut d, false);
    assert!(event(&mut app, &mut d, WeldPanelEvent::AllSketchPoints));
    let picked: Vec<String> = d.inputs[0].items.iter().filter_map(chip).collect();
    assert_eq!(picked, ["10.0, 5.0, 0.0", "20.0, 5.0, 0.0", "30.0, 5.0, 0.0"], "the one picked before once, the others added");
}

/// W554: one of a sketch's four points on a lap joint picked for a spot, then "All points of this sketch" clicked on
/// screen: all four are picked and stay. Clicked again, or with the sketch's points hidden, it says why it adds none.
#[test]
fn all_points_of_a_sketch_clicked_on_screen_are_picked_or_told_why_not_w554() {
    use crate::weld_panel::WeldType;
    let mut h = crate::scenario::Harness::new();
    for (name, z) in [("Lower", -4), ("Upper", -2)] {
        h.app.run("solid.box", json!({"length":160,"width":40,"height":2,"corner":[0,0,z],"operation":"new","body_name":name})).unwrap();
    }
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    for n in 1..=4 {
        h.app.run("sketch.point", json!({"point":[30 * n, 20],"id":format!("p{n}")})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    let d = h.app.dialog.as_mut().expect("the Weld panel");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Spot);
    state.type_chosen = true;
    // (as a click on the point in the view picks it)
    d.inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:p1") }];
    h.frames_after_preview(3);
    let click = |h: &mut crate::scenario::Harness| {
        const BUTTON: &str = "dialog:action:all_sketch_points";
        // (a refusal scrolls the panel to itself, animated: until it stands, the button is in sight and then gone)
        h.frames(30);
        let body = crate::scenario::rect_of("dialog:body:viewport").expect("the panel's body");
        scrolled_to(h, BUTTON, body.center().y);
        if let Err(why) = h.step(&json!({"click":{"handle":BUTTON}})) {
            let picked = h.app.dialog.as_ref().map(|d| (d.inputs[0].items.clone(), d.error.clone()));
            panic!("{why}\ndrawn at {:?}, the open panel's picks and error: {picked:?}", crate::scenario::rect_of(BUTTON));
        }
        let d = h.app.dialog.as_ref().expect("the panel stays open");
        (d.inputs[0].items.len(), d.error.clone().unwrap_or_default())
    };
    assert_eq!(click(&mut h), (4, String::new()));
    h.frames_after_preview(3);
    let (picked, why) = click(&mut h);
    assert!(picked == 4 && why.contains("picked already"), "{picked} {why}");
    h.app.run("sketch.options", json!({"sketch": sketch, "show_points": false})).unwrap();
    h.frames_after_preview(3);
    let (picked, why) = click(&mut h);
    assert!(picked == 4 && why.contains("Show Points"), "{picked} {why}");
}

/// W40: a fillet along two stems' feet, one stem deleted: the panel opens with both picks, and Done on
/// another size builds the joint that is left and keeps the lost one, name and all, for its part's
/// return. Taken out of the list by the user, it is gone.
#[test]
fn weld_edited_with_a_part_gone_keeps_its_pick_until_it_is_taken_out() {
    crate::i18n::install();
    let mut app = app();
    app.run("solid.box", json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":8,"height":40,"corner":[-80,-4,0],"operation":"new","body_name":"Left"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":8,"height":40,"corner":[40,-4,0],"operation":"new","body_name":"Right"})).unwrap();
    let world = app.session.world_state().unwrap();
    let foot = |name: &str, x: f64| {
        let at = [x, -4.0, 0.0];
        json!({"body":name,"index":world.body(name).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0,"edge":at})
    };
    // (the second joint by an edit, which stays one weld: made new, the two are a weld each)
    let one = json!({"line":[foot("Left", -60.0)]});
    let id = app.run("weld.create", json!({"weld_type":"fillet","size":{"a":4},"picks":one})).unwrap()["id"].as_u64().unwrap();
    let picks = json!({"line":[foot("Left", -60.0), foot("Right", 60.0)]});
    app.run("weld.create", json!({"weld_type":"fillet","size":{"a":4},"picks":picks,"replace":id})).unwrap();
    app.run("selection.delete", json!({"items":[{"type":"body","name":"Right"}]})).unwrap();
    let lost = app.session.doc.welds[0].settings.picks["line"][1].clone();
    assert!(lost.name.is_some());
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    rows(&mut app, &mut d, &mut Unpick(None));
    assert_eq!(d.inputs[0].items.len(), 2, "both joints are listed");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert!(state.why.is_none(), "the joint left is previewed: {:?}", state.why);
    assert_eq!(state.panel.picks_lost, [1], "the row of the part that is gone is told apart");
    assert_eq!(state.panel.joins, [("Left".to_owned(), false), ("Plate".to_owned(), true)]);
    state.panel.size.a = "5".into();
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let saved = &app.session.doc.welds[0].settings;
    assert_eq!((saved.size["a"], saved.picks["line"].len(), &saved.picks["line"][1]), (5.0, 2, &lost));
    let status = app.run("weld.status", json!({})).unwrap();
    assert_eq!(status["welds"][0]["status"], "built", "{status}");
    assert!(status["welds"][0]["notes"].as_array().is_some_and(|n| n.iter().any(|n| n["code"] == "joints_lost")), "{status}");
    // its x clicked: the user's own removal is saved
    rows(&mut app, &mut d, &mut Unpick(Some(1)));
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let left = &app.session.doc.welds[0].settings.picks["line"];
    assert_eq!((left.len(), left[0].body.as_deref()), (1, Some("Left")));
}

/// W40: a T picked by the edge at its web's foot: the panel names the web, and the base its bead lies on as
/// found; by a face of each part, both as picked.
#[test]
fn weld_panel_names_the_parts_it_joins() {
    /// The Weld panel drawn with no window: what its "Joins" line says.
    struct Joined(String);
    impl crate::dialogs::tool_body::ToolBody for Joined {
        fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields {
                if let crate::tool_form::Element::Value(label, text) = field.element
                    && field.id == "joins"
                {
                    self.0 = format!("{label}: {text}");
                }
            }
        }
    }
    crate::i18n::install();
    let mut app = app();
    let foot = tee(&mut app, 0);
    let world = app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let on = |f: &usize| body.face_square_level(*f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9);
        Sel::Face { body: name.into(), index: (0..body.face_count()).find(on).unwrap(), point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    // the web is 8 thick about x = 0 and stands on the base's top, z = 0
    let faces = vec![face("Base0", [0.0, 0.0, 1.0], [15.0, 0.0, 0.0]), face("Web0", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0])];
    for (items, said) in [(foot, "Joins: Web0, Base0 (found)"), (faces, "Joins: Base0, Web0")] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items;
        let mut host = Joined(String::new());
        rows(&mut app, &mut d, &mut host);
        assert_eq!(host.0, said);
    }
}

#[test]
fn weld_size_up_to_box_takes_the_next_pick_once_and_lets_go() {
    let mut app = app();
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let joint = Sel::Face { body: "A".into(), index: 1, point: at(1.0) };
    let reach = Sel::Vertex { body: String::new(), point: at(9.0) };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    // nothing picked yet: the box is refused, not armed
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(!state.panel.size_target_active && state.size_from.is_none());
    assert!(d.error.is_some(), "the joint comes first");
    // the joint picked, the box clicked: armed; clicked again: let go
    d.error = None;
    d.inputs[0].items = vec![joint.clone()];
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.panel.size_target_active);
    let told = app.status.as_ref().map(|status| status.0.clone());
    assert!(told.as_ref().is_some_and(|told| told.contains("not added to the picks")), "its own words, not the pick list's: {told:?}");
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(!state.panel.size_target_active && state.size_from.is_none());
    // armed, a corner picked: it is measured to (or refused) and taken out of the weld's picks
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    // (picks whose type is still to be told are all kept, armed or not)
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.type_chosen = true;
    collect_for_type(&mut d);
    d.inputs[0].items.push(reach);
    collect_for_type(&mut d);
    assert_eq!(d.inputs[0].items.len(), 2, "an armed box takes a corner");
    size_up_to(&mut app, &mut d);
    assert_eq!(d.inputs[0].items, vec![joint.clone()], "the reached pick is no joint pick");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(!state.panel.size_target_active && state.size_from.is_none(), "measured once: the box lets go");
    // armed, then a pick taken out instead: nothing measured, the box lets go
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    d.error = None;
    d.inputs[0].items.clear();
    size_up_to(&mut app, &mut d);
    assert!(d.error.is_none());
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(!state.panel.size_target_active);
}

/// W136: a fillet sized by its two legs, its joint the web's foot edge: a corner of the plate, 26
/// off the web's face, sizes the leg along the plate, and one at the web's top, 30 up, the leg up it.
#[test]
fn weld_size_up_to_with_two_legs_sizes_the_leg_the_pick_tells() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    (state.panel.unequal_legs, state.panel.size.z1, state.panel.size.z2) = (true, "3".into(), "4".into());
    for (corner, legs) in [([30.0, 20.0, 0.0], ("3", "26")), ([4.0, 20.0, 30.0], ("30", "26"))] {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.size_from = Some(1);
        d.inputs[0].items.push(Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(corner[0], corner[1], corner[2]) });
        size_up_to(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.panel.size.z1.as_str(), state.panel.size.z2.as_str()), legs, "{:?}", d.error);
    }
}

/// W477: the plate's corner 26 behind the web sizes a weld on the other side, alone or the same on both
/// sides, and the other side's own weld while that one is edited, the arrow side's size left as it was.
#[test]
fn weld_size_up_to_sizes_the_side_being_edited_w477() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    for (side, both, own) in [(1, false, false), (0, true, false), (0, true, true)] {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        (state.panel.side, state.panel.both_sides) = (side, both);
        (state.panel.size_by_leg, state.panel.size.z) = (true, "5".into());
        state.panel.other = own.then(|| Box::new(state.panel.clone()));
        state.panel.editing_other = own;
        state.panel.other_in_step();
        state.size_from = Some(1);
        d.inputs[0].items.push(Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(-30.0, 20.0, 0.0) });
        size_up_to(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        let other = state.panel.other.as_deref().map(|other| other.size.z.as_str());
        let want = if own { ("5", Some("26")) } else { ("26", None) };
        assert_eq!((state.panel.size.z.as_str(), other), want, "{side} {both} {own}: {:?}", d.error);
    }
}

/// pg2 W7: Size up to through the live panel, as clicked: the T's two faces picked in the view,
/// the box clicked (orange), then the face the weld reaches picked: the box lets go and the size
/// is measured or refused, never left waiting (he saw it stay orange).
#[test]
fn weld_size_up_to_clicked_in_the_live_panel_measures_and_lets_go() {
    use crate::weld_panel::WeldType;
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    h.app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &state.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    // what the weld reaches: the web's top, 30 above the base
    let (base, web, reach) = (
        face("Base", [0.0, 0.0, 1.0], [15.0, 0.0, 0.0]),
        face("Web", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0]),
        face("Web", [0.0, 0.0, 1.0], [0.0, 0.0, 30.0]),
    );
    h.app.start("weld.create");
    h.frames(2);
    let click_in_view = |h: &mut crate::scenario::Harness, sel: Sel| {
        let session = &h.app.session;
        h.app.dialog.as_mut().expect("the Weld panel is open").pick(session, sel);
        h.frames(3);
    };
    click_in_view(&mut h, base);
    click_in_view(&mut h, web);
    let looks = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.weld_type, state.panel.size_target_active, state.panel.size.a.clone(), d.inputs[0].items.len(), d.error.clone())
    };
    assert_eq!(looks(&h).0, WeldType::Fillet, "the T's faces mean a fillet");
    // the box clicked: the event its pick box sends (the size row is off the harness's screen)
    let mut d = h.app.dialog.take().expect("the Weld panel is open");
    assert!(event(&mut h.app, &mut d, WeldPanelEvent::SizeUpTo));
    h.app.dialog = Some(d);
    h.frames(2);
    assert!(looks(&h).1, "the box clicked is armed (orange): {:?}", looks(&h));
    click_in_view(&mut h, reach);
    let (_, active, a, picks, error) = looks(&h);
    assert!(!active, "the box lets go once the reach is picked: a {a:?}, {picks} picks, error {error:?}");
    assert_eq!(picks, 2, "the reach is no joint pick");
    // (the number is weld.size_up_to's, tested in the engine: here only that one arrives)
    println!("W7 size up to: a {a:?}, error {error:?}");
    assert!(error.is_some() || a.parse::<f64>().is_ok_and(|a| a > 0.0), "measured or refused: a {a:?}, error {error:?}");
}

/// pg2 W7 as he does it: the T's faces clicked in the view, Size up to's box clicked on screen,
/// then the web's top clicked in the view (he saw nothing happen). The test above hands the
/// dialog its event and picks; this one clicks, so a click lost on the way shows here.
#[test]
fn weld_size_up_to_clicked_on_screen_measures_and_lets_go() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    h.app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    // the iso view looks from +x, -y, +z: the base's top right of the web and the web's +x face show
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    let looks = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.size_target_active, state.size_from, state.panel.size.a.clone(), d.inputs[0].items.clone(), d.error.clone())
    };
    for at in [[15.0, 0.0, 0.0], [4.0, 0.0, 15.0]] {
        h.step(&json!({"click":{"world":at}})).unwrap();
        h.frames(3);
    }
    assert_eq!(looks(&h).3.len(), 2, "the T's two faces picked: {:?}", looks(&h));
    // as in the app: the bead's preview drawn before the box is clicked
    h.frames_after_preview(3);
    // the size row is below the card's fold: the widget step scrolls it up (its click lands on
    // the row's label, which does nothing), then the box itself is clicked
    h.step(&json!({"widget":"Size up to"})).unwrap();
    h.frames_after_preview(2);
    assert!(!looks(&h).0, "a click on the label arms nothing: {:?}", looks(&h));
    // the web's top face, then its top edge on the +x side
    for (what, reach) in [("face", [0.0, 0.0, 30.0]), ("edge", [4.0, 0.0, 30.0])] {
        let at = solidcraft_ui_registry::rect_of("dialog:action:size_up_to").expect("Size up to's box is shown").center();
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
        h.frames_after_preview(2);
        assert!(looks(&h).0, "the box clicked is armed ({what}): {:?}", looks(&h));
        h.step(&json!({"click":{"world":reach}})).unwrap();
        h.frames_after_preview(3);
        let (active, armed, a, picks, error) = looks(&h);
        println!("W7 on screen, {what}: a {a:?}, armed {armed:?}, picks {picks:?}, error {error:?}");
        assert!(!active, "the box lets go once the web's top {what} is clicked: a {a:?}, armed {armed:?}, picks {picks:?}, error {error:?}");
        assert_eq!(picks.len(), 2, "the reach is no joint pick ({what}): {picks:?}");
        assert!(error.is_some() || a.parse::<f64>().is_ok_and(|a| a > 0.0), "measured or refused ({what}): a {a:?}, error {error:?}");
        // what he sees: the size box on screen shows the number measured, not its old text
        assert!(error.is_some() || !h.widgets(&a).is_empty(), "the size box shows {a:?} ({what}): {:?}", h.widgets("3"));
    }
}

/// W111: a fillet picked on a sheet-metal part opens at the sheet's thickness (throat = t over
/// root 2), not at a3; a size typed in the panel stays when the picks change.
#[test]
fn a_fillet_on_sheet_metal_opens_at_the_sheet_thickness() {
    let mut s = solidcraft_engine_app::session();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let t = app.session.model.state().surface_sheets.iter().next().expect("the base flange is a sheet").sheet.thickness;
    let world = app.session.world_state().unwrap();
    let body = world.bodies.iter().find(|b| b.body.face_count() > 0).unwrap().name.clone();
    let pick = |index: usize| Sel::Face { body: body.clone(), index, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
    let mut state = WeldDialog::default();
    sheet_fillet_size(&app, &mut state, &[pick(0)]);
    let a: f64 = state.panel.size.a.parse().unwrap();
    assert!((a - t / std::f64::consts::SQRT_2).abs() < 0.006, "a {a} on a {t} mm sheet");
    // (and Leg z opens at the sheet's thickness, not at the leg of an a3: W391)
    let z: f64 = state.panel.size.z.parse().unwrap();
    assert!((z - t).abs() < 0.006, "z {z} on a {t} mm sheet");
    state.panel.size.a = "2.5".into();
    sheet_fillet_size(&app, &mut state, &[pick(1)]);
    assert_eq!(state.panel.size.a, "2.5", "a typed size stays");
}

/// B20-U5, B31-U10: Partial shows the depth it opens with, 3 on a plate and half the sheet on 2 mm sheet; a
/// depth typed stays when the picks change.
#[test]
fn partial_opens_with_its_depth_shown_and_short_of_a_thin_sheet_w452() {
    let mut app = app();
    for (name, y, t) in [("Thin", 0.0, 2.0), ("Thick", 100.0, 8.0)] {
        app.run("solid.box", json!({"length":60.0,"width":40.0,"height":t,"corner":[0.0, y, 0.0],"operation":"new","body_name":name})).unwrap();
    }
    let pick = |body: &str| [Sel::Face { body: body.to_owned(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) }];
    let mut state = WeldDialog::default();
    for (body, depth) in [("Thin", "1"), ("Thick", "3"), ("Thin", "1")] {
        assert!(!partial_depth(&app, &mut state, &pick(body)), "read at once in a test");
        assert_eq!(state.panel.size.s, depth, "{body}");
    }
    state.panel.size.s = "2.5".into();
    partial_depth(&app, &mut state, &pick("Thick"));
    assert_eq!(state.panel.size.s, "2.5", "a depth typed stays");
}

/// B26-U4: a seam clicked on a skin over a web 8 wide opens as a beam's, the stake weld it is; resistance
/// chosen after that stays; the proposed one goes back when two lapped sheets are clicked instead.
#[test]
fn a_seam_over_a_web_opens_as_a_beam_s_stake_weld() {
    let mut app = app();
    for (name, size, corner) in [
        ("Web", [120, 8, 40], [0, -4, -40]),
        ("Skin", [120, 60, 3], [0, -30, 0]),
        ("Lo", [120, 60, 3], [0, 100, 0]),
        ("Up", [120, 60, 3], [0, 100, 3]),
    ] {
        let [length, width, height] = size;
        app.run("solid.box", json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let click = |name: &str, p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let index = (0..body.face_count())
            .find(|&f| body.face_square_level(f, [0.0, 0.0, 1.0].into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
            .unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let (web, lap) = (click("Skin", [60.0, 0.0, 3.0]), click("Up", [60.0, 130.0, 6.0]));
    let follow = |app: &mut SolveApp, d: &mut Dialog, on: &Sel, set: &dyn Fn(&mut WeldPanelState)| {
        d.inputs[0].items = vec![on.clone()];
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.type_chosen = true;
        set(&mut state.panel);
        // (once to read the picks, once more with the process proposed)
        follow_picks(app, d);
        follow_picks(app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.process.clone(), state.panel.stake)
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    assert_eq!(follow(&mut app, &mut d, &web, &|p| p.pick_type(WeldType::Seam)), ("52".to_owned(), true));
    assert_eq!(follow(&mut app, &mut d, &lap, &|_| ()), ("22".to_owned(), false));
    assert_eq!(follow(&mut app, &mut d, &web, &|_| ()), ("52".to_owned(), true));
    assert_eq!(follow(&mut app, &mut d, &web, &|p| p.process = "22".into()), ("22".to_owned(), true));
}

/// B36-U1, B43-U3: a solid that reads as sheet of one thickness (from STEP, or modelled) opens a fillet
/// at that thickness too; a thick plate, a tube of thick wall and a machined part keep the a3.
#[test]
fn a_fillet_on_a_solid_that_reads_as_sheet_opens_at_its_thickness() {
    let mut app = app();
    let mut solid = |name: &str, corner: [f64; 3], size: [f64; 3], operation: &str| {
        app.run("solid.box", json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":operation,"body_name":name}))
            .unwrap();
    };
    solid("Thin", [0.0, 0.0, 0.0], [60.0, 40.0, 2.0], "new");
    solid("Thick", [0.0, 100.0, 0.0], [60.0, 40.0, 8.0], "new");
    // machined: a foot 3 thick, a wall 10 thick
    solid("Machined", [0.0, 200.0, 0.0], [60.0, 40.0, 30.0], "new");
    solid("Pocket", [10.0, 200.0, 3.0], [50.0, 40.0, 27.0], "cut");
    // a sheet of 5 bent up at x 0: its bend's inside r5 and outside r10, both about x 10, z 10
    solid("Bent", [0.0, 300.0, 0.0], [60.0, 40.0, 30.0], "new");
    solid("Inside", [5.0, 300.0, 5.0], [55.0, 40.0, 25.0], "cut");
    // a square tube 50 x 6, its corners r12 outside and r6 inside
    solid("Tube", [0.0, 400.0, 0.0], [50.0, 50.0, 40.0], "new");
    solid("Bore", [6.0, 406.0, 0.0], [38.0, 38.0, 40.0], "cut");
    let mut round = |body: &str, edges: serde_json::Value, radius: f64| {
        app.run("solid.fillet", json!({"body":body,"edges":edges,"radius":radius})).unwrap();
    };
    round("Bent", json!([[5, 320, 5]]), 5.0);
    round("Bent", json!([[0, 320, 0]]), 10.0);
    round("Tube", json!([[0, 400, 20], [50, 400, 20], [50, 450, 20], [0, 450, 20]]), 12.0);
    round("Tube", json!([[6, 406, 20], [44, 406, 20], [44, 444, 20], [6, 444, 20]]), 6.0);

    let opens = |parts: &[&str]| {
        let picks: Vec<Sel> =
            parts.iter().map(|body| Sel::Face { body: (*body).to_owned(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) }).collect();
        let mut state = WeldDialog::default();
        assert!(!sheet_fillet_size(&app, &mut state, &picks), "read at once in a test");
        (state.panel.size.a, state.panel.size.z)
    };
    // the leg is the thickness, the throat that over root 2
    let sheet = |a: &str, z: &str| (a.to_owned(), z.to_owned());
    assert_eq!(opens(&["Thin"]), sheet("1.41", "2"));
    assert_eq!(opens(&["Bent"]), sheet("3.54", "5"));
    assert_eq!(opens(&["Bent", "Thin"]), sheet("1.41", "2"), "the thinnest of them");
    assert_eq!(opens(&["Thick", "Bent"]), sheet("3.54", "5"), "a sheet on a thick plate");
    let every = WeldDialog::default().panel.size;
    for keeps in ["Thick", "Machined", "Tube"] {
        assert_eq!(opens(&[keeps]), (every.a.clone(), every.z.clone()), "{keeps}");
    }
}

/// W571 (W111): on sheet of any thickness a new fillet opens with the leg as long as the sheet is thick and the throat
/// that over root 2, to 0.01 mm, and to 0.0001 inch in an inch design: 0.8 / 1.41421 = 0.566, 1/16 inch / 1.41421 = 0.0442.
/// Every sheet as a sheet metal part tells its thickness; those no thicker than the leg every fillet opens with (4.24 mm;
/// 0.1414 inch) read off a flat solid too. Of two sheets the thinner one, whichever is clicked first.
#[test]
fn a_fillet_opens_at_the_thickness_of_every_sheet_in_both_units_w571() {
    let mut app = app();
    let panel = |inch: bool| {
        let mut state = WeldDialog::default();
        if inch {
            state
                .panel
                .in_unit(("in".into(), 25.4), |mm| format!("{}", (crate::ui_kit::parse_number(mm).unwrap_or(0.0) / 25.4 * 10.0).round() / 10.0));
        }
        state
    };
    let pick = |body: &str| Sel::Face { body: body.to_owned(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
    let mut wrong: Vec<String> = Vec::new();
    let mut check = |what: String, state: &WeldDialog, a: &str, z: &str| {
        let size = &state.panel.size;
        if (size.a.as_str(), size.z.as_str()) != (a, z) {
            wrong.push(format!("{what}: a {} z {} for a {a} z {z}", size.a, size.z));
        }
    };
    for (k, (t, inch, a, z)) in [
        (0.8, false, "0.57", "0.8"),
        (1.0, false, "0.71", "1"),
        (1.2, false, "0.85", "1.2"),
        (1.5, false, "1.06", "1.5"),
        (2.0, false, "1.41", "2"),
        (2.5, false, "1.77", "2.5"),
        (3.0, false, "2.12", "3"),
        (4.0, false, "2.83", "4"),
        (5.0, false, "3.54", "5"),
        (0.0299, true, "0.0211", "0.0299"),
        (0.0625, true, "0.0442", "0.0625"),
        (0.1196, true, "0.0846", "0.1196"),
        (0.125, true, "0.0884", "0.125"),
        (0.1875, true, "0.1326", "0.1875"),
    ]
    .into_iter()
    .enumerate()
    {
        let (mm, unit, most) = if inch { (t * 25.4, "inch", 0.1414) } else { (t, "mm", 4.24) };
        let mut state = panel(inch);
        open_at_sheet(&mut state.panel, Some(mm));
        check(format!("sheet of {t} {unit}"), &state, a, z);
        if t < most {
            let (name, y) = (format!("Sheet{k}"), 100.0 * k as f64);
            app.run("solid.box", json!({"length":60.0,"width":40.0,"height":mm,"corner":[0.0, y, 0.0],"operation":"new","body_name":&name})).unwrap();
            let mut state = panel(inch);
            sheet_fillet_size(&app, &mut state, &[pick(&name)]);
            check(format!("solid of {t} {unit}"), &state, a, z);
        }
    }
    for picks in [["Sheet0", "Sheet6"], ["Sheet6", "Sheet0"]] {
        let mut state = panel(false);
        sheet_fillet_size(&app, &mut state, &picks.map(pick));
        check(format!("0.8 and 3 mm, {} first", picks[0]), &state, "0.57", "0.8");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// B25-U4: a resistance spot on 4 on 6 mm opens at 5 x root 4 = 10, not at 5; an arc spot, whose
/// size that rule is not for, at the size every spot opens with; a size typed stays when a second
/// spot is clicked.
#[test]
fn a_spot_opens_at_five_root_t_of_the_thinnest_sheet() {
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":60,"height":6,"corner":[0,0,0],"operation":"new","body_name":"Lo"})).unwrap();
    app.run("solid.box", json!({"length":80,"width":60,"height":4,"corner":[0,0,6],"operation":"new","body_name":"Up"})).unwrap();
    let world = app.session.world_state().unwrap();
    let up = &world.body("Up").unwrap().body;
    let top = (0..up.face_count())
        .find(|&f| up.face_square_level(f, [0.0, 0.0, 1.0].into(), [40.0, 30.0, 10.0].into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
        .unwrap();
    let click = |x: f64| Sel::Face { body: "Up".into(), index: top, point: cad_values::Vec3::new(x, 30.0, 10.0) };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let mut follow = |d: &mut Dialog, set: &dyn Fn(&mut WeldPanelState)| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        set(&mut state.panel);
        follow_picks(&mut app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.size.d.clone(), state.panel.stack_sheets)
    };
    d.inputs[0].items = vec![click(25.0)];
    assert_eq!(follow(&mut d, &|p| p.pick_type(WeldType::Spot)), ("10".to_owned(), Some(2)));
    assert_eq!(request(&d).unwrap()["size"]["d"], json!("10"));
    assert_eq!(follow(&mut d, &|p| p.process = "141".into()), ("5.0".to_owned(), None));
    assert_eq!(follow(&mut d, &|p| p.process = "41".into()), ("10".to_owned(), Some(2)));
    d.inputs[0].items.push(click(55.0));
    assert_eq!(follow(&mut d, &|p| p.size.d = "7".into()), ("7".to_owned(), Some(2)));
}

/// Two 1.5 mm sheets: a spot in the middle opens at 5 x root 1.5 = 6.12; a second one 1 mm from the edge
/// holds both to 2 x 1 = 2, and the panel knows which spot, how near and what is proposed, to tell it. A size
/// typed is the user's: nothing is told.
#[test]
fn a_spot_near_an_edge_that_holds_the_size_of_all_is_told_w489() {
    let mut app = app();
    for (name, z) in [("Lo", 0.0), ("Up", 1.5)] {
        app.run("solid.box", json!({"length":80,"width":60,"height":1.5,"corner":[0,0,z],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let up = &world.body("Up").unwrap().body;
    let top = (0..up.face_count())
        .find(|&f| up.face_square_level(f, [0.0, 0.0, 1.0].into(), [40.0, 30.0, 3.0].into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
        .unwrap();
    let click = |x: f64| Sel::Face { body: "Up".into(), index: top, point: cad_values::Vec3::new(x, 30.0, 3.0) };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let mut follow = |d: &mut Dialog, set: &dyn Fn(&mut WeldPanelState)| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        set(&mut state.panel);
        follow_picks(&mut app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.size.d.clone(), state.panel.held_spot())
    };
    d.inputs[0].items = vec![click(40.0)];
    assert_eq!(follow(&mut d, &|p| p.pick_type(WeldType::Spot)), ("6.12".to_owned(), None));
    d.inputs[0].items.push(click(1.0));
    let (size, held) = follow(&mut d, &|_| {});
    let held = held.expect("held by the second spot");
    assert_eq!((size.as_str(), held.spot), ("2", 2));
    assert!((held.room - 1.0).abs() < 1e-6 && (held.proposed - 5.0 * 1.5_f64.sqrt()).abs() < 1e-6, "{held:?}");
    assert_eq!(follow(&mut d, &|p| p.size.d = "3".into()), ("3".to_owned(), None));
}

/// Q132, Q133: the depth and the shape of a fusion weld's melted zone reach weld.create, by its process and
/// half unless set; a resistance weld has neither, a stake weld its shape alone. Edit Weld brings them back.
#[test]
fn a_fusion_weld_s_depth_and_shape_are_sent_and_come_back_w870() {
    let mut state = WeldDialog::default();
    let sent = |state: &WeldDialog| params(state).map(|p| (p["fusion_depth"].clone(), p["fusion_shape"].clone()));
    for kind in [WeldType::Spot, WeldType::Seam] {
        state.panel.pick_type(kind);
        assert_eq!(sent(&state).unwrap(), (Value::Null, Value::Null), "pressed");
        state.panel.process = "52".into();
        (state.panel.fusion_depth, state.panel.fusion_shape) = ("50".into(), 0);
        assert_eq!(sent(&state).unwrap(), (json!(0.5), Value::Null));
        (state.panel.fusion_depth, state.panel.fusion_shape) = ("100 %".into(), 1);
        assert_eq!(sent(&state).unwrap(), (json!(1.0), json!("straight")));
        for wrong in ["0", "120", "abc"] {
            state.panel.fusion_depth = wrong.into();
            assert!(sent(&state).is_err(), "{wrong}");
        }
    }
    state.panel.stake = true;
    assert_eq!(sent(&state).unwrap(), (Value::Null, json!("straight")), "a stake weld's depth is its s");

    let mut app = app();
    let weld = json!({"weld_type":"seam","process":"141","size":{"w":"6 mm"},"fusion_depth":0.3,"fusion_shape":"tapered"});
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let kept = app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
    assert_eq!((kept.fusion_depth, kept.fusion_shape.as_deref()), (Some(0.3), Some("tapered")));
    // back to By process: the shape goes, the depth stays (H16)
    let Kind::Weld(state) = &mut app.dialog.as_mut().unwrap().kind else { panic!() };
    // (as every frame drawn sets it)
    state.panel.editing = true;
    state.panel.fusion_shape = 0;
    let sent = request(app.dialog.as_ref().unwrap()).unwrap();
    let now = app.session.weld_settings(&sent).unwrap();
    assert_eq!((now.fusion_depth, now.fusion_shape), (Some(0.3), None));
}

/// H39: the root height box emptied on a saved weld takes the height off, and the root stays melted through.
#[test]
fn an_emptied_root_height_is_taken_off_a_saved_weld_w870c() {
    let mut app = app();
    let weld = json!({"weld_type":"butt","size":{"h":"8 mm"},"root":"melt_through","root_height":"1.5 mm"});
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let kept = |app: &mut SolveApp| app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap();
    assert_eq!(kept(&mut app).root_height, Some(1.5));
    let Kind::Weld(state) = &mut app.dialog.as_mut().unwrap().kind else { panic!() };
    // (as every frame drawn sets it)
    state.panel.editing = true;
    state.panel.root_height.clear();
    let now = kept(&mut app);
    assert_eq!((now.root.as_str(), now.root_height), ("melt_through", None));
}

/// W15: the shape of a projection weld's projections reaches weld.create, with what is typed beside it alone; the
/// sheets are read with nothing typed too; a saved shape opens as it was, and a resistance spot sends none.
#[test]
fn long_and_ring_projections_are_sent_w15() {
    let mut state = WeldDialog::default();
    state.panel.pick_type(WeldType::Spot);
    let sent = |state: &WeldDialog| params(state).unwrap()["projection"].clone();
    assert_eq!(sent(&state), Value::Null);
    state.panel.process = "23".into();
    assert_eq!(sent(&state), json!({"shape":"round"}));
    state.panel.projection.shape = 2;
    assert_eq!(sent(&state), json!({"shape":"ring"}));
    assert!(WeldPanelState::for_sheets(json!({"projection": sent(&state)}))["projection"]["inner"].is_string());
    state.panel.projection.shape = 1;
    (state.panel.projection.length, state.panel.projection.angle) = ("9".into(), "30".into());
    assert_eq!(sent(&state), json!({"shape":"long","length":"9","angle":30.0}));
    let form = state.panel.projection_form();
    assert_eq!(form, Some(solidcraft_engine::doc::weld_projected::ProjectionForm::Long { length: 9.0, angle: 30.0 }));
    let mut again = WeldDialog::default();
    again.panel.pick_type(WeldType::Spot);
    again.panel.process = "23".into();
    again.panel.load_projection(form);
    assert_eq!(sent(&again), sent(&state));
}

/// H61: a notice under the preview is told in the user's language, its lengths in the design's unit: a face asked 3 mm high
/// and drawn 1.5 high, in inches 0.118 and 0.059. The English texts are the builder's own, word for word; a notice the
/// panel has no words for stays as it is.
#[test]
fn a_notice_under_the_preview_is_told_in_the_user_s_language_h61() {
    use solidcraft_engine::doc::weld_build::WeldNotice as Built;
    crate::i18n::install();
    let settings = solidcraft_engine::doc::weld::WeldSettings { weld_type: "fillet".into(), ..Default::default() };
    let texts = |notices: &[Built]| (settings.notices_in_words(notices), settings.notices_told(notices));
    let known = [
        Built::FaceHeightReduced { asked: 3.0, height: 1.5 },
        Built::FaceDepthReduced { asked: 3.0, depth: 1.5 },
        Built::FaceDepthReduced { asked: 3.0, depth: 0.0 },
        Built::SizeReduced { share: 0.8 },
        Built::RootBead { height: Some(1.2) },
        Built::RootBead { height: None },
        Built::PenetrationNotDrawn,
        Built::PenetrationNotAtCorners,
        Built::PicksSkipped { count: 1 },
        Built::PicksSkipped { count: 3 },
        Built::LargerThanParts { legs: 8.0, thinner: 5.0 },
        Built::PassesNotShown,
        Built::AllAround,
        Built::SpansNotShown,
        Built::ExtentNotShown,
        Built::LengthEndsSquare,
        Built::LengthToCorner,
        Built::PlugShut,
        Built::PlugGap { gap: 0.4 },
        Built::SpotJoinsNothing { count: 2 },
    ];
    let english = solidcraft_ui_text::Locale::for_language("en");
    let japanese = solidcraft_ui_text::Locale::for_language("ja");
    for notice in known {
        let (words, told) = texts(std::slice::from_ref(&notice));
        let [(text, parts)] = &told[..] else { panic!("{notice:?}: {told:?}") };
        assert_eq!(&words[..], std::slice::from_ref(text), "{notice:?}");
        let said = |part: &solidcraft_engine::doc::weld_build::Told| {
            let words: Vec<(&str, &str)> = part.words.iter().map(|(name, word)| (*name, word.as_str())).collect();
            english.format(&format!("ui.weld.notice.{}", part.code), &words)
        };
        assert_eq!(&parts.iter().map(said).collect::<Vec<_>>().join(" "), text, "{notice:?}");
        let mut state = WeldDialog { told: told.clone(), ..WeldDialog::default() };
        state.panel.unit = ("mm".into(), 1.0);
        let shown = in_language(&state, whole_mm(text), japanese);
        assert!(shown != whole_mm(text) && !shown.contains('{') && !shown.contains("ui.weld"), "{shown}");
    }
    let (words, told) = texts(&[Built::FaceHeightReduced { asked: 3.0, height: 1.5 }]);
    let mut state = WeldDialog { told, ..WeldDialog::default() };
    state.panel.unit = ("in".into(), 25.4);
    let note = whole_mm(&solidcraft_engine::weld_beads::in_unit(&words[0], "in", 25.4));
    let shown = in_language(&state, note.clone(), japanese);
    assert!(shown.contains("0.118 in") && shown.contains("0.059 in") && !shown.contains("mm"), "{shown}");
    assert_eq!(in_language(&state, note.clone(), english), note);
    assert_eq!(in_language(&state, "another".into(), japanese), "another");
}

/// H100: sentences with values, the engine's own and an export's, each told as its own text and not as a shorter one's.
#[test]
fn sentences_with_values_are_told_in_the_user_s_language_h100() {
    crate::i18n::install();
    for (words, language, expected) in [
        (
            "the stud stands 4.50 mm from the edge of the face, too near for its collar: move it in, or make it thinner",
            "ja",
            "スタッドが面のエッジから 4.50 mm の所にあり、カラーには近すぎます。内側へ移すか、細くしてください",
        ),
        (
            "an edge weld face that bulges or dips 3.00 mm is more than its height leaves room for: make it at most 2.00 mm",
            "de",
            "eine Stirnnaht, die sich 3.00 mm wölbt oder höhlt, braucht mehr Platz als ihre Höhe lässt: höchstens 2.00 mm wählen",
        ),
        (
            "Pattern1 copied its parts before too, so it is not known whether the weld on its copies was deleted; add it there where it is missing",
            "ja",
            "Pattern1 は以前からその部品をコピーしていたため、コピー上の溶接が削除されたのかどうか分かりません。足りない所に追加してください",
        ),
        (
            "on no body the design has now, so in no component's list: W1, W2",
            "de",
            "auf keinem Körper, den die Konstruktion jetzt hat, darum in der Liste keiner Komponente: W1, W2",
        ),
        (
            "on no body the design has now, so in no component's list: W1, W2 and 3 more",
            "de",
            "auf keinem Körper, den die Konstruktion jetzt hat, darum in der Liste keiner Komponente: W1, W2 und 3 weitere",
        ),
    ] {
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language(language)), expected);
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language("en")), words);
    }
}

/// H109: sentences with two values one after the other, with a part's name in quotation marks, and with words of the builder's
/// own inside them. A length keeps its unit: "3.00 mm" and "EN 1090-2", not "3.00" and "mm EN 1090-2".
#[test]
fn sentences_with_values_side_by_side_are_told_in_the_user_s_language_h109() {
    crate::i18n::install();
    for (words, language, expected) in [
        (
            "12.0 mm of the joint's 80.0 mm carries no bead: the gap grows there to 3.50 mm, past the 3.00 mm EN 1090-2 allows",
            "de",
            "12.0 mm der 80.0 mm des Stoßes tragen keine Raupe: der Spalt wächst dort auf 3.50 mm, mehr als die 3.00 mm, die EN 1090-2 erlaubt",
        ),
        (
            "the concave weld face dips 0.80 mm below the chord, not below either plate's surface",
            "de",
            "die hohle Nahtoberfläche liegt 0.80 mm unter der Sehne, aber unter keiner Blechoberfläche",
        ),
        (
            "The hole in \"Plate 2\" next to this one is wider, and no part lies under it: it is left open.",
            "ja",
            "この隣にある \"Plate 2\" の穴はより広く、下に部品がありません。開いたままにします。",
        ),
        (
            "All around: the bead does not close, it stops at 2 place(s) where the foot has no corner for a fillet to run on in.",
            "de",
            "Ringsum: die Raupe schließt sich nicht, sie endet an 2 Stelle(n), wo der Fuß keine Ecke hat, in der eine Kehlnaht weiterlaufen kann.",
        ),
        (
            "The bend is too tight for the seam's mark on this side: none is drawn there.",
            "ja",
            "そこの曲げは次のものには急すぎます: こちら側の継ぎ目の印 (何も描かれません)。",
        ),
    ] {
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language(language)), expected);
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language("en")), words);
    }
}

/// H117: a refusal that begins with a part's name, or with which of the two it is; and sentences put together from pieces.
#[test]
fn refusals_that_name_a_part_are_told_in_the_user_s_language_h117() {
    crate::i18n::install();
    for (words, language, expected) in [
        ("Plate 2: its outer face at the joint is not flat", "de", "Plate 2: seine Außenfläche am Stoß ist nicht eben"),
        (
            "the second part: a hole, cut-out or notch interrupts one of its faces at the groove, so the groove is not whole all along the joint",
            "ja",
            "2つ目の部品: 穴、切抜きまたは切欠きが開先にある面の 1 つを中断しているため、継手の全長で開先が完全になりません",
        ),
        (
            "The hole in \"Plate 2\" under this plug is 30.00 mm wide, more than the 24.00 mm a plug weld's may be in a part 8.00 mm thick (AWS D1.1:2025, 4.5.5.1): it is left open.",
            "de",
            "Das Loch in \"Plate 2\" unter dieser Lochnaht ist 30.00 mm breit, mehr als die 24.00 mm, die eine Lochnaht in einem 8.00 mm dicken Teil haben darf (AWS D1.1:2025, 4.5.5.1): es bleibt offen.",
        ),
        (
            "The second half's convex face, 1.50 mm high, does not fit on this narrow weld: it is drawn 0.80 mm high, the most that fits.",
            "ja",
            "後半の凸面の高さ 1.50 mm は、この細い溶接には収まりません。収まる最大の高さ 0.80 mm で描かれます。",
        ),
        (
            "the groove does not keep one section all along the joint (a groove wall is interrupted, by a notch say, or changes from 40.00 to 52.00 mm): weld 0.00 to 40.00 mm, 52.00 to 100.00 mm along it on their own",
            "de",
            "die Fuge behält nicht am ganzen Stoß einen Querschnitt (eine Fugenwand ist unterbrochen, etwa durch eine Kerbe, oder ändert sich von 40.00 to 52.00 mm): 0.00 to 40.00 mm, 52.00 to 100.00 mm daran jeweils für sich schweißen",
        ),
    ] {
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language(language)), expected);
        assert_eq!(said::told(words, solidcraft_ui_text::Locale::for_language("en")), words);
    }
}

/// H117: what the commands behind the weld dialogs refuse (Weld-on Parts, library, import, export) is told in every
/// language it has, each text as itself; without the command's name, with a reason inside another; another command's is left alone.
#[test]
fn a_weld_command_s_refusals_are_told_in_the_user_s_language_h117() {
    crate::i18n::install();
    let [german, english] = ["de", "en"].map(solidcraft_ui_text::Locale::for_language);
    let hole = "the hole is 9.00 mm wide, and the part covers only 8.00 mm";
    let shown = "das Loch ist 9.00 mm breit, und das Teil deckt nur 8.00 mm ab";
    assert_eq!(said::refused(&format!("invalid parameters for `weld.part.place`: {hole}"), german).as_deref(), Some(shown));
    assert_eq!(said::refused(&format!("invalid parameters for `weld.part.place`: {hole}"), english), None);
    assert_eq!(said::refused(&format!("invalid parameters for `solid.box`: {hole}"), german), None);
    let file = "invalid parameters for `weld.library.import`: nothing was imported: procedure `WPS-1` is there twice";
    assert_eq!(said::refused(file, german).as_deref(), Some("nichts wurde importiert: die Anweisung `WPS-1` ist doppelt vorhanden"));
    let library = "your weld library weld-library.json: another SolidCraft is changing it now; try again";
    assert_eq!(
        said::refused(library, german).as_deref(),
        Some("Ihre Schweißbibliothek weld-library.json: ein anderes SolidCraft ändert sie gerade; erneut versuchen")
    );
    let mut texts = Vec::new();
    solidcraft_ui_text::each_english_message(|id, text| {
        if id.starts_with("ui.weld.command.") {
            texts.push((id.to_owned(), text.to_owned()));
        }
    });
    assert_eq!(texts.len(), 103);
    for (id, text) in &texts {
        let names = text.split('{').skip(1).filter_map(|part| part.split_once('}').map(|(name, _)| name));
        let values: Vec<(&str, &str)> = names.map(|name| (name, "1.5 mm")).collect();
        let words = english.format(id, &values);
        for language in ["de", "ko", "ar", "he", "ja", "vi", "zh"].map(solidcraft_ui_text::Locale::for_language) {
            assert_eq!(said::by_command(&words, language), Some(language.format(id, &values)), "{id}");
        }
    }
}

/// H76: the builder's sentences without a kind of their own are found by their English words. Each English text is the
/// builder's still, piece by piece between its values, so one reworded there and not here is found; each is told in every
/// language it has; and a length keeps its unit.
#[test]
fn the_builder_s_sentences_are_told_in_the_user_s_language_h76() {
    fn sources(dir: &std::path::Path, all: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, all);
            } else if path.extension().is_some_and(|e| e == "rs") && !path.to_string_lossy().ends_with("tests.rs") {
                // (a text goes on past a line's end after a backslash)
                let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                let mut lines = text.split("\\\n");
                all.push_str(lines.next().unwrap_or_default());
                lines.for_each(|line| all.push_str(line.trim_start()));
            }
        }
    }
    crate::i18n::install();
    let mut builder = String::new();
    sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../feature-weld/src"), &mut builder);
    let builder = builder.replace("centre to centre", "center to center").replace("modelled", "modeled");
    // (of tubes the builder says "walls" where it says "plates" of plates; the root gaps of a face that drifts have a text of their own)
    let builder = builder.replace("{what}", "plates").replace("{gaps}", "");
    let side = |side: &str, opposite: &str| builder.replace("{side}", side).replace("{opposite}", opposite).to_lowercase();
    let builder = [side("arrow side", "other side"), side("other side", "arrow side")];
    let mut texts = Vec::new();
    solidcraft_ui_text::each_english_message(|id, text| {
        if id.starts_with("ui.weld.notice.said_") {
            texts.push((id.to_owned(), text.to_owned()));
        }
    });
    assert!(texts.len() > 90, "{}", texts.len());
    let languages = ["de", "ko", "ar", "he", "ja", "vi", "zh"].map(solidcraft_ui_text::Locale::for_language);
    let english = solidcraft_ui_text::Locale::for_language("en");
    for (id, text) in &texts {
        let own: Vec<&str> = text.split('{').map(|part| part.split_once('}').map_or(part, |(_, own)| own)).collect();
        for piece in own.iter().flat_map(|own| own.split(": ")).flat_map(|own| own.split(". ")) {
            let piece = piece.trim().trim_end_matches('.').to_lowercase();
            assert!(piece.len() < 8 || builder.iter().any(|b| b.contains(&piece)), "{id}: the builder says no more: {piece}");
        }
        let names = text.split('{').skip(1).filter_map(|part| part.split_once('}').map(|(name, _)| name));
        let values: Vec<(&str, &str)> =
            names.map(|name| (name, if name == "said" { "The plates reach 1 mm into each other." } else { "1.5 mm" })).collect();
        let words = english.format(id, &values);
        assert_eq!(said::told(&words, english), words);
        for language in languages {
            let shown = said::said(&words, language).unwrap_or_else(|| panic!("{id} is not told: {words}"));
            let own = !values.iter().any(|(name, _)| *name == "said");
            assert!(shown != words && !shown.contains('{') && (!own || shown == language.format(id, &values)), "{id}: {shown}");
        }
    }
    let [.., japanese, _, _] = languages;
    // two sentences, the second a side's; and a reason inside another text
    let shown = said::told("On the arrow side: The plates reach 1 mm into each other. The other side's has the size asked.", japanese);
    assert_eq!(shown, "矢の側: 板どうしが 1 mm 食い込んでいます。 反対側のビードは指定したサイズです。");
    let shown = said::told("Spot 2 is left out: the spot's line misses sheet 3.", japanese);
    assert_eq!(shown, "スポット 2 は省かれました: スポットの線が板 3 を通りません。");
    // a refusal behind the words every one of its kind begins with, and a side by its English name (H81)
    let shown = said::told("the weld's picks do not say where it goes: no joint found between the two parts picked", japanese);
    assert_eq!(shown, "溶接の選択からは位置が決まりません: 選択した 2 つの部品の間に継手が見つかりません");
    assert_eq!(said::told("inside", japanese), "内側");
    // a plain one, and the engine's own reason why a weld was not copied along (H95)
    let shown = said::told(
        "All around: the foot's ends are flush with the part it stands on, so nothing is welded round them; a bead lies along each side.",
        japanese,
    );
    assert_eq!(shown, "全周: 足元の端は載っている部品と面一なので、端は回して溶接されません。ビードは両側に沿って置かれます。");
    let why = "Pattern1 had failed and works again, so it is not known whether the weld on its copies was deleted; add it there where it is missing";
    let shown = said::told(why, japanese);
    assert_eq!(
        shown,
        "Pattern1 は失敗していましたが、再び機能しています。コピーの溶接が削除されたのかどうか分かりません。ないところには追加してください"
    );
    assert_eq!(said::told(why, solidcraft_ui_text::Locale::for_language("en")), why);
    // one with a full stop of its own (H86)
    let shown = said::told(
        "The bead could not be made in one piece round the sharp corners: each side of the section has a bead of its own, which ends at the corner.",
        japanese,
    );
    assert_eq!(shown, "鋭い角を回る一体のビードを作れませんでした。断面の各辺に、角で終わる別々のビードがあります。");
    // a sentence without a text leaves all of them in English
    let unknown = "The plates reach 1 mm into each other. Nobody has worded this one.";
    assert_eq!(said::told(unknown, japanese), unknown);
}

/// W47: spot 2 holds the size at 2 mm and the panel's own line says how near its edge it lies: the rule's notice of
/// that spot is left out beside it, in an inch design too, and is back once a size is typed or another spot holds it.
#[test]
fn a_spot_near_an_edge_is_told_once_w47() {
    use solidcraft_engine::doc::weld_build::{Held, Short, SpotRule, WeldNotice as Built};
    let rule = Built::SpotRule(SpotRule::Edge { spot: 2, found: Short { is: 1.0, least: 2.5 }, metal: Default::default() });
    for unit in [("mm", 1.0), ("in", 25.4)] {
        let mut state = WeldDialog::default();
        state.panel.pick_type(WeldType::Spot);
        state.panel.unit = (unit.0.into(), unit.1);
        state.panel.size.d = "2".into();
        state.panel.spot_proposed = Some("2".into());
        state.panel.built = std::sync::Arc::from([rule.clone()]);
        state.notes = vec!["another".into(), solidcraft_engine::weld_beads::in_unit(&rule.text().unwrap(), unit.0, unit.1)];
        for (spot, d, told) in [(2, "2", 1), (1, "2", 2), (2, "3", 2)] {
            state.panel.spot_held = Some(Held { proposed: 6.12, spot, room: 1.0 });
            state.panel.size.d = d.into();
            assert_eq!(notes(&state).len(), told, "{unit:?}, spot {spot}, {d}");
        }
    }
}

/// B25-U2: a resistance seam's nugget and its depth reach weld.create, the depth typed in % as the
/// fraction kept (30 % is 0.3, none typed half); on sheets that cannot take it only its marks do.
#[test]
fn a_seam_s_nugget_is_sent_with_its_depth() {
    let mut state = WeldDialog::default();
    state.panel.pick_type(WeldType::Seam);
    let sent = |state: &WeldDialog| params(state).map(|p| (p["spot_look"].clone(), p["nugget_depth"].clone()));
    assert_eq!(sent(&state).unwrap(), (json!("marks"), Value::Null));
    state.panel.spot_look = 2;
    assert_eq!(sent(&state).unwrap(), (json!("marks_ball"), json!(0.5)));
    state.panel.nugget_depth = "30 %".into();
    assert_eq!(sent(&state).unwrap(), (json!("marks_ball"), json!(0.3)));
    state.panel.nugget_depth = "120".into();
    assert!(sent(&state).is_err());
    take_sheets(&mut state, Some(Pressed { sheets: 2, diameter: None, held: None, nugget: true, row: true, pitch: None }));
    assert!(state.panel.nugget_offered() && state.panel.nugget_told().is_none() && sent(&state).is_err());
    take_sheets(&mut state, Some(Pressed { sheets: 3, diameter: None, held: None, nugget: false, row: true, pitch: None }));
    assert_eq!(sent(&state).unwrap(), (json!("marks"), Value::Null));
    assert!(state.panel.nugget_told().is_some_and(|told| told.contains("marks only")), "said, not only hidden");
}

#[test]
/// w872: a resistance seam's row of spots reaches weld.create with the pitch proposed for its sheets (25.4 / 7 = 3.6286,
/// cut to 3.62) or the one typed; nothing before the sheets are read, on a web's edge, or where the sheets take none.
fn a_seam_s_row_of_spots_is_sent_with_its_pitch_w872() {
    let mut state = WeldDialog::default();
    state.panel.pick_type(WeldType::Seam);
    let sent = |state: &WeldDialog| params(state).map(|p| p.get("seam_pitch").cloned());
    let read = |row: bool| Some(Pressed { sheets: 2, diameter: None, held: None, nugget: true, row, pitch: Some(25.4 / 7.0) });
    assert_eq!(sent(&state).unwrap(), None);
    state.panel.seam_row = 1;
    assert_eq!(sent(&state).unwrap(), None, "no sheets read yet");
    take_sheets(&mut state, read(true));
    assert_eq!(sent(&state).unwrap(), Some(json!("3.62")));
    state.panel.seam_pitch = "6".into();
    take_sheets(&mut state, read(true));
    assert_eq!(sent(&state).unwrap(), Some(json!("6")), "a pitch typed stays");
    for wrong in ["", "0"] {
        state.panel.seam_pitch = wrong.into();
        assert!(sent(&state).is_err(), "{wrong:?}");
    }
    state.panel.seam_pitch = "6".into();
    take_sheets(&mut state, read(false));
    assert_eq!(sent(&state).unwrap(), None, "round two tubes");
    take_sheets(&mut state, read(true));
    state.panel.stake = true;
    assert_eq!(sent(&state).unwrap(), None, "on a web's edge");
    state.panel.stake = false;

    let mut app = app();
    let weld = json!({"weld_type":"seam","process":"22","size":{"w":"5 mm"},"seam_pitch":"7 mm"});
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let kept = |app: &SolveApp| app.session.weld_settings(&request(app.dialog.as_ref().unwrap()).unwrap()).unwrap().seam_pitch;
    assert_eq!(kept(&app), Some(7.0));
    let Some(Kind::Weld(state)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
    // (as every frame drawn sets it)
    state.panel.editing = true;
    state.panel.seam_row = 0;
    assert_eq!(kept(&app), None, "back to one band");
}

#[test]
fn weld_clicks_choose_the_type_and_the_panel_previews_its_bead() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":[60,-20,-8],"operation":"new","body_name":"Left"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":[102,-20,-8],"operation":"new","body_name":"Right"})).unwrap();
    let state = app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &state.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let t = vec![face("Base", [0.0, 0.0, 1.0], [15.0, 0.0, 0.0]), face("Web", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0])];
    let plates = vec![face("Left", [0.0, 0.0, 1.0], [80.0, 0.0, 0.0]), face("Right", [0.0, 0.0, 1.0], [120.0, 0.0, 0.0])];
    let t_again = t.clone();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    // the faces of a T: a fillet, its bead previewed in the view before it is placed
    d.inputs[0].items = t.clone();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.weld_type, WeldType::Fillet, "{:?}", d.error);
    let beads = state.preview.0.lock().unwrap().beads.len();
    assert!(beads > 0, "the fillet is previewed: {:?}", d.error);
    assert!(app.session.doc.welds.is_empty(), "a preview places nothing");
    // a colour picked shows on the beads previewed, with no build, and the ghost keeps its
    // process's texture until that is switched off
    let held = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        let held = state.preview.0.lock().unwrap();
        (held.beads[0].body.clone(), held.style)
    };
    let (ghost, style) = held(&d);
    assert_eq!(ghost.color(), Some(PREVIEW_WHITE));
    assert!(style.1.is_some(), "a fillet starts as 135, which has a texture");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.bead_colour = "#c81e1e".into();
    state.panel.plain_texture = true;
    follow_picks(&mut app, &mut d);
    let (red, style) = held(&d);
    assert_eq!(red.color(), Some([0xc8, 0x1e, 0x1e].map(|c: u8| f32::from(c) / 255.0)));
    assert!(red.same_shape(&ghost) && style.1.is_none());
    // two plates side by side: a butt weld
    d.inputs[0].items = plates;
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(state.panel.weld_type, WeldType::Butt);
    // a type chosen in the panel stays when the clicks change
    state.panel.pick_type(WeldType::Tack);
    d.inputs[0].items = t;
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.weld_type, WeldType::Tack);
    // no picks: no preview
    d.inputs[0].items.clear();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.preview.0.lock().unwrap().beads.is_empty());
    // a type chosen before the first click stays too
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Stud);
    d.inputs[0].items = t_again;
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.weld_type, WeldType::Stud);
}

/// #24180 W7: a T's two faces, a sketch point and a plate's top far from every other part, picked
/// together: the panel lists a fillet and a spot weld to create, and the plate's face left out
/// with why; each row keeps its own settings (the fillet's side) while the other is shown, the
/// preview builds the shown row's picks only, and one OK makes both, taken back by one undo.
#[test]
fn weld_picks_of_several_types_make_every_weld_listed_at_one_ok() {
    use crate::weld_panel::WeldType;
    crate::i18n::install();
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":[200,-20,-8],"operation":"new","body_name":"Far"})).unwrap();
    let world = app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![
        face("Base", [0.0, 0.0, 1.0], [15.0, 0.0, 0.0]),
        face("Web", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0]),
        Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(-20.0, 10.0, 0.0) },
        face("Far", [0.0, 0.0, 1.0], [220.0, 0.0, 0.0]),
    ];
    follow_picks(&mut app, &mut d);
    let items = d.inputs[0].items.clone();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(state.mixed.rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>(), [vec![0, 1], vec![2]], "{:?}", d.error);
    assert_eq!(state.mixed.left, [(3, solidcraft_engine::doc::weld_build::NAMES_NO_WELD)]);
    assert_eq!(state.panel.weld_type, WeldType::Fillet);
    list_rows(&app, state, &items);
    let rows: Vec<(&str, bool)> = state.panel.will_create.iter().map(|row| (row.0.split(' ').next().unwrap_or(""), row.1)).collect();
    assert_eq!(rows, [("W1", true), ("W2", false)]);
    assert_eq!(state.panel.left_out.len(), 1);
    // the preview builds the fillet's two faces only
    let p = request(&d).unwrap();
    assert_eq!((p["picks"]["line"].as_array().map(Vec::len), p["picks"].get("point")), (Some(2), None), "{p}");
    // the fillet's side is kept while the spot weld is shown
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.side = 1;
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditRow(1)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.weld_type, WeldType::Spot);
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditRow(0)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.weld_type, state.panel.side), (WeldType::Fillet, 1));
    // one OK: both welds, each its own type, and the panel closes
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
    let types: Vec<&str> = app.session.doc.welds.iter().map(|w| w.settings.weld_type.as_str()).collect();
    assert_eq!(types, ["fillet", "spot"]);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.welds.is_empty(), "one undo takes back every weld the OK made");
    // the shared host's OK makes both too, and knows both for their notices
    place(&mut app, &mut d).unwrap();
    let ids: Vec<u64> = app.session.doc.welds.iter().map(|w| w.id).collect();
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((ids.len(), &state.placed), (2, &ids));
}

/// B26-U3, B24-U1: a type chosen before the clicks holds for all of them: tacks on two ribs are two rows
/// of tacks, not two fillets, and plugs in two holes, one clicked on its wall and one on its rim, one weld.
#[test]
fn a_type_chosen_first_holds_for_every_weld_the_clicks_make() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    app.run("solid.box", json!({"length":200,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"One"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[96,-20,0],"operation":"new","body_name":"Two"})).unwrap();
    let world = app.session.world_state().unwrap();
    let side = |name: &str, x: f64| {
        let (body, p) = (&world.body(name).unwrap().body, [x, 0.0, 10.0]);
        let level = |f: usize| body.face_square_level(f, [1.0, 0.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let items = vec![side("One", 4.0), side("Two", 104.0)];
    for (kind, listed) in [(WeldType::Tack, vec![vec![0], vec![1]]), (WeldType::Plug, vec![])] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        d.inputs[0].items = items.clone();
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(state.panel.weld_type, kind);
        assert!(state.mixed.rows.iter().all(|row| row.1.weld_type == kind));
        assert_eq!(state.mixed.rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>(), listed);
    }
}

/// W585: a plate's top clicked 18.5 from a wall it abuts and 23 from the plate beside it: Fillet; with the wall
/// hidden, Butt.
#[test]
fn a_hidden_part_names_no_weld_type_w585() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let solids = [("A", [40, 40, 4], [0.0, 0.0, 0.0]), ("B", [40, 40, 4], [41.0, 0.0, 0.0]), ("Wall", [4, 40, 60], [-4.5, 0.0, -20.0])];
    for (name, [length, width, height], corner) in solids {
        let solid = json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name});
        app.run("solid.box", solid).unwrap();
    }
    let p = [18.0, 20.0, 4.0];
    let world = app.session.world_state().unwrap();
    let body = &world.body("A").unwrap().body;
    let level = |f: usize| body.face_square_level(f, [0.0, 0.0, 1.0].into(), p.into()).unwrap();
    let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
    let mut told = |visible: bool| {
        app.run("browser.visibility", json!({"items":["Wall"],"visible":visible})).unwrap();
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = vec![Sel::Face { body: "A".into(), index, point: p.into() }];
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        state.panel.weld_type
    };
    assert_eq!((told(true), told(false)), (WeldType::Fillet, WeldType::Butt));
}

/// W495: the tops of two pairs of plates far apart, clicked for a butt weld: a row for each pair, and the row
/// shown sends its own two picks.
#[test]
fn butt_picks_on_two_joints_apart_are_a_row_each_w495() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let corners = [("A", 0, 0), ("B", 41, 0), ("C", 0, 200), ("D", 41, 200)];
    for (name, x, y) in corners {
        app.run("solid.box", json!({"length":40,"width":40,"height":4,"corner":[x,y,0],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let top = |(name, x, y): (&str, i32, i32)| {
        let (body, p) = (&world.body(name).unwrap().body, [f64::from(x) + 20.0, f64::from(y) + 20.0, 4.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, 0.0, 1.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    d.inputs[0].items = corners.map(top).to_vec();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(
        state.mixed.rows.iter().map(|row| (row.0.clone(), row.1.weld_type)).collect::<Vec<_>>(),
        [(vec![0, 1], WeldType::Butt), (vec![2, 3], WeldType::Butt)]
    );
    let sent = request(&d).unwrap();
    let picks = sent["picks"].as_object().unwrap().values().filter_map(|group| group.as_array()).map(Vec::len).sum::<usize>();
    assert_eq!(picks, 2, "{sent}");
}

/// Two square butts of 4 mm plates, 1 apart, a row each: the second row, shown after the first, reads as square too, not
/// the V a new weld opens with; the V set by hand in the first stays with the second shown and left again.
#[test]
fn a_row_shown_after_another_reads_its_own_groove() {
    let mut app = app();
    let corners = [("A", 0, 0), ("B", 41, 0), ("C", 0, 200), ("D", 41, 200)];
    for (name, x, y) in corners {
        app.run("solid.box", json!({"length":40,"width":40,"height":4,"corner":[x,y,0],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let top = |(name, x, y): (&str, i32, i32)| {
        let p = [f64::from(x) + 20.0, f64::from(y) + 20.0, 4.0];
        let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(crate::weld_panel::WeldType::Butt);
    assert_eq!(state.panel.groove_name(), "v", "as a new weld opens");
    d.inputs[0].items = corners.map(top).to_vec();
    let mut shown = |k: usize, by_hand: Option<usize>| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        show_row(state, k);
        for _ in 0..3 {
            follow_picks(&mut app, &mut d);
        }
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        assert!(state.mixed.rows.len() == 2 && state.panel.groove_read, "{:?}", state.why);
        let read = state.panel.groove_name();
        state.panel.groove = by_hand.unwrap_or(state.panel.groove);
        read
    };
    let v = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == "v");
    assert_eq!([shown(0, v), shown(1, None), shown(0, None)], ["square", "square", "v"]);
}

/// B26-U1, U5, U7: tacks at points in the panel: with the joint alone picked it says what to click; a
/// point clicked keeps the type and gives its tack; while tacks are ticked to skip, a click on the
/// picked edge leaves it picked.
#[test]
fn tacks_at_points_are_made_in_the_panel_and_ticking_one_keeps_the_picks() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let joint = tee(&mut app, 0);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Tack);
    state.panel.tack_mode = 2;
    d.inputs[0].items = joint.clone();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.why.as_deref(), Some(NO_TACK_POINT));
    // the middle of the web's foot on its +x side
    d.inputs[0].items.push(Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(4.0, 0.0, 0.0) });
    collect_for_type(&mut d);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!((state.panel.weld_type, state.why.as_deref()), (WeldType::Tack, None));
    assert_eq!(state.preview.0.lock().unwrap().beads.len(), 1);
    state.panel.skipping = true;
    let picked = d.inputs[0].items.clone();
    app.dialog = Some(d);
    assert!(ticking(&app));
    // (Size up to armed: the next click is its target)
    let arm = |app: &mut SolveApp, size_from: Option<usize>| {
        let Some(Kind::Weld(state)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
        state.size_from = size_from;
    };
    arm(&mut app, Some(2));
    assert!(!ticking(&app));
    arm(&mut app, None);
    let hit = crate::viewport::Hit::Vertex { body: String::new(), point: cad_values::Vec3::new(4.0, 0.0, 0.0) };
    crate::viewport::dialog_pick(&mut app, &hit, joint[0].clone());
    assert_eq!(app.dialog.as_ref().unwrap().inputs[0].items, picked);
}

/// W622b: a stem's front foot is welded; the ghost bead at its end foot shows the corner between them, and Done draws
/// just that: the bead does not grow.
#[test]
fn the_ghost_bead_has_the_corner_to_the_weld_before_it_w622b() {
    let mut h = crate::scenario::Harness::new();
    let cube = |name: &str, size: [i32; 3], corner: [i32; 3]| json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
    h.app.run("solid.box", cube("Plate", [200, 100, 10], [-100, -50, -10])).unwrap();
    h.app.run("solid.box", cube("Stem", [100, 8, 40], [-50, -4, 0])).unwrap();
    let foot = |app: &SolveApp, p: [f64; 3]| {
        let world = app.session.world_state().unwrap();
        world.body("Stem").unwrap().body.nearest_edge(p.into(), 1e-6).unwrap().unwrap().0
    };
    let (front, end) = ([0.0, -4.0, 0.0], [50.0, 0.0, 0.0]);
    let line = json!([{"body":"Stem","index":foot(&h.app, front),"edge":front}]);
    h.app.run("weld.create", json!({"weld_type":"fillet","face":"flat","size":{"a":5},"picks":{"line":line}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    let pick = Sel::Edge { body: "Stem".into(), index: foot(&h.app, end), point: cad_values::Vec3::new(end[0], end[1], end[2]) };
    under_a_press(&mut h, false, |d| d.inputs[0].items = vec![pick]);
    h.frames_after_preview(3);
    let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
    let Kind::Weld(state) = &d.kind else { panic!() };
    let ghost: f64 = state.preview.0.lock().unwrap().beads.iter().map(|b| b.body.volume_at(1e-6).unwrap()).sum();
    let asked = request(d).unwrap();
    let alone: f64 = h.app.session.weld_preview(&asked).unwrap().iter().map(|b| b.volume_at(1e-6).unwrap()).sum();
    assert!(ghost > 1.05 * alone, "{ghost} with the corner, {alone} without");
    let id = h.app.run("weld.create", asked).unwrap()["id"].as_u64().unwrap();
    let session = &h.app.session;
    let shown = session.with_weld_beads(session.world_state().unwrap());
    let drawn: f64 = shown.bodies.iter().filter(|b| session.weld_of_body(&b.name) == Some(id)).map(|b| b.body.volume_at(1e-6).unwrap()).sum();
    assert!((ghost - drawn).abs() < 1e-3 * drawn, "{ghost} shown, {drawn} drawn");
}

/// `change` made to the open panel while the pointer is held down, by a handle dragged or by a click that picks: one
/// step of the panel's own Undo.
fn under_a_press(h: &mut crate::scenario::Harness, dragged: bool, change: impl FnOnce(&mut Dialog)) {
    let ctx = h.ctx.clone();
    crate::dialog_drag_undo::track(&mut h.app, &ctx, true, true, false);
    let d = h.app.dialog.as_mut().expect("the Weld panel");
    change(d);
    if !dragged {
        d.drag_undo.picked();
    }
    crate::dialog_drag_undo::track(&mut h.app, &ctx, false, dragged, dragged);
    crate::dialog_drag_undo::track(&mut h.app, &ctx, false, false, false);
}

/// W594: Ctrl+Z after a joint picked and its throat dragged from 3 to 6 takes the ghost bead back with the box, then
/// with the pick, and Ctrl+Y brings each again.
#[test]
fn undo_takes_the_ghost_bead_back_with_the_box_and_the_pick_w594() {
    let mut h = crate::scenario::Harness::new();
    let picks = tee(&mut h.app, 0);
    h.app.start("weld.create");
    h.frames(2);
    let seen = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        let ghost: f64 = state.preview.0.lock().unwrap().beads.iter().map(|b| b.body.volume_at(1e-6).unwrap_or(0.0)).sum();
        (state.panel.size.a.parse::<f64>().unwrap(), d.inputs[0].items.len(), ghost)
    };
    let empty = seen(&h);
    under_a_press(&mut h, false, |d| d.inputs[0].items = picks);
    h.frames_after_preview(3);
    let thin = seen(&h);
    under_a_press(&mut h, true, |d| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.a = "6".into();
    });
    h.frames_after_preview(3);
    let thick = seen(&h);
    assert_eq!((empty, thin.0, thin.1, thick.0, thick.1), ((3.0, 0, 0.0), 3.0, 1, 6.0, 1));
    assert!(thin.2 > 0.0 && thick.2 > 2.0 * thin.2, "{thin:?} {thick:?}");
    for (key, want) in [("Z", thin), ("Z", empty), ("Y", thin), ("Y", thick)] {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.frames_after_preview(3);
        let now = seen(&h);
        assert!((now.0, now.1) == (want.0, want.1) && (now.2 - want.2).abs() <= 1e-3 * want.2, "Ctrl+{key}: {now:?}, not {want:?}");
    }
}

/// W594: Ctrl+Z twice and Ctrl+Y while the bead of a6 is still being built, on a slow weld: no other build starts
/// beside it, and once it has ended the bead of the values put back last, a5, is built.
#[test]
fn quick_undos_wait_for_the_build_that_runs_w594() {
    let mut h = crate::scenario::Harness::new();
    let picks = tee(&mut h.app, 0);
    h.app.start("weld.create");
    h.frames(2);
    // the throat, the request being built and the ghost's volume
    let seen = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        let ghost: f64 = state.preview.0.lock().unwrap().beads.iter().map(|b| b.body.volume_at(1e-6).unwrap_or(0.0)).sum();
        (state.panel.size.a.parse::<f64>().unwrap(), state.jobs.build.as_ref().map(|build| build.0.clone()), ghost)
    };
    under_a_press(&mut h, false, |d| d.inputs[0].items = picks);
    h.frames_after_preview(3);
    let mut ghosts = Vec::new();
    for a in ["5", "6"] {
        under_a_press(&mut h, true, |d| {
            let Kind::Weld(state) = &mut d.kind else { panic!() };
            state.panel.size.a = a.into();
        });
        h.frames_after_preview(3);
        ghosts.push(seen(&h).2);
    }
    assert!(ghosts[0] > 0.0 && ghosts[1] > 1.2 * ghosts[0], "{ghosts:?}");

    // (the test holds the build's slot, as the thread that builds does)
    let slow: Slot<Built> = Slot::default();
    let Kind::Weld(state) = &mut h.app.dialog.as_mut().expect("the Weld panel").kind else { panic!() };
    state.jobs.build = Some(("slow".into(), slow.clone()));
    for (key, a) in [("Z", 5.0), ("Z", 3.0), ("Y", 5.0)] {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.frames_after_preview(3);
        assert_eq!(seen(&h), (a, Some("slow".to_owned()), ghosts[1]), "Ctrl+{key}");
    }
    drop(slow);
    h.frames_after_preview(4);
    let (a, building, ghost) = seen(&h);
    assert!((a, building) == (5.0, None) && (ghost - ghosts[0]).abs() <= 1e-3 * ghosts[0], "{ghost}, not {}", ghosts[0]);
}

/// W594: a second joint picked while the first one's welds, type and sheets are still being read, on a slow model. The
/// panel takes those answers itself, so the state Undo puts back waits for ones that never come; it reads them
/// again, and Done places the first joint's weld.
#[test]
fn undo_to_picks_still_being_read_reads_them_again_w594() {
    let mut h = crate::scenario::Harness::new();
    let (first, second) = (tee(&mut h.app, 0), tee(&mut h.app, 1));
    h.app.start("weld.create");
    h.frames(2);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = first;
    h.frames_after_preview(3);
    let reading = |d: &mut Dialog, on: bool| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.jobs.split = on.then(|| (state.mixed.from.clone(), Slot::default()));
        state.jobs.tell = on.then(|| (state.told_from.clone(), Slot::default()));
        state.jobs.sheets = on.then(Slot::default);
    };
    reading(h.app.dialog.as_mut().expect("the Weld panel"), true);
    under_a_press(&mut h, false, |d| {
        reading(d, false);
        d.inputs[0].items.extend(second);
    });
    h.frames_after_preview(3);
    assert_eq!(h.app.dialog.as_ref().expect("the Weld panel").inputs[0].items.len(), 2);
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(h.app.dialog.as_ref().expect("the Weld panel").inputs[0].items.len(), 1);
    let at = crate::scenario::rect_of("dialog:ok").expect("Done").center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.dialog.is_none(), "Done waits no more");
    assert_eq!(h.app.session.doc.welds.len(), 1);
}

/// B26-U2: a seam's start and its end clicked on the top sheet are two places on its face, both sent;
/// the end near the sheet's edge is no pick of that edge.
#[test]
fn a_seam_s_start_and_end_are_two_clicks_on_one_face() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    for (name, z) in [("Low", 0), ("High", 2)] {
        app.run("solid.box", json!({"length":100,"width":40,"height":2,"corner":[0,0,z],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let place = |x: f64| {
        let (body, p) = (&world.body("High").unwrap().body, [x, 20.0, 4.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, 0.0, 1.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: "High".into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Seam);
    collect_for_type(&mut d);
    assert_ne!(d.inputs[0].accept & crate::selection::EDGES, 0, "an edge may name the seam");
    d.inputs[0].toggle(vec![place(20.0)]);
    collect_for_type(&mut d);
    assert_ne!(d.inputs[0].accept & crate::selection::EDGES, 0, "a seam only proposed: a fillet's foot edge may follow");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.type_chosen = true;
    collect_for_type(&mut d);
    assert_eq!(d.inputs[0].accept & crate::selection::EDGES, 0);
    d.inputs[0].toggle(vec![place(60.0)]);
    collect_for_type(&mut d);
    follow_picks(&mut app, &mut d);
    let sent = request(&d).unwrap();
    assert_eq!(
        (&sent["weld_type"], &sent["picks"]["line"][0]["face"][0], &sent["picks"]["line"][1]["face"][0]),
        (&json!("seam"), &json!(20.0), &json!(60.0))
    );
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.why, None);
    assert!(!state.preview.0.lock().unwrap().beads.is_empty());
}

/// W501: a bracket's flat front on two feet, clicked at each: two picks of the one face, both sent; a click
/// at a foot picked already takes that one out. The plate clicked with it, and again near the other foot, is
/// taken out (W516).
#[test]
fn a_front_s_two_feet_are_two_clicks_on_one_face_w501() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let mut solid = |size: [i32; 3], corner: [i32; 3], operation: &str, name: &str| {
        let [length, width, height] = size;
        let mut p = json!({"length":length,"width":width,"height":height,"corner":corner,"operation":operation});
        if operation == "new" {
            p["body_name"] = json!(name);
        }
        app.run("solid.box", p).unwrap();
    };
    solid([200, 120, 10], [-40, -60, -10], "new", "Plate");
    solid([120, 8, 50], [0, 0, 0], "new", "Bracket");
    solid([40, 10, 20], [40, -1, 0], "cut", "");
    let world = app.session.world_state().unwrap();
    let front = |x: f64| {
        let (body, p) = (&world.body("Bracket").unwrap().body, [x, 0.0, 40.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, -1.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: "Bracket".into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Fillet);
    collect_for_type(&mut d);
    let picked = |d: &Dialog| -> Vec<f64> {
        d.inputs[0].items.iter().map(|sel| if let Sel::Face { point, .. } = sel { point.x } else { panic!("{sel:?}") }).collect()
    };
    for (x, want) in [(20.0, vec![20.0]), (110.0, vec![20.0, 110.0]), (30.0, vec![110.0])] {
        d.pick(&app.session, front(x));
        collect_for_type(&mut d);
        assert_eq!(picked(&d), want, "after the click at {x}");
        assert_eq!(request(&d).unwrap()["picks"]["line"].as_array().map(Vec::len), Some(want.len()));
    }
    let floor = |x: f64| {
        let (body, p) = (&world.body("Plate").unwrap().body, [x, -10.0, 0.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, 0.0, 1.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: "Plate".into(), index, point: p.into() }
    };
    for (x, want) in [(100.0, vec![110.0, 100.0]), (20.0, vec![110.0])] {
        d.pick(&app.session, floor(x));
        collect_for_type(&mut d);
        assert_eq!(picked(&d), want, "after the plate's click at {x}");
    }
}

/// W512: a fillet on a bracket's two feet, both clicked, is a row each; with All around it is one weld, and a row
/// each again without. One Done makes all or none: with the second row's size refused, the first is not made
/// either, both stay to make, and the refusal names W2; put right, Done makes the two, not the first twice.
#[test]
fn two_feet_are_a_row_each_and_one_done_makes_all_or_none_w512() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    app.run("solid.box", json!({"length":200,"width":120,"height":10,"corner":[-40,-60,-10],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":120,"width":8,"height":50,"corner":[0,0,0],"operation":"new","body_name":"Bracket"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":10,"height":20,"corner":[40,-1,0],"operation":"cut"})).unwrap();
    let world = app.session.world_state().unwrap();
    let front = |x: f64| {
        let (body, p) = (&world.body("Bracket").unwrap().body, [x, 0.0, 10.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, -1.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: "Bracket".into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Fillet);
    d.inputs[0].items = vec![front(20.0), front(110.0)];
    let rows = |app: &mut SolveApp, d: &mut Dialog, around: bool| -> Vec<Vec<usize>> {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.all_around = around;
        follow_picks(app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        state.mixed.rows.iter().map(|row| row.0.clone()).collect()
    };
    assert_eq!(rows(&mut app, &mut d, false), [[0], [1]]);
    assert!(rows(&mut app, &mut d, true).is_empty(), "one weld all around");
    assert_eq!(rows(&mut app, &mut d, false), [[0], [1]]);

    let steps = app.session.undo.len();
    let size = |d: &mut Dialog, value: Option<&str>| -> String {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        // (the row shown has its settings in the panel)
        let panel = if state.mixed.at == 1 { &mut state.panel } else { &mut state.mixed.rows[1].1 };
        let by_leg = panel.size_by_leg;
        let size = if by_leg { &mut panel.size.z } else { &mut panel.size.a };
        match value {
            Some(value) => std::mem::replace(size, value.to_owned()),
            None => size.clone(),
        }
    };
    let good = size(&mut d, Some("no_such_size"));
    assert!(event(&mut app, &mut d, WeldPanelEvent::Done), "the panel stays open");
    assert!(app.session.doc.welds.is_empty(), "none made");
    assert_eq!((app.session.undo.len(), app.session.redo.len()), (steps, 0));
    assert!(d.error.as_deref().is_some_and(|why| why.starts_with("W2 ")), "{:?}", d.error);
    assert_eq!(rows(&mut app, &mut d, false), [[0], [1]]);
    size(&mut d, Some(&good));
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
    assert_eq!(app.session.doc.welds.len(), 2);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.welds.is_empty(), "one undo takes back both");
}

/// W524: a fillet on a bracket's two feet and one on a post, 8 typed for the post's: All around on either changes
/// no other row. On the first foot it makes the two feet one weld, the post's stays 8 and not all around; on the
/// post it leaves the feet as they are. The row shown stays shown, and a second post clicked keeps every row's.
#[test]
fn a_tick_on_one_row_leaves_the_other_rows_as_they_are_w524() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    app.run("solid.box", json!({"length":200,"width":120,"height":10,"corner":[-40,-60,-10],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":120,"width":8,"height":50,"corner":[0,0,0],"operation":"new","body_name":"Bracket"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":10,"height":20,"corner":[40,-1,0],"operation":"cut"})).unwrap();
    for (name, y) in [("Post", -50), ("Second", 40)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":50,"corner":[140,y,0],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let front = |name: &str, p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let level = |f: usize| body.face_square_level(f, [0.0, -1.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Fillet);
    d.inputs[0].items = vec![front("Bracket", [20.0, 0.0, 10.0]), front("Bracket", [110.0, 0.0, 10.0]), front("Post", [145.0, -50.0, 10.0])];
    follow_picks(&mut app, &mut d);
    // row `k` shown and changed; then the row shown, and the picks, throat and All around of each
    let change = |app: &mut SolveApp, d: &mut Dialog, k: usize, with: &dyn Fn(&mut WeldPanelState)| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        show_row(state, k);
        with(&mut state.panel);
        follow_picks(app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        let of = |(n, row): (usize, &(Vec<usize>, WeldPanelState))| {
            let panel = if n == state.mixed.at { &state.panel } else { &row.1 };
            (row.0.clone(), panel.size.a == "8", panel.all_around)
        };
        (state.mixed.at, state.mixed.rows.iter().enumerate().map(of).collect::<Vec<_>>())
    };
    let around = |on: bool| move |p: &mut WeldPanelState| p.all_around = on;
    let typed = |p: &mut WeldPanelState| p.size.a = "8".into();
    let apart = vec![(vec![0], false, false), (vec![1], false, false), (vec![2], true, false)];
    assert_eq!(change(&mut app, &mut d, 2, &typed), (2, apart.clone()));
    assert_eq!(change(&mut app, &mut d, 0, &around(true)), (0, vec![(vec![0, 1], false, true), (vec![2], true, false)]));
    assert_eq!(change(&mut app, &mut d, 0, &around(false)), (0, apart));
    let post = vec![(vec![0], false, false), (vec![1], false, false), (vec![2], true, true)];
    assert_eq!(change(&mut app, &mut d, 2, &around(true)), (2, post.clone()));
    // (the new row starts as the row shown, here the first foot's)
    assert_eq!(change(&mut app, &mut d, 0, &|_| ()), (0, post.clone()));
    d.inputs[0].items.push(front("Second", [145.0, 40.0, 10.0]));
    assert_eq!(change(&mut app, &mut d, 0, &|_| ()), (0, [post, vec![(vec![3], false, false)]].concat()));
    // the second foot set to tacks by hand is no part of the first one's All around, whatever is clicked next
    change(&mut app, &mut d, 1, &|p| p.pick_type(WeldType::Tack));
    change(&mut app, &mut d, 0, &around(true));
    d.inputs[0].items.pop();
    let apart = vec![(vec![0], false, true), (vec![1], false, false), (vec![2], true, true)];
    assert_eq!(change(&mut app, &mut d, 0, &|_| ()), (0, apart));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.mixed.rows[1].1.weld_type, WeldType::Tack);
}

/// W633: All around on the first of a bracket's two feet makes both one weld, set as the first. The 8 typed for the
/// second is gone, which the panel says until they are two again. A 4 the panel had set itself for a sheet is no loss.
#[test]
fn a_size_typed_for_the_other_foot_is_told_gone_by_all_around_w632() {
    let mut app = app();
    app.run("solid.box", json!({"length":200,"width":120,"height":10,"corner":[-40,-60,-10],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":120,"width":8,"height":50,"corner":[0,0,0],"operation":"new","body_name":"Bracket"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":10,"height":20,"corner":[40,-1,0],"operation":"cut"})).unwrap();
    let world = app.session.world_state().unwrap();
    let front = |x: f64| {
        let (body, p) = (&world.body("Bracket").unwrap().body, [x, 0.0, 10.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, -1.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: "Bracket".into(), index, point: p.into() }
    };
    for (size, typed) in [("8", true), ("4", false)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(crate::weld_panel::WeldType::Fillet);
        d.inputs[0].items = vec![front(20.0), front(110.0)];
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        show_row(state, 1);
        (state.panel.size_by_leg, state.panel.size.a) = (false, size.into());
        state.sizes_set.push(["4".into(), "5.66".into()]);
        show_row(state, 0);
        let mut told = |around: bool| -> (usize, String) {
            let Kind::Weld(state) = &mut d.kind else { panic!() };
            state.panel.all_around = around;
            follow_picks(&mut app, &mut d);
            let Kind::Weld(state) = &d.kind else { panic!() };
            let said = state.panel.notices.iter().filter(|notice| notice.message == "ui.weld.notice.rows_joined");
            (state.mixed.rows.len(), said.filter_map(|notice| notice.text.clone()).collect())
        };
        let (rows, said) = told(true);
        assert_eq!((rows, said.contains("W1") && said.contains("W2")), (0, typed), "{size}: {said}");
        assert_eq!(told(false), (2, String::new()), "{size}, two welds again");
    }
}

/// A fillet on each of two posts on a plate, by the front of each: a row each, throat 5 typed for the first, 8 for
/// the second, the first shown. With it the second post's right side.
fn two_posts_typed(app: &mut SolveApp) -> (Dialog, Sel) {
    app.run("solid.box", json!({"length":200,"width":60,"height":10,"corner":[-40,-30,-10],"operation":"new","body_name":"Plate"})).unwrap();
    for (name, x) in [("One", 0), ("Two", 100)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":50,"corner":[x,0,0],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let face = |name: &str, out: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let level = |f: usize| body.face_square_level(f, out.into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(crate::weld_panel::WeldType::Fillet);
    let front = [0.0, -1.0, 0.0];
    d.inputs[0].items = vec![face("One", front, [5.0, 0.0, 10.0]), face("Two", front, [105.0, 0.0, 10.0])];
    follow_picks(app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    show_row(state, 1);
    state.panel.size.a = "8".into();
    show_row(state, 0);
    state.panel.size.a = "5".into();
    (d, face("Two", [1.0, 0.0, 0.0], [110.0, 5.0, 10.0]))
}

/// W111: fillets on webs of 2 and of 4 mm clicked together: each row opens at its own web's thickness (2 / root 2 = 1.41, 4 / root 2
/// = 2.83), the second without ever being shown. A 5 typed for the first is the first's alone, also with the second shown and left again.
#[test]
fn every_fillet_row_opens_at_its_own_sheet_w111() {
    let mut app = app();
    app.run("solid.box", json!({"length":240,"width":60,"height":10,"corner":[-40,-30,-10],"operation":"new","body_name":"Plate"})).unwrap();
    for (name, x, t) in [("Thin", 0, 2), ("Thick", 100, 4)] {
        app.run("solid.box", json!({"length":60,"width":t,"height":50,"corner":[x,0,0],"operation":"new","body_name":name})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let front = |name: &str, x: f64| {
        let (body, p) = (&world.body(name).unwrap().body, [x, 0.0, 10.0]);
        let level = |f: usize| body.face_square_level(f, [0.0, -1.0, 0.0].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(crate::weld_panel::WeldType::Fillet);
    d.inputs[0].items = vec![front("Thin", 30.0), front("Thick", 130.0)];
    // row `k` shown, then the throat of the first row and of the second
    let throats = |app: &mut SolveApp, d: &mut Dialog, k: usize| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        show_row(state, k);
        follow_picks(app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        let of = |n: usize| if n == state.mixed.at { state.panel.size.a.clone() } else { state.mixed.rows[n].1.size.a.clone() };
        [of(0), of(1)]
    };
    assert_eq!(throats(&mut app, &mut d, 0), ["1.41", "2.83"]);
    let mut typed = d.clone();
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
    let made: Vec<f64> = app.session.doc.welds.iter().map(|w| w.settings.size["a"]).collect();
    assert_eq!(made, [1.41, 2.83]);

    let Kind::Weld(state) = &mut typed.kind else { panic!() };
    state.panel.size.a = "5".into();
    assert_eq!(throats(&mut app, &mut typed, 1), ["5", "2.83"]);
    assert_eq!(throats(&mut app, &mut typed, 0), ["5", "2.83"]);
}

/// W524: the shown post's click taken out: the weld left is the other post's, with its own 8, not the 5 shown.
#[test]
fn the_weld_left_after_a_click_is_taken_out_keeps_its_own_size_w524() {
    let mut app = app();
    let (mut d, _) = two_posts_typed(&mut app);
    d.inputs[0].items.remove(0);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.mixed.rows.len(), state.panel.size.a.as_str()), (0, "8"));
}

/// W524: a second side of the second post clicked, and taken out again: its row keeps the 8 typed for it, the
/// first the 5. Set to tacks by hand, that row stays tacks with the second side clicked, the first a fillet, and it
/// stays the row shown.
#[test]
fn a_second_pick_on_a_joint_keeps_its_row_s_size_w524() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let (mut d, side) = two_posts_typed(&mut app);
    let read = |app: &mut SolveApp, d: &mut Dialog| {
        follow_picks(app, d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.mixed.at, state.panel.size.a.as_str()), (0, "5"));
        let second = &state.mixed.rows[1];
        (state.mixed.rows.len(), second.0.clone(), second.1.weld_type, second.1.size.a.clone())
    };
    d.inputs[0].items.push(side.clone());
    assert_eq!(read(&mut app, &mut d), (2, vec![1, 2], WeldType::Fillet, "8".into()));
    d.inputs[0].items.pop();
    assert_eq!(read(&mut app, &mut d), (2, vec![1], WeldType::Fillet, "8".into()));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    show_row(state, 1);
    state.panel.pick_type(WeldType::Tack);
    follow_picks(&mut app, &mut d);
    d.inputs[0].items.push(side);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.mixed.at, state.panel.weld_type, state.mixed.rows.len()), (1, WeldType::Tack, 2));
    assert_eq!((&state.mixed.rows[1].0, state.mixed.rows[0].1.weld_type), (&vec![1, 2], WeldType::Fillet));
}

/// W524: a pick that makes two rows one weld: the row shown keeps its settings, here the second's 8, and the panel
/// says that the first's are gone; not where both are set alike, nor any longer once the picks change.
#[test]
fn rows_made_one_weld_say_whose_settings_are_gone_w524() {
    let mut app = app();
    let (mut d, _) = two_posts_typed(&mut app);
    let items = d.inputs[0].items.clone();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    show_row(state, 1);
    let both: Split = (vec![("fillet", vec![0, 1])], Vec::new(), Vec::new());
    let mut alike = state.clone();
    alike.mixed.rows[0].1 = alike.panel.clone();
    assert!(take_split(&mut alike, both.clone(), &items).is_empty());
    let joined = take_split(state, both, &items);
    assert_eq!((joined.as_slice(), state.panel.size.a.as_str()), (&[[1, 0]][..], "8"));
    tell_joined(&app, state, &joined);
    let told = |state: &WeldDialog| state.panel.notices.iter().filter_map(|notice| notice.text.clone()).collect::<Vec<_>>().join(" ");
    assert!(told(state).contains("W1") && told(state).contains("W2"), "{}", told(state));
    // (on a row not shown too)
    state.mixed.rows = vec![(vec![0], state.panel.clone()), (vec![1], state.panel.clone())];
    tell_joined(&app, state, &[]);
    assert_eq!(told(state), "");
    assert!(state.mixed.rows.iter().flat_map(|row| &row.1.notices).all(|notice| notice.message != "ui.weld.notice.rows_joined"));
}

/// W528: a sketch line picked is listed by its kind, number and sketch; it read "l1", its id.
#[test]
fn a_sketch_line_is_listed_by_name_w528() {
    let mut app = app();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let made = app.run("sketch.line", json!({"points":[[0.0, 0.0], [80.0, 0.0]]})).unwrap();
    let id = made["curves"][0].as_str().unwrap().to_owned();
    app.run("sketch.finish", json!({})).unwrap();
    let wanted = format!("Line {} · {}", id.trim_start_matches(|c: char| !c.is_ascii_digit()), app.session.doc.feature(sketch).unwrap().name);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch, id }];
    rows(&mut app, &mut d, &mut Unpick(None));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(*state.panel.pick_list(), [wanted]);
}

/// W528: the panel opened on a saved weld is titled Edit Weld, a new weld's is not.
#[test]
fn the_panel_on_a_saved_weld_is_titled_edit_weld_w528() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    let id = tee_weld(&mut h.app, 0);
    h.app.start("weld.create");
    h.frames(2);
    assert!(h.widgets("Edit Weld").is_empty(), "a new weld");
    edit(&mut h.app, id);
    h.frames(2);
    assert!(!h.widgets("Edit Weld").is_empty(), "the saved weld's panel");
}

/// B27-U5: two lines of a sketch that do not meet, clicked one after the other: a fillet for each, both
/// made at one Done; a third line on from the first's end belongs to the first's weld.
#[test]
fn sketch_lines_apart_are_a_weld_each() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let mut line = |from: [f64; 2], to: [f64; 2]| {
        let made = app.run("sketch.line", json!({"points":[from, to]})).unwrap();
        Sel::ExternalSketchCurve { sketch, id: made["curves"][0].as_str().unwrap().to_owned() }
    };
    let items = [line([0.0, 0.0], [80.0, 0.0]), line([0.0, 60.0], [80.0, 60.0]), line([80.0, 0.0], [80.0, 40.0])];
    app.run("sketch.finish", json!({})).unwrap();
    for (count, listed) in [(3, vec![vec![0, 2], vec![1]]), (2, vec![vec![0], vec![1]])] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items[..count].to_vec();
        collect_for_type(&mut d);
        follow_picks(&mut app, &mut d);
        let sent = request(&d).unwrap()["path"]["curves"].as_array().map(Vec::len);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(state.mixed.rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>(), listed);
        assert!(state.mixed.rows.iter().all(|row| row.1.weld_type == WeldType::Fillet));
        assert_eq!((sent, &state.why), (Some(listed[0].len()), &None), "the row shown alone is previewed");
        if count == 2 {
            assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
        }
    }
    let welds = &app.session.doc.welds;
    let curves: Vec<usize> = welds.iter().filter_map(|w| w.settings.path.as_ref()).map(|path| path.curves.len()).collect();
    assert_eq!(curves, [1, 1], "a weld for each line");
    assert!(welds.iter().all(|w| w.symbol.is_some()), "each with its symbol");
}

/// W37: Stud chosen after the clicks makes them one weld with a collar at each: two places on one
/// plate, and a T's faces, a point and a far plate, listed as two welds before. Spot chosen then
/// reads the same clicks as a panel does that had Spot chosen before them.
#[test]
fn stud_chosen_after_the_clicks_is_one_weld_and_spot_then_splits_them_afresh() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":[200,-20,-8],"operation":"new","body_name":"Far"})).unwrap();
    let world = app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: cad_values::Vec3::new(p[0], p[1], p[2]) }
    };
    let up = [0.0, 0.0, 1.0];
    let on_far = vec![face("Far", up, [210.0, 0.0, 0.0]), face("Far", up, [230.0, 0.0, 0.0])];
    let mixed = vec![
        face("Base", up, [15.0, 0.0, 0.0]),
        face("Web", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0]),
        Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(-20.0, 10.0, 0.0) },
        face("Far", up, [220.0, 0.0, 0.0]),
    ];
    let choose = |app: &mut SolveApp, d: &mut Dialog, kind: WeldType| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        follow_picks(app, d);
    };
    // the type shown, each listed weld's picks and type, the picks left out, the picks sent
    let read = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        let rows: Vec<_> = state.mixed.rows.iter().map(|row| (row.0.clone(), row.1.weld_type)).collect();
        (state.panel.weld_type, rows, state.mixed.left.clone(), request(d).unwrap()["picks"].clone())
    };
    for (items, listed) in [(on_far, 0), (mixed, 2)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items.clone();
        follow_picks(&mut app, &mut d);
        assert_eq!(read(&d).1.len(), listed);
        choose(&mut app, &mut d, WeldType::Stud);
        let (shown, rows, left, _) = read(&d);
        assert!(shown == WeldType::Stud && rows.is_empty() && left.is_empty(), "one stud weld");
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(state.preview.0.lock().unwrap().beads.len(), items.len(), "a collar at each click: {:?}", state.why);
        choose(&mut app, &mut d, WeldType::Spot);
        assert!(d.inputs[0].items == items, "the clicks stay, in their order");

        let mut fresh = Dialog::for_command(&app, "weld.create").unwrap();
        choose(&mut app, &mut fresh, WeldType::Spot);
        fresh.inputs[0].items = items;
        follow_picks(&mut app, &mut fresh);
        assert!(read(&d) == read(&fresh), "as with Spot chosen first");
    }
}

#[test]
fn another_spot_on_a_face_picked_before_tells_no_type_again() {
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let spot = |index: usize, x: f64| Sel::Face { body: "Top".into(), index, point: at(x) };
    let one = tell_key(&[spot(1, 0.0)]);
    assert_eq!(tell_key(&[spot(1, 0.0), spot(1, 20.0), spot(1, 40.0)]), one, "more spots on the same face");
    assert_ne!(tell_key(&[spot(1, 0.0), spot(4, 20.0)]), one, "a second face of the part may be an inside corner");
    assert_ne!(tell_key(&[spot(1, 5.0)]), one, "the first point says which part lies near");
}

#[test]
fn weld_new_bead_preserves_settings_and_cancel_does_not_run() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "6 mm".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.panel.number, "W2");
    assert_eq!(state.panel.size.a, "6 mm");
    assert_eq!(app.session.doc.welds.len(), 1);
    assert!(app.session.doc.welds[0].symbol.is_some(), "the engine builds the symbol after evaluating 6 mm");
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Cancel));
    assert_eq!(app.session.doc.welds.len(), 1);
}

/// W61: a personal preset keeps the panel's weld by name without its place, and fills in a panel in its
/// type, whose picks stay; the starred ones are listed first; rows that cannot be read are left out, one with
/// settings of a newer version is kept and refused.
#[test]
fn weld_presets_keep_the_settings_and_fill_in_the_panel() {
    fn panel(d: &mut Dialog) -> &mut WeldPanelState {
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        &mut state.panel
    }
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let p = panel(&mut d);
    (p.size.a, p.wps) = ("5".into(), "WPS-1".into());
    (p.extent, p.extent_start, p.extent_length) = (true, "5".into(), "20".into());
    presets::save(&mut app, &d, " Frame ").unwrap();
    assert_eq!(presets::save(&mut app, &d, "FRAME"), Err("hole_presets.name_exists"));
    assert_eq!(presets::save(&mut app, &d, "★ Frame"), Err("hole_presets.invalid_name"));
    let stored = json!(app.preferences.weld_presets);
    let settings = &stored[0]["settings"];
    assert_eq!((&stored[0]["name"], &settings["size"]["a"], &settings["wps"]), (&json!("Frame"), &json!(5.0), &json!("WPS-1")));
    assert_eq!((&settings["picks"], settings.get("extent")), (&json!({}), None));
    assert!(!presets::modified(&app, &mut d, "Frame"));
    panel(&mut d).size.a = "6".into();
    assert!(presets::modified(&app, &mut d, "Frame"));

    // chosen in a panel on another joint: its picks stay, the clicks keep the type, and it welds at a5
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 1);
    follow_picks(&mut app, &mut d);
    panel(&mut d).pick_type(WeldType::Tack);
    presets::choose(&app, &mut d, "Frame").unwrap();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.type_chosen && state.why.is_none(), "{:?}", state.why);
    assert_eq!((state.panel.weld_type, state.panel.size.a.as_str(), state.panel.extent), (WeldType::Fillet, "5", false));
    assert!(!presets::modified(&app, &mut d, "Frame"));
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let made = &app.session.doc.welds[0].settings;
    assert_eq!((made.size["a"], made.picks["line"][0].body.as_deref()), (5.0, Some("Web1")));

    // on an edited weld with a pre-heat, a preset without one says so: left unsaid, the weld would keep it
    let mut d = opened_on(&app, app.session.doc.welds[0].id).unwrap();
    let hot = solidcraft_engine::doc::weld::WeldTreatment { preheat: Some("100".into()), ..Default::default() };
    panel(&mut d).set_treatment(Some(&hot));
    presets::choose(&app, &mut d, "Frame").unwrap();
    panel(&mut d).editing = true; // (each frame sets it)
    assert_eq!(request(&d).unwrap().get("treatment"), Some(&Value::Null));

    // a floating groove keeps its angle and gap, though it names no sketch
    let row = |name: &str, settings: Value| json!({"name": name, "settings": settings});
    let groove = json!({"weld_type":"butt","size":{"h":1,"t":10},"face":"flat","angle":50.0,"root_gap":2.0,"path":{"sketch":7,"curves":["c1"]}});
    let rows = json!([
        row("Groove", groove), {"name": "Bad"}, null, row("groove", json!({})), row("Newer", json!({"weld_type":"fillet","sparks":3})),
        row("Not a weld", json!({"weld_type":"glue"})),
    ]);
    app.preferences.weld_presets = serde_json::from_value(rows).unwrap();
    presets::star(&mut app.preferences.weld_presets, "Newer");
    let stored = json!(app.preferences.weld_presets);
    let names: Vec<_> = stored.as_array().unwrap().iter().map(|row| row["name"].as_str().unwrap()).collect();
    assert_eq!((names, &stored[0]["settings"]["sparks"]), (vec!["Newer", "Groove", "Not a weld"], &json!(3)));
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    for name in ["Newer", "Not a weld"] {
        assert_eq!(presets::choose(&app, &mut d, name), Err("weld_presets.unsupported"));
        assert_eq!(panel(&mut d).size.a, "3.0", "{name}: nothing filled in");
    }
    presets::choose(&app, &mut d, "Groove").unwrap();
    let p = panel(&mut d);
    assert_eq!((p.weld_type, p.size.t.as_str(), p.float_angle.as_str(), p.root_gap.as_str()), (WeldType::Butt, "10", "50", "2"));
    // no sketch picked yet: no change of the preset, and it is not written over without its angle and thickness
    assert!(!presets::modified(&app, &mut d, "Groove"));
    assert!(presets::overwrite(&mut app, &d, "Groove").is_err());
    assert_eq!(json!(app.preferences.weld_presets), stored);
}

/// H87: depths typed along the joint belong to it, as From/To does: a preset chosen after them keeps them, also one of a
/// weld filled right through, which has no use for them until its penetration is partial again. They were gone, untold.
#[test]
fn a_preset_keeps_the_depths_typed_along_the_joint_h87() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.preferences.weld_presets = serde_json::from_value(json!([
        {"name":"Partial","settings":{"weld_type":"butt","groove":"v","face":"flat","penetration":"partial","size":{"s":4}}},
        {"name":"Full","settings":{"weld_type":"butt","groove":"v","face":"flat","size":{"h":1}}},
    ]))
    .unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let panel = |d: &Dialog| if let Kind::Weld(state) = &d.kind { state.panel.clone() } else { panic!("the Weld panel") };
    let typed = vec![["0".to_owned(), "6".to_owned()], ["60".to_owned(), "3".to_owned()]];
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    state.panel.pick_type(WeldType::Butt);
    (state.panel.partial_penetration, state.panel.depths) = (true, typed.clone());

    presets::choose(&app, &mut d, "Partial").unwrap();
    let p = panel(&d);
    assert_eq!((&p.depths, p.depths_shown(), p.depth_text().as_str()), (&typed, true, "6"), "over the preset's 4");
    presets::choose(&app, &mut d, "Full").unwrap();
    let p = panel(&d);
    assert_eq!((&p.depths, p.depths_shown()), (&typed, false));
    presets::choose(&app, &mut d, "Partial").unwrap();
    assert!(panel(&d).depths == typed && panel(&d).depths_shown());
}

/// AlexanderMech, 24 Dec 2026: a preset of a3 picked by hand is a3 on a 5 mm sheet too, where a remembered a3 of the
/// same size gives way to the sheet.
#[test]
fn a_preset_s_fillet_size_stays_on_a_sheet() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.preferences.remember_dialog_values = true;
    let sheet = [sheet_of_five(&mut app)];
    let a3 = json!({"weld_type":"fillet","face":"flat","size":{"a":3}});
    let id = saved_unplaced(&mut app.session, &a3);
    let mut placed = WeldDialog { placed: vec![id], ..WeldDialog::default() };
    placed.panel.size.a = "3".into();
    last::remember(&mut app, &placed);
    app.preferences.weld_presets = serde_json::from_value(json!([{"name":"Light","settings":a3}])).unwrap();
    for (preset, a) in [(false, "3.54"), (true, "3")] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        last::follow_type(&app, state);
        if preset {
            presets::choose(&app, &mut d, "Light").unwrap();
        }
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        assert!(!last::sheet_size(&app, state, &sheet) && !sheet_fillet_size(&app, state, &sheet), "read at once in tests");
        assert_eq!(state.panel.size.a, a, "preset {preset}");
    }
}

/// Check 4 (24 Dec 2026): a preset saved on a ring on 5 mm sheet keeps neither the ring's All around nor the
/// sheet's size, and reads as unchanged; on a plate it opens at the panel's own 3.0.
#[test]
fn a_preset_leaves_out_what_the_joint_set() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    let sheet = [sheet_of_five(&mut app)];
    let plate = tee(&mut app, 0);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    assert!(!sheet_fillet_size(&app, state, &sheet), "read at once in tests");
    read_closed(state, true);
    assert!(state.panel.size.a == "3.54" && state.panel.all_around);
    presets::save(&mut app, &d, "Ring").unwrap();
    let stored = json!(app.preferences.weld_presets);
    assert_eq!((&stored[0]["settings"]["size"], &stored[0]["settings"]["all_around"]), (&json!({}), &json!(false)));
    assert!(!presets::modified(&app, &mut d, "Ring"));
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    presets::choose(&app, &mut d, "Ring").unwrap();
    assert!(!presets::modified(&app, &mut d, "Ring"));
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    assert!(!sheet_fillet_size(&app, state, &plate), "read at once in tests");
    assert_eq!((state.panel.size.a.as_str(), state.panel.all_around), ("3.0", false));
}

/// W61: a preset is chosen and pinned in the live Weld panel, and lists with its star from then on.
#[test]
fn weld_presets_are_chosen_and_pinned_in_the_panel() {
    let mut h = crate::scenario::Harness::new();
    crate::fonts::setup_bundled_fonts(&h.ctx);
    h.call("ui.resize", json!({"width":1400,"height":1100}));
    for (name, a) in [("Light", "4"), ("Heavy", "8")] {
        let mut d = Dialog::for_command(&h.app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        state.panel.size.a = a.into();
        presets::save(&mut h.app, &d, name).unwrap();
    }
    h.app.start("weld.create");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:section:weld_presets.title"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:weld_presets.preset"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:weld_presets.preset:Heavy"}})).unwrap();
    h.frames(2);
    let Kind::Weld(state) = &h.app.dialog.as_ref().unwrap().kind else { panic!("the Weld panel") };
    assert_eq!(state.panel.size.a, "8");
    h.step(&json!({"click":{"handle":"dialog:weld_presets:star"}})).unwrap();
    h.frames(2);
    let stored = json!(h.app.preferences.weld_presets);
    assert_eq!((&stored[0]["name"], &stored[0]["favourite"]), (&json!("Heavy"), &json!(true)));
    h.step(&json!({"expect":{"shown":"★ Heavy"}})).unwrap();
}

/// N7: a chosen preset is written over with the size typed since, renamed in its prompt and deleted after the second question,
/// each by its button.
#[test]
fn a_weld_preset_is_written_over_renamed_and_deleted_by_its_buttons_n7() {
    let mut h = crate::scenario::Harness::new();
    crate::fonts::setup_bundled_fonts(&h.ctx);
    h.call("ui.resize", json!({"width":1400,"height":1100}));
    let d = Dialog::for_command(&h.app, "weld.create").unwrap();
    presets::save(&mut h.app, &d, "Light").unwrap();
    h.app.start("weld.create");
    h.frames(4);
    let click = |h: &mut crate::scenario::Harness, handle: &str| {
        h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(2);
    };
    click(&mut h, "dialog:section:weld_presets.title");
    h.step(&json!({"click":{"handle":"dialog:weld_presets.preset"}})).unwrap();
    click(&mut h, "dialog:weld_presets.preset:Light");
    let Kind::Weld(state) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the Weld panel") };
    state.panel.size.a = "6".into();
    h.frames(2);
    click(&mut h, "dialog:weld_presets:overwrite");
    let stored = |h: &crate::scenario::Harness| json!(h.app.preferences.weld_presets);
    assert_eq!((&stored(&h)[0]["name"], &stored(&h)[0]["settings"]["size"]["a"]), (&json!("Light"), &json!(6.0)));

    click(&mut h, "dialog:weld_presets:rename");
    let prompt = h.app.dialog.as_mut().unwrap().personal_presets.as_mut().and_then(|own| own.prompt.as_mut()).expect("the name is asked");
    assert_eq!((prompt.name.as_str(), prompt.renaming), ("Light", true));
    prompt.name = "Frame".into();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!((&stored(&h)[0]["name"], stored(&h).as_array().map(Vec::len)), (&json!("Frame"), Some(1)));
    assert!(h.app.dialog.is_some() && h.app.session.doc.welds.is_empty(), "Enter was the prompt's");

    click(&mut h, "dialog:weld_presets:delete");
    assert_eq!(stored(&h).as_array().map(Vec::len), Some(1), "asked again first");
    click(&mut h, "dialog:weld_presets:confirm_delete");
    assert_eq!(stored(&h).as_array().map(Vec::len), Some(0));
}

/// N7: a preset kept in an inch design, a 0.25, is 6.35 mm: it fills in 0.25 there and 6.35 in a design in mm.
#[test]
fn a_weld_preset_kept_in_inches_is_as_long_in_mm_n7() {
    let mut app = app();
    app.run("document.units", json!({ "units": "in" })).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "0.25".into();
    presets::save(&mut app, &d, "Quarter").unwrap();
    let kept = json!(app.preferences.weld_presets)[0]["settings"]["size"]["a"].as_f64().unwrap();
    assert!((kept - 6.35).abs() < 1e-9, "{kept}");
    for (unit, shown) in [("in", 0.25), ("mm", 6.35)] {
        app.run("document.units", json!({ "units": unit })).unwrap();
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        presets::choose(&app, &mut d, "Quarter").unwrap();
        assert!(!presets::modified(&app, &mut d, "Quarter"), "{unit}");
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!((state.panel.size.a.parse::<f64>().unwrap() - shown).abs() < 1e-6, "{unit}: {}", state.panel.size.a);
    }
}

/// A click at a web's foot on a plate 40 wide in front of it for 60 and then 4 for 40.
fn foot_at_a_step(app: &mut SolveApp) -> Vec<Sel> {
    for solid in [
        json!({"length":100,"width":60,"height":12,"corner":[0,-40,-12],"operation":"new","body_name":"Plate"}),
        json!({"length":41,"width":37,"height":14,"corner":[60,-41,-13],"operation":"cut","targets":["Plate"]}),
        json!({"length":100,"width":12,"height":60,"corner":[0,0,0],"operation":"new","body_name":"Web"}),
    ] {
        app.run("solid.box", solid).unwrap();
    }
    let world = app.session.world_state().unwrap();
    let foot = [30.0, 0.0, 0.0];
    let (index, _) = world.body("Web").unwrap().body.nearest_edge(foot.into(), 1e-6).unwrap().unwrap();
    vec![Sel::Edge { body: "Web".into(), index, point: cad_values::Vec3::new(foot[0], foot[1], foot[2]) }]
}

/// That joint, which makes two welds, and a T clicked with it: the T is the third weld, its row says so and its Edit button shows
/// it, and OK makes the three with those numbers.
#[test]
fn a_joint_after_one_at_a_step_has_the_number_it_gets() {
    let mut app = app();
    let mut items = foot_at_a_step(&mut app);
    items.extend(tee(&mut app, 1));
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = items.clone();
    follow_picks(&mut app, &mut d);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!((state.mixed.rows.len(), state.mixed.at), (2, 0));
    state.panel.size.a = "5".into();
    follow_picks(&mut app, &mut d);
    follow_picks(&mut app, &mut d);
    let listed = |app: &SolveApp, d: &mut Dialog| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        list_rows(app, state, &items);
        let rows = state.panel.will_create.iter().map(|row| (row.0.split(' ').next().unwrap_or("").to_owned(), row.1));
        (rows.collect::<Vec<_>>(), row_number(app, state, state.mixed.at))
    };
    let rows = |on: [bool; 3]| ["W1", "W2", "W3"].map(str::to_owned).into_iter().zip(on).collect::<Vec<_>>();
    assert_eq!(listed(&app, &mut d), (rows([true, true, false]), "W1".to_owned()));
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditRow(2)));
    assert_eq!(listed(&app, &mut d), (rows([false, false, true]), "W3".to_owned()));
    assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{:?}", d.error);
    assert_eq!(app.session.doc.welds.iter().map(|w| w.number).collect::<Vec<_>>(), [1, 2, 3]);
}

/// The T clicked first, so that it is the row shown: the joint beside it has a line for each of its two welds before it is ever shown
/// (throats of 5 and 4 / sqrt 2 = 2.83), and the panel is as it was. With a throat of 2 it is one weld, one line.
#[test]
fn a_joint_at_a_step_not_shown_yet_is_counted_as_its_welds() {
    for (throat, want) in [("5", vec![("W1", ""), ("W2", "5 mm"), ("W3", "2.83 mm")]), ("2", vec![("W1", ""), ("W2", "")])] {
        let mut app = app();
        let foot = foot_at_a_step(&mut app);
        let mut items = tee(&mut app, 1);
        items.extend(foot);
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items.clone();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.a = throat.into();
        follow_picks(&mut app, &mut d);
        let before = request(&d).unwrap();
        assert!(!count_rows(&app, &mut d), "read in place here");
        assert_eq!(request(&d).unwrap(), before);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        assert_eq!((state.mixed.rows.len(), state.mixed.at), (2, 0));
        list_rows(&app, state, &items);
        let rows: Vec<&str> = state.panel.will_create.iter().map(|row| row.0.as_str()).collect();
        let is = |row: &str, (number, size): (&str, &str)| row.starts_with(&format!("{number} ")) && row.contains(&format!(" · {size}"));
        assert!(rows.len() == want.len() && rows.iter().zip(want).all(|(row, want)| is(row, want)), "{throat}: {rows:?}");
    }
}

/// One click there (ruling of 27 Dec), a throat of 5: legs of 7.07 do not fit on the 4, a throat of 4 / sqrt 2 = 2.83 does. "Will
/// create" has a row for each weld with its size, OK places the beads shown, and "Welds made" lists both. A throat of 2 (legs of
/// 2.83) fits all along: one weld, no rows.
#[test]
fn a_plate_that_steps_back_has_a_row_for_each_weld() {
    let mut app = app();
    let items = foot_at_a_step(&mut app);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = items.clone();
    follow_picks(&mut app, &mut d);
    let mut rows = |app: &mut SolveApp, throat: &str| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.a = throat.into();
        follow_picks(app, &mut d);
        follow_picks(app, &mut d);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        list_rows(app, state, &items);
        let part = |row: &(String, bool)| (row.0.split(' ').next().unwrap_or("").to_owned(), row.0.split(" · ").nth(1).unwrap_or("").to_owned());
        state.panel.will_create.iter().map(part).collect::<Vec<_>>()
    };
    assert!(rows(&mut app, "2").is_empty(), "it fits all along");
    assert_eq!(rows(&mut app, "5"), [("W1".to_owned(), "5 mm".to_owned()), ("W2".to_owned(), "2.83 mm".to_owned())]);

    let Kind::Weld(state) = &d.kind else { panic!() };
    let shown: Vec<usize> = state.jobs.last.as_ref().unwrap().2.beads.iter().map(|bead| bead.solid_id()).collect();
    let steps = app.session.undo.len();
    place(&mut app, &mut d).unwrap();
    let laid: Vec<usize> = app.session.weld_beads().iter().map(|bead| bead.body.solid_id()).collect();
    assert_eq!((shown.len(), &laid), (2, &shown), "the previewed beads are placed, not built again");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.made, app.session.doc.welds.iter().map(|w| w.id).collect::<Vec<_>>());
    assert_eq!((state.made.len(), app.session.undo.len()), (2, steps + 1));
}

/// N7: with values remembered, a fillet a5 with a WPS made on one joint, then two joints clicked at once: both rows of "Will
/// create" have its settings, and Done makes both with them. A fillet round a sketched circle is all around by the
/// circle, and the next one, along a line, is not.
#[test]
fn the_rows_after_a_remembered_joint_have_its_settings_n7() {
    let mut app = app();
    app.preferences.remember_dialog_values = true;
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    (state.panel.size.a, state.panel.wps) = ("5".into(), "WPS-1".into());
    place(&mut app, &mut d).unwrap();

    let two: Vec<Sel> = [1, 2].into_iter().flat_map(|n| tee(&mut app, n)).collect();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = two;
    follow_picks(&mut app, &mut d);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(state.mixed.rows.len(), 2);
    for (k, row) in state.mixed.rows.iter().enumerate() {
        let own = if k == state.mixed.at { &state.panel } else { &row.1 };
        assert_eq!((own.size.a.as_str(), own.wps.as_str()), ("5", "WPS-1"), "row {k}");
    }
    place(&mut app, &mut d).unwrap();
    let made: Vec<_> = app.session.doc.welds.iter().map(|w| (w.settings.size["a"], w.settings.wps.as_deref())).collect();
    assert_eq!(made, [(5.0, Some("WPS-1")); 3]);

    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let circle = app.run("sketch.circle.center", json!({"center":[200,0],"radius":20})).unwrap()["curves"][0].clone();
    let line = app.run("sketch.line", json!({"points":[[300, 0], [340, 0]]})).unwrap()["curves"][0].clone();
    app.run("sketch.finish", json!({})).unwrap();
    for (curve, around) in [(circle, true), (line, false)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch, id: curve.as_str().unwrap().to_owned() }];
        collect_for_type(&mut d);
        follow_picks(&mut app, &mut d);
        follow_picks(&mut app, &mut d);
        place(&mut app, &mut d).unwrap();
        assert_eq!(app.session.doc.welds.last().unwrap().settings.all_around, around);
    }
}

/// W61: Weld Like This opens a new weld with an existing one's settings and no picks: its type,
/// sizes and placement of tacks are kept, its From/To is not, and it is saved beside the first.
#[test]
fn weld_like_this_opens_a_new_weld_with_the_settings_and_no_picks() {
    let mut app = app();
    let first = tee_weld(&mut app, 0);
    let doc = std::sync::Arc::make_mut(&mut app.session.doc);
    doc.welds[0].settings.size = [("a".to_owned(), 5.0)].into_iter().collect();
    doc.welds[0].settings.process = Some("141".into());
    doc.welds[0].settings.extent = Some([5.0, 20.0]);
    like(&mut app, first);
    let mut d = app.dialog.take().expect("the Weld panel opens");
    assert!(d.inputs[0].items.is_empty());
    d.inputs[0].items = tee(&mut app, 1);
    // (picks on a sheet do not replace the copied size)
    let items = d.inputs[0].items.clone();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    sheet_fillet_size(&app, state, &items);
    assert!(state.editing.is_none() && state.type_chosen);
    assert_eq!((state.panel.number.as_str(), state.panel.size.a.as_str()), ("W2", "5"));
    let p = request(&d).unwrap();
    assert!(p.get("replace").is_none() && p.get("extent").is_none(), "{p}");
    app.run("weld.create", p).unwrap();
    let saved: Vec<_> = app.session.doc.welds.iter().map(|w| (w.settings.size["a"], w.settings.process.as_deref(), w.settings.extent)).collect();
    assert_eq!(saved, [(5.0, Some("141"), Some([5.0, 20.0])), (5.0, Some("141"), None)]);
    // tacks laid by count: 3 of them, 6 mm long, not the pitch the panel opens with
    let tacks = saved_unplaced(&mut app.session, &json!({"weld_type":"tack","tack_mode":"count","size":{"l":"6 mm","n":3}}));
    like(&mut app, tacks);
    let p = request(app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((&p["tack_mode"], &p["size"]), (&json!("count"), &json!({"l":"6","n":"3"})), "{p}");
}

/// W61: with "Remember command dialog values" on, a new weld opens with the settings of the last one of its
/// type, not its From/To, and takes another type's as that type comes; an edited weld is not the last. Off,
/// as by default, it opens as ever.
#[test]
fn a_new_weld_takes_the_last_settings_of_its_type_when_values_are_remembered() {
    fn panel(d: &mut Dialog) -> &mut WeldPanelState {
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        &mut state.panel
    }
    let mut app = app();
    app.preferences.remember_dialog_values = true;
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let p = panel(&mut d);
    (p.size.a, p.wps) = ("5".into(), "WPS-1".into());
    (p.extent, p.extent_start, p.extent_length) = (true, "5".into(), "20".into());
    place(&mut app, &mut d).unwrap();
    // the same weld edited to a7
    let id = app.session.doc.welds[0].id;
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    panel(&mut d).size.a = "7".into();
    place(&mut app, &mut d).unwrap();
    assert_eq!(app.session.doc.welds[0].settings.size["a"], 7.0);
    // tacks laid by count, 3 of them 6 mm long
    let tacks = saved_unplaced(&mut app.session, &json!({"weld_type":"tack","tack_mode":"count","size":{"l":"6 mm","n":3}}));
    last::remember(&mut app, &WeldDialog { placed: vec![tacks], ..WeldDialog::default() });

    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    follow_picks(&mut app, &mut d);
    let p = panel(&mut d);
    assert_eq!((p.weld_type, p.size.a.as_str(), p.wps.as_str(), p.extent), (WeldType::Fillet, "5", "WPS-1", false));
    p.size.a = "6".into();
    p.pick_type(WeldType::Tack);
    follow_picks(&mut app, &mut d);
    let asked = request(&d).unwrap();
    assert_eq!((&asked["tack_mode"], &asked["size"], asked.get("wps")), (&json!("count"), &json!({"l":"6","n":"3"}), None), "{asked}");
    // back to the fillet: as it was typed in this panel, not the last one again
    panel(&mut d).pick_type(WeldType::Fillet);
    follow_picks(&mut app, &mut d);
    assert_eq!(panel(&mut d).size.a, "6");
    // the joint picked after is welded with them
    d.inputs[0].items = tee(&mut app, 1);
    follow_picks(&mut app, &mut d);
    let made = app.session.weld_settings(&request(&d).unwrap()).unwrap();
    assert_eq!((made.size["a"], made.picks["line"].len()), (6.0, 1));

    app.preferences.remember_dialog_values = false;
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    follow_picks(&mut app, &mut d);
    let p = panel(&mut d);
    assert_eq!((p.size.a.as_str(), p.wps.as_str()), ("3.0", ""));
}

/// A 5 mm sheet-metal plate in `app`, one face of it picked.
fn sheet_of_five(app: &mut SolveApp) -> Sel {
    app.run("sheet.manage_rules", json!({"name":"S5","thickness":"5 mm","k_factor":0.44,"bend_radius":"5 mm","active":true})).unwrap();
    app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0":[200,0],"p1":[300,60]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"sketch":"Base"})).unwrap();
    assert_eq!(app.session.model.state().surface_sheets[0].sheet.thickness, 5.0);
    let world = app.session.world_state().unwrap();
    let body = world.bodies.iter().find(|b| b.body.face_count() > 0).unwrap().name.clone();
    Sel::Face { body, index: 0, point: cad_values::Vec3::new(200.0, 0.0, 0.0) }
}

/// AlexanderMech, 24 Dec 2026: a remembered a3 gives way to a 5 mm sheet (z 5, a 5/root 2 = 3.54) and stays on an
/// 8 mm plate; so do remembered legs of 4 and 6. The other last settings are kept, and a size typed is.
#[test]
fn a_remembered_fillet_size_gives_way_to_a_sheet_and_stays_on_a_plate() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.preferences.remember_dialog_values = true;
    let sheet = [sheet_of_five(&mut app)];
    let plate = tee(&mut app, 0);
    let equal = (json!({"a":"3 mm"}), ["3", "4.2", "", ""]);
    let legs = (json!({"z1":"4 mm","z2":"6 mm"}), ["3.0", "4.2", "4", "6"]);
    for (size, kept) in [equal, legs] {
        let id = saved_unplaced(&mut app.session, &json!({"weld_type":"fillet","face":"flat","wps":"WPS-1","size":size}));
        let mut placed = WeldDialog { placed: vec![id], ..WeldDialog::default() };
        placed.panel.size.a = "3".into();
        last::remember(&mut app, &placed);
        let open = |picks: &[Sel], typed: Option<&str>| {
            let mut d = Dialog::for_command(&app, "weld.create").unwrap();
            let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
            last::follow_type(&app, state);
            if let Some(a) = typed {
                state.panel.size.a = a.into();
            }
            assert!(!last::sheet_size(&app, state, picks) && !sheet_fillet_size(&app, state, picks), "read at once in tests");
            assert_eq!((state.panel.wps.as_str(), state.panel.face), ("WPS-1", Face::Flat));
            let size = &state.panel.size;
            [&size.a, &size.z, &size.z1, &size.z2].map(String::clone)
        };
        assert_eq!(open(&sheet, None), ["3.54", "5", "", ""]);
        assert_eq!(open(&plate, None), kept);
        assert_eq!(open(&sheet, Some("6"))[0], "6", "typed since");
    }
    // the last one in a 120 degree corner of that sheet (a 2.5, z 5): sized to the sheet once, the corner's own
    // throat, the same again, then stays
    let mut state = WeldDialog::default();
    (state.panel.size.a, state.panel.size.z) = ("2.5".into(), "5".into());
    state.last_sizes = last::fillet_sizes(&state.panel);
    last::sheet_size(&app, &mut state, &sheet);
    assert_eq!(state.panel.size.a, "3.54");
    state.panel.leg_per_throat = 2.0;
    assert!(sheet_leg_in_corner(&mut state));
    last::sheet_size(&app, &mut state, &sheet);
    assert_eq!(state.panel.size.a, "2.5");
}

/// The last weld's own fillet on the other side opens at the sheet's thickness too, each side a 5/root 2 = 3.54.
#[test]
fn remembered_fillets_on_both_sides_give_way_to_a_sheet() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.preferences.remember_dialog_values = true;
    let sheet = [sheet_of_five(&mut app)];
    let own = json!({"weld_type":"fillet","face":"flat","size":{"a":4}});
    let weld = json!({"weld_type":"fillet","face":"flat","size":{"a":3},"both_sides":true,"other_side":own});
    let id = saved_unplaced(&mut app.session, &weld);
    let mut placed = WeldDialog { placed: vec![id], ..WeldDialog::default() };
    placed.panel.size.a = "3".into();
    last::remember(&mut app, &placed);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
    last::follow_type(&app, state);
    assert_eq!(state.panel.other.as_ref().expect("its own fillet").size.a, "4");
    assert!(!last::sheet_size(&app, state, &sheet), "read at once in tests");
    assert_eq!((state.panel.size.a.as_str(), state.panel.other.as_ref().unwrap().size.a.as_str()), ("3.54", "3.54"));
}

/// Check 4 (24 Dec 2026): what the panel set from the joint is not carried to the next weld: All around of a
/// ring, Both of an X, the fillet behind a T cut from one face, a stake weld's laser, the depth and the spot
/// size of thin sheet. The same settings chosen by the user are.
#[test]
fn what_the_joint_set_is_no_setting_of_the_next_weld() {
    type Set = fn(&mut WeldDialog);
    type Left = fn(&solidcraft_engine::doc::weld::WeldSettings) -> bool;
    let app = app();
    let behind = json!({"weld_type":"fillet","face":"flat","size":{"a":3}});
    let cases: [(Value, WeldType, Set, Left); 6] = [
        (json!({"weld_type":"fillet","size":{"a":5},"all_around":true}), WeldType::Fillet, |s| s.panel.closed_run = true, |w| w.all_around),
        (
            json!({"weld_type":"butt","groove":"x","size":{"h":1},"both_sides":true}),
            WeldType::Butt,
            |s| s.panel.both_by_groove = true,
            |w| w.both_sides,
        ),
        (
            json!({"weld_type":"butt","groove":"bevel","size":{"h":1},"both_sides":true,"other_side":behind}),
            WeldType::Butt,
            |s| s.fillet_behind = true,
            |w| w.both_sides && w.other_side.is_some(),
        ),
        (
            json!({"weld_type":"seam","size":{"w":3},"process":"52"}),
            WeldType::Seam,
            |s| s.beam_proposed = true,
            |w| w.process.as_deref() == Some("52"),
        ),
        // half of a 2 mm sheet
        (
            json!({"weld_type":"butt","penetration":"partial","size":{"h":1,"s":1}}),
            WeldType::Butt,
            |s| s.panel.depth_opens = 1.0,
            |w| w.size.contains_key("s"),
        ),
        // 5 root t of 1 mm sheets
        (
            json!({"weld_type":"spot","size":{"d":5}}),
            WeldType::Spot,
            |s| (s.panel.spot_proposed, s.panel.stack_sheets) = (Some("5".into()), Some(2)),
            |w| w.size.contains_key("d"),
        ),
    ];
    for (weld, kind, set, left) in cases {
        let settings = app.session.weld_settings(&weld).unwrap();
        for by_joint in [false, true] {
            let mut state = WeldDialog::default();
            state.panel.pick_type(kind);
            state.panel.partial_penetration = settings.penetration == "partial";
            (state.panel.size.s, state.panel.size.d) = ("1".into(), "5".into());
            if by_joint {
                set(&mut state);
            }
            let mut kept = settings.clone();
            last::own_values(&state, &state.panel, &mut kept, false, None);
            assert_eq!(left(&kept), !by_joint, "{weld}");
            if by_joint {
                // the size left out is the panel's to propose, or the last one the user gave
                last::complete(&mut kept);
                kept.validate().unwrap_or_else(|why| panic!("{weld}: {why}"));
            }
        }
    }
}

/// A fillet size the panel took from a 5 mm sheet (3.54) is not the next weld's on a plate: that opens at the
/// last size the user gave, a4, and at the panel's own 3.0 where none was given.
#[test]
fn a_fillet_size_taken_from_a_sheet_is_not_remembered() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.preferences.remember_dialog_values = true;
    let sheet = [sheet_of_five(&mut app)];
    let plate = tee(&mut app, 0);
    for (given, wanted) in [(None, "3.0"), (Some("4"), "4")] {
        // a weld on a plate with the size typed, then one on the sheet, then a new one on the plate
        for typed in given.into_iter().map(Some).chain([None]) {
            let mut d = Dialog::for_command(&app, "weld.create").unwrap();
            let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
            last::follow_type(&app, state);
            let (picks, a): (&[Sel], &str) = if typed.is_some() { (&plate[..], "4") } else { (&sheet[..], "3.54") };
            assert!(!last::sheet_size(&app, state, picks) && !sheet_fillet_size(&app, state, picks), "read at once in tests");
            if let Some(typed) = typed {
                state.panel.size.a = typed.into();
            }
            assert_eq!(state.panel.size.a, a);
            let weld = json!({"weld_type":"fillet","face":"flat","size":{"a":a}});
            state.placed = vec![saved_unplaced(&mut app.session, &weld)];
            last::remember(&mut app, state);
        }
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        last::follow_type(&app, state);
        assert!(!last::sheet_size(&app, state, &plate) && !sheet_fillet_size(&app, state, &plate), "read at once in tests");
        assert_eq!(state.panel.size.a, wanted);
    }
}

/// W79: the panel's symbol look is saved with the weld (a colour that is not #RRGGBB refused),
/// and opens again with it.
#[test]
fn weld_panel_saves_the_symbol_look() {
    use solidcraft_engine::doc::weld_symbol_place::{Font, Look};
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.symbol_colour = "#12ab".into();
    state.panel.symbol_look = Look { font: Some(Font::Monospace), font_size: Some(20.0), tail_lines: Some(true), ..Default::default() };
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    assert!(app.session.doc.welds.is_empty() && d.error.is_some(), "a bad colour is refused, nothing saved");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.symbol_colour = "#12ab34".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let colour = Some([0x12, 0xab, 0x34]);
    let saved = Look { colour, font: Some(Font::Monospace), font_size: Some(20.0), tail_lines: Some(true), ..Default::default() };
    assert_eq!(app.session.doc.welds[0].settings.symbol_look, Some(saved.clone()));
    let id = app.session.doc.welds[0].id;
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.symbol_colour.as_str(), state.panel.symbol_look.clone()), ("#12AB34", Look { colour: None, ..saved }));
}

/// W517: the app's own OK ([`place`]) refuses a box of the symbol's values it cannot read, in words, and makes
/// no weld; readable again, the weld is made with it. The same where one OK makes a weld at each of two joints.
#[test]
fn ok_refuses_a_box_of_the_symbol_alone_it_cannot_read_w517() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    crate::i18n::install();
    let mut app = app();
    // a 5, then ",x" typed after it: the last number read stays
    let typed = |d: &mut Dialog, text: &str, read: bool| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.by_hand.arrow_side.size = Some(Some(Size::Throat(5.0)));
        state.panel.by_hand_drafts.insert("symbol_only_arrow_size_0".into(), (text.into(), read));
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    typed(&mut d, "5,x", false);
    assert!(place(&mut app, &mut d).is_err_and(|why| why.contains("5,x")));
    assert!(app.session.doc.welds.is_empty());
    typed(&mut d, "5", true);
    place(&mut app, &mut d).unwrap();
    assert_eq!(app.session.doc.welds[0].symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().size, Some(Size::Throat(5.0)));

    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = [tee(&mut app, 1), tee(&mut app, 2)].concat();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    let panel = state.panel.clone();
    state.mixed = Mixed { rows: vec![(vec![0], panel.clone()), (vec![1], panel)], ..Mixed::default() };
    typed(&mut d, "5,x", false);
    assert!(place(&mut app, &mut d).is_err_and(|why| why.contains("5,x")));
    assert_eq!(app.session.doc.welds.len(), 1, "neither of the two");
    typed(&mut d, "5", true);
    place(&mut app, &mut d).unwrap();
    let by_hand: Vec<bool> = app.session.doc.welds.iter().map(|w| w.settings.symbol_by_hand.is_some()).collect();
    assert_eq!(by_hand, [true, true, false]);
}

/// W70: a gap or an angle set on an AWS butt weld's symbol alone asks for the preview again; what else is set there, another
/// weld's values and an ISO document's do not.
#[test]
fn a_preview_follows_what_an_aws_groove_reads_of_its_symbol_w70() {
    let read =
        |kind: &str, standard: &str, set: Value| read_on_symbol(&json!({"weld_type":kind,"symbol_standard":standard,"symbol":{"by_hand":set}}));
    let gap = |mm: f64| read("butt", "aws_a2_4_2020", json!({"arrow_side":{"gap_mm":mm}}));
    assert!(gap(5.0).is_some() && gap(5.0) != gap(6.0));
    assert_eq!(read("butt", "aws_a2_4_2020", json!({"arrow_side":{"contour":"flush"}})), None);
    assert_eq!(read("fillet", "aws_a2_4_2020", json!({"arrow_side":{"gap_mm":5}})), None);
    assert_eq!(read("butt", "iso2553_2019_a", json!({"arrow_side":{"gap_mm":5}})), None);
    assert_eq!(read_on_symbol(&json!({"weld_type":"butt","symbol_standard":"aws_a2_4_2020","symbol":null})), None);
}

/// W517: a size set on the symbol alone, or cleared, builds no new preview. What was told of the size drawn (a3
/// at 47 %: 3 x 0.47 = 1.41) then says of the symbol what it shows now, whichever was set when it was built.
#[test]
fn the_size_told_beside_the_preview_follows_the_symbol_w517() {
    use solidcraft_engine::doc::{weld::WeldSettings, weld_build::WeldNotice as Told};
    use solidcraft_engine::weld_beads::WeldPreview;
    use solidcraft_feature_weld::{symbol_drawing::Size, weld_symbol_by_hand::SymbolByHand};
    let mut set = SymbolByHand::default();
    set.arrow_side.size = Some(Some(Size::Throat(5.0)));
    let notices: Arc<[Told]> = Arc::from([Told::SizeReduced { share: 0.47 }]);
    let mut state = WeldDialog::default();
    for symbol_by_hand in [None, Some(set.clone())] {
        let size = [("a".to_owned(), 3.0)].into();
        let settings = WeldSettings { weld_type: "fillet".into(), size, size_by_leg: false, symbol_by_hand, ..Default::default() };
        show_preview(&mut state, Ok(WeldPreview { notes: settings.notices_in_words(&notices), notices: notices.clone(), ..Default::default() }));
        for (now, says) in [(&set, "The symbol keeps the size set on it by hand."), (&SymbolByHand::default(), "The symbol shows the size drawn")] {
            state.panel.by_hand = now.clone();
            let told = notes(&state).join(" ");
            assert!(told.contains("1.41") && told.contains(says) && told.matches("The symbol ").count() == 1, "{told}");
        }
    }
}

/// W503 (w394): a throat of 5 set on the symbol alone is saved with the weld, whose own stays, is told,
/// and comes back in the panel; the next bead's symbol is as built.
#[test]
fn weld_panel_saves_what_is_set_on_the_symbol_alone_w503() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.by_hand.arrow_side.size = Some(Some(Size::Throat(5.0)));
    let set = state.panel.by_hand.clone();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let weld = &app.session.doc.welds[0];
    let (id, plain) = (weld.id, weld.settings.size.clone());
    assert_eq!(weld.settings.symbol_by_hand, Some(set.clone()));
    assert_eq!(weld.symbol.as_ref().unwrap().arrow_side.as_ref().unwrap().size, Some(Size::Throat(5.0)));
    assert_ne!(plain.get("a"), Some(&5.0));
    assert!(built_notices(&app, Some(id)).iter().any(|n| n.message == "ui.weld.notice.symbol_only"));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.panel.by_hand.is_empty(), "the next bead");
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((&state.panel.by_hand, state.panel.by_hand_open), (&set, true));
}

/// W68, W73: the panel's bead colour and texture switch are saved with the weld (a colour that is
/// not #RRGGBB refused) and open again with it.
#[test]
fn weld_panel_saves_the_bead_colour_and_the_texture_switch() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.bead_colour = "red".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    assert!(app.session.doc.welds.is_empty() && d.error.is_some(), "a bad colour is refused, nothing saved");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.bead_colour = "#c81e1e".into();
    state.panel.plain_texture = true;
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let saved = &app.session.doc.welds[0];
    assert_eq!((saved.settings.bead_colour, saved.settings.plain_texture), (Some([0xc8, 0x1e, 0x1e]), true));
    let id = saved.id;
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.bead_colour.as_str(), state.panel.plain_texture), ("#C81E1E", true));
}

/// W131: a bead is in no component. With a component active it stays as solid as the parts it lies on, which are lit:
/// see-through only while another component is worked in.
#[test]
fn a_bead_stays_solid_while_the_component_of_its_parts_is_active_w131() {
    let mut app = app();
    let part = app.run("component.create", json!({"name": "Frame"})).unwrap()["component"].as_u64().unwrap();
    app.run("component.activate", json!({"component": part})).unwrap();
    let id = tee_weld(&mut app, 0);
    // (the bead, then its two parts)
    let faded = |app: &SolveApp| {
        let world = crate::open_meshing::shown_world(app);
        let active = crate::viewport::active_body_names(app);
        let fades = |b: &solidcraft_engine::doc::ModelBody| crate::viewport::body_faded(app, b, &active);
        let bead = world.bodies.iter().find(|b| app.session.weld_of_body(&b.name) == Some(id)).expect("its bead");
        let parts: Vec<bool> = world.bodies.iter().filter(|b| app.session.weld_of_body(&b.name).is_none()).map(fades).collect();
        (fades(bead), parts)
    };
    assert_eq!(faded(&app), (false, vec![false, false]), "worked in");
    app.run("component.activate", json!({"component": 0})).unwrap();
    assert_eq!(faded(&app), (false, vec![false, false]), "the whole design");
    let other = app.run("component.create", json!({"name": "Lid"})).unwrap()["component"].as_u64().unwrap();
    app.run("component.activate", json!({"component": other})).unwrap();
    assert_eq!(faded(&app), (true, vec![true, true]), "another one worked in");
}

/// W131: a bead between the parts of two components stays solid while either is worked in, though the other's part fades; it
/// fades with both, while a third one is.
#[test]
fn a_bead_between_two_components_stays_solid_while_either_is_active_w979r() {
    let mut app = app();
    let mut made = Vec::new();
    for (name, size, corner) in [("Plate", [60, 40, 8], [-30, -20, -8]), ("Stem", [8, 40, 30], [-4, -20, 0])] {
        app.run("component.activate", json!({"component": 0})).unwrap();
        let part = app.run("component.create", json!({"name": format!("{name} part")})).unwrap()["component"].as_u64().unwrap();
        app.run("component.activate", json!({"component": part})).unwrap();
        app.run("solid.box", json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name})).unwrap();
        made.push(part);
    }
    app.run("component.activate", json!({"component": 0})).unwrap();
    made.push(app.run("component.create", json!({"name": "Lid"})).unwrap()["component"].as_u64().unwrap());
    app.run("component.activate", json!({"component": 0})).unwrap();
    let world = app.session.world_state().unwrap();
    let pick = |name: &str, p: [f64; 3]| json!({"face": p, "body": name, "index": world.body(name).unwrap().body.nearest_face(p.into()).unwrap().1});
    let line = [pick("Stem", [4.0, 0.0, 15.0]), pick("Plate", [15.0, 0.0, 0.0])];
    let id = app.run("weld.create", json!({"weld_type": "fillet", "size": {"a": 3}, "picks": {"line": line}})).unwrap()["id"].as_u64().unwrap();
    for (active, want) in [(0, [false; 3]), (made[0], [false, false, true]), (made[1], [false, true, false]), (made[2], [true; 3])] {
        app.run("component.activate", json!({"component": active})).unwrap();
        let world = crate::open_meshing::shown_world(&app);
        let bodies = crate::viewport::active_body_names(&app);
        let bead = world.bodies.iter().find(|b| app.session.weld_of_body(&b.name) == Some(id)).expect("its bead");
        let faded = [bead, world.body("Plate").unwrap(), world.body("Stem").unwrap()].map(|b| crate::viewport::body_faded(&app, b, &bodies));
        assert_eq!(faded, want, "bead, plate, stem with component {active} worked in");
    }
}

/// W120: an edit of a weld's look alone (its bead's colour, its symbol's tail) keeps the beads it has,
/// in the preview and once placed, with its picks as saved; an edit of its size builds it again.
#[test]
fn weld_edited_in_its_look_only_keeps_its_beads() {
    let mut app = app();
    let id = tee_weld(&mut app, 0);
    let picks = app.session.doc.welds[0].settings.picks.clone();
    let bead = |app: &SolveApp| {
        let world = crate::open_meshing::shown_world(app);
        world.bodies.iter().find(|b| app.session.weld_of_body(&b.name) == Some(id)).expect("its bead").body.clone()
    };
    let before = bead(&app);
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(state.preview.0.lock().unwrap().beads[0].body.solid_id(), before.solid_id(), "the preview is the bead it has");
    state.panel.bead_colour = "#c81e1e".into();
    state.panel.tail_text = "see note 3".into();
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let after = bead(&app);
    assert_eq!(after.solid_id(), before.solid_id(), "not built again");
    assert_eq!(after.color(), Some([0xc8, 0x1e, 0x1e].map(|c: u8| f32::from(c) / 255.0)));
    let saved = &app.session.doc.welds[0].settings;
    assert_eq!((saved.tail_text.as_deref(), &saved.picks), (Some("see note 3"), &picks));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "4".into();
    app.run("weld.create", request(&d).unwrap()).unwrap();
    assert_ne!(bead(&app).solid_id(), before.solid_id(), "another size is another bead");
}

/// W121: with Tangent Chain on, the previewed weld is the weld Done places, the edges its chain
/// brings with it, so Done builds nothing on the window thread.
#[test]
fn weld_with_a_tangent_chain_is_placed_as_previewed() {
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":30,"corner":[-20,-20,0],"operation":"new","body_name":"Post"})).unwrap();
    let upright = json!([[20, 20, 15], [-20, 20, 15], [-20, -20, 15], [20, -20, 15]]);
    app.run("solid.fillet", json!({"body":"Post","edges":upright,"radius":5})).unwrap();
    let foot = [20.0, 0.0, 0.0];
    let index = app.session.world_state().unwrap().body("Post").unwrap().body.nearest_edge(foot.into(), 1e-6).unwrap().unwrap().0;
    let p = json!({"weld_type":"fillet","size":{"a":3},"tangent_chain":true,"picks":{"line":[{"edge":foot,"body":"Post","index":index}]}});
    let (settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    assert_eq!(settings.picks["line"].len(), 8, "four sides and four rounds");
    // picked all the way round it is all around (W127); with one edge out it is not
    let closed = |s: &solidcraft_engine::doc::weld::WeldSettings| solidcraft_engine::weld_beads::weld_runs_closed(s, &world, &[]);
    let mut open = settings.clone();
    open.picks.get_mut("line").unwrap().pop();
    assert!(closed(&settings) && !closed(&open));
    // the post has a loop to go round: All around stays offered (W116)
    assert!(!solidcraft_engine::weld_beads::weld_no_way_around(&open, &world));
    // (kept with no bead at all: one built again would be drawn)
    app.session.keep_weld_preview(settings, &world, Vec::new(), Arc::from([]));
    app.run("weld.create", p).unwrap();
    assert!(app.session.weld_beads().is_empty(), "the previewed beads are placed, not built again");
}

/// A corner at 1, 2, 0 inches is named so in an inch design, not "25.4, 50.8, 0.0".
#[test]
fn a_picked_point_is_named_in_the_design_s_unit() {
    let mut app = app();
    let corner = Sel::Vertex { body: "Box".into(), point: cad_values::Vec3::new(25.4, 50.8, 0.0) };
    assert_eq!(curve_name(&app, &corner).or_else(|| chip(&corner)).unwrap(), "25.4, 50.8, 0.0");
    app.run("document.units", json!({ "units": "in" })).unwrap();
    assert_eq!(curve_name(&app, &corner).unwrap(), "1.000, 2.000, 0.000 in");
}

/// w915: one click on a bare plate with the type Stud: Weld-on Parts takes over with that place. Not for the stud's side or
/// its flat end, nor with a stud picked too, nor for another type or a saved weld.
#[test]
fn a_stud_on_a_bare_plate_is_for_weld_on_parts_w915() {
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.cylinder", json!({"base":[0,0,0],"radius":5,"height":20,"operation":"new","body_name":"Stud"})).unwrap();
    let face = |body: &str, at: [f64; 3]| {
        let index = app.session.world_state().unwrap().body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        Sel::Face { body: body.into(), index, point: at.into() }
    };
    let [plate, side, end] = [face("Plate", [25.0, 0.0, 0.0]), face("Stud", [5.0, 0.0, 10.0]), face("Stud", [0.0, 0.0, 20.0])];
    let opens = |kind: WeldType, editing: Option<u64>, items: &[&Sel]| {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items.iter().copied().cloned().collect();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        state.editing = editing;
        weld_on_instead(&app, &d)
    };
    let next = opens(WeldType::Stud, None, &[&plate]).expect("the panel of weld-on parts");
    assert!(matches!(&next.kind, Kind::WeldPart(k) if k.editing.is_none()));
    assert_eq!(next.inputs[0].items, std::slice::from_ref(&plate));
    for (kind, editing, items) in [
        (WeldType::Stud, None, vec![&side]),
        (WeldType::Stud, None, vec![&end]),
        (WeldType::Stud, None, vec![&plate, &side]),
        (WeldType::Stud, None, vec![]),
        (WeldType::Spot, None, vec![&plate]),
        (WeldType::Stud, Some(1), vec![&plate]),
    ] {
        assert!(opens(kind, editing, &items).is_none(), "{kind:?} {editing:?} {items:?}");
    }
}

/// w915b: a plate 80 x 80 x 8 with its top at z = 0 and a stud of radius 5, 20 high, in its middle.
fn stud_on_plate(app: &mut SolveApp) {
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.cylinder", json!({"base":[0,0,0],"radius":5,"height":20,"operation":"new","body_name":"Stud"})).unwrap();
}

/// w915b: the plate clicked first, then the stud: Weld-on Parts opens and gives way to the Weld panel again, with its
/// values as they were and the stud first. The same by the stud's foot edge. The wall and rim of a hole in another part
/// stay places, and Weld-on Parts opened by itself stays.
#[test]
fn a_stud_clicked_after_its_plate_is_welded_w915b() {
    let mut app = app();
    stud_on_plate(&mut app);
    app.run("solid.box", json!({"length":20,"width":20,"height":8,"corner":[50,-10,-8],"operation":"new","body_name":"Holed"})).unwrap();
    app.run("solid.hole", json!({"position":[60,0,0],"diameter":6})).unwrap();
    let world = app.session.world_state().unwrap();
    let face = |body: &str, at: [f64; 3]| {
        let index = world.body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        Sel::Face { body: body.into(), index, point: at.into() }
    };
    let ring = |body: &str, at: [f64; 3]| {
        let part = &world.body(body).unwrap().body;
        let on = |c: cad_values::Vec3| (c.z - at[2]).abs() < 1e-6;
        let index =
            (0..part.edge_count()).find(|e| solidcraft_engine::kernel::edge_circle(part, *e).is_some_and(|c| on(c.center))).expect("the ring");
        Sel::Edge { body: body.into(), index, point: at.into() }
    };
    let plate = face("Plate", [25.0, 0.0, 0.0]);
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![plate.clone()];
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Stud);
    state.panel.tail_text = "see note 3".into();
    let parts = weld_on_instead(&app, &d).expect("the panel of weld-on parts");
    let then = |pick: &Sel| {
        let mut parts = parts.clone();
        parts.inputs[0].items.push(pick.clone());
        weld_instead(&app, &parts)
    };
    for stud in [face("Stud", [5.0, 0.0, 10.0]), ring("Stud", [5.0, 0.0, 0.0])] {
        let weld = then(&stud).expect("the Weld panel again");
        assert_eq!(weld.inputs[0].items, [stud, plate.clone()]);
        let Kind::Weld(state) = &weld.kind else { panic!() };
        assert_eq!((state.panel.weld_type, state.panel.tail_text.as_str()), (WeldType::Stud, "see note 3"));
        assert!(weld_on_instead(&app, &weld).is_none(), "it stays");
    }
    for place in [face("Plate", [-25.0, 0.0, 0.0]), face("Holed", [63.0, 0.0, -4.0]), ring("Holed", [63.0, 0.0, 0.0])] {
        assert!(then(&place).is_none(), "{place:?}");
    }
    let (kind, mut inputs) = crate::dialogs_weld_part::start(&app, "weld.part.place").unwrap();
    inputs[0].items = vec![plate, face("Stud", [5.0, 0.0, 10.0])];
    assert!(weld_instead(&app, &Dialog::new(kind, inputs)).is_none(), "opened by itself");
}

/// w915b: a sketch point clicked with the type Stud, or picked before that type was chosen (a fixed place by then), is a
/// place for Weld-on Parts, not a collar with no stud in it. A corner of a part is none.
#[test]
fn a_stud_on_a_sketch_point_is_for_weld_on_parts_w915b() {
    let mut app = app();
    stud_on_plate(&mut app);
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.point", json!({"point":[20, 10],"id":"p1"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let point = cad_values::Vec3::new(20.0, 10.0, 0.0);
    for (pick, opens) in [
        (Sel::SketchPoint { id: format!("{sketch}:p1") }, true),
        (Sel::Vertex { body: String::new(), point }, true),
        (Sel::Vertex { body: "Plate".into(), point: cad_values::Vec3::new(40.0, 40.0, 0.0) }, false),
    ] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = vec![pick.clone()];
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(WeldType::Stud);
        let next = weld_on_instead(&app, &d);
        assert_eq!(next.is_some(), opens, "{pick:?}");
        let Some(mut next) = next else { continue };
        let Kind::WeldPart(k) = &mut next.kind else { panic!() };
        k.take_first();
        let (id, p) = crate::dialogs_weld_part::commands(&app, k, &next.inputs).unwrap().remove(0);
        assert_eq!((id.as_str(), &p["at"]), ("weld.part.place", &json!([[20.0, 10.0, 0.0]])));
    }
}

/// w915b, in the open window with real clicks: type Stud, the plate clicked, Weld-on Parts is there with the place; the
/// stud's side clicked, the Weld panel is back with both. Then a weld-on part placed and double-clicked in the view: its
/// own panel opens. The home view looks from +x, -y, +z: the side of a round part shows at (r cos 45, -r sin 45).
#[test]
fn a_stud_switches_panels_by_clicks_on_screen_w915b() {
    let mut h = crate::scenario::Harness::new();
    stud_on_plate(&mut h.app);
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    let Kind::Weld(state) = &mut h.app.dialog.as_mut().expect("the Weld panel").kind else { panic!() };
    state.panel.pick_type(WeldType::Stud);
    state.type_chosen = true;
    h.step(&json!({"click":{"world":[15.0, -15.0, 0.0]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("a panel is open");
    assert!(matches!(&d.kind, Kind::WeldPart(k) if k.editing.is_none()) && d.inputs[0].items.len() == 1, "{:?}", d.inputs[0].items);
    h.step(&json!({"click":{"world":[3.5355, -3.5355, 12.0]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("a panel is open");
    let bodies: Vec<&str> =
        d.inputs[0].items.iter().filter_map(|sel| if let Sel::Face { body, .. } = sel { Some(body.as_str()) } else { None }).collect();
    assert!(matches!(&d.kind, Kind::Weld(_)), "the Weld panel is back");
    assert_eq!(bodies, ["Stud", "Plate"]);
    crate::dialogs::cancel(&mut h.app);

    // an M8 stud with a flange of 9 at (20, -20), 20 long: its shank, 4 from the middle, half way up
    let placed = h.app.run("weld.part.place", json!({"kind":"stud_pt","size":"M8","length":20,"at":[[20, -20, 0]]})).unwrap();
    h.app.session.clear_selection();
    h.frames(3);
    h.step(&json!({"click":{"world":[22.8, -22.8, 10.0]},"double":true})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("the double click opens a panel");
    assert!(matches!(&d.kind, Kind::WeldPart(k) if k.editing == placed["component"].as_u64()), "the part's own panel");
}

/// w530: a stud 10 thick picked by its side with the box d, hidden then, at 5: the panel's symbol, the weld
/// saved and the list give 10, and nothing counts as set on the symbol by hand.
#[test]
fn a_stud_made_in_the_panel_keeps_the_part_s_size_on_its_symbol_w530() {
    use solidcraft_feature_weld::symbol_drawing::Size;
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.cylinder", json!({"base":[0,0,0],"radius":5,"height":20,"operation":"new","body_name":"Stud"})).unwrap();
    let side = [5.0, 0.0, 10.0];
    let index = app.session.world_state().unwrap().body("Stud").unwrap().body.nearest_face(side.into()).unwrap().1;
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![Sel::Face { body: "Stud".into(), index, point: side.into() }];
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Stud);
    state.type_chosen = true;
    // (drawn once: the panel's rows read that the pick is the stud itself)
    rows(&mut app, &mut d, &mut Unpick(None));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(state.panel.stud_picked && state.why.is_none(), "{:?}", state.why);
    let told = state.panel.built.clone();
    let shown = crate::weld_panel::symbol::drawn(&state.panel).unwrap().arrow_side.unwrap().size;
    app.run("weld.create", request(&d).unwrap()).unwrap();
    let saved = app.session.doc.welds[0].clone();
    assert!(saved.settings.symbol_by_hand.is_none(), "{:?}", saved.settings.symbol_by_hand);
    let symbol = saved.settings.symbol_as_built(saved.symbol.as_ref(), &told, 1.0).unwrap();
    for size in [shown, symbol.arrow_side.unwrap().size] {
        assert!(matches!(size, Some(Size::Nominal(v)) if (v - 10.0).abs() < 1e-6), "{size:?}");
    }
    let list = app.run("weld.export", json!({})).unwrap();
    let list: Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
    assert!((list["welds"][0]["sides"][0]["size"]["d"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{list}");
}

/// W979x: a fillet made in the panel along the four lines of a sketched rectangle is all around with the circle in its symbol, and
/// so are both of two rectangles clicked together, the one never shown too; along three of the lines it is not. Taken off
/// by hand it stays off.
#[test]
fn a_new_weld_along_a_closed_sketch_path_has_its_circle_in_the_panel_w979x() {
    let mut app = app();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let mut rectangle = |x: f64| {
        let points = [[x, 0.0], [x + 40.0, 0.0], [x + 40.0, 30.0], [x, 30.0], [x, 0.0]];
        let made = app.run("sketch.line", json!({ "points": points })).unwrap();
        let curves = made["curves"].as_array().unwrap().clone();
        curves.iter().map(|id| Sel::ExternalSketchCurve { sketch, id: id.as_str().unwrap().to_owned() }).collect::<Vec<_>>()
    };
    let (one, two) = (rectangle(0.0), rectangle(100.0));
    app.run("sketch.finish", json!({})).unwrap();
    let both: Vec<Sel> = one.iter().chain(&two).cloned().collect();
    for (what, items, by_hand, want) in [
        ("closed", one.clone(), false, vec![true]),
        ("three lines", one[..3].to_vec(), false, vec![false]),
        ("two", both, false, vec![true, true]),
        ("taken off", one, true, vec![false]),
    ] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items;
        collect_for_type(&mut d);
        follow_picks(&mut app, &mut d);
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        assert_eq!(state.panel.all_around, want[0] || by_hand, "{what}: {:?}", state.why);
        if by_hand {
            state.panel.all_around = false;
            follow_picks(&mut app, &mut d);
        }
        assert!(!event(&mut app, &mut d, WeldPanelEvent::Done), "{what}: {:?}", d.error);
        let made = |w: &solidcraft_engine::doc::weld::WeldRecord| (w.settings.all_around, w.symbol.as_ref().is_some_and(|symbol| symbol.all_round));
        let got: Vec<(bool, bool)> = app.session.doc.welds.iter().map(made).collect();
        assert_eq!(got, want.iter().map(|&on| (on, on)).collect::<Vec<_>>(), "{what}");
        while !app.session.doc.welds.is_empty() {
            app.run("edit.undo", json!({})).unwrap();
        }
    }
}

/// W979p: a stud picked by its side with its plate clicked once is that one stud, and no size is asked; a second click on the
/// plate is a stud more, of the size typed: the panel has the box for it then (W867).
#[test]
fn a_click_more_beside_a_picked_stud_shows_its_size_box_w979p() {
    let mut app = app();
    stud_on_plate(&mut app);
    let world = app.session.world_state().unwrap();
    let face = |body: &str, at: [f64; 3]| {
        let index = world.body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        Sel::Face { body: body.into(), index, point: at.into() }
    };
    let (stud, near, far) = (face("Stud", [5.0, 0.0, 10.0]), face("Plate", [8.0, 0.0, 0.0]), face("Plate", [30.0, 0.0, 0.0]));
    for (items, shown) in [(vec![stud.clone()], false), (vec![stud.clone(), near.clone()], false), (vec![stud, near, far], true)] {
        let clicks = items.len();
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items;
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(WeldType::Stud);
        state.type_chosen = true;
        rows(&mut app, &mut d, &mut Unpick(None));
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.panel.stud_picked, state.panel.stud_places), (true, shown), "{clicks} picks");
    }
}

/// B16-U1: a side chosen before the joint is read holds Done. A solid stud has no other side: the weld is
/// back on the arrow side, the panel says why and Done is not carried out; a T has one, kept as chosen.
#[test]
fn weld_side_the_joint_has_not_is_said_and_holds_done_w447() {
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[160,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.cylinder", json!({"base":[200,0,0],"radius":10,"height":40,"operation":"new","body_name":"Stud"})).unwrap();
    let foot = [210.0, 0.0, 0.0];
    let index = app.session.world_state().unwrap().body("Stud").unwrap().body.nearest_edge(foot.into(), 1e-6).unwrap().unwrap().0;
    let stud = vec![Sel::Edge { body: "Stud".into(), index, point: foot.into() }];
    for (what, items, has) in [("stud", stud, false), ("T", tee(&mut app, 0), true)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = items;
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.type_chosen = true;
        state.panel.side = 1;
        d.op_auto.pending = false;
        hold_unread(&mut d, true);
        assert!(d.op_auto.pending, "{what}: Done waits");
        d.op_auto.ok_waiting = Some(false);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.panel.joint_unread && state.panel.bead_unread, "{what}");
        let running = follow_picks(&mut app, &mut d);
        hold_unread(&mut d, running);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(!state.panel.joint_unread && !state.panel.bead_unread, "{what}: read");
        assert_eq!((state.panel.side, state.panel.both_sides), (usize::from(has), false), "{what}: {:?}", state.why);
        assert_eq!((state.side_lost.is_none(), d.op_auto.ok_waiting.is_some()), (has, has), "{what}");
        // built again on the arrow side it is still said, until the picks go
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(state.side_lost.is_none(), has, "{what}");
        d.inputs[0].items.clear();
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.side_lost.is_none(), "{what}");
    }
}

/// B18-U6: All around on a solid web is on both its sides, so the side chosen is held while it is on,
/// with Done not held up; taken off, the side is back as it was.
#[test]
fn weld_all_around_gives_the_side_chosen_back_w448() {
    let mut app = app();
    let items = tee(&mut app, 0);
    for chosen in [(0, true), (1, false)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items.clone_from(&items);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.type_chosen = true;
        (state.panel.side, state.panel.both_sides) = chosen;
        for around in [false, true, false] {
            let Kind::Weld(state) = &mut d.kind else { panic!() };
            state.panel.all_around = around;
            d.op_auto.ok_waiting = Some(false);
            // (the parts read, built, then built again with the side the joint gave)
            for _ in 0..4 {
                follow_picks(&mut app, &mut d);
            }
            assert!(d.op_auto.ok_waiting.is_some(), "{chosen:?}, all around {around}: Done is not held");
            let Kind::Weld(state) = &d.kind else { panic!() };
            let (shown, held) = if around { ((0, false), Some(chosen)) } else { (chosen, None) };
            assert_eq!((state.panel.side, state.panel.both_sides), shown, "all around {around}: {:?}", state.why);
            assert_eq!((state.panel.side_kept, state.side_lost), (held, None), "{chosen:?}, all around {around}");
            assert_eq!(state.panel.no_other_side.is_some(), around, "{chosen:?}");
        }
    }
}

/// W596: an edited edge weld whose loop is opened by taking an edge off is no longer all around; an edited fillet
/// keeps the mark it was saved with.
#[test]
fn an_edge_taken_off_an_edited_loop_takes_all_around_with_it_w596() {
    let app = app();
    for (kind, kept) in [(WeldType::Edge, false), (WeldType::Fillet, true)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        state.editing = Some(1);
        (state.panel.closed_run, state.panel.all_around) = (true, true);
        read_closed(state, false);
        assert_eq!((state.panel.closed_run, state.panel.all_around), (false, kept), "{kind:?}");
    }
}

/// W596: an edited edge weld round a mitre, whose seam only its bead tells to be a ring, with another pick on it: the
/// joint is read as open long before the bead is built, and All around stays until the bead itself is open. It
/// stays too while every pick is taken out on the way to another.
#[test]
fn an_edited_ring_keeps_all_around_until_its_bead_is_open_w596() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let items = tee(&mut app, 0);
    d.inputs[0].items.clone_from(&items);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Edge);
    state.editing = Some(1);
    (state.panel.closed_run, state.panel.all_around) = (true, true);
    // the joint is read, its bead still being built (its slot is held here, as by the thread that builds)
    let joint = Joint {
        picks: joint_key(state, &items),
        closed: false,
        round_gap: false,
        no_other: None,
        other_types: None,
        other_inside: false,
        no_around: false,
        around: false,
    };
    let building: Slot<Built> = Slot::default();
    state.jobs.build = Some(("before".into(), building.clone()));
    state.jobs.joint = Some(Arc::new(Mutex::new(Some(joint.clone()))));
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!((&state.joint_read, state.bead_read.as_str()), (&joint.picks, ""), "the joint is read, the bead not");
    assert!(state.panel.all_around, "only the bead tells");
    take_joint(state, &joint, false, None);
    assert!(!state.panel.all_around, "the bead is open");

    (state.panel.closed_run, state.panel.all_around, state.jobs.build) = (true, true, None);
    d.inputs[0].items.clear();
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.closed_run, state.panel.all_around), (false, true), "nothing picked");
}

/// B19-U2, B19-U5, B21-U4, B21-U5: a bar and the plate it lies on clicked for a butt weld: the panel takes
/// Flare-bevel by itself, never showing the V's refusal, and draws the flare; Both draws the two channels.
/// A V named by hand and then the flare again leaves no refusal of the V behind.
#[test]
fn weld_on_a_bar_and_its_plate_opens_as_a_flare_bevel_w422() {
    let mut app = app();
    app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[160,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.cylinder", json!({"base":[170,0,10],"radius":10,"height":60,"axis":[1,0,0],"operation":"new","body_name":"Bar"})).unwrap();
    let sel = |app: &SolveApp, body: &str, p: [f64; 3]| {
        let world = app.session.world_state().unwrap();
        let index = world.body(body).unwrap().body.nearest_face(p.into()).unwrap().1;
        Sel::Face { body: body.into(), index, point: p.into() }
    };
    let items = vec![sel(&app, "Bar", [200.0, 10.0, 10.0]), sel(&app, "Plate", [200.0, 30.0, 0.0])];
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = items;
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.type_chosen = true;
    state.panel.pick_type(crate::weld_panel::WeldType::Butt);
    let named = |name: &str| solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == name).unwrap();
    state.panel.groove = named("v");
    follow_picks(&mut app, &mut d);
    let shown = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        (state.panel.groove_name(), state.why.clone(), state.preview.0.lock().unwrap().beads.len())
    };
    let (groove, why, _) = shown(&d);
    assert_eq!((groove, why), ("flare_bevel", None));
    follow_picks(&mut app, &mut d);
    assert_eq!(shown(&d), ("flare_bevel", None, 1));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.both_sides = true;
    follow_picks(&mut app, &mut d);
    assert_eq!(shown(&d), ("flare_bevel", None, 2));
    for name in ["v", "flare_bevel"] {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        (state.panel.groove, state.panel.both_sides) = (named(name), false);
        follow_picks(&mut app, &mut d);
    }
    assert_eq!(shown(&d), ("flare_bevel", None, 1));
}

/// W127: every edge of a foot picked, one side of it flush with the plate's edge and so without a
/// bead: the weld is not all around, and the panel does not tick All around by itself.
#[test]
fn weld_round_a_foot_with_a_flush_side_is_not_all_around_by_itself() {
    let mut app = app();
    app.run("solid.box", json!({"length":120,"width":80,"height":8,"corner":[-60,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":40,"width":40,"height":30,"corner":[-20,-20,0],"operation":"new","body_name":"Post"})).unwrap();
    let world = app.session.world_state().unwrap();
    let post = &world.body("Post").unwrap().body;
    let foot = [[20.0, 0.0, 0.0], [0.0, 20.0, 0.0], [-20.0, 0.0, 0.0], [0.0, -20.0, 0.0]];
    let line: Vec<_> = foot.iter().map(|&p| json!({"edge":p,"body":"Post","index":post.nearest_edge(p.into(), 1e-6).unwrap().unwrap().0})).collect();
    let p = json!({"weld_type":"fillet","size":{"a":3},"picks":{"line":line}});
    let (mut settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    assert!(solidcraft_engine::weld_beads::weld_runs_closed(&settings, &world, &[]), "the edges themselves close a loop");
    let built = solidcraft_engine::weld_beads::build_weld_preview_saving(&mut settings, &world).unwrap();
    assert!(!built.beads.is_empty());
    assert!(!solidcraft_engine::weld_beads::weld_runs_closed(&settings, &world, &built.notices), "{:?}", built.notices);
}

/// W127, the curved bead builder: every edge picked round the foot of an elliptical bar with one flat
/// side, where only the flat side gets a bead. The weld is not all around, and the panel does not
/// tick All around by itself.
#[test]
fn weld_round_a_curved_foot_with_roots_left_out_is_not_all_around_by_itself() {
    let mut app = app();
    for (command, params) in [
        ("solid.box", json!({"length":160,"width":160,"height":8,"corner":[-80,-80,-8],"operation":"new","body_name":"Base"})),
        ("sketch.create", json!({"plane":"XY","name":"S"})),
        ("sketch.ellipse", json!({"center":[10,0],"major":[10,30],"minor_radius":20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"S","distance":40,"operation":"new","body_name":"Post"})),
        ("solid.box", json!({"length":60,"width":100,"height":60,"corner":[20,-50,-5],"operation":"cut","targets":["Post"]})),
    ] {
        app.run(command, params).unwrap();
    }
    let edges = app.run("model.edges", json!({"body":"Post"})).unwrap();
    let flat = |p: &serde_json::Value| p[2].as_f64().unwrap().abs() < 1e-9;
    let foot = edges["edges"].as_array().unwrap().iter().filter(|e| ["start", "mid", "end"].iter().all(|at| flat(&e[*at])));
    let line: Vec<_> = foot.map(|e| json!({"edge":e["mid"],"body":"Post","index":e["index"]})).collect();
    assert!(line.len() > 1, "{line:?}");
    let p = json!({"weld_type":"fillet","size":{"a":3},"picks":{"line":line}});
    let (mut settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    assert!(solidcraft_engine::weld_beads::weld_runs_closed(&settings, &world, &[]), "the edges themselves close a loop");
    let built = solidcraft_engine::weld_beads::build_weld_preview_saving(&mut settings, &world).unwrap();
    assert!(!built.beads.is_empty());
    assert!(built.notices.iter().filter_map(|n| n.text()).any(|told| told.starts_with("No bead on")), "{:?}", built.notices);
    assert!(!solidcraft_engine::weld_beads::weld_runs_closed(&settings, &world, &built.notices), "{:?}", built.notices);
}

/// W122: Done on an edit does not wait for a preview no longer asked for.
#[test]
fn weld_done_drops_a_preview_no_longer_asked_for() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    // a build that never ends, of picks taken out since
    let endless: Slot<Built> = Arc::new(Mutex::new(None));
    state.jobs.build = Some(("before".into(), endless.clone()));
    state.type_chosen = true;
    d.op_auto.ok_waiting = Some(false);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!(Arc::strong_count(&endless), 1, "let go");
    assert!(!state.preview.0.lock().unwrap().beads.is_empty(), "{:?}", state.why);
}

/// W17: "Reset symbol position" puts the edited weld's dragged 3D symbol back in its default
/// place, one undo step.
#[test]
fn weld_panel_resets_the_symbol_position() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let id = app.session.doc.welds[0].id;
    app.run("weld.symbol.place", json!({ "id": id, "offset": [5.0, 10.0, 0.0], "along": 0.2 })).unwrap();
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    assert!(event(&mut app, &mut d, WeldPanelEvent::SymbolPlaceReset));
    assert_eq!(app.session.doc.welds[0].symbol_place, None, "back in its default place");
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.welds[0].symbol_place.is_some(), "one undo step");
}

/// The symbol look of the weld in the panel made the design's: its own parts over what the design
/// has, one undo step, then nothing more to offer; a weld with no look of its own takes it off.
#[test]
fn weld_panel_sets_the_designs_symbol_look() {
    use crate::weld_panel::symbol::look_for_all;
    let mut app = app();
    app.run("weld.symbol.look", json!({ "look": { "line_width": 2.0 } })).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.symbol_look.font_size = Some(20.0);
    assert!(event(&mut app, &mut d, WeldPanelEvent::SymbolLookAll));
    let look = app.session.doc.weld_symbol_look.clone().unwrap();
    assert_eq!((look.font_size, look.line_width), (Some(20.0), Some(2.0)));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!(look_for_all(&state.panel), None, "the design has it");
    state.panel.symbol_look.font_size = None;
    assert!(event(&mut app, &mut d, WeldPanelEvent::SymbolLookAll));
    assert_eq!(app.session.doc.weld_symbol_look, None, "back to the view's own");
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.weld_symbol_look.is_some(), "one undo step");
}

/// W898: a weld renamed while its panel is open, by command or in the Browser, is called by the new name there, and so
/// is the weld it is offered to be fused with.
#[test]
fn an_open_weld_panel_takes_a_new_name_w898() {
    let mut app = app();
    let ids = [0, 1].map(|n| tee_weld(&mut app, n));
    edit(&mut app, ids[0]);
    let mut d = app.dialog.take().unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    assert_eq!((state.editing, state.panel.number.as_str()), (Some(ids[0]), "W1"));
    state.fuse = Some(solidcraft_engine::weld_beads::FuseOffer { id: ids[1], name: "W2".into(), stays: false, extent: None });
    app.run("weld.rename", json!({"id": ids[0], "name": "Rib left"})).unwrap();
    app.run("weld.rename", json!({"id": ids[1], "name": "W7"})).unwrap();
    list_made(&app, state);
    assert_eq!((state.panel.number.as_str(), state.fuse.as_ref().map(|offer| offer.name.as_str())), ("Rib left", Some("W7")));
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    list_made(&app, state);
    assert_eq!(state.panel.number, "W1", "undone");
}

#[test]
fn weld_panel_lists_the_welds_made_and_opens_one_again() {
    use crate::weld_panel::WeldType;
    crate::i18n::install();
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    // the second on a joint of its own (a weld needs picks; a T builds no spot)
    d.inputs[0].items = tee(&mut app, 1);
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let ids: Vec<u64> = app.session.doc.welds.iter().map(|w| w.id).collect();
    assert_eq!(ids.len(), 2);
    let listed = |app: &SolveApp, d: &mut Dialog| {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        list_made(app, state);
        state.panel.made.iter().map(|(id, name, current)| (*id, name.clone(), *current)).collect::<Vec<_>>()
    };
    let fillet = solidcraft_ui_text::tr_by_id("ui.weld.type.fillet");
    assert_eq!(listed(&app, &mut d), [(ids[0], format!("W1 {fillet}"), false), (ids[1], format!("W2 {fillet}"), false)]);
    // the first one opened again in the same panel, the list kept
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(ids[0])));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.editing, state.panel.weld_type), (Some(ids[0]), WeldType::Fillet));
    assert_eq!(listed(&app, &mut d).iter().map(|row| row.2).collect::<Vec<_>>(), [true, false]);
    // placed again: the same weld, not a new row
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    assert_eq!(app.session.doc.welds.len(), 2);
    assert_eq!(listed(&app, &mut d).len(), 2);
}

/// W125: a weld alike a saved one that it runs on into (the fillets on two edges of a post's foot,
/// 20 x 20, that meet at a corner; the back edge meets the front one nowhere) is offered to be fused
/// with it. The offer changes nothing by itself: a new weld goes into the saved one at Done, and so
/// does an edited one into a weld made before it, one undo step.
#[test]
fn a_weld_that_runs_on_into_a_saved_one_alike_is_offered_to_be_fused() {
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":60,"height":8,"corner":[-30,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":20,"width":20,"height":30,"corner":[-10,-10,0],"operation":"new","body_name":"Post"})).unwrap();
    let post = app.session.world_state().unwrap().body("Post").unwrap().body.clone();
    let foot = |at: [f64; 3]| Sel::Edge { body: "Post".into(), index: post.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0, point: at.into() };
    let (front, right, back) = (foot([0.0, -10.0, 0.0]), foot([10.0, 0.0, 0.0]), foot([0.0, 10.0, 0.0]));
    let opened = |app: &mut SolveApp, pick: &Sel| {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        d.inputs[0].items = vec![pick.clone()];
        follow_picks(app, &mut d);
        d
    };
    let offer = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.why.is_none(), "{:?}", state.why);
        state.fuse.as_ref().map(|offer| offer.id)
    };
    let placed = |app: &mut SolveApp, d: &Dialog| app.run("weld.create", request(d).unwrap()).unwrap()["id"].as_u64().unwrap();
    let d = opened(&mut app, &front);
    assert_eq!(offer(&d), None, "no weld to touch");
    let first = placed(&mut app, &d);
    assert_eq!(offer(&opened(&mut app, &back)), None, "the front and the back weld do not touch");
    // another size: touching, not alike
    let mut d = opened(&mut app, &right);
    assert_eq!(offer(&d), Some(first));
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "4".into();
    follow_picks(&mut app, &mut d);
    assert_eq!(offer(&d), None);

    // a new weld goes into the saved one
    let mut d = opened(&mut app, &right);
    let before = app.session.doc.clone();
    fuse_touching(&app, &mut d);
    follow_picks(&mut app, &mut d);
    assert_eq!(offer(&d), None);
    assert_eq!(app.session.doc, before, "nothing changes before Done");
    assert_eq!(placed(&mut app, &d), first);
    let lines = |app: &SolveApp| app.session.doc.welds.iter().map(|w| (w.id, w.settings.picks["line"].len())).collect::<Vec<_>>();
    assert_eq!(lines(&app), [(first, 2)]);

    // an edited weld goes into the one made before it
    let d = opened(&mut app, &back);
    let second = placed(&mut app, &d);
    edit(&mut app, second);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    follow_picks(&mut app, &mut d);
    assert_eq!(offer(&d), Some(first));
    // which says what is not kept of the edited one, which goes (W599)
    let lost = |app: &SolveApp| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        not_kept(app, state)
    };
    assert_eq!(lost(&app), None, "W2 has no name or place of its own");
    app.session.doc_mut().welds[0].label = Some("Rim".into());
    app.run("weld.symbol.place", json!({ "id": first, "offset": [5.0, 10.0, 0.0], "along": 0.2 })).unwrap();
    assert_eq!(lost(&app), None, "the first keeps its own");
    app.run("weld.symbol.place", json!({ "id": second, "offset": [5.0, 10.0, 0.0], "along": 0.2 })).unwrap();
    assert!(lost(&app).is_some_and(|said| said.ends_with("Not kept of W2: where its symbol was put.")), "{:?}", lost(&app));
    app.session.doc_mut().welds[1].label = Some("Edge".into());
    assert!(lost(&app).is_some_and(|said| said.ends_with(": its name and where its symbol was put.")), "{:?}", lost(&app));
    app.session.doc_mut().welds[0].symbol_deleted = true;
    assert!(lost(&app).is_some_and(|said| said.ends_with(" and its symbol.")), "{:?}", lost(&app));
    app.session.doc_mut().welds[0].symbol_deleted = false;
    fuse_touching(&app, &mut d);
    follow_picks(&mut app, &mut d);
    assert_eq!(offer(&d), None);
    assert_eq!(lines(&app), [(first, 2), (second, 1)]);
    assert_eq!(placed(&mut app, &d), first);
    assert_eq!(lines(&app), [(first, 3)]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(lines(&app), [(first, 2), (second, 1)]);
    // the next bead of the panel replaces no weld
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    applied_again(&app, state);
    assert!(request(&d).unwrap().get("replace").is_none());
}

/// W125 (AlexanderMech, 24 Dec 2026): fillets 0 to 50 and 50 to 100 on the foot of a web 100 long are offered to be one, told
/// what comes of it. The weld made first stays, 0 to 100, whether the second is new, or either of them is edited; undo
/// brings both back in one step. No offer with another size, nor with a gap of 10. So it is for two whole welds that meet
/// at the web's corner, but for the From/To; not with the web's back, 10 from the front.
#[test]
fn two_from_to_welds_end_to_end_on_one_joint_are_offered_to_be_fused_w596c() {
    let on_foot = |edited: Option<usize>, from_to: bool| {
        let mut app = app();
        app.run("solid.box", json!({"length":120,"width":60,"height":8,"corner":[-60,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        app.run("solid.box", json!({"length":100,"width":10,"height":30,"corner":[-50,-5,0],"operation":"new","body_name":"Web"})).unwrap();
        let web = app.session.world_state().unwrap().body("Web").unwrap().body.clone();
        let foot = |at: [f64; 3]| Sel::Edge { body: "Web".into(), index: web.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0, point: at.into() };
        let front = foot([0.0, -5.0, 0.0]);
        // (the first, the second and one that does not touch the first)
        let [one, two, apart] = if from_to {
            [(front.clone(), "0", "50"), (front.clone(), "50", "50"), (front, "60", "40")]
        } else {
            [(front, "", ""), (foot([50.0, 0.0, 0.0]), "", ""), (foot([0.0, 5.0, 0.0]), "", "")]
        };
        let opened = |app: &mut SolveApp, (pick, from, length): &(Sel, &str, &str), size: Option<&str>| {
            let mut d = Dialog::for_command(app, "weld.create").unwrap();
            d.inputs[0].items = vec![pick.clone()];
            let Kind::Weld(state) = &mut d.kind else { panic!() };
            state.panel.extent = from_to;
            if from_to {
                (state.panel.extent_start, state.panel.extent_length) = ((*from).into(), (*length).into());
            }
            follow_picks(app, &mut d);
            if let (Some(size), Kind::Weld(state)) = (size, &mut d.kind) {
                state.panel.size.a = size.into();
                follow_picks(app, &mut d);
            }
            d
        };
        let offer = |d: &Dialog| {
            let Kind::Weld(state) = &d.kind else { panic!() };
            assert!(state.why.is_none(), "{:?}", state.why);
            (state.fuse.as_ref().map(|offer| offer.id), one_from_to_told(state).unwrap_or_default())
        };
        let placed = |app: &mut SolveApp, d: &Dialog| app.run("weld.create", request(d).unwrap()).unwrap()["id"].as_u64().unwrap();
        let welds =
            |app: &SolveApp| app.session.doc.welds.iter().map(|w| (w.id, w.settings.extent, w.settings.picks["line"].len())).collect::<Vec<_>>();
        let case = format!("edited {edited:?}, From/To {from_to}");

        let d = opened(&mut app, &one, None);
        let first = placed(&mut app, &d);
        assert_eq!(offer(&opened(&mut app, &two, Some("4.5"))).0, None, "{case}: another size");
        assert_eq!(offer(&opened(&mut app, &apart, None)).0, None, "{case}: apart");
        let mut d = opened(&mut app, &two, None);
        let mut found = first;
        if let Some(k) = edited {
            let second = placed(&mut app, &d);
            edit(&mut app, [first, second][k]);
            d = app.dialog.take().expect("Edit Weld opens the Weld panel");
            follow_picks(&mut app, &mut d);
            found = [second, first][k];
        }
        let (id, told) = offer(&d);
        assert_eq!(id, Some(found), "{case}");
        assert_eq!(told.contains("W1, from 0 mm to 100 mm"), from_to, "{case}: {told}");
        let before = welds(&app);
        fuse_touching(&app, &mut d);
        follow_picks(&mut app, &mut d);
        assert_eq!(offer(&d).0, None, "{case}");
        // (whether it covers the weld it takes in is told by now: Done builds nothing for that)
        let asked = request(&d).unwrap();
        let taken: Vec<u64> = asked["fuse"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        assert!(taken.is_empty() || app.session.weld_cover(&asked, &taken).is_none(), "{case}");
        assert_eq!(welds(&app), before, "{case}: nothing changes before Done");
        assert_eq!(placed(&mut app, &d), first, "{case}: the first stays");
        let want = if from_to { (first, Some([0.0, 100.0]), 1) } else { (first, None, 2) };
        assert_eq!(welds(&app), [want], "{case}");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(welds(&app), before, "{case}: one undo step");
    };
    for edited in [None, Some(0), Some(1)] {
        on_foot(edited, true);
        on_foot(edited, false);
    }
}

/// W125, W596b: butt welds on two walls of a box section's end that meet (60 x 60 x 4, 2 apart), clicked one after the
/// other: the second is offered to be fused with the first, and is then one weld with it.
#[test]
fn a_butt_weld_on_the_next_wall_is_offered_to_be_fused_w599() {
    let mut app = app();
    for (name, x) in [("A", 0), ("B", 82)] {
        app.run("solid.box", json!({"length":80,"width":60,"height":60,"corner":[x,0,0],"operation":"new","body_name":name})).unwrap();
    }
    app.run("solid.box", json!({"length":164,"width":52,"height":52,"corner":[-1,4,4],"operation":"cut","targets":["A","B"]})).unwrap();
    let opened = |app: &mut SolveApp, [y, z]: [f64; 2]| {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        let world = app.session.world_state().unwrap();
        let wall = |body: &str, x: f64| {
            let index = world.body(body).unwrap().body.nearest_face([x, y, z].into()).unwrap().1;
            Sel::Face { body: body.into(), index, point: [x, y, z].into() }
        };
        d.inputs[0].items = vec![wall("A", 40.0), wall("B", 122.0)];
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.type_chosen = true;
        state.panel.pick_type(crate::weld_panel::WeldType::Butt);
        // (once more for the groove read from the plates)
        for _ in 0..3 {
            follow_picks(app, &mut d);
        }
        d
    };
    let offer = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.why.is_none(), "{:?}", state.why);
        state.fuse.as_ref().map(|offer| offer.id)
    };
    let placed = |app: &mut SolveApp, d: &Dialog| app.run("weld.create", request(d).unwrap()).unwrap()["id"].as_u64().unwrap();
    let d = opened(&mut app, [30.0, 60.0]);
    assert_eq!(offer(&d), None, "no weld to touch");
    let top = placed(&mut app, &d);
    assert_eq!(offer(&opened(&mut app, [30.0, 0.0])), None, "the wall opposite");
    let mut d = opened(&mut app, [0.0, 30.0]);
    assert_eq!(offer(&d), Some(top));
    fuse_touching(&app, &mut d);
    for _ in 0..3 {
        follow_picks(&mut app, &mut d);
    }
    assert_eq!(offer(&d), None);
    assert_eq!(placed(&mut app, &d), top);
    assert_eq!(app.session.doc.welds.iter().map(|w| (w.id, w.settings.picks["groove"].len())).collect::<Vec<_>>(), [(top, 4)]);
}

/// The fillet's Tangent Chain (offered with the curved bead builder on): ticked, one edge of a rim
/// with rounded corners stands for the whole rim; unticked, for itself again. Size up to takes out
/// the edge clicked last with its chain.
#[test]
fn weld_tangent_chain_takes_the_rim_one_edge_is_on_and_gives_it_back() {
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Plate"})).unwrap();
    app.run("solid.fillet", json!({"edges":[[-30,-20,4],[30,-20,4],[30,20,4],[-30,20,4]],"radius":5})).unwrap();
    let world = crate::open_meshing::session_world(&app.session);
    let mesh = world.body("Plate").expect("the plate").mesh();
    // the straight edge along the plate's front at height z
    let front = |z: f64| {
        let index = (0..mesh.edges.len())
            .find(|&i| mesh.edges[i].len() >= 2 && mesh.edges[i].iter().all(|p| (p.y + 20.0).abs() < 1e-6 && (p.z - z).abs() < 1e-6))
            .expect("the front edge");
        Sel::Edge { body: "Plate".into(), index, point: mesh.edges[index][0] }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].chain = Some(false);
    d.inputs[0].items = vec![front(8.0)];
    assert!(event(&mut app, &mut d, WeldPanelEvent::SketchChain(true)));
    assert_eq!(d.inputs[0].items.len(), 8, "four straight edges and four arcs");
    assert_eq!(request(&d).unwrap()["picks"]["line"].as_array().unwrap().len(), 8);
    // another rim clicked, then taken out again as the last pick
    d.inputs[0].items.push(front(0.0));
    d.sync_input_chains(&app.session);
    assert_eq!(d.inputs[0].items.len(), 16);
    assert_eq!(take_last_pick(&mut d.inputs[0]), Some(front(0.0)));
    assert_eq!(d.inputs[0].items.len(), 8);
    assert!(take_last_pick(&mut d.inputs[0]).is_none(), "the joint itself stays");
    assert!(event(&mut app, &mut d, WeldPanelEvent::SketchChain(false)));
    assert_eq!(d.inputs[0].items, vec![front(8.0)]);
}

/// W63: the joint clicked in the view, 5 typed and Enter pressed, with no click in the panel: an a5 fillet.
#[test]
fn a_size_typed_after_the_click_and_enter_place_the_fillet_w63() {
    let mut h = crate::scenario::Harness::new();
    tee(&mut h.app, 0);
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    // the web's +x face, which stands on the base
    h.step(&json!({"click":{"world":[4.0, 0.0, 15.0]}})).unwrap();
    h.frames_after_preview(3);
    h.step(&json!({"text":"5"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames_after_preview(3);
    let refused = h.app.dialog.as_ref().map(|d| d.error.clone());
    assert!(refused.is_none(), "Enter closes the panel: {refused:?}");
    let sizes: Vec<_> = h.app.session.doc.welds.iter().map(|w| w.settings.size.get("a").copied()).collect();
    assert_eq!(sizes, [Some(5.0)]);
}

/// W63: the joint clicked in the view, 5 typed, and the key bound to Dialog Apply pressed. The click puts the keyboard
/// in the size box; the key does what New weld bead does all the same: an a5 is saved and the panel stays open for the
/// next weld, nothing picked. Dialog OK's key closes it. Bound to a letter, the key is the box's and runs nothing.
#[test]
fn a_key_bound_to_dialog_apply_saves_the_weld_and_keeps_the_panel_open_w63() {
    for (command, open) in [("ui.dialog_apply", true), ("ui.dialog_ok", false)] {
        let mut h = crate::scenario::Harness::new();
        tee(&mut h.app, 0);
        h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
        h.app.start("weld.create");
        h.frames(2);
        h.step(&json!({"click":{"world":[4.0, 0.0, 15.0]}})).unwrap();
        h.frames_after_preview(3);
        h.step(&json!({"text":"5"})).unwrap();
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "a value box has the keyboard");
        crate::keymap::bind(&mut h.app, command, "K", true).unwrap();
        h.step(&json!({"key":"K"})).unwrap();
        h.frames_after_preview(3);
        assert!(h.app.session.doc.welds.is_empty() && h.app.dialog.is_some(), "{command}: a letter is typed, not run");
        crate::keymap::bind(&mut h.app, command, "F9", false).unwrap();
        h.step(&json!({"key":"F9"})).unwrap();
        h.frames_after_preview(3);
        let sizes: Vec<_> = h.app.session.doc.welds.iter().map(|w| w.settings.size.get("a").copied()).collect();
        let refused = h.app.dialog.as_ref().map(|d| d.error.clone());
        assert_eq!((sizes, h.app.dialog.is_some()), (vec![Some(5.0)], open), "{command}: {refused:?}");
        let Some(d) = &h.app.dialog else { continue };
        let Kind::Weld(state) = &d.kind else { panic!("Weld dialog remains active") };
        assert_eq!((state.panel.number.as_str(), d.inputs[0].items.len()), ("W2", 0));
    }
}

/// W63: before any click a pale disc lies under the pointer where a spot, or a stud placed by a click, would go:
/// 5 across, square to the base's top. A stud picked by its own part has none.
#[test]
fn a_spot_or_a_stud_shows_its_disc_before_the_first_click_w63() {
    let mut app = app();
    tee(&mut app, 0);
    let at = cad_values::Vec3::new(20.0, 3.0, 0.0);
    let index = app.session.world_state().unwrap().body("Base0").unwrap().body.nearest_face([20.0, 3.0, 0.0].into()).unwrap().1;
    app.viewport.hover = Some(crate::viewport::Hit::Face { body: "Base0".into(), index, point: at });
    for (kind, stud_picked, shown) in [(WeldType::Spot, false, true), (WeldType::Stud, false, true), (WeldType::Stud, true, false)] {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.pick_type(kind);
        state.panel.stud_picked = stud_picked;
        follow_picks(&mut app, &mut d);
        app.dialog = Some(d);
        let disc = hover_spot(&app).map(|spot| (spot.at, spot.normal, spot.across));
        assert_eq!(disc, shown.then_some(([20.0, 3.0, 0.0], [0.0, 0.0, 1.0], 5.0)), "{kind:?}, picked by its part: {stud_picked}");
        app.dialog = None;
    }
}

#[test]
fn weld_dialog_left_new_bead_target_saves_and_keeps_the_tool_open() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(3);
    let picks = tee(&mut h.app, 0);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks;
    h.frames(1);
    let apply = crate::scenario::rect_of("dialog:apply").expect("left New weld bead target");
    let cancel = crate::scenario::rect_of("dialog:cancel").unwrap();
    assert!(apply.right() <= cancel.left());
    h.step(&json!({"click":[apply.center().x, apply.center().y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.welds.len(), 1);
    let dialog = h.app.dialog.as_ref().expect("New weld bead keeps the tool open");
    let Kind::Weld(state) = &dialog.kind else { panic!("Weld dialog remains active") };
    let made: Vec<u64> = state.panel.made.iter().map(|row| row.0).collect();
    assert_eq!(made, [h.app.session.doc.welds[0].id], "listed under Welds made (W527)");
    assert_eq!(state.panel.number, "W2");
    let cancel = crate::scenario::rect_of("dialog:cancel").unwrap();
    h.step(&json!({"click":[cancel.center().x, cancel.center().y]})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.welds.len(), 1);
}

/// W527: New weld bead, then Done, clicked on screen: the feet of two T joints 100 mm apart are a fillet each
/// (W512). New weld bead lists both under Welds made; one undo takes back the two Done made.
#[test]
fn new_weld_bead_and_done_on_screen_make_every_weld_listed_w527() {
    let mut h = crate::scenario::Harness::new();
    let feet: Vec<Sel> = (0..4).flat_map(|n| tee(&mut h.app, n)).collect();
    h.app.start("weld.create");
    h.frames(2);
    for (button, picks, open) in [("dialog:apply", &feet[..2], true), ("dialog:ok", &feet[2..], false)] {
        h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks.to_vec();
        h.frames_after_preview(3);
        let at = crate::scenario::rect_of(button).expect(button).center();
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
        h.frames_after_preview(3);
        assert_eq!(h.app.dialog.is_some(), open, "{button}");
        let Some(d) = &h.app.dialog else { continue };
        let Kind::Weld(state) = &d.kind else { panic!() };
        let ids: Vec<u64> = h.app.session.doc.welds.iter().map(|w| w.id).collect();
        assert_eq!((ids.len(), state.panel.made.iter().map(|row| row.0).collect::<Vec<_>>()), (2, ids), "{:?}", d.error);
    }
    assert_eq!(h.app.session.doc.welds.len(), 4);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.welds.len(), 2, "one undo takes back both");
}

/// W527: a fillet's two faces and a spot weld's point, picked before the panel opens on its Fillet, whose clicks
/// take no point: the point stays, before the welds are told and after; New weld bead makes both; the last one's
/// type is not taken as chosen by hand. The point alone is a spot weld, and so with a face that names no weld.
#[test]
fn picks_of_two_types_stay_and_are_both_made_on_screen_w527() {
    use crate::weld_panel::WeldType;
    let mut h = crate::scenario::Harness::new();
    tee(&mut h.app, 0);
    h.app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":[200,-20,-8],"operation":"new","body_name":"Far"})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let level = |f: usize| body.face_square_level(f, n.into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let point = Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(-20.0, 10.0, 0.0) };
    let picks = vec![face("Base0", [0.0, 0.0, 1.0], [15.0, 0.0, 0.0]), face("Web0", [1.0, 0.0, 0.0], [4.0, 0.0, 15.0]), point];
    for items in [picks[2..].to_vec(), vec![face("Far", [0.0, 0.0, 1.0], [220.0, 0.0, 0.0]), picks[2].clone()]] {
        let mut d = Dialog::for_command(&h.app, "weld.create").unwrap();
        d.inputs[0].items.clone_from(&items);
        rows(&mut h.app, &mut d, &mut Unpick(None));
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.panel.weld_type, &d.inputs[0].items), (WeldType::Spot, &items));
    }
    h.app.start("weld.create");
    h.frames(2);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks;
    h.frames_after_preview(3);
    let d = h.app.dialog.as_ref().expect("the Weld panel");
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((d.inputs[0].items.len(), state.mixed.rows.len(), state.panel.weld_type), (3, 2, WeldType::Fillet), "{:?}", state.why);
    let at = crate::scenario::rect_of("dialog:apply").expect("New weld bead").center();
    h.step(&json!({"click":[at.x, at.y]})).unwrap();
    h.frames_after_preview(3);
    let types: Vec<&str> = h.app.session.doc.welds.iter().map(|w| w.settings.weld_type.as_str()).collect();
    let d = h.app.dialog.as_ref().expect("New weld bead keeps the panel open");
    assert_eq!(types, ["fillet", "spot"], "{:?}", d.error);
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.made.len(), state.type_chosen), (2, false));
}

/// W527: a click in the view gives the keyboard back to a value box of the panel. Esc then lets a picked length,
/// or Instances to skip, go and keeps the panel with its picks; the next Esc closes it.
#[test]
fn escape_from_a_value_box_lets_a_picked_length_go_first_w527() {
    for skipping in [false, true] {
        let mut h = crate::scenario::Harness::new();
        let foot = tee(&mut h.app, 0);
        h.app.start("weld.create");
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the Weld panel");
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.spans = true;
        d.inputs[0].items = foot;
        h.frames_after_preview(3);
        let d = h.app.dialog.as_mut().expect("the Weld panel");
        // (what a click in the view asks for, `viewport.rs`)
        d.restore_value_focus = true;
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        (state.panel.section_picked, state.panel.skipping) = ((!skipping).then_some((false, 1)), skipping);
        h.frames(2);
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "a value box has the keyboard");
        h.step(&json!({"key": "Escape"})).unwrap();
        let d = h.app.dialog.as_ref().expect("the first Esc keeps the panel open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.panel.section_picked, state.panel.skipping), (None, false));
        assert_eq!(d.inputs[0].items.len(), 1, "the joint stays picked");
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(h.app.dialog.is_none(), "the next Esc closes the panel");
    }
}

/// W553: Esc closes the innermost open thing only, one a press: the Quality list in Define weld, that window (with
/// the keyboard in its Note box), then the panel. What is set and typed in the window stays. With and without the
/// view's status chips, which route Esc by another way.
#[test]
fn escape_closes_the_list_then_define_weld_then_the_panel_w553() {
    for status in [true, false] {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.viewport_analysis_status = status;
        h.app.preferences.viewport_section_status = status;
        let foot = tee(&mut h.app, 0);
        h.app.start("weld.create");
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the Weld panel");
        d.inputs[0].items = foot;
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.symbol_open = true;
        state.panel.quality = "ISO 5817-C".into();
        h.frames_after_preview(3);
        // (whether Define weld is open, its quality and note, and the picks)
        let left = |h: &crate::scenario::Harness| {
            let d = h.app.dialog.as_ref().expect("the panel stays open");
            let Kind::Weld(state) = &d.kind else { panic!() };
            (state.panel.symbol_open, state.panel.quality.clone(), state.panel.tail_text.clone(), d.inputs[0].items.len())
        };
        h.step(&json!({"click":{"handle":"dialog:Quality"}})).unwrap();
        h.frames(2);
        assert!(egui::Popup::is_any_open(&h.ctx), "the Quality list is open");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(!egui::Popup::is_any_open(&h.ctx), "the first Esc closes the list");
        assert_eq!(left(&h), (true, "ISO 5817-C".to_owned(), String::new(), 1), "and nothing else, status {status}");
        h.step(&json!({"click":{"handle":"dialog:Note"}})).unwrap();
        h.step(&json!({"text": "by hand"})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert_eq!(left(&h), (false, "ISO 5817-C".to_owned(), "by hand".to_owned(), 1), "the second closes Define weld, status {status}");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "the third closes the panel");
    }
}

/// W553: the pointer on a picked face's row in the panel lights that face as the pointer on it in the view lights
/// it before it is picked. It had neither that fill nor the pick's.
#[test]
fn hovering_a_picked_faces_row_fills_the_face_w553() {
    use crate::scenario::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    tee(&mut h.app, 0);
    // (the web is x -4 to 4, y -20 to 20, z 0 to 30: a point on its +x face)
    let pick = crate::dialogs::face_sel(&h.app.session, cad_values::Vec3::new(4.0, 10.0, 15.0)).expect("the web's face");
    h.app.start("weld.create");
    h.frames(2);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = vec![pick.clone()];
    h.frames_after_preview(3);
    let row = "dialog:list:Geometry:0:remove";
    for _ in 0..10 {
        let body = rect_of("dialog:body:viewport").expect("the panel's body");
        if body.shrink(20.0).contains(handle_at(row).expect("the pick's row")) {
            break;
        }
        h.call("ui.scroll", json!({"x": body.center().x, "y": body.center().y, "delta": -100.0}));
        h.frames(40);
    }
    h.step(&json!({"move":{"handle":row}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().expect("the Weld panel").list_hover, Some((0, pick)), "the row is under the pointer");
    assert!(matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::Face { body, .. }) if body == "Web0"));
    // Bytes of fill drawn over the model: a face lit in the model's own colours is in `hover_faces`.
    let fill = |h: &crate::scenario::Harness| {
        let scene = crate::viewport::build_highlight(&h.app);
        scene.hover_faces.len() + scene.merged().tris.len()
    };
    let on_row = fill(&h);
    let d = h.app.dialog.as_mut().expect("the Weld panel");
    d.list_hover = None;
    d.inputs[0].items.clear();
    let unpicked = fill(&h);
    h.app.viewport.hover = None;
    let bare = fill(&h);
    assert!(unpicked > bare, "a face under the pointer is filled: {unpicked}, {bare}");
    assert_eq!(on_row, unpicked, "the row fills its face just so");
}

/// W576: the panel used as a person uses it, for every weld type: its rows set by the shared tool host's own path ([`rows`], [`place`]), and
/// its buttons, keys, arrows and corners on screen.
mod through_the_panel {
    use super::*;

    /// W576: one way to set a row of the panel: a place in its choices, its tick, a text or a number typed, a key of its list, or its
    /// button.
    #[derive(Clone, Debug, PartialEq)]
    enum Way {
        At(usize),
        Flip,
        Text(String),
        Number(f64),
        Key(String),
        Click,
    }

    /// W576: a person at the panel, in the place of the shared tool host's drawing: every row that can be set now with the ways to set it,
    /// and what the panel tells. It sets the one row `turn`, as that row's control does.
    #[derive(Default)]
    struct Hand {
        turn: Option<(String, Way)>,
        turned: bool,
        rows: Vec<(String, Vec<Way>)>,
        told: Vec<String>,
    }

    /// W576: what is typed into the box `id`, which shows `now`: four fifths of its number.
    fn typed_over(id: &str, now: &str) -> String {
        match (id, crate::ui_kit::parse_number(now).filter(|v| *v != 0.0)) {
            // (counts; layers and passes; a layer thinner than one pass lays)
            ("span_count" | "size_n", _) => "2".into(),
            ("passes_layout", _) => "2, 2".into(),
            ("pass_height", _) => "1.5".into(),
            // (a fillet's penetration is over its throat of 3)
            ("size_s", None) => "4".into(),
            ("extent_start", None) => "10".into(),
            (_, None) => "3".into(),
            (_, Some(v)) => format!("{:.3}", v * 0.8),
        }
    }

    impl Hand {
        fn asked(&self, id: &str) -> Option<Way> {
            self.turn.as_ref().filter(|(row, _)| row == id).map(|(_, way)| way.clone())
        }

        fn choice(&mut self, id: &str, count: usize, selected: &mut usize, off: &[usize]) {
            let now = *selected;
            self.rows.push((id.to_owned(), (0..count).filter(|k| *k != now && !off.contains(k)).map(Way::At).collect()));
            if let Some(Way::At(k)) = self.asked(id) {
                *selected = k;
                self.turned = true;
            }
        }

        fn text(&mut self, id: &str, value: &mut String, shown: &str) -> bool {
            let now = if value.trim().is_empty() { shown } else { value.as_str() };
            let way = Way::Text(typed_over(id, now));
            self.rows.push((id.to_owned(), vec![way]));
            let Some(Way::Text(text)) = self.asked(id) else { return false };
            *value = text;
            self.turned = true;
            true
        }

        fn list(&mut self, id: &str, keys: Vec<String>, chosen: &mut Option<String>) {
            self.rows.push((id.to_owned(), keys.into_iter().map(Way::Key).collect()));
            if let Some(Way::Key(key)) = self.asked(id) {
                *chosen = Some(key);
                self.turned = true;
            }
        }

        /// A button pressed when it is asked for.
        fn press(&mut self, id: &str, clicked: &mut bool) {
            if self.asked(id) == Some(Way::Click) {
                *clicked = true;
                self.turned = true;
            }
        }

        fn see(&mut self, id: &str, element: crate::tool_form::Element<'_>) {
            use crate::tool_form::{Accessory, Control, Element, Numeric};
            match element {
                Element::Choice { selected, options, .. } => self.choice(id, options.len(), selected, &[]),
                Element::Toggle(_, value) => {
                    self.rows.push((id.to_owned(), vec![Way::Flip]));
                    if self.asked(id) == Some(Way::Flip) {
                        *value = !*value;
                        self.turned = true;
                    }
                }
                Element::Text { value, placeholder, changed, .. } => {
                    let typed = self.text(id, value, placeholder);
                    if let Some(changed) = changed {
                        *changed |= typed;
                    }
                }
                Element::Numeric(Numeric::Number(_, value, range, ..) | Numeric::Resettable(_, value, range, ..)) => {
                    let to = (*value * 0.8).clamp(*range.start(), *range.end());
                    self.rows.push((id.to_owned(), vec![Way::Number(to)]));
                    if let Some(Way::Number(to)) = self.asked(id) {
                        *value = to;
                        self.turned = true;
                    }
                }
                Element::Action { enabled, clicked, .. } if enabled => self.press(id, clicked),
                Element::Section { children, .. } => crate::dialogs::tool_body::ToolBody::fields(self, children),
                Element::Status(text, _) => self.told.push(text.to_owned()),
                Element::Hint(text) if id.starts_with("weld_") => self.told.push(text.to_owned()),
                Element::Accessory(Accessory::WeldSize(section)) => {
                    for row in section.rows {
                        self.text(&format!("size_{}", row.name), row.value, row.placeholder);
                    }
                }
                Element::Accessory(Accessory::Dimension { value, placeholder, .. }) => {
                    self.text(id, value, placeholder);
                }
                Element::Accessory(Accessory::SpotLooks { labels, selected, off }) => self.choice(id, labels.len(), selected, off),
                // (a closed section is opened, as its rows are)
                Element::Accessory(Accessory::Disclosure { expanded, .. }) => *expanded = true,
                Element::Accessory(Accessory::Palette { chosen, .. }) => {
                    if let Some(Way::Key(key)) = self.asked(id) {
                        *chosen = Some(key);
                        self.turned = true;
                    }
                }
                Element::Accessory(Accessory::GeometryPick(_, outcome)) => match self.asked(id) {
                    // (the x of a row of the pick list; the box itself)
                    Some(Way::At(k)) => {
                        outcome.removed = Some(k);
                        self.turned = true;
                    }
                    Some(Way::Click) => {
                        outcome.activate = true;
                        self.turned = true;
                    }
                    _ => {}
                },
                Element::Accessory(Accessory::ColourGrid { items, chosen, .. }) => {
                    let keys = items.iter().filter(|item| !item.selected).map(|item| item.key.clone()).collect();
                    self.list(id, keys, chosen);
                }
                Element::Control(Control::Icons { labels, selected, off, .. }) => {
                    let off: Vec<usize> = off.iter().map(|(k, _)| *k).collect();
                    self.choice(id, labels.len(), selected, &off);
                }
                Element::Control(Control::Search { options, current, chosen, .. }) => {
                    let (named, other) = (current.to_owned(), format!("{current} \u{b7} "));
                    let others = options.iter().filter(|(_, label, _)| *label != named && !label.starts_with(&other));
                    self.list(id, others.map(|(key, ..)| (*key).to_owned()).collect(), chosen);
                }
                // (Instances to skip: it opens the boxes in the view, and is no setting)
                Element::Control(Control::Pick { pick, .. }) => self.press(id, pick),
                _ => {}
            }
        }
    }

    impl crate::dialogs::tool_body::ToolBody for Hand {
        fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {}
        fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
            for field in fields.into_iter().filter(|field| field.enabled) {
                self.see(field.id, field.element);
            }
        }
    }

    /// W576: the panel drawn once, the row `turn` set in it.
    fn drawn_once(app: &mut SolveApp, d: &mut Dialog, turn: Option<(&str, Way)>) -> Hand {
        let mut hand = Hand { turn: turn.map(|(row, way)| (row.to_owned(), way)), ..Default::default() };
        rows(app, d, &mut hand);
        hand
    }

    /// W576: what [`at_rest`] says of a panel that goes on changing by itself.
    const RESTLESS: &str = "the panel never comes to rest";

    /// W576: the panel drawn until nothing changes in it any more.
    fn at_rest(app: &mut SolveApp, d: &mut Dialog) -> Result<Hand, String> {
        let mut last = None;
        for _ in 0..14 {
            let hand = drawn_once(app, d, None);
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            let now = Some((state.previewed.clone(), hand.rows.clone(), hand.told.clone()));
            if now == last && state.jobs.build.is_none() {
                return Ok(hand);
            }
            last = now;
        }
        Err(RESTLESS.to_owned())
    }

    /// W576: rows set one after the other, each once the panel is at rest.
    fn turn_rows(app: &mut SolveApp, d: &mut Dialog, turns: &[(&str, Way)]) -> Result<(), String> {
        for (row, way) in turns {
            if !drawn_once(app, d, Some((*row, way.clone()))).turned {
                return Err(format!("there is no row {row} to set to {way:?}"));
            }
            at_rest(app, d)?;
        }
        Ok(())
    }

    /// W576: the parts of a joint for a weld of type `kind`, along y round y = 300 n and 120 long (three intermittent lengths of 10 fit at
    /// the 30 the panel opens with), and what is clicked on them for it.
    fn joint_for(app: &mut SolveApp, kind: WeldType, n: u32) -> Vec<Sel> {
        let y = 300.0 * f64::from(n);
        let mut solid = |name: &str, x: f64, z: f64, length: f64, height: f64| {
            let corner = [x, y - 60.0, z];
            let p = json!({"length":length,"width":120,"height":height,"corner":corner,"operation":"new","body_name":format!("{name}{n}")});
            app.run("solid.box", p).unwrap();
        };
        let clicks: Vec<[f64; 3]> = match kind {
            WeldType::Fillet | WeldType::Tack => {
                solid("Base", -30.0, -8.0, 60.0, 8.0);
                solid("Web", -4.0, 0.0, 8.0, 30.0);
                vec![[4.0, 0.0, 0.0]]
            }
            // (a square gap of 1 between plates of 4, one of its faces)
            WeldType::Butt => {
                solid("Left", -61.0, -4.0, 60.0, 4.0);
                solid("Right", 0.0, -4.0, 60.0, 4.0);
                vec![[-1.0, 0.0, -2.0]]
            }
            WeldType::Edge => {
                solid("Lower", -30.0, 0.0, 60.0, 3.0);
                solid("Upper", -30.0, 3.0, 60.0, 3.0);
                vec![[30.0, 0.0, 1.5]]
            }
            // (a hole of 20 through the upper plate, its wall)
            WeldType::Plug => {
                solid("Under", -40.0, -8.0, 80.0, 8.0);
                solid("Over", -40.0, 0.0, 80.0, 8.0);
                vec![[10.0, 0.0, 4.0]]
            }
            WeldType::Spot | WeldType::Seam => {
                solid("Low", -40.0, 0.0, 80.0, 2.0);
                solid("High", -40.0, 2.0, 80.0, 2.0);
                if kind == WeldType::Spot { vec![[0.0, -15.0, 4.0], [0.0, 15.0, 4.0]] } else { vec![[0.0, 0.0, 4.0]] }
            }
            WeldType::Stud => {
                solid("Plate", -40.0, -8.0, 80.0, 8.0);
                vec![[10.0, 0.0, 0.0]]
            }
            WeldType::Surfacing => {
                solid("Bar", -15.0, -8.0, 30.0, 8.0);
                vec![[0.0, 0.0, 0.0]]
            }
            // (one face of each of two parts that touch)
            WeldType::Interface => {
                solid("Base", -30.0, -8.0, 60.0, 8.0);
                solid("Web", -4.0, 0.0, 8.0, 30.0);
                vec![[4.0, 0.0, 15.0], [-20.0, 0.0, 0.0]]
            }
        };
        if kind == WeldType::Plug {
            let hole = json!({"base":[0.0,y,0.0],"radius":10,"height":8,"operation":"cut","targets":[format!("Over{n}")]});
            app.run("solid.cylinder", hole).unwrap();
        }
        let click = |at: &[f64; 3]| {
            let at = cad_values::Vec3::new(at[0], y + at[1], at[2]);
            let edge = matches!(kind, WeldType::Fillet | WeldType::Tack);
            let pick = if edge { crate::dialogs::edge_sel(&app.session, at) } else { crate::dialogs::face_sel(&app.session, at) };
            pick.expect("a click on the part")
        };
        clicks.iter().map(click).collect()
    }

    /// W576: a new sketch on XY with these lines, each as the view picks it.
    fn sketch_lines(app: &mut SolveApp, lines: &[[[f64; 2]; 2]]) -> Vec<Sel> {
        let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let mut picks = Vec::new();
        for line in lines {
            let made = app.run("sketch.line", json!({ "points": line })).unwrap();
            picks.push(Sel::ExternalSketchCurve { sketch, id: made["curves"][0].as_str().unwrap().to_owned() });
        }
        app.run("sketch.finish", json!({})).unwrap();
        picks
    }

    /// W576: a type's name in the design.
    fn name_of(kind: WeldType) -> &'static str {
        kind.info().label.strip_prefix("ui.weld.type.").unwrap()
    }

    /// W576: the Weld panel opened, `kind` clicked in its row of types, then `picks` clicked one by one.
    fn opened_for(app: &mut SolveApp, kind: WeldType, picks: &[Sel]) -> Result<Dialog, String> {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        turn_rows(app, &mut d, &[("weld_type", Way::Key(kind.info().icon.to_owned()))])?;
        for pick in picks {
            d.pick(&app.session, pick.clone());
            at_rest(app, &mut d)?;
        }
        Ok(d)
    }

    /// W576: OK as the shared tool host carries it out ([`place`]), on a copy of the panel: the first weld it made, or its refusal.
    fn ok_pressed(app: &mut SolveApp, d: &Dialog) -> Result<u64, String> {
        let mut d = d.clone();
        place(app, &mut d)?;
        let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
        state.placed.first().copied().ok_or_else(|| "OK made no weld and did not say why".to_owned())
    }

    /// W576: the design taken back to `steps` steps of undo.
    fn undone_to(app: &mut SolveApp, steps: usize) {
        while app.session.undo.len() > steps {
            app.run("edit.undo", json!({})).unwrap();
        }
    }

    /// W576: what a weld comes to in the design: its beads, each by its volume, its box and its faces; its symbol; how both look; and what is
    /// told of it.
    #[derive(Clone, Debug, Default)]
    struct Outcome {
        beads: Vec<[f64; 8]>,
        symbol: String,
        look: String,
        told: Vec<String>,
    }

    impl Outcome {
        fn of(app: &SolveApp, id: u64, told: Vec<String>) -> Self {
            let weld = app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved");
            let world = crate::open_meshing::shown_world(app);
            let beads = world.bodies.iter().filter(|b| app.session.weld_of_body(&b.name) == Some(id)).map(|b| {
                let (at, volume) = (b.body.exact_bounds().unwrap(), b.body.volume_at(1e-6).unwrap_or(0.0));
                [volume, at.min.x, at.min.y, at.min.z, at.max.x, at.max.y, at.max.z, b.body.face_count() as f64]
            });
            let s = &weld.settings;
            let look = format!("{:?}", (s.bead_colour, s.plain_texture, &s.symbol_look));
            Self { beads: beads.collect(), symbol: format!("{:?}", weld.symbol), look, told }
        }

        /// (to a ten-thousandth: far under what any size typed here changes)
        fn same_beads(&self, other: &Self) -> bool {
            let near = |(a, b): (&[f64; 8], &[f64; 8])| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
            self.beads.len() == other.beads.len() && self.beads.iter().zip(&other.beads).all(near)
        }

        fn same(&self, other: &Self) -> bool {
            self.same_beads(other) && (&self.symbol, &self.look, &self.told) == (&other.symbol, &other.look, &other.told)
        }
    }

    /// W576: weld `id` as the design file has it, by name, its settings among the rest.
    fn written(app: &SolveApp, id: u64) -> std::collections::BTreeMap<String, Value> {
        let weld = app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved");
        let mut all = serde_json::to_value(weld).unwrap();
        let settings = all.as_object_mut().unwrap().remove("settings").unwrap();
        [all, settings].iter().flat_map(|part| part.as_object().unwrap().iter()).map(|(key, value)| (key.clone(), value.clone())).collect()
    }

    /// W576: what differs between a weld as [`written`] before and after, in words.
    fn differing(before: &std::collections::BTreeMap<String, Value>, after: &std::collections::BTreeMap<String, Value>) -> Vec<String> {
        let names: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        let changed = names.into_iter().filter(|name| before.get(*name) != after.get(*name));
        changed.map(|name| format!("{name} was {:?}, is {:?}", before.get(name), after.get(name))).collect()
    }

    /// W576: Edit Weld on weld `id`, and OK with nothing changed: all that this changes.
    fn edited_unchanged(app: &mut SolveApp, id: u64) -> Vec<String> {
        let (before, beads) = (written(app, id), Outcome::of(app, id, Vec::new()));
        edit(app, id);
        let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
        if let Err(why) = at_rest(app, &mut d).and_then(|_| ok_pressed(app, &d)) {
            return vec![format!("refused: {why}")];
        }
        let mut changed = differing(&before, &written(app, id));
        if !Outcome::of(app, id, Vec::new()).same_beads(&beads) {
            changed.push("its beads".to_owned());
        }
        changed
    }

    /// W576: a panic as a failure in words.
    fn panicked(why: &(dyn std::any::Any + Send)) -> String {
        let words = why.downcast_ref::<String>().cloned().or_else(|| why.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        format!("panicked: {}", words.unwrap_or_default())
    }

    /// W576: the panel at rest, what OK makes of it (a refusal: no bead, and its words) and what Edit Weld with nothing changed then changes;
    /// the design taken back. A panic on the way is a failure of this case alone.
    fn tried(app: &mut SolveApp, d: &mut Dialog) -> Result<(Hand, Outcome, Vec<String>), String> {
        let steps = app.session.undo.len();
        let run = || -> Result<(Hand, Outcome, Vec<String>), String> {
            let hand = at_rest(app, d)?;
            let (made, changed) = match ok_pressed(app, d) {
                Ok(id) => (Outcome::of(app, id, hand.told.clone()), edited_unchanged(app, id)),
                Err(why) => (Outcome { told: vec![why], ..Default::default() }, Vec::new()),
            };
            Ok((hand, made, changed))
        };
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|why| Err(panicked(why.as_ref())));
        undone_to(app, steps);
        done
    }

    /// W576: `case` for each of `cases`, three side by side, each on a thread of its own: all that failed or panicked is told together, each
    /// with its case, and stops no other.
    fn side_by_side<T: Copy + Send + std::fmt::Debug>(cases: &[T], case: impl Fn(T) -> Result<(), String> + Sync) {
        crate::i18n::install();
        let case = &case;
        let mut wrong = Vec::new();
        for some in cases.chunks(3) {
            std::thread::scope(|scope| {
                let running: Vec<_> = some.iter().map(|&one| (one, scope.spawn(move || case(one)))).collect();
                for (one, run) in running {
                    if let Err(why) = run.join().unwrap_or_else(|why| Err(panicked(why.as_ref()))) {
                        wrong.push(format!("{one:?}: {why}"));
                    }
                }
            });
        }
        assert!(wrong.is_empty(), "{} of {} cases:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    }

    /// W576: whether the row `id` sets only how the bead and the symbol look: these are gone through beside the others.
    fn of_the_look(id: &str) -> bool {
        id.starts_with("bead_") || id.starts_with("symbol_")
    }

    /// W576: every row the panel offers for a weld of type `kind` on `picks`, and every row those bring, set in every way once. Each has to
    /// change the weld saved, its symbol, how they look or what is told, or bring rows of its own (AlexanderMech: an option that does nothing is
    /// a bug), and Edit Weld with nothing changed has to save it as it was. `starts`: rows set first, with the rows to go through again then;
    /// the first goes through all. `looks`: the rows [`of_the_look`], or all the others. The settings that end in a refusal pass.
    fn every_row(app: &mut SolveApp, kind: WeldType, picks: &[Sel], looks: bool, starts: &[(Vec<(&str, Way)>, Vec<&str>)]) -> Result<(), String> {
        let joint = match picks.first() {
            Some(Sel::Face { .. } | Sel::Edge { .. }) => "parts",
            Some(Sel::Profile { .. }) => "sketched contour",
            _ => "sketched line",
        };
        let (mut wrong, mut count) = (Vec::new(), 0);
        let mut seen: std::collections::BTreeSet<String> = Default::default();
        for (first, again) in starts {
            seen.retain(|row| !again.contains(&row.as_str()));
            let start = if first.is_empty() { "as it opens".to_owned() } else { format!("{first:?}") };
            let opened = opened_for(app, kind, picks).and_then(|mut d| turn_rows(app, &mut d, first).map(|()| d));
            let d = match opened {
                Ok(d) => d,
                Err(why) => {
                    wrong.push(format!("{start}: {why}"));
                    continue;
                }
            };
            let mut todo = std::collections::VecDeque::from([(start.clone(), d)]);
            while let Some((path, mut d)) = todo.pop_front() {
                let (hand, before, changed) = match tried(app, &mut d) {
                    Ok(tried) => tried,
                    Err(why) => {
                        wrong.push(format!("{path}: {why}"));
                        continue;
                    }
                };
                if path == start {
                    wrong.extend(changed.iter().map(|what| format!("{path}, Edit Weld and OK with nothing changed: {what}")));
                }
                // (told above, or as a refusal: with no weld to compare, no row can be judged)
                if before.beads.is_empty() {
                    if path == start {
                        wrong.push(format!("{path}: not built: {:?}", before.told));
                    }
                    continue;
                }
                // (what an edit changes of this weld already is not told again of every row)
                let known: Vec<String> = changed.iter().filter_map(|what| what.split(' ').next().map(str::to_owned)).collect();
                for (row, ways) in &hand.rows {
                    if of_the_look(row) != looks || !seen.insert(row.clone()) {
                        continue;
                    }
                    for way in ways {
                        count += 1;
                        let name = format!("{path}, {row} {way:?}");
                        let mut d = d.clone();
                        if !drawn_once(app, &mut d, Some((row.as_str(), way.clone()))).turned {
                            wrong.push(format!("{name}: cannot be set"));
                            continue;
                        }
                        let (now, after, changed) = match tried(app, &mut d) {
                            Ok(tried) => tried,
                            Err(why) => {
                                wrong.push(format!("{name}: {why}"));
                                continue;
                            }
                        };
                        let new: Vec<&String> = now.rows.iter().map(|row| &row.0).filter(|id| !hand.rows.iter().any(|row| row.0 == **id)).collect();
                        // (an own tolerance value says something only of a joint past it: [`a_gap_within_the_weld_s_own_value_w645`])
                        if new.is_empty() && after.same(&before) && !row.starts_with("tolerance_") {
                            wrong.push(format!("{name}: changes nothing"));
                        }
                        let fresh = changed.iter().filter(|what| !known.iter().any(|field| what.starts_with(field.as_str())));
                        wrong.extend(fresh.map(|what| format!("{name}, Edit Weld and OK with nothing changed: {what}")));
                        if new.iter().any(|id| of_the_look(id) == looks && !seen.contains(*id)) {
                            todo.push_back((name, d));
                        }
                    }
                }
            }
        }
        let kind = name_of(kind);
        must(count > 0 && wrong.is_empty(), || format!("{} of {count} settings of {kind} on a {joint}:\n{}", wrong.len(), wrong.join("\n")))
    }

    /// W576: [`every_row`] for `kind` on what `joint` makes and picks, the rows of the look beside the others, each on a design of its own.
    fn every_row_on(kind: WeldType, joint: impl Fn(&mut SolveApp) -> Vec<Sel> + Sync, starts: Vec<(Vec<(&str, Way)>, Vec<&str>)>) {
        side_by_side(&["the rows of the weld", "the rows of its look"], |part| {
            let mut app = app();
            let picks = joint(&mut app);
            every_row(&mut app, kind, &picks, part.ends_with("look"), &starts)
        });
    }

    /// W576: [`every_row`] on the parts of a joint for `kind`.
    fn every_row_on_parts(kind: WeldType, starts: Vec<(Vec<(&str, Way)>, Vec<&str>)>) {
        every_row_on(kind, |app| joint_for(app, kind, 0), starts);
    }

    /// W576: [`every_row`] on a sketched line of 120, with the rows `first` set.
    fn every_row_on_a_line(kind: WeldType, first: Vec<(&str, Way)>) {
        every_row_on(kind, |app| sketch_lines(app, &[[[0.0, 0.0], [120.0, 0.0]]]), vec![(first, vec![])]);
    }

    /// W645: a web 1.5 over its plate, both 8 thick, a fillet a3 at level C: told past 0.5 + 0.2 x 3 = 1.1 mm, its legs grown by the gap.
    /// An own gap of 1.6 typed in the panel: neither.
    #[test]
    fn a_gap_within_the_weld_s_own_value_w645() {
        use solidcraft_engine::doc::weld_build::WeldNotice as Told;
        use solidcraft_engine::doc::weld_fillet_apart::FilletNotice;
        crate::i18n::install();
        let mut app = app();
        for (name, corner, size) in [("Base", [-30.0, -60.0, -8.0], [60.0, 120.0, 8.0]), ("Web", [-4.0, -60.0, 1.5], [8.0, 120.0, 30.0])] {
            let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
            app.run("solid.box", p).unwrap();
        }
        let foot = crate::dialogs::edge_sel(&app.session, cad_values::Vec3::new(4.0, 0.0, 1.5)).expect("the web's foot");
        let mut d = opened_for(&mut app, WeldType::Fillet, &[foot]).unwrap();
        let gap_told = |d: &Dialog| {
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            state.panel.built.iter().any(|told| matches!(told, Told::FilletApart(FilletNotice::Gap { .. })))
        };
        assert!(gap_told(&d), "past the standard's 1.1");
        turn_rows(&mut app, &mut d, &[("tolerance_gap", Way::Text("1.6".into()))]).unwrap();
        assert!(!gap_told(&d), "within the weld's own 1.6");
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved");
        assert_eq!(weld.settings.tolerances.get("gap"), Some(&1.6));
    }

    #[test]
    fn every_row_of_a_fillet_does_something_w576() {
        let both = vec![("side", Way::At(2)), ("spans", Way::Flip)];
        let thin = vec![("pass_height", Way::Text("1.5".into()))];
        // (both sides in lengths: Staggered; more passes than one: how their layers lie)
        let starts = vec![(vec![], vec![]), (both, vec!["span_gap", "size_a"]), (thin, vec!["passes_vertical"])];
        every_row_on_parts(WeldType::Fillet, starts);
    }

    #[test]
    fn every_row_of_a_butt_weld_does_something_w576() {
        let both = vec![("side", Way::At(2))];
        every_row_on_parts(WeldType::Butt, vec![(vec![], vec![]), (both, vec!["face_profile", "spans", "root_insert"])]);
    }

    #[test]
    fn every_row_of_an_edge_weld_does_something_w576() {
        let both = vec![("side", Way::At(2)), ("spans", Way::Flip)];
        every_row_on_parts(WeldType::Edge, vec![(vec![], vec![]), (both, vec!["span_gap", "face_profile"])]);
    }

    #[test]
    fn every_row_of_a_plug_weld_does_something_w576() {
        every_row_on_parts(WeldType::Plug, vec![(vec![], vec![])]);
    }

    /// Two spots 30 apart, clicked on the sheet: one symbol for the row is offered.
    #[test]
    fn every_row_of_a_spot_weld_does_something_w576() {
        every_row_on_parts(WeldType::Spot, vec![(vec![], vec![])]);
    }

    /// W582: two spots 30 apart clicked on the sheet, one symbol ticked: the panel's symbol says 2 (30), and so does the weld saved.
    #[test]
    fn spots_clicked_on_a_sheet_have_one_symbol_as_the_panel_draws_it_w582() {
        crate::i18n::install();
        let mut app = app();
        let picks = joint_for(&mut app, WeldType::Spot, 0);
        let mut d = opened_for(&mut app, WeldType::Spot, &picks).unwrap();
        turn_rows(&mut app, &mut d, &[("spots_grouped", Way::Flip)]).unwrap();
        let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
        let drawn = crate::weld_panel::symbol::drawn(&state.panel).unwrap().arrow_side.and_then(|side| side.intermittent);
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved");
        let saved = weld.symbol.clone().and_then(|symbol| symbol.arrow_side).and_then(|side| side.intermittent);
        assert_eq!(drawn.map(|row| (row.count, row.pitch_mm)), Some((Some(2), 30.0)));
        assert_eq!(saved, drawn);
    }

    /// W639: three studs 25 apart clicked on a plate, one symbol for the row ticked: the panel's symbol says 3 (25), as the
    /// view does of the weld saved. Two plates' edge with s 2 typed: 2 on the symbol. A square gap's melt-through asked 1.5
    /// high: its sign behind with 1.5, saved and opened again.
    #[test]
    fn rows_edges_and_roots_have_their_numbers_from_the_panel_w639() {
        use solidcraft_feature_weld::symbol_drawing::{Kind as Sign, Size, Weld};
        crate::i18n::install();
        let mut app = app();
        joint_for(&mut app, WeldType::Stud, 0);
        let studs: Vec<Sel> = [-25.0, 0.0, 25.0].map(|y| crate::dialogs::face_sel(&app.session, cad_values::Vec3::new(10.0, y, 0.0)).unwrap()).into();
        let mut d = opened_for(&mut app, WeldType::Stud, &studs).unwrap();
        turn_rows(&mut app, &mut d, &[("spots_grouped", Way::Flip)]).unwrap();
        let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
        let row = |symbol: Weld| symbol.arrow_side.unwrap().intermittent.map(|row| (row.count, row.pitch_mm));
        assert_eq!(row(crate::weld_panel::symbol::drawn(&state.panel).unwrap()), Some((Some(3), 25.0)));
        let id = ok_pressed(&mut app, &d).unwrap();
        let told = app.session.weld_notices(id).unwrap();
        let saved = |app: &SolveApp, id: u64| app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved").clone();
        let weld = saved(&app, id);
        assert_eq!(row(weld.settings.symbol_as_built(weld.symbol.as_ref(), &told, 1.0).unwrap()), Some((Some(3), 25.0)));

        let picks = joint_for(&mut app, WeldType::Edge, 1);
        let mut d = opened_for(&mut app, WeldType::Edge, &picks).unwrap();
        turn_rows(&mut app, &mut d, &[("size_s", Way::Text("2".into()))]).unwrap();
        let id = ok_pressed(&mut app, &d).unwrap();
        assert_eq!(saved(&app, id).symbol.unwrap().arrow_side.unwrap().size, Some(Size::Nominal(2.0)));

        let picks = joint_for(&mut app, WeldType::Butt, 2);
        let mut d = opened_for(&mut app, WeldType::Butt, &picks).unwrap();
        turn_rows(&mut app, &mut d, &[("root", Way::At(1)), ("root_height", Way::Text("1.5".into()))]).unwrap();
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = saved(&app, id);
        assert_eq!(weld.settings.root_height, Some(1.5));
        let behind = weld.symbol.unwrap().other_side.map(|side| (side.kind, side.size));
        assert_eq!(behind, Some((Sign::MeltThrough, Some(Size::Nominal(1.5)))));
        let changed = edited_unchanged(&mut app, id);
        assert!(changed.is_empty(), "{changed:?}");
    }

    /// W878: a consumable insert ticked in the panel and its material typed: saved, named in the symbol's tail, kept by an edit
    /// that changes nothing. Welded from both sides the weld has a spacer to tick instead, and no insert is saved.
    #[test]
    fn a_root_insert_is_ticked_and_saved_w878() {
        use solidcraft_feature_weld::symbol_drawing::RootSign;
        crate::i18n::install();
        let mut app = app();
        let picks = joint_for(&mut app, WeldType::Butt, 0);
        let mut d = opened_for(&mut app, WeldType::Butt, &picks).unwrap();
        let sign = |d: &Dialog| {
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            crate::weld_panel::symbol::root_sign(&state.panel)
        };
        let saved = |app: &SolveApp, id: u64| app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved").clone();
        let has = |weld: &solidcraft_engine::doc::weld::WeldRecord| (weld.settings.root_insert.clone(), weld.settings.root_insert_note.clone());
        assert_eq!(sign(&d), None);
        let steps = app.session.undo.len();
        turn_rows(&mut app, &mut d, &[("root_insert", Way::Flip), ("root_insert_note", Way::Text("3 mm 308L".into()))]).unwrap();
        assert_eq!(sign(&d), Some(RootSign::Insert));
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = saved(&app, id);
        assert_eq!(has(&weld), (Some("consumable".into()), Some("3 mm 308L".into())));
        assert!(weld.symbol.unwrap().tail.unwrap().contains("consumable insert 3 mm 308L"));
        let changed = edited_unchanged(&mut app, id);
        assert!(changed.is_empty(), "{changed:?}");
        undone_to(&mut app, steps);

        turn_rows(&mut app, &mut d, &[("side", Way::At(2))]).unwrap();
        assert_eq!(sign(&d), None);
        let id = ok_pressed(&mut app, &d).unwrap();
        assert_eq!(has(&saved(&app, id)), (None, None));
        undone_to(&mut app, steps);
        turn_rows(&mut app, &mut d, &[("root_insert", Way::Flip)]).unwrap();
        assert_eq!(sign(&d), Some(RootSign::Spacer));
        let id = ok_pressed(&mut app, &d).unwrap();
        assert_eq!(has(&saved(&app, id)).0, Some("spacer".into()));
    }

    #[test]
    fn every_row_of_a_seam_weld_does_something_w576() {
        every_row_on_parts(WeldType::Seam, vec![(vec![], vec![])]);
    }

    #[test]
    fn every_row_of_a_stud_weld_does_something_w576() {
        every_row_on_parts(WeldType::Stud, vec![(vec![], vec![])]);
    }

    /// W873: the edges of a smooth layer chosen in the panel are saved and opened again; separate rows have no such row.
    #[test]
    fn a_smooth_layer_s_edges_are_chosen_and_saved_w873() {
        crate::i18n::install();
        let mut app = app();
        let picks = joint_for(&mut app, WeldType::Surfacing, 0);
        let mut d = opened_for(&mut app, WeldType::Surfacing, &picks).unwrap();
        assert!(turn_rows(&mut app, &mut d, &[("smooth_edges", Way::At(1))]).is_err(), "rows have no edges to choose");
        turn_rows(&mut app, &mut d, &[("builds_as", Way::At(0)), ("smooth_edges", Way::At(1))]).unwrap();
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = app.session.doc.welds.iter().find(|w| w.id == id).unwrap();
        assert_eq!(weld.settings.smooth_edges.as_deref(), Some("run_out"));
        let changed = edited_unchanged(&mut app, id);
        assert!(changed.is_empty(), "{changed:?}");
    }

    /// W873: a contour clicked beside the face, before or after it, lays the layer on that part of the face alone: 20 x 40
    /// of the bar's 30 x 120 top, 3 thick with square edges, 2400. It is no floating layer, and opens again as it was
    /// saved. With the contour taken out it covers the whole face.
    #[test]
    fn a_surfacing_layer_lies_inside_the_contour_picked_in_the_panel_w873c() {
        crate::i18n::install();
        let mut app = app();
        let mut picks = joint_for(&mut app, WeldType::Surfacing, 0);
        let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        app.run("sketch.rectangle.two_point", json!({"p0":[-10, -20],"p1":[10, 20]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        picks.push(Sel::Profile { sketch, index: 0 });
        let floats = |d: &Dialog| matches!(&d.kind, Kind::Weld(state) if state.panel.floating);
        let turned: Vec<Sel> = picks.iter().rev().cloned().collect();
        for picks in [&turned, &picks] {
            let steps = app.session.undo.len();
            let mut d = opened_for(&mut app, WeldType::Surfacing, picks).unwrap();
            turn_rows(&mut app, &mut d, &[("builds_as", Way::At(0)), ("smooth_edges", Way::At(0))]).unwrap();
            assert!(!floats(&d) && d.error.is_none(), "{:?}", d.error);
            let id = ok_pressed(&mut app, &d).unwrap();
            let weld = app.session.doc.welds.iter().find(|w| w.id == id).unwrap().clone();
            let contours = weld.settings.path.as_ref().map(|path| path.contours.len());
            assert_eq!((weld.settings.picks["area"].len(), contours), (1, Some(1)));
            let shown = app.session.with_weld_beads(app.session.world_state().unwrap());
            let beads = shown.bodies.iter().filter(|b| b.name.starts_with(&format!("W{} ", weld.number)));
            let volume: f64 = beads.map(|b| b.body.volume_at(1e-9).unwrap()).sum();
            assert!((volume - 2_400.0).abs() < 1e-3, "{volume}");
            let changed = edited_unchanged(&mut app, id);
            assert!(changed.is_empty(), "{changed:?}");
            d.inputs[0].items.retain(|sel| matches!(sel, Sel::Face { .. }));
            at_rest(&mut app, &mut d).unwrap();
            assert!(request(&d).unwrap().get("path").is_none_or(serde_json::Value::is_null));
            undone_to(&mut app, steps);
        }
    }

    /// W873: the box Rows along takes the next pick, a straight edge, which is saved as the one the rows run along and
    /// never as a pick of the layer. The bar's top is 30 by 120: its short edge at y -60. A face is refused. One smooth
    /// layer sends no edge.
    #[test]
    fn surfacing_rows_run_along_the_edge_picked_in_the_panel_w873b() {
        crate::i18n::install();
        let mut app = app();
        let picks = joint_for(&mut app, WeldType::Surfacing, 0);
        let mut d = opened_for(&mut app, WeldType::Surfacing, &picks).unwrap();
        let along = |d: &Dialog| {
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            (state.panel.rows_along.is_some(), state.panel.size_target_active, d.inputs[0].items.len())
        };
        assert_eq!(along(&d), (false, false, 1));
        turn_rows(&mut app, &mut d, &[("rows_along", Way::Click)]).unwrap();
        assert_eq!(along(&d), (false, true, 1));
        let edge = crate::dialogs::edge_sel(&app.session, cad_values::Vec3::new(0.0, -60.0, 0.0)).unwrap();
        d.pick(&app.session, edge);
        at_rest(&mut app, &mut d).unwrap();
        assert_eq!(along(&d), (true, false, 1), "{:?}", d.error);
        let id = ok_pressed(&mut app, &d).unwrap();
        let start = |app: &SolveApp| app.session.doc.welds.iter().find(|w| w.id == id).unwrap().settings.picks.get("start").cloned();
        assert!(matches!(start(&app).as_deref(), Some([pick]) if pick.edge.is_some()), "{:?}", start(&app));
        let changed = edited_unchanged(&mut app, id);
        assert!(changed.is_empty(), "{changed:?}");
        let mut smooth = d.clone();
        turn_rows(&mut app, &mut smooth, &[("builds_as", Way::At(0))]).unwrap();
        assert!(request(&smooth).unwrap()["picks"].get("start").is_none(), "a smooth layer has no rows");
        assert!(event(&mut app, &mut d, WeldPanelEvent::RowsAlongOff));
        assert!(!along(&d).0 && request(&d).unwrap()["picks"].get("start").is_none());
        rows_run_along(&app, &mut d, &picks[0]);
        assert!(!along(&d).0 && d.error.is_some(), "a face is no edge");
    }

    #[test]
    fn every_row_of_a_surfacing_weld_does_something_w576() {
        every_row_on_parts(WeldType::Surfacing, vec![(vec![], vec![])]);
    }

    #[test]
    fn every_row_of_a_tack_weld_does_something_w576() {
        every_row_on_parts(WeldType::Tack, vec![(vec![], vec![])]);
    }

    /// W890: the box Angle from takes the next pick, reads the angle from it and lets the pick go. A line along x drawn on XY,
    /// a fillet's first leg along y and its angle typed 60: the plane XZ stands square to it, 90; so does the upright edge of a
    /// box. YZ is square to the line and a round face has no plane: refused, and the angle stays. The weld saved has the angle
    /// and one curve.
    #[test]
    fn a_floating_weld_s_angle_is_read_from_a_pick_w890() {
        crate::i18n::install();
        let mut app = app();
        let solid = json!({"length":10,"width":10,"height":20,"corner":[200,0,0],"operation":"new","body_name":"Post"});
        app.run("solid.box", solid).unwrap();
        let rod = json!({"base":[250.0,0.0,0.0],"radius":5,"height":20,"operation":"new","body_name":"Rod"});
        app.run("solid.cylinder", rod).unwrap();
        let line = sketch_lines(&mut app, &[[[0.0, 0.0], [120.0, 0.0]]]);
        let mut d = opened_for(&mut app, WeldType::Fillet, &line).unwrap();
        let now = |d: &Dialog| {
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            (state.panel.float_angle.clone(), state.panel.size_target_active, d.inputs[0].items.len())
        };
        let plane = |name: &str| Sel::Plane { name: name.into(), feature: None };
        let edge = crate::dialogs::edge_sel(&app.session, cad_values::Vec3::new(200.0, 0.0, 10.0)).unwrap();
        let round = crate::dialogs::face_sel(&app.session, cad_values::Vec3::new(250.0, -5.0, 10.0)).unwrap();
        for (pick, angle) in [(plane("XZ"), "90"), (edge, "90"), (plane("YZ"), "60"), (round, "60")] {
            turn_rows(&mut app, &mut d, &[("float_angle", Way::Text("60".into())), ("angle_from", Way::Click)]).unwrap();
            assert_eq!(now(&d), ("60".into(), true, 1));
            d.pick(&app.session, pick.clone());
            at_rest(&mut app, &mut d).unwrap();
            assert_eq!(now(&d), (angle.into(), false, 1), "{pick:?}: {:?}", d.error);
        }
        turn_rows(&mut app, &mut d, &[("angle_from", Way::Click)]).unwrap();
        d.pick(&app.session, plane("XZ"));
        at_rest(&mut app, &mut d).unwrap();
        let id = ok_pressed(&mut app, &d).unwrap();
        let weld = app.session.doc.welds.iter().find(|w| w.id == id).expect("the weld saved");
        assert_eq!((weld.settings.angle, weld.settings.path.as_ref().map(|path| path.curves.len())), (Some(90.0), Some(1)));
    }

    #[test]
    fn every_row_of_a_fillet_on_a_sketched_line_does_something_w576() {
        every_row_on_a_line(WeldType::Fillet, vec![]);
    }

    #[test]
    fn every_row_of_a_butt_weld_on_a_sketched_line_does_something_w576() {
        every_row_on_a_line(WeldType::Butt, vec![]);
    }

    /// (with the width it needs there)
    #[test]
    fn every_row_of_an_edge_weld_on_a_sketched_line_does_something_w576() {
        every_row_on_a_line(WeldType::Edge, vec![("size_w", Way::Text("6".into()))]);
    }

    #[test]
    fn every_row_of_a_tack_weld_on_a_sketched_line_does_something_w576() {
        every_row_on_a_line(WeldType::Tack, vec![]);
    }

    #[test]
    fn every_row_of_a_surfacing_weld_on_a_contour_does_something_w576() {
        let contour = |app: &mut SolveApp| {
            let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            app.run("sketch.rectangle.two_point", json!({"p0":[0, 0],"p1":[120, 30]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            vec![Sel::Profile { sketch, index: 0 }]
        };
        every_row_on(WeldType::Surfacing, contour, vec![(vec![], vec![])]);
    }

    /// W576: the nine types of the panel.
    const KINDS: [WeldType; 9] = [
        WeldType::Fillet,
        WeldType::Butt,
        WeldType::Edge,
        WeldType::Plug,
        WeldType::Spot,
        WeldType::Seam,
        WeldType::Stud,
        WeldType::Surfacing,
        WeldType::Tack,
    ];

    /// W576: `case` for each of [`KINDS`] ([`side_by_side`]).
    fn for_each_type(case: impl Fn(WeldType) -> Result<(), String> + Sync) {
        side_by_side(&KINDS, case);
    }

    /// W576: `ok`, or `what` as the failure.
    fn must(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
        if ok { Ok(()) } else { Err(what()) }
    }

    /// W576: a button of the panel's footer clicked on screen.
    fn footer(h: &mut crate::scenario::Harness, button: &str) -> Result<(), String> {
        let at = crate::scenario::rect_of(button).ok_or_else(|| format!("{button} is not on screen"))?.center();
        h.step(&json!({"click":[at.x, at.y]}))?;
        h.frames_after_preview(3);
        Ok(())
    }

    /// W576: the Weld tool started, and `kind` clicked on screen in the panel's row of types.
    fn choose_on_screen(h: &mut crate::scenario::Harness, kind: WeldType) -> Result<(), String> {
        h.app.start("weld.create");
        h.frames(3);
        let at = crate::scenario::rect_of(kind.info().icon).ok_or("the type is not in the panel's row")?.center();
        h.step(&json!({"click":[at.x, at.y]}))?;
        h.frames(2);
        let Some(Kind::Weld(state)) = h.app.dialog.as_ref().map(|d| &d.kind) else { return Err("no Weld panel".into()) };
        must(state.panel.weld_type == kind, || format!("its button chose {:?}", state.panel.weld_type))
    }

    /// W576: `picks` given to the open panel one by one, as a click in the view gives them.
    fn click_in_view(h: &mut crate::scenario::Harness, picks: &[Sel]) -> Result<(), String> {
        for pick in picks {
            let session = &h.app.session;
            h.app.dialog.as_mut().ok_or("the panel is closed")?.pick(session, pick.clone());
            h.frames_after_preview(4);
        }
        // (a plate clicked for a stud opens Weld-on Parts, which places nothing before a part is clicked: the first)
        if let Some(Kind::WeldPart(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && k.unchosen()
        {
            k.take_first();
            h.frames_after_preview(4);
        }
        Ok(())
    }

    /// W576: the types of the design's welds, and what the open panel says.
    fn state_of(h: &crate::scenario::Harness) -> (Vec<String>, String) {
        let types = h.app.session.doc.welds.iter().map(|w| w.settings.weld_type.clone()).collect();
        let said = match h.app.dialog.as_ref().map(|d| (&d.kind, &d.error)) {
            Some((Kind::Weld(state), error)) => format!("the panel is open, error {error:?}, why {:?}", state.why),
            Some((Kind::WeldPart(_), error)) => format!("Weld-on Parts is open, error {error:?}"),
            _ => "the panel is closed".to_owned(),
        };
        (types, said)
    }

    /// Each type on screen: its button, its picks, New weld bead (made, the panel open and empty for the next), the next joint's picks, Enter
    /// (made, the panel closed). One undo takes back one weld, one redo brings one back.
    #[test]
    fn each_type_is_made_with_new_weld_bead_then_enter_w576() {
        for_each_type(|kind| {
            let name = name_of(kind);
            let mut h = crate::scenario::Harness::new();
            let picks = [0, 1].map(|n| joint_for(&mut h.app, kind, n));
            choose_on_screen(&mut h, kind)?;
            click_in_view(&mut h, &picks[0])?;
            footer(&mut h, "dialog:apply")?;
            let (types, said) = state_of(&h);
            must(types == [name], || format!("New weld bead made {types:?}, {said}"))?;
            let left = h.app.dialog.as_ref().map(|d| d.inputs[0].items.len());
            must(left == Some(0), || format!("the picks left after New weld bead: {left:?}"))?;
            click_in_view(&mut h, &picks[1])?;
            h.step(&json!({"key":"Enter"}))?;
            h.frames_after_preview(3);
            let (types, said) = state_of(&h);
            must(types == [name, name] && h.app.dialog.is_none(), || format!("after Enter {types:?}, {said}"))?;
            for (command, count) in [("edit.undo", 1), ("edit.undo", 0), ("edit.redo", 1), ("edit.redo", 2)] {
                h.app.run(command, json!({}))?;
                let now = h.app.session.doc.welds.len();
                must(now == count, || format!("{now} welds after {command}, not {count}"))?;
            }
            Ok(())
        });
    }

    /// W576: the first size box of a type: its label, its row for [`Hand`], its letter in the design, and a size to type.
    fn first_size(kind: WeldType) -> Option<(&'static str, &'static str, &'static str, f64)> {
        match kind {
            WeldType::Fillet => Some(("Throat a", "size_a", "a", 4.0)),
            WeldType::Edge => Some(("Width w", "size_w", "w", 3.0)),
            WeldType::Spot => Some(("Diameter d", "size_d", "d", 6.0)),
            WeldType::Seam => Some(("Width w", "size_w", "w", 5.0)),
            WeldType::Stud => Some(("Diameter d", "size_d", "d", 8.0)),
            WeldType::Surfacing => Some(("Layer height t", "size_t", "t", 2.0)),
            WeldType::Tack => Some(("Tack length l", "size_l", "l", 8.0)),
            // (a groove and a hole have the parts' size)
            WeldType::Butt | WeldType::Plug | WeldType::Interface => None,
        }
    }

    /// W576: [`first_size`] on screen: a click on the plate opens Weld-on Parts (W207), and a stud's weld has the size of its part.
    fn size_on_screen(kind: WeldType) -> Option<(&'static str, &'static str, &'static str, f64)> {
        first_size(kind).filter(|_| kind != WeldType::Stud)
    }

    /// W576: the middle of the panel's first size box, `label`, once the panel is scrolled so far that it shows. (By its place, not by its
    /// label: a fillet's "Throat a" is a choice of Sized by too.)
    fn first_size_box(h: &mut crate::scenario::Harness, label: &str) -> Result<egui::Pos2, String> {
        for _ in 0..32 {
            let at = crate::scenario::rect_of("weld:size:input:0").ok_or_else(|| format!("no box for {label}"))?.center();
            let body = crate::scenario::rect_of("dialog:body:viewport").ok_or("the panel has no body")?;
            if body.shrink(12.0).contains(at) {
                return Ok(at);
            }
            let middle = body.center();
            let delta = if at.y < middle.y { 100 } else { -100 };
            h.step(&json!({"call":"ui.scroll","params":{"x":middle.x,"y":middle.y,"delta":delta}}))?;
            // (the wheel is smoothed: until it stands)
            for _ in 0..120 {
                if h.ctx.input(|input| !input.is_scrolling()) {
                    break;
                }
                h.frame();
            }
        }
        Err(format!("the box for {label} cannot be scrolled to"))
    }

    /// W576: `text` typed on screen into the first size box, `label`, over what is in it.
    fn type_on_screen(h: &mut crate::scenario::Harness, label: &str, text: &str) -> Result<(), String> {
        let at = first_size_box(h, label)?;
        h.step(&json!({"click":[at.x, at.y]}))?;
        h.frames(2);
        h.step(&json!({"key":"A","cmd":true}))?;
        h.step(&json!({ "text": text }))?;
        h.frames_after_preview(3);
        Ok(())
    }

    /// Esc, and Cancel, with the panel just opened, a type chosen, its picks made and a size typed: nothing of the design changes. Cancel
    /// closes the panel at once; so does Esc, but that clicks which are places (spots, studs, a seam's ends) are let go first.
    #[test]
    fn each_type_is_left_by_escape_and_cancel_at_every_stage_w576() {
        for_each_type(|kind| {
            let mut h = crate::scenario::Harness::new();
            let picks = joint_for(&mut h.app, kind, 0);
            let (before, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
            for (stage, what) in ["opened", "type chosen", "picked", "size typed"].into_iter().enumerate() {
                for escape in [true, false] {
                    if stage == 0 {
                        h.app.start("weld.create");
                        h.frames(3);
                    } else {
                        choose_on_screen(&mut h, kind)?;
                    }
                    if stage >= 2 {
                        click_in_view(&mut h, &picks)?;
                    }
                    if stage == 3 {
                        let Some((label, ..)) = size_on_screen(kind) else {
                            crate::dialogs::cancel(&mut h.app);
                            continue;
                        };
                        type_on_screen(&mut h, label, "2")?;
                    }
                    let mut presses = 0;
                    while h.app.dialog.is_some() && presses < 4 {
                        if escape {
                            h.step(&json!({"key":"Escape"}))?;
                            h.frames(2);
                        } else {
                            footer(&mut h, "dialog:cancel")?;
                        }
                        presses += 1;
                    }
                    // (a box being typed in may take the first Esc for itself)
                    let most = 1 + usize::from(escape && stage >= 2 && takes_places(kind)) + usize::from(escape && stage == 3);
                    let how = if escape { "Esc" } else { "Cancel" };
                    must(h.app.dialog.is_none() && presses <= most, || format!("{what}: {how} pressed {presses} times, {}", state_of(&h).1))?;
                    must(h.app.session.doc == before && h.app.session.undo.len() == steps, || format!("{what}: {how} changed the design"))?;
                }
            }
            Ok(())
        });
    }

    /// Each type's weld opened with Edit Weld on screen: OK with nothing changed changes nothing of it; a size typed changes that size and what
    /// the symbol says of it alone, and one undo takes it back; Cancel after a size typed leaves it.
    #[test]
    fn each_type_is_edited_on_screen_w576() {
        for_each_type(|kind| {
            let mut h = crate::scenario::Harness::new();
            let picks = joint_for(&mut h.app, kind, 0);
            choose_on_screen(&mut h, kind)?;
            click_in_view(&mut h, &picks)?;
            footer(&mut h, "dialog:ok")?;
            let (types, said) = state_of(&h);
            must(types == [name_of(kind)] && h.app.dialog.is_none(), || format!("OK made {types:?}, {said}"))?;
            let id = h.app.session.doc.welds[0].id;
            let (before, beads) = (written(&h.app, id), Outcome::of(&h.app, id, Vec::new()));
            edit(&mut h.app, id);
            h.frames_after_preview(4);
            footer(&mut h, "dialog:ok")?;
            must(h.app.dialog.is_none(), || format!("OK with nothing changed: {}", state_of(&h).1))?;
            let changed = differing(&before, &written(&h.app, id));
            must(changed.is_empty(), || format!("OK with nothing changed: {}", changed.join("; ")))?;
            must(Outcome::of(&h.app, id, Vec::new()).same_beads(&beads), || "OK with nothing changed built other beads".to_owned())?;
            let Some((label, _, letter, size)) = size_on_screen(kind) else { return Ok(()) };
            for button in ["dialog:cancel", "dialog:ok"] {
                edit(&mut h.app, id);
                h.frames_after_preview(4);
                type_on_screen(&mut h, label, &size.to_string())?;
                footer(&mut h, button)?;
                must(h.app.dialog.is_none(), || format!("{button} after {size} typed: {}", state_of(&h).1))?;
                let after = written(&h.app, id);
                if button == "dialog:cancel" {
                    must(after == before, || format!("Cancel after {size} typed: {}", differing(&before, &after).join("; ")))?;
                    continue;
                }
                let saved = after["size"][letter].as_f64();
                must(saved == Some(size), || format!("{size} typed for {letter}, {saved:?} saved"))?;
                // (a leg goes with its throat only in the panel: neither is saved with the other)
                let (mut was, mut is) = (before.clone(), after);
                for of_the_size in ["size", "symbol"] {
                    was.remove(of_the_size);
                    is.remove(of_the_size);
                }
                let changed = differing(&was, &is);
                must(changed.is_empty(), || format!("{size} typed for {letter} also changed: {}", changed.join("; ")))?;
            }
            h.app.run("edit.undo", json!({}))?;
            must(written(&h.app, id) == before, || "one undo does not take the size back".to_owned())
        });
    }

    /// Each type's weld edited: every pick taken out by its x in the list, OK is refused and the weld stays; the same picks clicked again in
    /// the same order, OK leaves it as it was.
    #[test]
    fn each_type_edited_with_its_picks_out_and_back_stays_as_it_was_w576() {
        for_each_type(|kind| {
            let mut app = app();
            let picks = joint_for(&mut app, kind, 0);
            let mut d = opened_for(&mut app, kind, &picks)?;
            at_rest(&mut app, &mut d)?;
            let id = ok_pressed(&mut app, &d)?;
            let (before, beads) = (written(&app, id), Outcome::of(&app, id, Vec::new()));
            edit(&mut app, id);
            let mut d = app.dialog.take().ok_or("Edit Weld opens nothing")?;
            at_rest(&mut app, &mut d)?;
            let own = d.inputs[0].items.clone();
            must(own.len() == picks.len(), || format!("{} picks listed of {}", own.len(), picks.len()))?;
            for _ in &own {
                turn_rows(&mut app, &mut d, &[("pick_geometry", Way::At(0))])?;
            }
            must(d.inputs[0].items.is_empty(), || format!("still picked: {:?}", d.inputs[0].items))?;
            let refused = ok_pressed(&mut app, &d);
            must(refused.as_ref().is_err_and(|why| !why.is_empty()), || format!("OK with nothing picked: {refused:?}"))?;
            must(written(&app, id) == before, || "OK with nothing picked changed the weld".to_owned())?;
            for pick in own {
                d.pick(&app.session, pick);
                at_rest(&mut app, &mut d)?;
            }
            let again = ok_pressed(&mut app, &d)?;
            must(again == id && app.session.doc.welds.len() == 1, || "the weld is not replaced".to_owned())?;
            let changed = differing(&before, &written(&app, id));
            must(changed.is_empty(), || changed.join("; "))?;
            must(Outcome::of(&app, id, Vec::new()).same_beads(&beads), || "built otherwise".to_owned())
        });
    }

    /// OK of a new weld with nothing picked, for each type: refused in words, nothing made.
    #[test]
    fn each_type_with_nothing_picked_is_refused_w576() {
        for_each_type(|kind| {
            let mut app = app();
            joint_for(&mut app, kind, 0);
            let d = opened_for(&mut app, kind, &[])?;
            let made = ok_pressed(&mut app, &d);
            must(made.as_ref().is_err_and(|why| why.contains("pick the joint first")) && app.session.doc.welds.is_empty(), || format!("{made:?}"))
        });
    }

    /// Another type looked at, on the same picks, and back: the weld is the one it was, a size typed before kept with its type.
    #[test]
    fn another_type_shown_and_left_again_changes_nothing_w576() {
        for_each_type(|kind| {
            let mut app = app();
            let picks = joint_for(&mut app, kind, 0);
            let mut d = opened_for(&mut app, kind, &picks)?;
            if let Some((_, row, _, size)) = first_size(kind) {
                turn_rows(&mut app, &mut d, &[(row, Way::Text(size.to_string()))])?;
            }
            let (_, before, _) = tried(&mut app, &mut d)?;
            must(!before.beads.is_empty(), || format!("not built: {:?}", before.told))?;
            // (a type that takes these picks too: it lets go of none)
            let other = match kind {
                WeldType::Fillet => WeldType::Tack,
                WeldType::Spot => WeldType::Seam,
                WeldType::Stud | WeldType::Seam => WeldType::Spot,
                WeldType::Butt | WeldType::Surfacing | WeldType::Plug | WeldType::Interface => WeldType::Edge,
                WeldType::Edge | WeldType::Tack => WeldType::Fillet,
            };
            for shown in [other, kind] {
                turn_rows(&mut app, &mut d, &[("weld_type", Way::Key(shown.info().icon.to_owned()))])?;
            }
            must(d.inputs[0].items.len() == picks.len(), || format!("{} picks left", d.inputs[0].items.len()))?;
            let (_, after, _) = tried(&mut app, &mut d)?;
            must(after.same(&before), || format!("after {}: {before:?}\nis now {after:?}", name_of(other)))
        });
    }

    /// Two fillets, a butt and a plug weld on four joints, clicked one after the other with no type chosen and made by one OK on screen: each
    /// the weld it is when made alone. One undo takes back all four, one redo brings all back.
    #[test]
    fn joints_of_three_types_are_made_by_one_ok_as_each_alone_w576() {
        crate::i18n::install();
        let kinds = [WeldType::Fillet, WeldType::Butt, WeldType::Plug, WeldType::Fillet];
        let mut h = crate::scenario::Harness::new();
        let picks: Vec<Vec<Sel>> = (0u32..).zip(kinds).map(|(n, kind)| joint_for(&mut h.app, kind, n)).collect();
        let alone: Vec<Outcome> = kinds
            .iter()
            .zip(&picks)
            .map(|(kind, picks)| {
                let mut d = opened_for(&mut h.app, *kind, picks).unwrap();
                tried(&mut h.app, &mut d).unwrap().1
            })
            .collect();
        h.app.start("weld.create");
        h.frames(3);
        for picks in &picks {
            click_in_view(&mut h, picks).unwrap();
        }
        footer(&mut h, "dialog:ok").unwrap();
        let (mut types, said) = state_of(&h);
        types.sort();
        assert_eq!(types, ["butt", "fillet", "fillet", "plug"], "{said}");
        let together: Vec<Outcome> = h.app.session.doc.welds.iter().map(|w| Outcome::of(&h.app, w.id, Vec::new())).collect();
        let missing: Vec<&str> = kinds
            .iter()
            .zip(&alone)
            .filter(|(_, one)| !together.iter().any(|weld| weld.same_beads(one) && weld.symbol == one.symbol))
            .map(|(kind, _)| name_of(*kind))
            .collect();
        assert!(missing.is_empty(), "made otherwise than alone: {missing:?}\nalone {alone:#?}\ntogether {together:#?}");
        for (command, count) in [("edit.undo", 0), ("edit.redo", 4)] {
            h.app.run(command, json!({})).unwrap();
            assert_eq!(h.app.session.doc.welds.len(), count, "{command}");
        }
    }

    /// Three joints in one panel, the middle one's row opened by its Edit button and its throat typed: that weld alone has it, also with the
    /// first row opened again before OK.
    #[test]
    fn a_size_typed_for_one_row_is_that_weld_s_alone_w576() {
        crate::i18n::install();
        let mut app = app();
        let picks: Vec<Sel> = (0..3).flat_map(|n| joint_for(&mut app, WeldType::Fillet, n)).collect();
        let mut d = opened_for(&mut app, WeldType::Fillet, &picks).unwrap();
        let turns = [("will_create_1", Way::Click), ("size_a", Way::Text("5".into())), ("will_create_0", Way::Click)];
        turn_rows(&mut app, &mut d, &turns).unwrap();
        ok_pressed(&mut app, &d).unwrap();
        let mut throats: Vec<(f64, Option<f64>)> = Vec::new();
        for weld in &app.session.doc.welds {
            let y = weld.settings.picks["line"][0].edge.map_or(f64::NAN, |at| at[1].round());
            throats.push((y, weld.settings.size.get("a").copied()));
        }
        throats.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(throats, [(0.0, Some(3.0)), (300.0, Some(5.0)), (600.0, Some(3.0))]);
    }

    /// Numbers typed into a type's first size box, in a design in mm and in one in inches: a number read is saved as that size, with a decimal
    /// comma, a sum or a unit of its own too; what is no size is refused in words and saves nothing. An empty box is the size it stands for.
    #[test]
    fn sizes_typed_are_saved_as_read_or_refused_in_both_units_w576() {
        let good = [
            // (1/8 in is 3.175 mm)
            ("mm", vec![("3.5", 3.5), ("3,5", 3.5), ("2 + 1", 3.0), ("4 mm", 4.0), ("0.125 in", 3.175)]),
            ("in", vec![("0.125", 3.175), ("0,125", 3.175), ("1/8", 3.175), ("1/16 + 1/16", 3.175), ("3 mm", 3.0)]),
        ];
        let bad = ["abc", "-3", "0", "1000000", "3..5", "3 kg"];
        for_each_type(|kind| {
            let Some((_, row, letter, _)) = first_size(kind) else { return Ok(()) };
            let (mut wrong, mut count) = (Vec::new(), 0);
            for (unit, good) in &good {
                let mut app = app();
                let picks = joint_for(&mut app, kind, 0);
                app.run("document.units", json!({ "units": unit }))?;
                let base = opened_for(&mut app, kind, &picks)?;
                let Kind::Weld(state) = &base.kind else { panic!("the Weld panel") };
                let empty = state.panel.basic_size(letter);
                let mut typed = |text: &str| -> Result<Option<f64>, String> {
                    let (mut d, steps) = (base.clone(), app.session.undo.len());
                    turn_rows(&mut app, &mut d, &[(row, Way::Text(text.to_owned()))])?;
                    let id = ok_pressed(&mut app, &d)?;
                    let saved = app.session.doc.welds.iter().find(|w| w.id == id).and_then(|w| w.settings.size.get(letter).copied());
                    undone_to(&mut app, steps);
                    Ok(saved)
                };
                let wanted = good.iter().map(|(text, mm)| (*text, Some(*mm))).chain([("", empty)]);
                for (text, mm) in wanted {
                    count += 1;
                    let saved = typed(text);
                    let right = match (&saved, mm) {
                        (Ok(Some(saved)), Some(mm)) => (saved - mm).abs() < 1e-6,
                        (Ok(saved), mm) => saved.is_none() && mm.is_none(),
                        (Err(_), _) => false,
                    };
                    if !right {
                        wrong.push(format!("in {unit}, {letter} {text:?}: {saved:?}, not {mm:?} mm"));
                    }
                }
                for text in bad {
                    count += 1;
                    let saved = typed(text);
                    if !saved.as_ref().is_err_and(|why| !why.is_empty() && why != RESTLESS) {
                        wrong.push(format!("in {unit}, {letter} {text:?} is not refused: {saved:?}"));
                    }
                }
            }
            must(wrong.is_empty(), || format!("{} of {count} numbers:\n{}", wrong.len(), wrong.join("\n")))
        });
    }

    /// The other boxes, with what no weld can have typed in: OK is refused in words, and no weld is made.
    #[test]
    fn boxes_with_what_is_no_length_or_count_are_refused_w576() {
        let long = ("extent", Way::Flip);
        let row = ("spans", Way::Flip);
        let cases: Vec<(WeldType, Vec<(&str, Way)>, &str, Vec<&str>)> = vec![
            (WeldType::Fillet, vec![], "size_s", vec!["abc", "-1"]),
            // (the joint is 120 long)
            (WeldType::Fillet, vec![long.clone()], "extent_start", vec!["abc", "-5", "500"]),
            (WeldType::Fillet, vec![long], "extent_length", vec!["abc", "-5", "0"]),
            (WeldType::Fillet, vec![row.clone()], "span_length", vec!["abc", "-1", "0"]),
            (WeldType::Fillet, vec![row.clone()], "span_gap", vec!["abc", "-1", "0"]),
            (WeldType::Fillet, vec![row], "span_count", vec!["abc", "-2", "0", "1.5"]),
            (WeldType::Fillet, vec![], "pass_height", vec!["abc", "-1", "0"]),
            (WeldType::Fillet, vec![("passes", Way::Flip)], "passes_layout", vec!["abc", "0", "1, x"]),
            (WeldType::Butt, vec![("penetration", Way::At(1))], "size_s", vec!["abc", "-1", "0"]),
            (WeldType::Seam, vec![("seam_look", Way::At(1))], "nugget_depth", vec!["abc", "0", "100"]),
            (WeldType::Tack, vec![], "size_e", vec!["abc", "-1", "0"]),
            (WeldType::Tack, vec![("builds_as", Way::At(1))], "size_n", vec!["abc", "-1", "0", "1.5"]),
            (WeldType::Surfacing, vec![], "size_n", vec!["abc", "-1", "0", "1.5", "21"]),
            (WeldType::Surfacing, vec![], "size_w", vec!["abc", "-1", "0"]),
        ];
        let places: Vec<usize> = (0..cases.len()).collect();
        side_by_side(&places, |k| {
            let (kind, first, row, texts) = &cases[k];
            let mut app = app();
            let picks = joint_for(&mut app, *kind, 0);
            let base = opened_for(&mut app, *kind, &picks).and_then(|mut d| turn_rows(&mut app, &mut d, first).map(|()| d));
            let mut wrong = Vec::new();
            for text in texts {
                let case = format!("{} {first:?}, {row} {text:?}", name_of(*kind));
                let made = base.clone().and_then(|mut d| {
                    turn_rows(&mut app, &mut d, &[(*row, Way::Text((*text).to_owned()))])?;
                    Ok(ok_pressed(&mut app, &d))
                });
                match made {
                    Ok(Err(why)) if !why.is_empty() && app.session.doc.welds.is_empty() => {}
                    Ok(made) => {
                        let saved = app.session.doc.welds.last().map(|w| &w.settings);
                        let saved = saved.map(|s| (&s.size, &s.extent, &s.spans, &s.passes));
                        wrong.push(format!("{case} is not refused: {made:?} {saved:?}"));
                        undone_to_no_weld(&mut app);
                    }
                    Err(why) => wrong.push(format!("{case}: {why}")),
                }
            }
            must(wrong.is_empty(), || format!("{} of {} texts:\n{}", wrong.len(), texts.len(), wrong.join("\n")))
        });
    }

    /// W576: the welds made taken back, their parts left.
    fn undone_to_no_weld(app: &mut SolveApp) {
        while !app.session.doc.welds.is_empty() {
            app.run("edit.undo", json!({})).unwrap();
        }
    }

    /// Size up to on a fillet sized by its leg, its box clicked in the panel, then the plate's corner: the web's face is at x 4 and the plate's
    /// end at x 30, so the leg is 26 mm, 1.0236 in an inch design. The corner is no pick of the weld, the box lets go, and OK saves the leg.
    #[test]
    fn size_up_to_is_measured_and_saved_in_both_units_w576() {
        side_by_side(&[("mm", "26"), ("in", "1.0236")], |(unit, shown)| {
            let mut app = app();
            let picks = joint_for(&mut app, WeldType::Fillet, 0);
            app.run("document.units", json!({ "units": unit })).unwrap();
            let mut d = opened_for(&mut app, WeldType::Fillet, &picks).unwrap();
            turn_rows(&mut app, &mut d, &[("size_mode", Way::At(1)), ("size_up_to", Way::Click)]).unwrap();
            d.pick(&app.session, Sel::Vertex { body: "Base0".into(), point: cad_values::Vec3::new(30.0, 60.0, 0.0) });
            at_rest(&mut app, &mut d).unwrap();
            let Kind::Weld(state) = &d.kind else { panic!("the Weld panel") };
            let now = (state.panel.size.z.as_str(), state.panel.size_target_active, d.inputs[0].items.len());
            assert_eq!(now, (shown, false, 1), "{unit}: {:?}", d.error);
            // (a leg as long as the plate takes: built, or refused in the builder's words, but never at another size)
            match ok_pressed(&mut app, &d) {
                Ok(_) => {
                    let size = &app.session.doc.welds[0].settings.size;
                    assert!((size["z"] - 26.0).abs() < 2e-3, "{unit}: {size:?}");
                }
                Err(why) => assert!(!why.is_empty(), "{unit}"),
            }
            Ok(())
        });
    }

    /// Spots at the points of a sketch on the top sheet, one point clicked and the rest by the panel's button: three spots, one taken out by its
    /// x leaves the other two. Tacks at the points of a sketch alone are three domes on it.
    #[test]
    fn the_points_of_a_sketch_are_spots_and_tacks_w576() {
        side_by_side(&[WeldType::Spot, WeldType::Tack], |kind| {
            let start = if kind == WeldType::Tack { vec![("builds_as", Way::At(2))] } else { vec![] };
            let what = name_of(kind);
            let mut app = app();
            if kind == WeldType::Spot {
                for (name, z) in [("Low", -4), ("High", -2)] {
                    app.run("solid.box", json!({"length":80,"width":60,"height":2,"corner":[0,0,z],"operation":"new","body_name":name})).unwrap();
                }
            }
            let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            for (id, x) in [("a", 20.0), ("b", 40.0), ("c", 60.0)] {
                app.run("sketch.point", json!({"point":[x, 30.0],"id":id})).unwrap();
            }
            app.run("sketch.finish", json!({})).unwrap();
            let mut d = opened_for(&mut app, kind, &[]).unwrap();
            turn_rows(&mut app, &mut d, &start).unwrap();
            d.pick(&app.session, Sel::SketchPoint { id: format!("{sketch}:b") });
            at_rest(&mut app, &mut d).unwrap();
            turn_rows(&mut app, &mut d, &[("all_sketch_points", Way::Click)]).unwrap();
            let volume = [3, 2].map(|left| {
                let steps = app.session.undo.len();
                let id = ok_pressed(&mut app, &d).unwrap_or_else(|why| panic!("{what}, {left} points: {why}"));
                assert_eq!(app.session.doc.welds[0].settings.picks["point"].len(), left, "{what}");
                let volume: f64 = Outcome::of(&app, id, Vec::new()).beads.iter().map(|bead| bead[0]).sum();
                undone_to(&mut app, steps);
                turn_rows(&mut app, &mut d, &[("pick_geometry", Way::At(1))]).unwrap();
                volume
            });
            // (all alike: three have half as much again as two)
            assert!(volume[1] > 0.0 && (volume[0] / volume[1] - 1.5).abs() < 0.01, "{what}: {volume:?}");
            Ok(())
        });
    }

    /// W576: a row of the open panel set, and the frames after it.
    fn turn_on_screen(h: &mut crate::scenario::Harness, row: &str, way: Way) {
        let mut d = h.app.dialog.take().expect("the Weld panel");
        turn_rows(&mut h.app, &mut d, &[(row, way)]).unwrap();
        h.app.dialog = Some(d);
        h.frames_after_preview(3);
    }

    /// W576: the home view, moved back until the points `at` show in it clear of the open panel, the browser and all else drawn over the view:
    /// a view fitted with no panel open leaves some of the joint under it.
    fn in_sight(h: &mut crate::scenario::Harness, at: &[[f64; 3]]) {
        h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
        for _ in 0..12 {
            let shown: Vec<[f64; 2]> = at.iter().filter_map(|point| h.at(&json!({ "world": point })).ok()).collect();
            let clear = |[x, y]: &[f64; 2]| {
                let point = egui::pos2(*x as f32, *y as f32);
                h.app.viewport.rect.is_some_and(|view| view.contains(point)) && !crate::shell::covered(&h.app, point)
            };
            if shown.len() == at.len() && shown.iter().all(clear) {
                return;
            }
            h.app.cam.distance *= 1.2;
            h.frames(2);
        }
        panic!("{at:?} cannot be seen beside the panel");
    }

    /// W576: the open Weld panel's settings.
    fn panel_of(h: &crate::scenario::Harness) -> &WeldPanelState {
        let Some(Kind::Weld(state)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the Weld panel is open") };
        &state.panel
    }

    /// The From/To arrows on a sketched path of 80 and then 60 round a corner, dragged in the view: the start to 40 along, then the end to 30 up
    /// the second line, which is 110 along. The boxes follow (to the view's round step), and OK saves what they show, in mm and in inches.
    #[test]
    fn the_from_to_arrows_set_what_is_saved_w576() {
        side_by_side(&["mm", "in"], |unit| {
            let mut h = crate::scenario::Harness::new();
            let picks = sketch_lines(&mut h.app, &[[[0.0, 0.0], [80.0, 0.0]], [[80.0, 0.0], [80.0, 60.0]]]);
            h.app.run("document.units", json!({ "units": unit })).unwrap();
            h.app.start("weld.create");
            h.frames(3);
            click_in_view(&mut h, &picks).unwrap();
            turn_on_screen(&mut h, "extent", Way::Flip);
            let boxes = |h: &crate::scenario::Harness| {
                let p = panel_of(h);
                [&p.extent_start, &p.extent_length].map(|text| p.mm(text).unwrap_or(f64::NAN))
            };
            let near = |[a, b]: [f64; 2], [x, y]: [f64; 2]| (a - x).abs() <= 13.0 && (b - y).abs() <= 13.0;
            assert!(near(boxes(&h), [0.0, 140.0]), "{unit}: ticked it covers the path: {:?}", boxes(&h));
            in_sight(&mut h, &[[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [80.0, 60.0, 0.0], [80.0, 30.0, 0.0]]);
            h.step(&json!({"drag":[{"handle":"sc_weld_extent_start"},{"world":[40, 0, 0]}]})).unwrap();
            h.frames_after_preview(3);
            let moved = boxes(&h);
            assert!((moved[0] - 40.0).abs() <= 13.0, "{unit}: the start dragged to 40: {moved:?}");
            h.step(&json!({"drag":[{"handle":"sc_weld_extent_length"},{"world":[80, 30, 0]}]})).unwrap();
            h.frames_after_preview(3);
            let moved = boxes(&h);
            assert!(near([moved[0], moved[0] + moved[1]], [40.0, 110.0]), "{unit}: the end dragged to 110: {moved:?}");
            assert_eq!(panel_of(&h).picks.line.len(), 2, "{unit}: a drag picks nothing");
            footer(&mut h, "dialog:ok").unwrap();
            let (types, said) = state_of(&h);
            assert_eq!(types, ["fillet"], "{unit}: {said}");
            let saved = h.app.session.doc.welds[0].settings.extent.expect("a From/To");
            assert!((saved[0] - moved[0]).abs() < 1e-3 && (saved[1] - moved[1]).abs() < 1e-3, "{unit}: {moved:?} shown, {saved:?} saved");
            Ok(())
        });
    }

    /// The end arrow on a T's foot, 120 long, dragged to the foot's middle: 60 are welded, and saved so.
    #[test]
    fn the_end_arrow_on_a_straight_foot_sets_the_length_w576() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        let picks = joint_for(&mut h.app, WeldType::Fillet, 0);
        h.app.start("weld.create");
        h.frames(3);
        click_in_view(&mut h, &picks).unwrap();
        turn_on_screen(&mut h, "extent", Way::Flip);
        in_sight(&mut h, &[[4.0, -60.0, 0.0], [4.0, 0.0, 0.0], [4.0, 60.0, 0.0]]);
        h.step(&json!({"drag":[{"handle":"sc_weld_extent_length"},{"world":[4, 0, 0]}]})).unwrap();
        h.frames_after_preview(3);
        let shown = panel_of(&h).mm(&panel_of(&h).extent_length).unwrap();
        assert!((shown - 60.0).abs() <= 13.0, "{shown}");
        footer(&mut h, "dialog:ok").unwrap();
        let id = h.app.session.doc.welds[0].id;
        let saved = h.app.session.doc.welds[0].settings.extent.map(|[_, length]| length);
        assert!(saved.is_some_and(|saved| (saved - shown).abs() < 1e-3), "{shown} shown, {saved:?} saved");
        let [_, _, low, _, _, high, ..] = Outcome::of(&h.app, id, Vec::new()).beads[0];
        assert!((high - low - shown).abs() < 0.5, "the bead is {} long, not {shown}", high - low);
    }

    /// W576: [`tried`] on the open panel, which stays as it is.
    fn tried_on_screen(h: &mut crate::scenario::Harness) -> (Outcome, Vec<String>) {
        // (put aside: Edit Weld closes an open panel)
        let open = h.app.dialog.take();
        let mut d = open.clone().expect("the Weld panel");
        let (_, made, changed) = tried(&mut h.app, &mut d).unwrap();
        h.app.dialog = open;
        (made, changed)
    }

    /// All around a post of 20 x 20: a click in the view on one of its corners mitres that corner alone, saved by its place; Edit Weld with
    /// nothing changed keeps it, and Wrap all corners gives the first bead again.
    #[test]
    fn a_corner_clicked_in_the_view_is_mitred_and_wrapped_again_w576() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":30,"corner":[-10,-10,0],"operation":"new","body_name":"Post"})).unwrap();
        let foot = crate::dialogs::edge_sel(&h.app.session, cad_values::Vec3::new(0.0, -10.0, 0.0)).unwrap();
        h.app.start("weld.create");
        h.frames(3);
        click_in_view(&mut h, &[foot]).unwrap();
        turn_on_screen(&mut h, "all_around", Way::Flip);
        let corners = panel_of(&h).preview_corners.clone();
        assert_eq!(corners.len(), 4, "{corners:?}, {}", state_of(&h).1);
        let (wrapped, _) = tried_on_screen(&mut h);
        // (the home view looks from +x, -y: the corner between those two sides is in front)
        let front = corners.iter().map(|corner| corner.0).find(|at| at[0] > 0.0 && at[1] < 0.0).expect("the corner in front");
        in_sight(&mut h, &[front]);
        h.step(&json!({"click":{"world":front}})).unwrap();
        h.frames_after_preview(4);
        let clicked = panel_of(&h).corners_at.clone();
        assert!(matches!(&clicked[..], [c] if c.corners == "mitred" && c.at[0] > 0.0 && c.at[1] < 0.0), "{clicked:?}");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(1), "the click is no pick");
        let (mitred, changed) = tried_on_screen(&mut h);
        assert!(!mitred.beads.is_empty() && !mitred.same_beads(&wrapped), "{mitred:?}");
        assert!(changed.is_empty(), "{changed:?}");
        turn_on_screen(&mut h, "wrap_all_corners", Way::Click);
        let (again, _) = tried_on_screen(&mut h);
        assert!(panel_of(&h).corners_at.is_empty() && again.same_beads(&wrapped), "{again:?}\n{wrapped:?}");
    }

    /// Instances to skip: its box clicked, then the box over the second tack in the view: that tack is left out of the weld saved, and
    /// ticked again it is back.
    #[test]
    fn a_tack_ticked_in_the_view_is_left_out_w576() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        let picks = joint_for(&mut h.app, WeldType::Tack, 0);
        choose_on_screen(&mut h, WeldType::Tack).unwrap();
        click_in_view(&mut h, &picks).unwrap();
        let volume = |h: &mut crate::scenario::Harness| tried_on_screen(h).0.beads.iter().map(|bead| bead[0]).sum::<f64>();
        let all = volume(&mut h);
        turn_on_screen(&mut h, "section_skip", Way::Click);
        for left_out in [true, false] {
            let ends = panel_of(&h).section_runs[0].1.iter().find(|s| s.number == 2).expect("a second tack").ends;
            in_sight(&mut h, &ends);
            let [a, b] = ends.map(|end| h.at(&json!({ "world": end })).unwrap());
            // (the box stands 18 over the tack's middle)
            h.step(&json!({"click":[0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]) - 18.0]})).unwrap();
            h.frames_after_preview(3);
            let skipped: Vec<u32> = panel_of(&h).sections.iter().filter(|s| s.skip).map(|s| s.number).collect();
            assert_eq!(skipped, if left_out { vec![2] } else { vec![] });
            assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(1), "the joint stays picked");
            let now = volume(&mut h);
            assert!(if left_out { now < all - 1.0 } else { (now - all).abs() < 1e-3 }, "{now} of {all}");
        }
    }
}

/// w531: a preview still building shows the spinner every tool's preview shows, between New weld bead and
/// Cancel, and one that takes [`SLOW_WELD`] says so.
#[test]
fn weld_panel_shows_that_its_preview_is_building_w531() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(3);
    let picks = tee(&mut h.app, 0);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks;
    h.frames_after_preview(3);
    let at = crate::scenario::rect_of;
    assert!(at("dialog:footer:spinner").is_none(), "nothing is being built");
    // a build that never ends, started long ago
    let endless: Slot<Built> = Arc::new(Mutex::new(None));
    let Kind::Weld(state) = &mut h.app.dialog.as_mut().expect("the Weld panel").kind else { panic!() };
    state.jobs.build = Some(("before".into(), endless.clone()));
    state.jobs.drafted = false;
    state.jobs.since = web_time::Instant::now().checked_sub(SLOW_WELD);
    h.frames(2);
    let spinner = at("dialog:footer:spinner").expect("the spinner");
    assert!(at("dialog:apply").unwrap().right() <= spinner.left() && spinner.right() <= at("dialog:cancel").unwrap().left());
    let said = h.app.status.as_ref().map(|(text, _, _)| text.as_str());
    assert_eq!(said, Some(solidcraft_ui_text::tr_by_id("ui.plugin_preview_working")));
}

/// A 20 x 20 post on a plate, one fillet along two sides of its foot that meet in a corner, and Edit Weld open on it with
/// the second side taken out.
fn post_edit_with_a_side_taken_out() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":80,"width":80,"height":8,"corner":[-40,-40,-8],"operation":"new","body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":30,"corner":[-10,-10,0],"operation":"new","body_name":"Post"})).unwrap();
    let side = |h: &crate::scenario::Harness, x: f64, y: f64| crate::dialogs::edge_sel(&h.app.session, cad_values::Vec3::new(x, y, 0.0)).unwrap();
    let mut d = Dialog::for_command(&h.app, "weld.create").unwrap();
    d.inputs[0].items = vec![side(&h, 0.0, -10.0), side(&h, 10.0, 0.0)];
    let id = h.app.run("weld.create", request(&d).unwrap()).unwrap()["id"].as_u64().unwrap();
    assert_eq!(h.app.session.doc.welds[0].settings.picks["line"].len(), 2);
    edit(&mut h.app, id);
    h.frames_after_preview(4);
    let picked = &mut h.app.dialog.as_mut().expect("Edit Weld opens the Weld panel").inputs[0].items;
    assert_eq!(picked.len(), 2);
    picked.truncate(1);
    h
}

/// W927: Done at once on an edit with a pick taken out ends by itself: the panel closes and the one weld keeps one side of
/// the post, and has a bead.
#[test]
fn an_edit_with_a_pick_taken_out_finishes_w927() {
    let mut h = post_edit_with_a_side_taken_out();
    h.app.dialog.as_mut().unwrap().confirm = true;
    for _ in 0..1000 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames_after_preview(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none(), "the panel stays open: {:?}", h.app.status);
    assert_eq!(h.app.session.doc.welds.len(), 1);
    assert_eq!(h.app.session.doc.welds[0].settings.picks["line"].len(), 1);
    assert_eq!(h.app.session.weld_problem(h.app.session.doc.welds[0].id), None);
}

/// W927: the bead of an edit has been building for [`LONG_EDIT`] and never ends: Done closes the panel all the same, the
/// edit saved. Before that time it waits for the bead.
#[test]
fn an_edit_that_builds_long_is_placed_before_its_bead_w927() {
    for placed in [false, true] {
        let mut h = post_edit_with_a_side_taken_out();
        // (the preview of the one side has landed)
        for _ in 0..1000 {
            h.frames_after_preview(2);
            let Kind::Weld(state) = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
            if state.jobs.build.is_none() && state.jobs.last.as_ref().is_some_and(|last| last.0.picks["line"].len() == 1) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let asked = request(h.app.dialog.as_ref().unwrap()).unwrap();
        let plan = h.app.session.weld_preview_plan(&asked).unwrap();
        // (and is forgotten again, so that nothing but the draft can be placed)
        let (mut other, world) = plan.clone().expect("a joint is picked");
        other.weld_type = "butt".into();
        h.app.session.keep_weld_refusal(other, &world, "another weld".into());
        let endless: Slot<Built> = Arc::new(Mutex::new(None));
        // (an hour ahead: the time does not pass while the test runs)
        let now = web_time::Instant::now();
        let since = if placed { now.checked_sub(LONG_EDIT) } else { now.checked_add(std::time::Duration::from_secs(3600)) };
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.jobs.build = Some((state.previewed.clone(), endless.clone()));
        (state.jobs.stand_in, state.jobs.joint, state.jobs.drafted) = (None, None, false);
        (state.jobs.since, state.jobs.later) = (since, plan);
        d.confirm = true;
        h.frames(20);
        assert_eq!(h.app.dialog.is_none(), placed, "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.welds[0].settings.picks["line"].len(), if placed { 1 } else { 2 });
    }
}

/// w531: the panel opens where it opened the first time, not where the last one was scrolled to.
#[test]
fn weld_panel_opens_at_its_top_again_w531() {
    let mut h = crate::scenario::Harness::new();
    let scrolled = || crate::scenario::count_of("dialog:body:scroll_y").expect("the panel's body");
    h.app.start("weld.create");
    h.frames(8);
    let top = scrolled();
    let body = crate::scenario::rect_of("dialog:body:viewport").expect("the panel's body").center();
    h.call("ui.scroll", json!({"x": body.x, "y": body.y, "delta": -400.0}));
    h.frames(40);
    assert!(scrolled() > top + 100.0, "scrolled down: {}", scrolled());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    h.app.start("weld.create");
    h.frames(8);
    assert!((scrolled() - top).abs() < 0.5, "opened at {}, not {top}", scrolled());
}

#[test]
fn weld_done_errors_stay_in_the_dialog_and_programmatic_calls_do_not_open_it() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    // nothing picked: refused in the panel in weld.create's words, nothing saved (18 Dec)
    assert!(event(&mut app, &mut d, WeldPanelEvent::Done));
    assert!(format!("{:?}", d.error).contains("pick the joint first"), "{:?}", d.error);
    assert!(app.session.doc.welds.is_empty());
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "-1 mm".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::Done));
    assert!(d.error.is_some());
    assert!(app.session.doc.welds.is_empty());
    // (the picks are the dialog's own selections now, never typed labels: no bad label to refuse)
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "4 mm".into();
    app.session.execute("weld.create", &request(&d).unwrap()).unwrap();
    assert!(app.dialog.is_none());
}

/// Done while a weld that may be on the same joint is still being built: nothing is placed, the status line names that
/// weld, and once it is there the panel's is placed by itself, once.
#[test]
fn weld_done_waits_for_a_weld_that_may_be_on_its_joint_w623() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(3);
    let picks = tee(&mut h.app, 0);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks;
    h.frames_after_preview(3);
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let held = crate::weld_wait::hold();
    h.app.dialog.as_mut().expect("the Weld panel").confirm = true;
    h.frames(3);
    assert!(h.app.dialog.is_some() && h.app.session.doc.welds.is_empty(), "placed before it was compared");
    let said = h.app.status.as_ref().map(|(text, _, _)| text.clone());
    assert!(said.as_ref().is_some_and(|text| text.contains("W1")), "{said:?}");
    drop(held);
    h.frames(3);
    assert!(h.app.dialog.is_none() && h.app.session.doc.welds.len() == 1, "{:?}", h.app.status);
}

/// W63: the arrow of the size that is set, dragged in the view. The T's root lies at x 4, z 0. The throat's arrow runs
/// along (1, 0, 1)/√2: dragged to 6 along it (6/√2 = 4.243 each way) the box says 6 and the leg √2 times that.
/// Sized by its leg, the arrow runs along the base: to x 13 is a leg of 9. The preview is built for the new size,
/// and not again while nothing moves. Another joint picked with a size that is refused has no arrow, not the first's.
#[test]
fn a_fillet_s_size_arrow_dragged_sets_the_size_in_its_box_w63() {
    let mut h = crate::scenario::Harness::new();
    let picks = tee(&mut h.app, 0);
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks.clone();
    h.frames_after_preview(4);
    let looks = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
        let Kind::Weld(state) = &d.kind else { panic!() };
        let mm = |text: &str| text.parse::<f64>().unwrap_or_else(|e| panic!("{text:?}: {e}"));
        let generation = state.preview.0.lock().unwrap().generation;
        ([mm(&state.panel.size.a), mm(&state.panel.size.z)], d.inputs[0].items.len(), generation)
    };
    assert_eq!(looks(&h).0[0], 3.0);
    // (Ctrl: no round steps)
    let along = 6.0 / std::f64::consts::SQRT_2;
    h.step(&json!({"drag":[{"handle":"arrow2"},{"world":[4.0 + along, 0.0, along]}],"ctrl":true})).unwrap();
    h.frames_after_preview(4);
    let ([a, z], picked, built) = looks(&h);
    assert!((a - 6.0).abs() < 0.3 && (z - a * std::f64::consts::SQRT_2).abs() < 1e-3, "a {a}, z {z}");
    assert_eq!(picked, 1, "the drag picks nothing");
    h.frames_after_preview(4);
    assert_eq!(looks(&h).2, built, "no preview built again");

    let Some(Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
    state.panel.size_by_leg = true;
    h.frames_after_preview(4);
    h.step(&json!({"drag":[{"handle":"arrow2"},{"world":[13.0, 0.0, 0.0]}],"ctrl":true})).unwrap();
    h.frames_after_preview(4);
    let z = looks(&h).0[1];
    assert!((z - 9.0).abs() < 0.3, "z {z}");

    let other = tee(&mut h.app, 1);
    for (items, shown) in [(other, false), (picks, true)] {
        let d = h.app.dialog.as_mut().expect("the Weld panel");
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.z = "x".into();
        d.inputs[0].items = items;
        h.frames_after_preview(4);
        let d = h.app.dialog.as_ref().expect("the Weld panel");
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(size_arrows(state, &d.inputs[0].items).is_some(), shown, "{:?}", state.why);
    }
}

/// H7 (W63): the other side's own weld edited: its throat's arrow runs from the root behind the web, x -4, along
/// (-1, 0, 1)/√2. Dragged to 6 along it, that side's box says 6 and this side's stays at 3.
#[test]
fn the_other_side_s_size_arrow_dragged_sets_that_side_s_size_h7() {
    let mut h = crate::scenario::Harness::new();
    let picks = tee(&mut h.app, 0);
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("weld.create");
    h.frames(2);
    h.app.dialog.as_mut().expect("the Weld panel").inputs[0].items = picks;
    h.frames_after_preview(4);
    let Some(Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
    state.panel.both_sides = true;
    state.panel.other = Some(Box::new(state.panel.clone()));
    state.panel.editing_other = true;
    state.panel.other_in_step();
    h.frames_after_preview(4);
    let along = 6.0 / std::f64::consts::SQRT_2;
    h.step(&json!({"drag":[{"handle":"arrow2"},{"world":[-4.0 - along, 0.0, along]}],"ctrl":true})).unwrap();
    h.frames_after_preview(4);
    let Some(Kind::Weld(state)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!() };
    let other = state.panel.other.as_deref().expect("the other side's own weld");
    let (own, this) = (&other.size.a, &state.panel.size.a);
    assert!((own.parse::<f64>().unwrap() - 6.0).abs() < 0.3 && this.parse::<f64>().unwrap() == 3.0, "{own} {this} {:?}", state.why);
}

/// W63: a saved stud weld of 5 at a place on the base's top, z 0, edited (a new one there is Weld-on Parts', w915b): the arrow of
/// its diameter runs in that face from the place to the rim, x 20 to 22.5. Dragged to x 24 it is 4 out from the middle: a stud of 8.
#[test]
fn a_stud_s_diameter_arrow_dragged_sets_twice_the_way_from_its_middle_w63() {
    let mut h = crate::scenario::Harness::new();
    tee(&mut h.app, 0);
    let at = [20.0, 3.0, 0.0];
    let index = h.app.session.world_state().unwrap().body("Base0").unwrap().body.nearest_face(at.into()).unwrap().1;
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    let stud = json!({"weld_type":"stud","size":{"d":5},"picks":{"point":[{"face":at,"body":"Base0","index":index}]}});
    h.app.run("weld.create", stud).unwrap();
    let id = h.app.session.doc.welds[0].id;
    super::edit(&mut h.app, id);
    h.frames(2);
    h.frames_after_preview(4);
    h.step(&json!({"drag":[{"handle":"arrow2"},{"world":[24.0, 3.0, 0.0]}],"ctrl":true})).unwrap();
    h.frames_after_preview(4);
    let d = h.app.dialog.as_ref().expect("the Weld panel stays open");
    let Kind::Weld(state) = &d.kind else { panic!() };
    let size: f64 = state.panel.size.d.parse().unwrap_or_else(|e| panic!("{:?}: {e}, {:?}", state.panel.size.d, state.why));
    assert!((size - 8.0).abs() < 0.4, "d {size}");
}

/// Done while the weld is still being worked out: it is placed, its bead is built after, and the
/// user is told of both.
#[test]
fn weld_done_before_the_bead_is_ready_places_it_and_finishes_later() {
    use solidcraft_engine::weld_beads::WeldNews;
    let mut app = app();
    app.run("solid.box", json!({"length":60,"width":40,"height":8,"corner":[-30,-20,-8],"operation":"new","body_name":"Base"})).unwrap();
    app.run("solid.box", json!({"length":8,"width":40,"height":30,"corner":[-4,-20,0],"operation":"new","body_name":"Web"})).unwrap();
    let world = app.session.world_state().unwrap();
    let body = &world.body("Web").unwrap().body;
    let foot = (0..body.edge_count())
        .find_map(|e| {
            let curve = body.edge_curve(e)?;
            let [a, b] = curve.interval();
            let p = curve.point(0.5 * (a + b))?;
            ((p.x - 4.0).abs() < 1e-6 && p.y.abs() < 1e-6 && p.z.abs() < 1e-6).then_some((e, p))
        })
        .expect("the web's foot");
    let p = json!({"weld_type":"fillet","size":{"a":3},"picks":{"line":[{"edge":[foot.1.x, foot.1.y, foot.1.z],"body":"Web","index":foot.0}]}});
    let (settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    app.session.keep_weld_draft(settings, &world, Vec::new());
    app.run("weld.create", p).unwrap();
    assert_eq!(app.session.doc.welds.len(), 1);
    let name = app.session.doc.welds[0].name();
    assert_eq!(app.session.take_weld_news(), [WeldNews::Placed(name.clone())]);
    // drawing the design builds it
    let shown = crate::open_meshing::shown_world(&app);
    assert_eq!(shown.bodies.len(), 3, "{:?}", app.session.weld_problem(app.session.doc.welds[0].id));
    assert_eq!(app.session.take_weld_news(), [WeldNews::Ready(name)]);
}

/// F9: Done on the weld the panel previewed places the preview's beads as they are, and one whose
/// preview was refused is refused with the preview's words: neither is built again on the window
/// thread (Done held the window 4-21 s).
#[test]
fn weld_done_on_the_previewed_weld_places_its_preview_or_says_its_refusal() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let p = request(&d).unwrap();
    let (settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    // (kept with no bead at all: one built again would be drawn)
    app.session.keep_weld_preview(settings, &world, Vec::new(), Arc::from([]));
    app.run("weld.create", p).unwrap();
    assert_eq!(app.session.doc.welds.len(), 1);
    assert!(app.session.weld_beads().is_empty(), "the previewed beads are placed, not built again");
    d.inputs[0].items = tee(&mut app, 1);
    let p = request(&d).unwrap();
    let (settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    app.session.keep_weld_refusal(settings, &world, "kept refusal".into());
    let why = app.run("weld.create", p).unwrap_err();
    assert!(why.contains("kept refusal"), "{why}");
    assert_eq!(app.session.doc.welds.len(), 1, "nothing placed");
}

/// The preview is built on the design's own kernel, because OK places its beads as they are: on the
/// probe, which makes no fillet's bead, the panel says whose refusal it is, shows no bead of
/// solidcore's, and OK places nothing.
#[test]
fn the_preview_of_a_weld_is_built_on_the_designs_own_kernel() {
    use solidcraft_engine::kernel::held_kernel::WorkKernel;
    for (runs_on, builds) in [(RunsOn::default(), true), (RunsOn::only(WorkKernel::only(Arc::new(solidcraft_kernel_probe::ProbeKernel))), false)] {
        let mut app = app();
        // first: the plates are the design's kernel's too, since a body of solidcore's stays with it
        Arc::make_mut(&mut app.session.doc).runs_on = runs_on;
        let picks = tee(&mut app, 0);
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = picks;
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(!state.preview.0.lock().unwrap().beads.is_empty(), builds, "{:?}", state.why);
        assert_eq!(state.why.as_ref().map(|why| why.contains(solidcraft_kernel_probe::NAME)), (!builds).then_some(true), "{:?}", state.why);
        let placed = app.run("weld.create", request(&d).unwrap());
        assert_eq!((placed.is_ok(), app.session.doc.welds.len()), (builds, usize::from(builds)), "{placed:?}");
    }
}

/// F9: a preview made on another copy of the world, every part the very same shape (a world placed
/// or evaluated again), is still the preview of the weld Done places: not built again.
#[test]
fn weld_done_places_the_preview_made_on_a_world_with_the_same_parts() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let p = request(&d).unwrap();
    let (settings, world) = app.session.weld_preview_plan(&p).unwrap().unwrap();
    let copy = Arc::new((*world).clone());
    assert!(!Arc::ptr_eq(&copy, &app.session.world_state().unwrap()));
    // (kept with no bead at all: one built again would be drawn)
    app.session.keep_weld_preview(settings, &copy, Vec::new(), Arc::from([]));
    app.run("weld.create", p).unwrap();
    assert_eq!(app.session.doc.welds.len(), 1);
    assert!(app.session.weld_beads().is_empty(), "the previewed beads are placed, not built again");
}

#[test]
fn weld_panel_type_ids_match_the_engine_contract() {
    let app = app();
    let mut state = WeldDialog::default();
    for kind in crate::weld_panel::TYPES {
        state.panel.weld_type = kind.weld_type;
        let p = params(&state).unwrap();
        assert!(solidcraft_engine::doc::weld::TYPES.contains(&p["weld_type"].as_str().unwrap()));
    }
    assert!(start(&app, "weld.create").is_some());
}

#[test]
fn weld_dialog_host_fills_available_tool_height_with_pinned_actions() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(3);
    let card = h.app.viewport.dialog_rect.expect("visible weld card");
    let header = crate::scenario::rect_of("dialog:header").expect("shared header");
    let body = crate::scenario::rect_of("dialog:body:viewport").expect("body viewport");
    let footer = crate::scenario::rect_of("dialog:footer").expect("shared footer");
    let define = crate::scenario::rect_of("weld:define_symbol").expect("Define symbol");
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK");
    let cancel = crate::scenario::rect_of("dialog:cancel").expect("Cancel");
    let apply = crate::scenario::rect_of("dialog:apply").expect("New weld bead");
    let t = solidcraft_theme::Tokens::get();
    let vp = crate::agent_chat::tool_space(&h.app, crate::shell::content_rect(&h.app, h.app.viewport.rect.unwrap()));
    let drag_bounds = crate::shell::tool_drag_rect(&h.app, vp);
    let gap = crate::ui_kit::Container::new(&h.ctx, crate::ui_kit::Surface::Feature).gap();
    assert!(
        (card.bottom() - (drag_bounds.bottom() - gap)).abs() <= 1.0,
        "card {card:?}, bounds {drag_bounds:?}, gap {gap}, body {body:?}, footer {footer:?}"
    );
    assert!((header.top() - card.top()).abs() <= 1.0);
    assert!((footer.bottom() - card.bottom()).abs() <= 1.0);
    assert!(header.bottom() <= body.top());
    assert!(body.bottom() <= footer.top() + 0.5);
    for button in [apply, cancel, ok] {
        assert!(footer.contains_rect(button));
    }
    assert!(define.bottom() <= footer.top() + 0.5, "the symbol row is above the Cancel / OK bar");
    for button in [cancel, ok] {
        assert!((button.height() - t.form_button_height).abs() <= 0.5);
    }
    assert!(!define.intersects(cancel));
    assert!(apply.right() <= cancel.left(), "New weld bead is at the left of the normal Cancel / OK pair");
    assert!(!cancel.intersects(ok));
    if let Some(path) = std::env::var_os("SOLIDCRAFT_WELD_PANEL_EVIDENCE") {
        crate::test_support::capture_tool_panel(&mut h.app, path);
    }
    println!(
        "live dialog headless host: card {card:?}; header {header:?}; body {body:?}; footer {footer:?}; Define {define:?}; Cancel {cancel:?}; OK {ok:?}"
    );
}

#[test]
fn weld_params_save_type_sizes_names_optional_values_and_symbols() {
    crate::i18n::install();
    let mut s = solidcraft_engine_app::session();
    let mut dialog = WeldDialog::default();
    for info in crate::weld_panel::TYPES {
        dialog.panel.pick_type(info.weld_type);
        dialog.panel.ends = 1; // The real panel order is square, tapered, rounded.
        dialog.panel.spot_look = 3;
        let p = params(&dialog).unwrap();
        let typ = p["weld_type"].as_str().unwrap();
        let keys: Vec<_> = p["size"].as_object().unwrap().keys().map(String::as_str).collect();
        assert!(keys.iter().all(|key| solidcraft_engine::doc::weld::size_keys(typ).contains(key)));
        // end shapes only on the types that build them (fillet, edge); weld.create refuses others
        let shaped = matches!(info.weld_type, crate::weld_panel::WeldType::Fillet | crate::weld_panel::WeldType::Edge);
        assert_eq!(p["ends"], if shaped { "tapered" } else { "square" }, "{typ}");
        assert_eq!(p["spot_look"], "marks_pin");
        assert_eq!(p["reference_plane"], "sketch");
        assert_eq!(p["side"], "arrow");
        assert!(p.get("density").is_none());
        assert!(p.get("overlap").is_none());
        assert!(p.get("texture").is_none());
        assert!(p.get("tack").is_none());
        let tack = info.weld_type == crate::weld_panel::WeldType::Tack;
        // every type has its symbol
        let supported = true;
        assert_eq!(!p["symbol"].is_null(), supported, "{typ}");
        if tack {
            // ISO 2553 basic symbol: "tack" and its lengths follow the process in the tail.
            let tail = p["process"].as_str().map_or_else(|| "tack".to_owned(), |process| format!("{process}/tack"));
            assert!(p["symbol"]["tail"].as_str().is_some_and(|got| got.starts_with(&tail)), "{}", p["symbol"]["tail"]);
        } else if supported {
            assert_eq!(p["symbol"]["tail"], p["process"]);
        }
        if typ == "butt" {
            assert_eq!(keys, ["h"]);
            assert!(p["symbol"]["arrow_side"]["size"].is_null());
            // Standard face (the default): no contour on the symbol.
            assert!(p["symbol"]["arrow_side"]["contour"].is_null());
        }
        saved_unplaced(&mut s, &p);
        assert_eq!(s.doc.welds.last().unwrap().symbol.is_some(), supported);
    }
    let back = solidcraft_engine::doc::format::read(&serde_json::to_string(&s.doc).unwrap()).unwrap();
    assert_eq!(back.welds, s.doc.welds);
    dialog.panel.pick_type(crate::weld_panel::WeldType::Fillet);
    assert_eq!(params(&dialog).unwrap()["size"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["a"]);
    dialog.panel.size_by_leg = true;
    assert_eq!(params(&dialog).unwrap()["size"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["z"]);
    dialog.panel.advanced_open = true;
    dialog.panel.size.z1 = "4".into();
    dialog.panel.size.z2 = "6".into();
    // unequal legs replace the equal leg
    assert_eq!(params(&dialog).unwrap()["size"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["z1", "z2"]);
    dialog.panel.spans = true;
    dialog.panel.size.z1.clear();
    dialog.panel.size.z2.clear();
    dialog.panel.span_count = "3".into();
    dialog.panel.span_length = "10".into();
    (dialog.panel.span_by_gap, dialog.panel.span_pitch) = (0, "40".into());
    dialog.panel.density = "7850".into();
    dialog.panel.overlap = "2".into();
    let p = params(&dialog).unwrap();
    assert_eq!(p["spans"], json!({"count":3,"length_mm":"10","pitch_mm":"40"}));
    assert_eq!(p["symbol"]["arrow_side"]["length_mm"], 10.);
    assert_eq!(p["symbol"]["arrow_side"]["intermittent"], json!({"count":3,"pitch_mm":40.}));
    saved_unplaced(&mut s, &p);
    assert_eq!(s.doc.welds.last().unwrap().settings.density, Some(7850.));
    dialog.panel.span_count = "1.5".into();
    assert!(params(&dialog).is_err());
    // W89: a surfacing layer's rows save them too, a smooth layer never
    dialog.panel.span_count = "3".into();
    dialog.panel.pick_type(crate::weld_panel::WeldType::Surfacing);
    assert_eq!(params(&dialog).unwrap()["spans"], json!({"count":3,"length_mm":"10","pitch_mm":"40"}));
    dialog.panel.surfacing_rows = false;
    assert!(params(&dialog).unwrap()["spans"].is_null());
}

/// #28084: an edge weld made from the panel with its width left empty saves no `w`, so its cap
/// melts each plate edge at most 2 mm (`an_edge_weld_with_no_width_melts_each_edge_at_most_2_mm`
/// builds it); a typed
/// width is saved. A seam opens 6 mm wide, a surfacing layer in rows of 10.
#[test]
fn an_edge_weld_from_the_panel_saves_a_width_only_when_typed() {
    use crate::weld_panel::WeldType;
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Edge);
    assert!(dialog.panel.size.w.is_empty());
    let p = params(&dialog).unwrap();
    assert!(p["size"].get("w").is_none(), "{p}");
    let mut app = app();
    saved_unplaced(&mut app.session, &p);
    assert!(!app.session.doc.welds[0].settings.size.contains_key("w"));
    dialog.panel.size.w = "4".into();
    assert_eq!(params(&dialog).unwrap()["size"]["w"], "4");
    for (kind, width) in [(WeldType::Seam, "6.0"), (WeldType::Surfacing, "10.0")] {
        let mut dialog = WeldDialog::default();
        dialog.panel.pick_type(kind);
        assert_eq!(params(&dialog).unwrap()["size"]["w"], width, "{kind:?}");
    }
    // B27-U10: one layer of 3 mm
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Surfacing);
    let size = params(&dialog).unwrap()["size"].clone();
    assert!(size["t"] == "3.0" && size["n"] == "1", "{size}");
}

/// W126: From/To starting past the path's end, on two tubes butt welded end to end (whose own builder
/// lays no lengths), stays asked for and is previewed once: it was dropped and asked for again by
/// turns, each a build, and Done held for ever. No weld lies there: refused in words, not built whole
/// (B38-5).
#[test]
fn weld_from_to_past_the_end_of_the_path_is_previewed_once() {
    let mut app = app();
    for (name, z) in [("Low", -31), ("High", 1)] {
        app.run("solid.cylinder", json!({"base":[0,0,z],"radius":48,"height":30,"operation":"new","body_name":name})).unwrap();
        app.run("solid.cylinder", json!({"base":[0,0,z],"radius":40,"height":30,"operation":"cut","targets":[name]})).unwrap();
    }
    let world = app.session.world_state().unwrap();
    // the tubes' ends 2 mm apart, picked in the middle of the wall
    let end = |name: &str, up: f64| {
        let (body, p) = (&world.body(name).unwrap().body, [44.0, 0.0, -up]);
        let level = |f: usize| body.face_square_level(f, [0.0, 0.0, up].into(), p.into()).unwrap();
        let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        Sel::Face { body: name.into(), index, point: p.into() }
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![end("Low", 1.0), end("High", -1.0)];
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    follow_picks(&mut app, &mut d);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    // round the outside: 2 pi 48 = 301.6 mm
    let length = state.panel.path_length.unwrap_or_else(|| panic!("no path told: {:?}", state.why));
    assert!((length - std::f64::consts::TAU * 48.0).abs() < 3.0, "{length}");
    (state.panel.extent, state.panel.extent_start, state.panel.extent_length) = (true, "500".into(), "50".into());
    follow_picks(&mut app, &mut d);
    let asked = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        let refused = state.why.as_deref().is_some_and(|why| why.contains("starts past the end of its joint"));
        assert!(refused && state.preview.0.lock().unwrap().beads.is_empty(), "no weld past the end: {:?}", state.why);
        (state.previewed.clone(), request(d).unwrap().get("extent").cloned())
    };
    let first = asked(&d);
    assert_eq!(first.1, Some(json!(["500", "50"])));
    follow_picks(&mut app, &mut d);
    assert_eq!(asked(&d), first, "the same request, not built again");

    // Intermittent on before any preview, no count typed (B27-U11): the weld whole tells its path first,
    // then the lengths are counted along it. Round the seam 301.6 / 40 = 7 have their gap (an open
    // path that long takes 8); previewed, they stay as counted
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = vec![end("Low", 1.0), end("High", -1.0)];
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pick_type(WeldType::Butt);
    state.panel.spans = true;
    assert!(request(&d).is_err_and(|why| why.contains("path")));
    let mut previewed = String::new();
    for step in 0..3 {
        follow_picks(&mut app, &mut d);
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert!(state.panel.spans && state.panel.path_closes, "{step}: {:?}", state.why);
        assert_eq!(request(&d).unwrap()["spans"]["count"], 7, "{step}");
        assert!(step < 2 || state.previewed == previewed, "not asked for by turns");
        previewed = state.previewed.clone();
    }
}

/// 6a: From/To is sent as [start, length] on the types that build it (an empty start is 0), and
/// not on the others; Edit Weld opens with it, keeps the saved start apart from the picks shown,
/// and sends it back with them.
#[test]
fn weld_from_to_is_saved_on_the_types_that_build_it_and_edit_keeps_its_start() {
    use crate::weld_panel::WeldType;
    let mut dialog = WeldDialog::default();
    (dialog.panel.extent, dialog.panel.extent_start, dialog.panel.extent_length) = (true, String::new(), "25".into());
    for (kind, sent) in [
        (WeldType::Fillet, true),
        (WeldType::Butt, true),
        (WeldType::Edge, true),
        (WeldType::Seam, true),
        (WeldType::Spot, false),
        (WeldType::Tack, false),
    ] {
        dialog.panel.pick_type(kind);
        let p = params(&dialog).unwrap();
        assert_eq!(p.get("extent").cloned(), sent.then(|| json!(["0", "25"])), "{kind:?}");
        // pg2-4: a tack or spot left out is saved with its weld
        if matches!(kind, WeldType::Spot | WeldType::Tack) {
            dialog.panel.section_mut(false, 2).skip = true;
            assert_eq!(params(&dialog).unwrap()["sections"][0]["number"], json!(2), "{kind:?}");
        }
    }
    dialog.panel.pick_type(WeldType::Fillet);
    dialog.panel.closed_run = true;
    assert_eq!(params(&dialog).unwrap().get("extent").cloned(), Some(json!(["0", "25"])), "a fillet round its joint takes From/To too (#24180 W10)");
    // a weld previewed that runs along no path (a relief filled) has none (W126)
    dialog.panel.no_path = true;
    assert!(params(&dialog).unwrap().get("extent").is_none(), "no path, no From/To");
    dialog.panel.no_path = false;

    let mut app = app();
    let start = json!([{"face":[0.0,-20.0,8.0],"body":"Body 1","index":4}]);
    saved_unplaced(&mut app.session, &json!({"weld_type":"fillet","extent":["5 mm","20 mm"]}));
    // (a start saved as a placed weld saves it; no part here to place one on)
    let doc = std::sync::Arc::make_mut(&mut app.session.doc);
    doc.welds[0].settings.picks.insert("start".into(), serde_json::from_value(start.clone()).unwrap());
    let id = app.session.doc.welds[0].id;
    edit(&mut app, id);
    let d = app.dialog.as_mut().expect("Edit Weld opens the Weld panel");
    assert!(d.inputs[0].items.is_empty(), "the saved start is no pick of the user's: {:?}", d.inputs[0].items);
    d.inputs[0].items = vec![Sel::Face { body: "Body 1".into(), index: 2, point: cad_values::Vec3::new(1.0, 2.0, 3.0) }];
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(
        state.panel.extent && state.panel.extent_start == "5" && state.panel.extent_length == "20",
        "{:?}",
        (&state.panel.extent_start, &state.panel.extent_length)
    );
    let p = request(d).unwrap();
    assert_eq!(p["picks"]["start"], start);
    assert_eq!(p["extent"], json!(["5", "20"]));
}

/// W32: the From box takes a plane and the To box a face, each the next pick after its click and no pick of the
/// joint; clicked again it lets go, and an edge is refused. The numbers the preview measures fill
/// the boxes and are not sent as typed; From alone runs on to the path's end until a length is typed.
#[test]
fn weld_from_and_to_take_a_pick_each_w32() {
    use solidcraft_engine::doc::weld_build::WeldNotice;
    let mut app = app();
    let at = |x: f64| cad_values::Vec3::new(x, 0.0, 0.0);
    let joint = Sel::Face { body: "A".into(), index: 1, point: at(1.0) };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    fn panel(d: &mut Dialog) -> &mut WeldPanelState {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        &mut state.panel
    }
    let mut pick = |d: &mut Dialog, to: bool, sel: Option<Sel>| {
        panel(d).limits.clicked = Some(to);
        limits::follow(&mut app, d);
        let armed = panel(d).limits.active;
        if let Some(sel) = sel {
            collect_for_type(d);
            d.inputs[0].items.push(sel);
            collect_for_type(d);
            assert_eq!(d.inputs[0].items.len(), 2, "an armed box takes it");
            limits::follow(&mut app, d);
            assert_eq!(panel(d).limits.active, None, "it lets go");
        }
        armed
    };
    let p = panel(&mut d);
    (p.extent, p.path_length) = (true, Some(100.0));
    (p.extent_start, p.extent_length) = ("0".into(), "100".into());
    assert_eq!(pick(&mut d, false, None), None, "the joint comes first");
    assert!(d.error.take().is_some());
    d.inputs[0].items = vec![joint.clone()];
    assert_eq!(pick(&mut d, false, None), Some(false));
    assert_eq!(pick(&mut d, false, None), None, "clicked again it lets go");
    pick(&mut d, false, Some(Sel::Plane { name: "YZ".into(), feature: None }));
    assert_eq!(d.inputs[0].items, vec![joint.clone()], "a limit is no joint pick");
    let sent = request(&d).unwrap();
    assert_eq!(sent["from"]["plane"], "YZ", "{sent}");
    assert!(sent["to"].is_null() && sent["extent"].is_null(), "on to the path's end: {sent}");

    let told = |d: &mut Dialog, extent: [f64; 2]| {
        let p = panel(d);
        p.built = std::sync::Arc::from([WeldNotice::Limited { extent, other: extent }]);
        p.limits_told();
        (p.extent_start.clone(), p.extent_length.clone())
    };
    assert_eq!(told(&mut d, [30.0, 70.0]), ("30".into(), "70".into()));
    assert_eq!(request(&d).unwrap(), sent, "what was measured asks for no other weld");
    panel(&mut d).extent_length = "20".into();
    assert_eq!(request(&d).unwrap()["extent"], json!(["0", "20"]), "a length typed");

    pick(&mut d, true, Some(Sel::Face { body: "Rib".into(), index: 4, point: at(70.0) }));
    panel(&mut d).limits.to.offset = "10".into();
    let sent = request(&d).unwrap();
    assert_eq!(sent["to"], json!({"face": [70.0, 0.0, 0.0], "body": "Rib", "index": 4, "offset": "10"}));
    assert!(sent["extent"].is_null(), "{sent}");
    assert_eq!(told(&mut d, [30.0, 30.0]), ("30".into(), "30".into()));
    assert_eq!(request(&d).unwrap(), sent);

    pick(&mut d, true, Some(Sel::Edge { body: "Rib".into(), index: 2, point: at(70.0) }));
    assert!(d.error.take().is_some(), "an edge is no limit");
    assert_eq!((d.inputs[0].items.len(), request(&d).unwrap()), (1, sent));
    panel(&mut d).extent = false;
    let whole = request(&d).unwrap();
    assert!(whole["from"].is_null() && whole["to"].is_null(), "{whole}");
}

/// W32: a limit picked is lit in the view beside the joint's picks, while From/To is on. One the preview tells is gone is an
/// error row in its own box and lit no more, until another is picked there.
#[test]
fn a_picked_limit_is_lit_and_a_lost_one_is_red_in_its_box_w32() {
    use solidcraft_engine::doc::weld_build::WeldNotice;
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    fn panel(d: &mut Dialog) -> &mut WeldPanelState {
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        &mut state.panel
    }
    let joint = Sel::Face { body: "A".into(), index: 1, point: cad_values::Vec3::new(1.0, 0.0, 0.0) };
    let [near, far] = ["YZ", "XZ"].map(|name| Sel::Plane { name: name.into(), feature: None });
    d.inputs[0].items = vec![joint.clone()];
    panel(&mut d).extent = true;
    let mut pick = |d: &mut Dialog, to: bool, sel: &Sel| {
        panel(d).limits.clicked = Some(to);
        limits::follow(&mut app, d);
        collect_for_type(d);
        d.inputs[0].items.push(sel.clone());
        collect_for_type(d);
        limits::follow(&mut app, d);
    };
    pick(&mut d, false, &near);
    pick(&mut d, true, &far);
    let lit = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        state.panel.limits_lit().cloned().collect::<Vec<_>>()
    };
    assert_eq!(lit(&d), [near.clone(), far.clone()]);

    let p = panel(&mut d);
    p.built = std::sync::Arc::from([WeldNotice::LimitLost { to: true, why: "gone".into() }]);
    p.limits_told();
    assert_eq!((p.limits.from.lost, p.limits.to.lost), (false, true));
    assert_eq!(lit(&d), std::slice::from_ref(&near));
    pick(&mut d, true, &far);
    assert!(!panel(&mut d).limits.to.lost, "another one is picked");
    assert_eq!(d.highlighted(&app.session), [joint.clone(), near, far], "in the view");
    panel(&mut d).extent = false;
    assert_eq!(d.highlighted(&app.session), [joint]);
}

/// W32: Edit Weld opens a weld between limits as it was asked for.
#[test]
fn an_edited_weld_keeps_what_it_runs_from_w32() {
    let mut app = app();
    let limited = json!({"weld_type":"fillet","extent":["0 mm","20 mm"],"from":{"plane":"XZ","offset":"-2 mm"}});
    let id = saved_unplaced(&mut app.session, &limited);
    edit(&mut app, id);
    let d = app.dialog.as_mut().expect("Edit Weld opens the Weld panel");
    let sent = request(d).unwrap();
    assert_eq!((&sent["from"]["plane"], &sent["from"]["offset"], &sent["extent"]), (&json!("XZ"), &json!("-2"), &json!(["0", "20"])), "{sent}");
}

/// 6d: the row's lengths the preview tells reach the panel; a length's drag room ends at its
/// neighbours (as edited), its edits are saved with the row only, and Edit Weld brings them back.
#[test]
fn weld_section_edits_stop_at_their_neighbours_and_are_saved_with_the_row() {
    use solidcraft_engine::doc::weld_fillet::PlacedSection;
    let at = |x: f64| [x, 0.0, 0.0];
    let placed = |number, a, b| PlacedSection { number, ends: [at(a), at(b)], skip: false, other_side: false, along: [a, b] };
    let row = vec![placed(1, 0.0, 10.0), placed(2, 40.0, 50.0), placed(3, 80.0, 90.0)];
    let mut dialog = WeldDialog::default();
    let preview = solidcraft_engine::weld_beads::WeldPreview { sections: vec![([at(0.0), at(100.0)], row)], ..Default::default() };
    show_preview(&mut dialog, Ok(preview));
    let p = &mut dialog.panel;
    let span = p.section_span(false, 2).unwrap();
    assert_eq!((span.start, span.length, span.room, span.of), (40.0, 10.0, [10.0, 80.0], 3));
    assert!(p.section_span(true, 2).is_none(), "no other side's row was built");
    p.section_mut(false, 2).length = Some(35.0);
    p.section_mut(false, 3).skip = true;
    assert_eq!(p.section_span(false, 3).unwrap().room, [75.0, 100.0], "the next one's room starts where the edited one ends");
    assert_eq!(p.section_span(false, 1).unwrap().room, [0.0, 40.0]);
    (p.spans, p.span_count) = (true, "3".into());
    assert_eq!(params(&dialog).unwrap()["sections"], json!([{"number":2,"length":35.0},{"number":3,"skip":true}]));
    dialog.panel.spans = false;
    assert!(params(&dialog).unwrap().get("sections").is_none(), "no row, no lengths of it");
    dialog.panel.spans = true;
    let mut app = app();
    saved_unplaced(&mut app.session, &params(&dialog).unwrap());
    let id = app.session.doc.welds[0].id;
    edit(&mut app, id);
    let Kind::Weld(state) = &app.dialog.as_ref().expect("Edit Weld opens the Weld panel").kind else { panic!() };
    assert_eq!(state.panel.sections, dialog.panel.sections);
}

/// W582: Layers stays offered while the preview is refused, and goes when a weld is built that it does nothing on.
/// A pass height nobody can read is not sent while its box is hidden (the passes set by their number); one that can is.
#[test]
fn layers_stay_offered_while_the_preview_is_refused_w582() {
    use solidcraft_engine::doc::weld_build::WeldNotice as Told;
    let preview = |told: Vec<Told>| solidcraft_engine::weld_beads::WeldPreview { notices: told.into(), ..Default::default() };
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(crate::weld_panel::WeldType::Butt);
    show_preview(&mut dialog, Ok(preview(vec![Told::MoreSideBySide])));
    show_preview(&mut dialog, Err("refused".into()));
    assert!(dialog.panel.layers_matter && dialog.panel.built.is_empty());
    show_preview(&mut dialog, Ok(preview(Vec::new())));
    assert!(!dialog.panel.layers_matter);

    (dialog.panel.passes_shown, dialog.panel.passes_layout) = (true, "3".into());
    for (typed, sent) in [("abc", Value::Null), ("2.5", json!("2.5"))] {
        dialog.panel.pass_height = typed.into();
        assert_eq!(params(&dialog).unwrap()["pass_height"], sent, "{typed}");
    }
}

/// pg2 W2: the corners the preview tells reach the panel; a click turns a corner the other way,
/// saved by its point, and a corner turned back to the Corners choice is no longer kept; Edit
/// Weld keeps the clicked corners; Wrap all corners forgets them and sets the choice to wrapped.
#[test]
fn weld_corners_clicked_in_the_preview_are_saved_by_point_and_wrap_all_forgets_them() {
    use crate::weld_panel::WeldType;
    let (a, b) = ([0.0, 0.0, 0.0], [40.0, 0.0, 0.0]);
    let preview = |corners| solidcraft_engine::weld_beads::WeldPreview { corners, ..Default::default() };
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Fillet);
    show_preview(&mut dialog, Ok(preview(vec![(a, "wrapped", true, false), (b, "wrapped", false, false)])));
    assert_eq!(dialog.panel.preview_corners, vec![(a, "wrapped", true, false), (b, "wrapped", false, false)]);
    assert!(!dialog.panel.no_corners, "nothing built, or corners told: Corners stays (W116)");
    dialog.panel.turn_corner(a, "wrapped", false);
    assert_eq!(params(&dialog).unwrap()["corners_at"], json!([{"at":[0.0,0.0,0.0],"corners":"mitred"}]));
    // built again it reads mitred: a click turns it back to wrapped, the Corners choice
    show_preview(&mut dialog, Ok(preview(vec![(a, "mitred", true, false), (b, "wrapped", false, false)])));
    dialog.panel.turn_corner(a, "mitred", false);
    assert!(params(&dialog).unwrap().get("corners_at").is_none());
    // with Corners set to mitred, a corner clicked to wrapped is kept
    dialog.panel.fillet_corners = 1;
    dialog.panel.turn_corner(a, "mitred", false);
    assert_eq!(params(&dialog).unwrap()["corners_at"], json!([{"at":[0.0,0.0,0.0],"corners":"wrapped"}]));
    let mut app = app();
    saved_unplaced(&mut app.session, &params(&dialog).unwrap());
    assert_eq!(app.session.doc.welds[0].settings.corners_at, dialog.panel.corners_at);
    let id = app.session.doc.welds[0].id;
    edit(&mut app, id);
    let Kind::Weld(state) = &app.dialog.as_ref().expect("Edit Weld opens the Weld panel").kind else { panic!() };
    assert_eq!(state.panel.corners_at, dialog.panel.corners_at);
    dialog.panel.wrap_all_corners();
    assert!(dialog.panel.corners_at.is_empty() && dialog.panel.fillet_corners == 0);
    assert!(params(&dialog).unwrap().get("corners_at").is_none());
    // no clicked corners for a weld type whose corners do not turn
    dialog.panel.turn_corner(b, "wrapped", false);
    dialog.panel.pick_type(WeldType::Butt);
    assert!(params(&dialog).unwrap().get("corners_at").is_none());
    // an edge weld's corner goes on through mitred, rounded and wrapped
    dialog.panel.pick_type(WeldType::Edge);
    assert_eq!(["mitred", "rounded", "wrapped"].map(|c| dialog.panel.corner_next(c, true)), ["rounded", "wrapped", "mitred"]);
    // with Corners on Mitred a very sharp corner is wrapped: one click mitres it, and that is kept
    dialog.panel.corners_at.clear();
    dialog.panel.corners = 0;
    dialog.panel.turn_corner(a, "wrapped", true);
    assert_eq!(params(&dialog).unwrap()["corners_at"], json!([{"at":[0.0,0.0,0.0],"corners":"mitred"}]));
    dialog.panel.corners_at.clear();
    // over a fold of the parts rounded is the wrapped shape: never offered there (W128)
    assert_eq!(["mitred", "wrapped"].map(|c| dialog.panel.corner_next(c, false)), ["wrapped", "mitred"]);
    // a straight run whose weld is then refused does not offer Corners again (B10-U6)
    dialog.panel.no_corners = true;
    show_preview(&mut dialog, Err("refused".into()));
    assert!(dialog.panel.no_corners);
}

/// W568: an overlap of 0 typed for a surfacing layer's rows is saved as 0 (they only touch), is still 0 in the file read
/// back and when the weld is opened again; an empty box saves none (they lap half). Blended toes with 0 are the plain
/// convex face, as before.
#[test]
fn an_overlap_of_0_is_saved_for_surfacing_rows_w568() {
    use crate::weld_panel::WeldType;
    let mut app = app();
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Surfacing);
    for (typed, saved) in [("0", Some(0.0)), ("", None), ("2", Some(2.0))] {
        dialog.panel.overlap = typed.into();
        let id = saved_unplaced(&mut app.session, &params(&dialog).unwrap());
        assert_eq!(app.session.doc.welds.last().unwrap().settings.overlap, saved, "{typed:?}");
        let opened = opened_on(&app, id).unwrap();
        let Kind::Weld(state) = &opened.kind else { panic!("the Weld panel") };
        assert_eq!(state.panel.overlap, typed);
    }
    let back = solidcraft_engine::doc::format::read(&serde_json::to_string(&app.session.doc).unwrap()).unwrap();
    assert_eq!(back.welds, app.session.doc.welds);
    dialog.panel.pick_type(WeldType::Fillet);
    (dialog.panel.face, dialog.panel.blend_toes, dialog.panel.overlap) = (Face::Convex, true, "0".into());
    let p = params(&dialog).unwrap();
    assert!(p["blend_toes"] == false && p.get("overlap").is_none_or(Value::is_null), "{p}");
}

/// B4-U5: an edge weld's blended toes and their overlap are sent on a mitre, and on no other joint.
#[test]
fn an_edge_weld_s_blended_toes_are_sent_only_on_a_mitre_w454() {
    use crate::weld_panel::WeldType;
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Edge);
    (dialog.panel.face, dialog.panel.blend_toes, dialog.panel.overlap) = (Face::Convex, true, "3".into());
    for mitre in [true, false] {
        dialog.panel.mitre_joint = mitre;
        let p = params(&dialog).unwrap();
        assert_eq!((&p["face"], &p["blend_toes"]), (&json!("convex"), &json!(mitre)));
        assert_eq!(p.get("overlap").and_then(|o| o.as_str()), mitre.then_some("3"));
    }
}

#[test]
fn weld_tack_modes_and_butt_choices_save_only_applicable_dimensions() {
    use crate::weld_panel::WeldType;
    let mut dialog = WeldDialog::default();
    dialog.panel.pick_type(WeldType::Tack);
    for (mode, keys) in [(0, vec!["e", "l"]), (1, vec!["l", "n"]), (2, vec!["l"])] {
        dialog.panel.tack_mode = mode;
        let p = params(&dialog).unwrap();
        assert_eq!(p["size"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), keys);
        assert_eq!(p["tack_mode"], ["pitch", "count", "points"][mode]);
        let mut app = app();
        saved_unplaced(&mut app.session, &p);
        assert_eq!(app.session.doc.welds.len(), 1);
    }
    // the corners, set on an edge weld, are not sent for a butt weld (its choice is hidden)
    dialog.panel.pick_type(WeldType::Edge);
    dialog.panel.corners = 1;
    assert_eq!(params(&dialog).unwrap()["corners"], "rounded");
    dialog.panel.pick_type(WeldType::Butt);
    assert!(params(&dialog).unwrap()["corners"].is_null());
    // a fillet's own choice (pg2): wrapped by default, sent as nothing; mitred when chosen
    dialog.panel.pick_type(WeldType::Fillet);
    assert!(params(&dialog).unwrap()["corners"].is_null());
    dialog.panel.fillet_corners = 1;
    assert_eq!(params(&dialog).unwrap()["corners"], "mitred");
    dialog.panel.fillet_corners = 0;
    dialog.panel.pick_type(WeldType::Butt);
    dialog.panel.size.s = "2".into();
    assert!(params(&dialog).unwrap()["size"].get("s").is_none());
    dialog.panel.partial_penetration = true;
    assert_eq!(params(&dialog).unwrap()["size"]["s"], "2");
    // depths along the joint (W25): sent as typed, the first as size s, whose own box goes
    assert!(params(&dialog).unwrap().get("depths").is_none());
    dialog.panel.depths = vec![["".into(), "6".into()], ["60".into(), "3".into()]];
    let p = params(&dialog).unwrap();
    assert_eq!((&p["depths"], &p["size"]["s"]), (&json!([{"at":"0","depth":"6"},{"at":"60","depth":"3"}]), &json!("6")));
    assert!(!dialog.panel.size_letters().contains(&"s"));
    dialog.panel.depths.clear();
    for (groove, supported) in (0..9).map(|i| (i, true)) {
        dialog.panel.groove = groove;
        let p = params(&dialog).unwrap();
        assert_eq!(p["groove"], solidcraft_engine::doc::weld::GROOVES[groove]);
        assert_eq!(!p["symbol"].is_null(), supported);
    }
    dialog.panel.root = 2;
    dialog.panel.symbol_standard = "aws_a2_4_2020".into();
    let p = params(&dialog).unwrap();
    assert_eq!(p["root"], "backing_run");
    assert_eq!(p["symbol_standard"], "aws_a2_4_2020");
    // W51: the run is welded first unless chosen otherwise, and only a backing run has an order
    assert!(p["back_run_after"].is_null());
    dialog.panel.back_run_after = 1;
    assert_eq!(params(&dialog).unwrap()["back_run_after"], true);
    dialog.panel.root = 1;
    assert!(params(&dialog).unwrap()["back_run_after"].is_null());
}

/// The two texts of a GOST symbol: sent trimmed and not at all while empty, saved with the weld, which names the one
/// missing, and back in the panel with it.
#[test]
fn the_joint_standard_and_the_weld_code_are_saved_and_open_again() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.symbol_standard = "gost_2_312_72".into();
    let p = params(state).unwrap();
    assert!(p.get("joint_standard").is_none() && p.get("weld_code").is_none(), "{p}");
    state.panel.joint_standard = " 5264-80 ".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let saved = &app.session.doc.welds[0];
    assert_eq!((saved.settings.joint_standard.as_deref(), saved.settings.weld_code.as_deref()), (Some("5264-80"), None));
    let id = saved.id;
    let named = |n: &WeldNotice| n.text.as_deref().is_some_and(|text| text.contains("the weld code is not given"));
    assert!(built_notices(&app, Some(id)).iter().any(named));
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.joint_standard.as_str(), state.panel.weld_code.as_str()), ("5264-80", ""));
}

/// W42 (#24180): a design with a weld standard of its own starts the panel on it, whatever the
/// preference; without one, the preference as before.
#[test]
fn a_design_s_weld_standard_starts_the_panel_over_the_preference() {
    let mut app = app();
    crate::prefs::control(&mut app, &json!({"weld_symbol_standard":"iso2553_2019_b"})).unwrap();
    let standard = |app: &SolveApp| {
        let (kind, _) = start(app, "weld.create").unwrap();
        let Kind::Weld(dialog) = kind else { panic!() };
        dialog.panel.symbol_standard
    };
    assert_eq!(standard(&app), "iso2553_2019_b");
    app.session.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
    assert_eq!(standard(&app), "aws_a2_4_2020");
    app.session.execute("weld.standard", &json!({"clear":true})).unwrap();
    assert_eq!(standard(&app), "iso2553_2019_b");
}

/// A row of spots by command, 10 mm in from the long edge of the upper of two sheets (100 x 40 x 2), by
/// `rule` (its count `n` or its pitch `e`), the lower sheet picked under it: its identity.
fn spot_row_weld(h: &mut crate::scenario::Harness, rule: &Value) -> u64 {
    let at = |x: f64, y: f64, z: f64| cad_values::Vec3::new(x, y, z);
    for (name, z) in [("Under", 0.0), ("Top", 2.0)] {
        h.app.run("solid.box", json!({"length":100,"width":40,"height":2,"corner":[0,0,z],"operation":"new","body_name":name})).unwrap();
    }
    let world = h.app.session.world_state().unwrap();
    let (top, under) = (&world.body("Top").unwrap().body, &world.body("Under").unwrap().body);
    let face_at = |body: &Body, p: cad_values::Vec3| {
        (0..body.face_count()).find(|&f| body.point_lies_on_face(f, p, 1e-6).ok().flatten().is_some()).expect("a face there")
    };
    let edge = (0..top.edge_count())
        .find(|&e| {
            let curve = top.edge_curve(e).unwrap();
            let [a, b] = curve.interval();
            curve.point(0.5 * (a + b)).is_some_and(|p| (p.x - 50.0).abs() < 1e-6 && p.y.abs() < 1e-6 && (p.z - 4.0).abs() < 1e-6)
        })
        .expect("the top sheet's long edge");
    let mut size = json!({"d": 5, "o": 10});
    size.as_object_mut().unwrap().extend(rule.as_object().unwrap().clone());
    let weld = json!({"weld_type": "spot", "process": "21", "size": size, "picks": {
        "line": [{"edge": [50, 0, 4], "body": "Top", "index": edge}],
        "point": [{"face": [50, 20, 4], "body": "Top", "index": face_at(top, at(50.0, 20.0, 4.0))}],
        "area": [{"face": [50, 20, 0], "body": "Under", "index": face_at(under, at(50.0, 20.0, 0.0))}],
    }});
    h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap()
}

/// Presses OK in the open Weld panel and runs frames until it has closed. Beads with many edges (six
/// spots, not four) are measured on a thread of their own before they are placed, and OK waits for
/// it: how many frames that takes depends on how busy the machine is (#40903).
fn press_ok(h: &mut crate::scenario::Harness) {
    h.app.dialog.as_mut().expect("the Weld panel is open").confirm = true;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
    h.frame();
    while h.app.dialog.as_ref().is_some_and(|d| d.op_auto.ok_waiting.is_some()) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.frame();
    }
    assert!(h.app.dialog.is_none(), "OK closes the panel: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

/// #36001: a row of spots along an edge (made by command, by count or by pitch) opens in the panel
/// with its edge, its inset and its count or pitch, and OK keeps the whole weld; a count typed in
/// its box lays that many. The sheet picked under it stays the sheet under it, no second spot.
#[test]
fn a_row_of_spots_opened_in_the_panel_stays_a_row() {
    use crate::weld_panel::SpotRow;
    for (rule, row) in [(json!({"n": 4}), SpotRow::Count), (json!({"e": 22.0}), SpotRow::Pitch)] {
        let mut h = crate::scenario::Harness::new();
        let id = spot_row_weld(&mut h, &rule);
        // (names and distances the weld follows its parts by are given again by the engine)
        let saved = |h: &crate::scenario::Harness| {
            let mut record = h.app.session.doc.welds[0].clone();
            for pick in record.settings.picks.values_mut().flatten() {
                (pick.name, pick.from_edges) = (None, None);
            }
            record
        };
        let before = saved(&h);
        edit(&mut h.app, id);
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("Edit Weld opens the Weld panel");
        assert_eq!(d.inputs[0].items.len(), 3, "the edge, the click beside it and the sheet under it");
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!((state.panel.spot_row, state.panel.size.o.as_str()), (Some(row), "10"));
        assert_eq!(state.panel.spot_points.len(), 1, "one click beside the edge");
        press_ok(&mut h);
        assert_eq!(saved(&h), before, "OK with nothing changed keeps the row");
        edit(&mut h.app, id);
        h.frames(2);
        // An emptied distance is refused, by pitch too: the row never turns into single spots.
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.o.clear();
        let emptied = request(d).unwrap();
        assert!(h.app.session.weld_settings(&emptied).is_err(), "{emptied}");
        if row == SpotRow::Pitch {
            continue;
        }
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.size.o = "10".into();
        state.panel.size.n = "6".into();
        press_ok(&mut h);
        let mut six = before;
        six.settings.size.insert("n".into(), 6.0);
        assert_eq!(saved(&h).settings, six.settings, "six spots, the rest as it was");
    }
}

/// #36001: Edit Weld and OK with nothing changed keeps every setting, also those the panel has no
/// control for; a new weld made after it in the same panel does not take them.
#[test]
fn an_edited_weld_keeps_the_settings_the_panel_does_not_show() {
    for weld in [
        json!({"weld_type":"tack","process":"135","size":{"l":5,"n":3},"tack_mode":"count"}),
        json!({"weld_type":"spot","process":"21","size":{"d":6},"spot_look":"marks_pin","picks":{"point":[
            {"point":[0,0,0],"source":{"id":"SP1","system":"line 4"}}, {"point":[20,0,0],"source":{"id":"SP2"}}, {"point":[20,0,0],"source":{"id":"SP3"}}]}}),
        json!({"weld_type":"seam","process":"22","size":{"w":5},"spot_look":"marks_ball","nugget_depth":0.3}),
        json!({"weld_type":"edge","process":"141","size":{"w":4,"h":2,"c":1},"corners":"rounded"}),
        json!({"weld_type":"butt","process":"135","size":{"h":1,"a":4},"face":"convex","groove":"bevel","add_fillet":true,"root_gap":1.5}),
        json!({"weld_type":"fillet","process":"135","size":{"a":3,"h":1,"s":5},"penetration_shown":true,"merge_crossing":false,
            "treatment":{"preheat":"min 100 C","low_hydrogen":true}}),
    ] {
        let mut app = app();
        let id = saved_unplaced(&mut app.session, &weld);
        let saved = app.session.doc.welds[0].settings.clone();
        edit(&mut app, id);
        let d = app.dialog.as_mut().expect("Edit Weld opens the Weld panel");
        let again = app.session.weld_settings(&request(d).unwrap()).unwrap();
        assert_eq!(again, saved, "{weld}");
        let mut d = app.dialog.take().unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        // A spot's look stays with the spot: another type starts with its own, and it is back with it.
        let (kind, look) = (state.panel.weld_type, state.panel.spot_look);
        use crate::weld_panel::WeldType::{Seam, Spot};
        state.panel.pick_type(if kind == Seam { Spot } else { Seam });
        assert_eq!(params(state).unwrap()["spot_look"], "marks", "{weld}");
        state.panel.pick_type(kind);
        assert_eq!(state.panel.spot_look, look, "{weld}");
        applied_again(&app, state);
        d.inputs[0].items.clear();
        let new = app.session.weld_settings(&request(&d).unwrap()).unwrap();
        assert!(!new.add_fillet && new.root_gap.is_none(), "{weld}");
        // (the depth of a nugget that is drawn and the treatment have boxes, and what a box shows goes along, as the
        // filler and the quality do)
        assert_eq!((new.nugget_depth, &new.treatment), (saved.nugget_depth, &saved.treatment), "{weld}");
        assert!(new.merge_crossing, "{weld}");
    }
}

/// Edit Weld shows the groove depth given with a weld's symbol, which the panel has no field for, also
/// when the weld's own depth is typed anew, and leaves building that symbol to `weld.create`; a new
/// weld made after it in the same panel has none.
#[test]
fn an_edited_weld_keeps_the_groove_depth_given_with_its_symbol() {
    let mut weld = json!({"weld_type":"butt","process":"135","groove":"v","penetration":"partial","size":{"s":16},"symbol_standard":"aws_a2_4_2020"});
    let mut app = app();
    let mut symbol = serde_json::to_value(app.session.weld_settings(&weld).unwrap().symbol().unwrap()).unwrap();
    symbol["arrow_side"]["groove_depth_mm"] = json!(10.0);
    weld["symbol"] = symbol.clone();
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    assert!(request(&d).unwrap()["symbol"].is_null(), "built by the command");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    let shown = |state: &WeldDialog| serde_json::to_value(crate::weld_panel::symbol::record(&state.panel).unwrap()).unwrap();
    assert_eq!(shown(state), symbol, "nothing changed");
    state.panel.size.s = "14".into();
    let side = &shown(state)["arrow_side"];
    assert_eq!((&side["groove_depth_mm"], &side["size"]["mm"]), (&json!(10.0), &json!(14.0)));
    applied_again(&app, state);
    let next = &params(state).unwrap()["symbol"]["arrow_side"];
    assert!(next.is_object() && next.get("groove_depth_mm").is_none(), "{next}");
}

/// A groove weld with a groove depth, opened in Edit Weld and confirmed with OK, is refused and
/// left as it is when the panel's change would lose the depth (switching from partial to full
/// penetration); an edit that keeps the groove and its partial depth is applied and keeps the
/// depth, beside the root gap typed as a sum: 1 mm + 2 mm = 3 mm.
#[test]
fn an_edited_weld_that_would_lose_a_groove_depth_is_refused() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let line = h.app.run("sketch.line", json!({"points":[[0, 0], [40, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut weld = json!({"weld_type":"butt","groove":"v","penetration":"partial","size":{"s":16},"path":{"sketch":sketch,"curves":line["curves"]}});
    let mut symbol = h.app.session.weld_settings(&weld).unwrap().symbol().unwrap();
    symbol.arrow_side.as_mut().unwrap().groove_depth_mm = Some(10.0);
    weld["symbol"] = json!(symbol);
    let id = h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
    for lose in [true, false] {
        edit(&mut h.app, id);
        h.frames(3);
        let Some(Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the Weld panel") };
        if lose {
            state.panel.partial_penetration = false;
            state.panel.size.t = "16".into();
        } else {
            state.panel.root_gap = "1 mm + 2 mm".into();
        }
        let before = h.app.session.doc.clone();
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(3);
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        let saved = h.app.session.doc.welds.iter().find(|w| w.id == id).unwrap();
        let built = saved.symbol.as_ref().unwrap();
        assert_eq!(built.groove_depths(), symbol.groove_depths());
        if lose {
            assert!(error.as_deref().is_some_and(|why| why.contains("groove depth")), "{error:?}");
            assert_eq!(h.app.session.doc, before);
            h.app.dialog = None;
        } else {
            assert!(h.app.dialog.is_none(), "{error:?}");
            assert_eq!(built.arrow_side.as_ref().and_then(|side| side.gap_mm), Some(3.0));
        }
    }
}

#[test]
fn weld_standard_preference_is_validated_reset_on_design_and_copied_at_start() {
    let mut app = app();
    assert_eq!(app.preferences.weld_symbol_standard, "iso2553_2019_a");
    for standard in solidcraft_engine::doc::weld::SYMBOL_STANDARDS {
        crate::prefs::control(&mut app, &json!({"weld_symbol_standard":standard})).unwrap();
        let (kind, _) = start(&app, "weld.create").unwrap();
        let Kind::Weld(dialog) = kind else { panic!() };
        assert_eq!(dialog.panel.symbol_standard, *standard);
        let p = params(&dialog).unwrap();
        assert_eq!(p["symbol_standard"], *standard);
        let saved = serde_json::to_value(&app.preferences).unwrap();
        let restored: crate::prefs::Prefs = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.weld_symbol_standard, *standard);
    }
    for invalid in [json!("jis"), json!(3), json!(null)] {
        let before = app.preferences.clone();
        assert!(crate::prefs::control(&mut app, &json!({"weld_symbol_standard":invalid})).is_err());
        assert_eq!(app.preferences, before);
    }
    crate::prefs::control(&mut app, &json!({"open":"Design","button":"defaults"})).unwrap();
    assert_eq!(app.preferences.weld_symbol_standard, "iso2553_2019_a");
}

/// The second half's face and height (#24180 W23) are sent only while "Different shape per half"
/// is on for a fillet, with the first half's h; a flat half's height is not sent; an empty h2
/// takes the first half's, an empty first half 0.5 mm (#29353).
#[test]
fn the_dialog_sends_the_second_half_only_when_different_halves_is_on() {
    use crate::weld_panel::{Face, WeldType};
    let mut dialog = WeldDialog::default();
    dialog.panel.face2 = Face::Flat;
    dialog.panel.size.h2 = "0.5".into();
    let p = params(&dialog).unwrap();
    assert!(p.get("face2").is_none() && p["size"].get("h2").is_none() && p["size"].get("h").is_none(), "{p}");
    dialog.panel.different_halves = true;
    dialog.panel.face = Face::Convex;
    let p = params(&dialog).unwrap();
    assert_eq!((&p["face2"], &p["different_halves"]), (&json!("flat"), &json!(true)));
    assert!(p["size"].get("h2").is_none(), "a flat half has no height: {p}");
    assert_eq!(p["size"]["h"], "0.5", "the first half's height, at its default");
    let mut app = app();
    saved_unplaced(&mut app.session, &p);
    let saved = &app.session.doc.welds[0].settings;
    assert_eq!((saved.face2.as_deref(), saved.size.get("h"), saved.size.get("h2")), (Some("flat"), Some(&0.5), None));
    let contour = |w: &solidcraft_engine::doc::weld::WeldRecord| w.symbol.as_ref().and_then(|s| s.arrow_side.as_ref()).map(|side| side.contour);
    assert_eq!(contour(&app.session.doc.welds[0]), Some(None), "convex and flat halves: no contour");
    dialog.panel.face2 = Face::Convex;
    dialog.panel.size.h2.clear();
    dialog.panel.size.h1 = "2".into();
    assert_eq!(params(&dialog).unwrap()["size"]["h2"], "2", "the first half's");
    dialog.panel.size.h1.clear();
    let p = params(&dialog).unwrap();
    assert_eq!((&p["size"]["h"], &p["size"]["h2"]), (&json!("0.5"), &json!("0.5")), "else 0.5 mm");
    dialog.panel.pick_type(WeldType::Butt);
    let p = params(&dialog).unwrap();
    assert!(p.get("face2").is_none() && p["size"].get("h2").is_none(), "{p}");
    saved_unplaced(&mut app.session, &p);
    dialog.panel.pick_type(WeldType::Fillet);
    dialog.panel.different_halves = false;
    let p = params(&dialog).unwrap();
    assert_eq!((&p["size"]["h"], p["size"].get("h2")), (&json!("1.0"), None), "off: the one arc's own height");
}

/// Edit Weld opens a weld with a face on each half as it was saved, and sends the same again.
#[test]
fn a_weld_with_a_face_on_each_half_is_edited_as_saved() {
    use crate::weld_panel::Face;
    let mut app = app();
    let weld = json!({"weld_type":"fillet","size":{"a":4,"h":0.7,"h2":0.9},"face":"convex","face2":"concave","different_halves":true,
        "picks":{"line":[{"point":[0,0,0]}]}});
    // (a point on no part builds nothing, so weld.create refuses it: saved as an older design holds it)
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { panic!("the Weld panel is open") };
    assert!(state.panel.different_halves);
    assert_eq!((state.panel.face, state.panel.face2), (Face::Convex, Face::Concave));
    let p = params(state).unwrap();
    assert_eq!((&p["face2"], &p["size"]["h"], &p["size"]["h2"]), (&json!("concave"), &json!("0.7"), &json!("0.9")));
}

/// H46: so does the other side's own weld, its halves its own: the arrow side beside it has one face.
#[test]
fn the_other_sides_halves_are_edited_as_saved_w920b() {
    use crate::weld_panel::Face;
    let mut app = app();
    let own = json!({"weld_type":"fillet","size":{"a":4,"h":0.7,"h2":0.9},"face":"convex","face2":"concave"});
    let weld = json!({"weld_type":"fillet","size":{"a":4},"face":"flat","both_sides":true,"other_side":own,"picks":{"line":[{"point":[0,0,0]}]}});
    let id = saved_unplaced(&mut app.session, &weld);
    edit(&mut app, id);
    let Some(Kind::Weld(state)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the Weld panel is open") };
    let halves = |p: &crate::weld_panel::WeldPanelState| (p.different_halves, p.face, p.face2);
    assert!(!state.panel.different_halves);
    assert_eq!(state.panel.other.as_deref().map(halves), Some((true, Face::Convex, Face::Concave)));
    let p = params(state).unwrap();
    let sent = &p["other_side"];
    assert_eq!((&sent["face2"], &sent["size"]["h"], &sent["size"]["h2"]), (&json!("concave"), &json!("0.7"), &json!("0.9")));
    assert!(p.get("face2").is_none(), "{p}");
    // switched off there: one face again
    state.panel.other.as_mut().unwrap().different_halves = false;
    let p = params(state).unwrap();
    assert!(p["other_side"].get("face2").is_none() && p["other_side"]["size"].get("h2").is_none(), "{p}");
}

/// A fillet made by command with only a leg keeps it when it is opened and OK is pressed with
/// nothing changed, without `size_by_leg` too (#37345): it came back as the 3 mm throat the panel
/// opens with. One with only a throat keeps that, and one with both the one its flag names.
#[test]
fn a_fillet_saved_with_only_a_leg_or_a_throat_keeps_its_size() {
    for (size, by_leg, key, other) in [
        (json!({"z": 4}), false, "z", "a"),
        (json!({"z": 4}), true, "z", "a"),
        (json!({"a": 2.5}), true, "a", "z"),
        (json!({"a": 2.5}), false, "a", "z"),
        (json!({"a": 2.5, "z": 4}), false, "a", "z"),
        (json!({"a": 2.5, "z": 4}), true, "z", "a"),
    ] {
        let mut h = crate::scenario::Harness::new();
        let mut d = Dialog::for_command(&h.app, "weld.create").unwrap();
        d.inputs[0].items = tee(&mut h.app, 0);
        let mut weld = request(&d).unwrap();
        weld["size"] = size.clone();
        weld["size_by_leg"] = json!(by_leg);
        let id = h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
        let saved = h.app.session.doc.welds[0].settings.size.clone();
        edit(&mut h.app, id);
        press_ok(&mut h);
        assert_eq!(h.app.session.doc.welds.len(), 1);
        let kept = &h.app.session.doc.welds[0].settings;
        assert_eq!(kept.size.get(key), saved.get(key), "{size} {by_leg}: {:?}", kept.size);
        assert_eq!(kept.size.get(other), None, "{size} {by_leg}: {:?}", kept.size);
        assert_eq!(kept.size_by_leg, key == "z", "{size} {by_leg}");
    }
}

/// A flat half's leftover height does not block Apply (#29353): a 0 typed in a half's height, then
/// that half set flat, is not sent; and a flat first half's 0 is not carried into the second
/// half's empty height, which starts at 0.5 mm instead.
#[test]
fn a_flat_halfs_leftover_height_is_not_sent() {
    use crate::weld_panel::Face;
    let mut dialog = WeldDialog::default();
    dialog.panel.different_halves = true;
    dialog.panel.size.h2 = "0".into();
    dialog.panel.face2 = Face::Flat;
    let p = params(&dialog).unwrap();
    assert!(p["size"].get("h2").is_none(), "{p}");
    let mut app = app();
    saved_unplaced(&mut app.session, &p);
    dialog.panel.size.h2.clear();
    dialog.panel.size.h1 = "0".into();
    dialog.panel.face = Face::Flat;
    dialog.panel.face2 = Face::Convex;
    let p = params(&dialog).unwrap();
    assert!(p["size"].get("h").is_none(), "{p}");
    assert_eq!(p["size"]["h2"], "0.5", "{p}");
    saved_unplaced(&mut app.session, &p);
}

/// #24180 W19: the panel words a built weld's gap notice from the beads the evaluation laid. A
/// slot through the base under the web's foot (y from -5 to 5) splits the fillet in two, 30 in
/// all; a weld that does not build has nothing to tell.
#[test]
fn a_built_weld_s_gap_notice_is_worded_for_the_panel() {
    let mut app = app();
    let s = &mut app.session;
    s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":16,"width":10,"height":10,"corner":[-8,-5,-1],"operation":"cut"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([8.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
        {"face":side.point,"body":"Web","index":side.face},
        {"face":top.point,"body":"Base","index":top.face}
    ]}});
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64();
    let told = built_notices(&app, id);
    let [notice] = told.as_slice() else { panic!("{told:?}") };
    assert_eq!((notice.kind, notice.message), (NoticeKind::Info, "ui.weld.notice.stops_at_gap"));
    let text = notice.text.as_deref().unwrap_or_default();
    assert!(text.contains("2 stretches") && text.contains("30 mm"), "{text}");
    assert!(built_notices(&app, Some(9_999)).is_empty());
    assert!(built_notices(&app, None).is_empty());
}

/// #24180 W19 item 2: the panel words a built weld's "hole under the toe" notice, naming the part:
/// a hole through the base under the leg (x from 5 to 9, y from 5 to 13).
#[test]
fn a_hole_under_the_toe_is_worded_for_the_panel() {
    let mut app = app();
    let s = &mut app.session;
    s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":4,"width":8,"height":10,"corner":[5,5,-1],"operation":"cut"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, -15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([8.0, -15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
        {"face":side.point,"body":"Web","index":side.face},
        {"face":top.point,"body":"Base","index":top.face}
    ]}});
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64();
    let told = built_notices(&app, id);
    let [notice] = told.as_slice() else { panic!("{told:?}") };
    assert_eq!((notice.kind, notice.message), (NoticeKind::Info, "ui.weld.notice.hole_under_toe"));
    let text = notice.text.as_deref().unwrap_or_default();
    assert!(text.contains("Base") && text.contains("built over it"), "{text}");
}

/// #24180 W19: after the shared host applies the dialog (`applied`, which its OK and New Bead
/// reach, where the panel body emits no Done or New Bead), the weld just made tells every notice
/// its builder gave: a slot through the base under the web's foot (y from -5 to 5, a gap in the
/// joint) and a hole under the toe further along (x from 5 to 9, y from 8 to 14). Kept open for
/// the next bead, the panel shows both; closing, the status line tells both.
#[test]
fn the_weld_just_applied_tells_all_its_notices() {
    let mut app = app();
    let s = &mut app.session;
    s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":16,"width":10,"height":10,"corner":[-8,-5,-1],"operation":"cut"})).unwrap();
    s.execute("solid.box", &json!({"length":4,"width":6,"height":10,"corner":[5,8,-1],"operation":"cut"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([8.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
        {"face":side.point,"body":"Web","index":side.face},
        {"face":top.point,"body":"Base","index":top.face}
    ]}});
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("not the weld dialog") };
    state.placed.extend(id);
    applied(&mut app, &mut d, true);
    let Kind::Weld(state) = &d.kind else { panic!("not the weld dialog") };
    let mut shown: Vec<&str> = state.panel.notices.iter().map(|n| n.message).collect();
    shown.sort_unstable();
    assert_eq!(shown, ["ui.weld.notice.hole_under_toe", "ui.weld.notice.stops_at_gap"]);
    applied(&mut app, &mut d, false);
    let status = app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    assert!(status.contains("2 stretches") && status.contains("Base"), "{status}");
}

/// Done on an edited weld tells of that weld, not of the last one in the list: the first of two
/// flat fillets edited to legs 4.5, concave 0.5 (throat 4.5 / sqrt 2 - 0.5 = 2.7, under 3.2).
#[test]
fn an_edited_weld_tells_its_own_notices_not_the_last_weld_s() {
    let mut app = app();
    let first = tee_weld(&mut app, 0);
    let last = tee_weld(&mut app, 1);
    let mut d = opened_on(&app, first).unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("not the weld dialog") };
    state.panel.face = crate::weld_panel::Face::Concave;
    state.panel.size_by_leg = true;
    (state.panel.size.z, state.panel.size.h) = ("4.5".into(), "0.5".into());
    place(&mut app, &mut d).unwrap();
    assert_eq!(app.session.doc.welds.iter().map(|w| w.id).collect::<Vec<_>>(), [first, last]);
    assert!(built_notices(&app, Some(last)).is_empty(), "the last weld has nothing to tell");
    // closing: on the status line
    applied(&mut app, &mut d, false);
    let status = app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    assert!(status.contains("ISO 5817"), "{status}");
    // kept open: in the panel, which the host has cleared for the next bead before
    let Kind::Weld(state) = &mut d.kind else { panic!("not the weld dialog") };
    applied_again(&app, state);
    applied(&mut app, &mut d, true);
    let Kind::Weld(state) = &d.kind else { panic!("not the weld dialog") };
    let shown: Vec<&str> = state.panel.notices.iter().map(|n| n.message).collect();
    assert_eq!(shown, ["ui.weld.notice.concavity_past_standard"]);
}

/// #24180 W21: the panel words a concave face that takes the throat below the size as a warning:
/// legs 4.5, concave 0.5, the throat 2.7 under 3.2, with the band's source; after the real apply
/// it shows in the panel kept open and on the status line.
#[test]
fn a_concave_face_short_of_the_throat_is_worded_for_the_panel() {
    let mut app = app();
    let s = &mut app.session;
    s.execute("solid.box", &json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, -15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([18.0, -15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let weld = json!({"weld_type":"fillet","size":{"z":4.5,"h":0.5},"face":"concave","picks":{"line":[
        {"face":side.point,"body":"Web","index":side.face},
        {"face":top.point,"body":"Base","index":top.face}
    ]}});
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64();
    let told = built_notices(&app, id);
    let [notice] = told.as_slice() else { panic!("{told:?}") };
    assert_eq!((notice.kind, notice.message), (NoticeKind::Warn, "ui.weld.notice.concavity_past_standard"));
    let text = notice.text.as_deref().unwrap_or_default();
    assert!(text.contains("2.7") && text.contains("3.2") && text.contains("ISO 5817"), "{text}");
    // after the real apply (the host's `applied`): in the panel kept open, on the status line
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("not the weld dialog") };
    state.placed.extend(id);
    applied(&mut app, &mut d, true);
    let Kind::Weld(state) = &d.kind else { panic!("not the weld dialog") };
    let shown: Vec<&str> = state.panel.notices.iter().map(|n| n.message).collect();
    assert_eq!(shown, ["ui.weld.notice.concavity_past_standard"]);
    applied(&mut app, &mut d, false);
    let status = app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    assert!(status.contains("ISO 5817"), "{status}");
}

#[test]
fn a_built_weld_s_bead_is_drawn_in_the_viewport_but_is_not_a_body() {
    // #24180 W77: a weld's bead is display only. The viewport draws it after the bodies, while
    // the session's bodies (Bodies list, measure, exports) stay the parts; undo and weld.delete
    // take it out of the picture again
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":100,"width":100,"height":10,"corner":[0,0,0],"body_name":"Base"})).unwrap();
    h.app.run("solid.box", json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"})).unwrap();
    let drawn = |h: &crate::scenario::Harness| crate::viewport::build_scene(&h.app).merged().tris.len();
    let parts = drawn(&h);
    assert!(parts > 0);
    let picks = json!({"line":[{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]});
    let id = h.app.run("weld.create", json!({"weld_type":"fillet","size":{"a":"4 mm"},"face":"flat","picks":picks})).unwrap()["id"].as_u64().unwrap();
    let names = |st: &solidcraft_engine::doc::ModelState| st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&crate::open_meshing::session_world(&h.app.session)), ["Base", "Stem"], "the bead is not a body");
    assert_eq!(names(&crate::open_meshing::drawn_world(&h.app.session)), ["Base", "Stem", "W1 fillet 1"], "the viewport draws the bead");
    let welded = drawn(&h);
    assert!(welded > parts, "the bead's triangles are drawn: {welded} vs {parts}");
    // the same picture state at every frame: the bead is meshed once, not again per frame
    assert!(std::sync::Arc::ptr_eq(&crate::open_meshing::drawn_world(&h.app.session), &crate::open_meshing::drawn_world(&h.app.session)));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(drawn(&h), parts, "undo takes the bead out of the picture");
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(drawn(&h), welded);
    h.app.run("weld.delete", json!({"id": id})).unwrap();
    assert_eq!(drawn(&h), parts, "weld.delete takes it out too");
}

/// W230: the window's text of a fillet angle gets the sentence on the two editions only under 60 degrees, not at 60, 120 or 121.
#[test]
fn the_window_says_both_editions_of_an_angle_under_60_w230() {
    let app = app();
    let sentence = "EN 1993-1-8:2024 no longer does: the weld's strength may be found by testing.";
    for (degrees, under) in [(59.0, true), (60.0, false), (120.0, false), (121.0, false)] {
        let text = angle_outside_text(&app, degrees, 60.0, 120.0, "EN 1993-1-8:2005 4.3.2.1, EN 1993-1-8:2024 6.3.2.1");
        assert_eq!(text.contains(sentence), under, "{degrees}°: {text}");
        assert!(text.starts_with("The faces meet at"), "{degrees}°: {text}");
    }
}
