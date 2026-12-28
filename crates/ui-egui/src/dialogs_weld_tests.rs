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
    d.confirm = true;
    h.frames(2);
    assert!(h.app.dialog.is_none());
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
        app.run(
            "solid.box",
            json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":operation,"body_name":name}),
        )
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
            state.panel.in_unit(("in".into(), 25.4), |mm| {
                format!("{}", (crate::ui_kit::parse_number(mm).unwrap_or(0.0) / 25.4 * 10.0).round() / 10.0)
            });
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
    assert_eq!((ids.len(), &state.saved), (2, &ids));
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
    assert_eq!(state.mixed.rows.iter().map(|row| (row.0.clone(), row.1.weld_type)).collect::<Vec<_>>(), [
        (vec![0, 1], WeldType::Butt),
        (vec![2, 3], WeldType::Butt)
    ]);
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
    let closed = |s: &solidcraft_engine::doc::weld::WeldSettings| solidcraft_engine::weld_beads::weld_runs_closed(s, &world);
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
    let id = app.run("weld.create", weld).unwrap()["id"].as_u64();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    let Kind::Weld(state) = &mut d.kind else { panic!("not the weld dialog") };
    state.saved.extend(id);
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
    state.saved.extend(id);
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
