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
    doc.welds.push(WeldRecord { id, number, label: None, settings, symbol, symbol_place: None, suppressed: false, symbol_deleted: false });
    id
}

/// #43694: in an inch design a formula typed in the Weld panel is in inches, as a number is: a leg, the
/// weld on the other side, the gap, the pass height, From/To, and the intermittent lengths, whose keys
/// are in mm. A weld that names a parameter follows it at that size. One in which the unit has no place
/// is refused.
#[test]
fn formulas_typed_in_the_weld_panel_are_in_the_designs_unit() {
    let mut app = app();
    // (its sizes are in mm, so it is made before the design is in inches)
    let foot = tee(&mut app, 0);
    app.run("document.units", json!({"units":"in"})).unwrap();
    app.run("parameters.add", json!({"name":"w","expression":"1/8"})).unwrap();
    let settings = |app: &SolveApp, d: &Dialog| app.session.weld_settings(&request_in_unit(&app.session, d).unwrap()).unwrap();
    let panel = |app: &SolveApp, set: &dyn Fn(&mut WeldPanelState)| {
        let mut d = Dialog::for_command(app, "weld.create").unwrap();
        let Kind::Weld(state) = &mut d.kind else { panic!("the Weld panel") };
        set(&mut state.panel);
        d
    };
    let is = |mm: f64, inches: f64, what: &str| assert!((mm - inches * 25.4).abs() < 1e-6, "{what}: {mm} mm is not {inches} in");
    for (text, inches) in [("0.25", 0.25), ("1/4", 0.25), ("w + 1/8", 0.25), ("1/4 in", 0.25)] {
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
    let max = |p: &mut WeldPanelState| {
        p.pick_type(WeldType::Fillet);
        p.size_by_leg = true;
        p.size.z = "max(w, 1/4)".into();
    };
    let e = request_in_unit(&app.session, &panel(&app, &max)).unwrap_err();
    assert!(e.contains("write the unit of each length in `max(w, 1/4)`"), "{e}");

    // Made on a joint, it keeps the unit and follows `w`.
    let mut d = panel(&app, &|p| {
        p.pick_type(WeldType::Fillet);
        p.size_by_leg = true;
        p.size.z = "w + 1/8".into();
    });
    d.inputs[0].items = foot;
    let p = request_in_unit(&app.session, &d).unwrap();
    app.run("weld.create", p).unwrap();
    let weld = |app: &SolveApp| app.session.doc.welds[0].settings.clone();
    assert_eq!(weld(&app).expressions["size.z"], "w + 1/8 in");
    app.run("parameters.change", json!({"name":"w","expression":"1/4"})).unwrap();
    is(weld(&app).size["z"], 0.375, "after a change of w");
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
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert!(!state.panel.size_target_active && state.size_from.is_none());
    // armed, a corner picked: it is measured to (or refused) and taken out of the weld's picks
    assert!(event(&mut app, &mut d, WeldPanelEvent::SizeUpTo));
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
    state.panel.symbol_look = Look { font: Some(Font::Monospace), font_size: Some(20.0), ..Default::default() };
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    assert!(app.session.doc.welds.is_empty() && d.error.is_some(), "a bad colour is refused, nothing saved");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.symbol_colour = "#12ab34".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::NewBead));
    let saved = Look { colour: Some([0x12, 0xab, 0x34]), font: Some(Font::Monospace), font_size: Some(20.0), line_width: None };
    assert_eq!(app.session.doc.welds[0].settings.symbol_look, Some(saved.clone()));
    let id = app.session.doc.welds[0].id;
    assert!(event(&mut app, &mut d, WeldPanelEvent::EditMade(id)));
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.symbol_colour.as_str(), state.panel.symbol_look.clone()), ("#12AB34", Look { colour: None, ..saved }));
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
    assert_eq!(state.panel.number, "W2");
    let cancel = crate::scenario::rect_of("dialog:cancel").unwrap();
    h.step(&json!({"click":[cancel.center().x, cancel.center().y]})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.welds.len(), 1);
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
}

/// #28084: an edge weld made from the panel with its width left empty saves no `w`, so its cap
/// melts each plate edge at most 2 mm (`an_edge_weld_with_no_width_melts_each_edge_at_most_2_mm`
/// builds it); a typed
/// width is saved. Seam and surfacing keep their 6 mm width.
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
    for kind in [WeldType::Seam, WeldType::Surfacing] {
        let mut dialog = WeldDialog::default();
        dialog.panel.pick_type(kind);
        assert_eq!(params(&dialog).unwrap()["size"]["w"], "6.0", "{kind:?}");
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
    // over a fold of the parts rounded is the wrapped shape: never offered there (W128)
    assert_eq!(["mitred", "wrapped"].map(|c| dialog.panel.corner_next(c, false)), ["wrapped", "mitred"]);
    // a straight run whose weld is then refused does not offer Corners again (B10-U6)
    dialog.panel.no_corners = true;
    show_preview(&mut dialog, Err("refused".into()));
    assert!(dialog.panel.no_corners);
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
        assert!(new.treatment.is_none() && new.merge_crossing && new.nugget_depth.is_none() && !new.add_fillet && new.root_gap.is_none(), "{weld}");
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
    assert!(text.contains("2 stretches") && text.contains("30.0 mm"), "{text}");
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
    app.run("weld.create", weld).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    applied(&mut app, &mut d, true);
    let Kind::Weld(state) = &d.kind else { panic!("not the weld dialog") };
    let shown: Vec<&str> = state.panel.notices.iter().map(|n| n.message).collect();
    assert_eq!(shown, ["ui.weld.notice.stops_at_gap", "ui.weld.notice.hole_under_toe"]);
    applied(&mut app, &mut d, false);
    let status = app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    assert!(status.contains("2 stretches") && status.contains("Base"), "{status}");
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
