use super::*;
use crate::{Services, dialogs::Dialog};
use solidcraft_engine::Session;

fn app() -> SolveApp {
    SolveApp::new(Session::default(), Services::default())
}

#[test]
fn weld_dialog_done_creates_one_graphic_and_undo_removes_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:action:pick_geometry"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_mut().expect("Weld starts as a real dialog");
    assert!(d.inputs.is_empty());
    assert!(d.error.is_none(), "clicking an unavailable picker must not generate a validation error");

    assert!(matches!(d.kind, Kind::Weld(_)));
    d.confirm = true;
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.welds.len(), 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.welds.is_empty());
}

#[test]
fn weld_new_bead_preserves_settings_and_cancel_does_not_run() {
    let mut app = app();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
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

#[test]
fn weld_dialog_left_new_bead_target_saves_and_keeps_the_tool_open() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("weld.create");
    h.frames(3);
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
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "-1 mm".into();
    assert!(event(&mut app, &mut d, WeldPanelEvent::Done));
    assert!(d.error.is_some());
    assert!(app.session.doc.welds.is_empty());
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.size.a = "3 mm".into();
    state.panel.picks.line.push("local edge label".into());
    assert!(event(&mut app, &mut d, WeldPanelEvent::Done));
    assert!(d.error.is_some());
    assert!(app.session.doc.welds.is_empty());
    app.session.execute("weld.create", &json!({"weld_type":"fillet"})).unwrap();
    assert!(app.dialog.is_none());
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
        assert_eq!(p["ends"], "tapered");
        assert_eq!(p["spot_look"], "marks_pin");
        assert_eq!(p["reference_plane"], "sketch");
        assert_eq!(p["side"], "arrow");
        assert!(p.get("density").is_none());
        assert!(p.get("overlap").is_none());
        assert!(p.get("texture").is_none());
        assert!(p.get("tack").is_none());
        let tack = info.weld_type == crate::weld_panel::WeldType::Tack;
        let supported = tack || matches!(info.weld_type, crate::weld_panel::WeldType::Fillet | crate::weld_panel::WeldType::Butt);
        assert_eq!(!p["symbol"].is_null(), supported, "{typ}");
        if tack {
            // ISO 2553 basic symbol: "tack" follows the process in the tail.
            let tail = p["process"].as_str().map_or_else(|| "tack".to_owned(), |process| format!("{process}/tack"));
            assert_eq!(p["symbol"]["tail"], tail.as_str());
        } else if supported {
            assert_eq!(p["symbol"]["tail"], p["process"]);
        }
        if typ == "butt" {
            assert_eq!(keys, ["h"]);
            assert!(p["symbol"]["arrow_side"]["size"].is_null());
            assert_eq!(p["symbol"]["arrow_side"]["contour"], "flush");
        }
        s.execute("weld.create", &p).unwrap();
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
    assert_eq!(params(&dialog).unwrap()["size"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["z", "z1", "z2"]);
    dialog.panel.spans = true;
    dialog.panel.size.z1.clear();
    dialog.panel.size.z2.clear();
    dialog.panel.span_count = "3".into();
    dialog.panel.span_length = "10".into();
    dialog.panel.span_pitch = "40".into();
    dialog.panel.density = "7850".into();
    dialog.panel.overlap = "2".into();
    let p = params(&dialog).unwrap();
    assert_eq!(p["spans"], json!({"count":3,"length_mm":"10","pitch_mm":"40"}));
    assert_eq!(p["symbol"]["arrow_side"]["length_mm"], 10.);
    assert_eq!(p["symbol"]["arrow_side"]["intermittent"], json!({"count":3,"pitch_mm":40.}));
    s.execute("weld.create", &p).unwrap();
    assert_eq!(s.doc.welds.last().unwrap().settings.density, Some(7850.));
    dialog.panel.span_count = "1.5".into();
    assert!(params(&dialog).is_err());
}

/// #28084: an edge weld made from the panel with its width left empty saves no `w`, so its cap
/// spans the whole stack (`an_edge_weld_with_no_width_spans_the_whole_stack` builds it); a typed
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
    app.run("weld.create", p).unwrap();
    assert!(!app.session.doc.welds[0].settings.size.contains_key("w"));
    dialog.panel.size.w = "4".into();
    assert_eq!(params(&dialog).unwrap()["size"]["w"], "4");
    for kind in [WeldType::Seam, WeldType::Surfacing] {
        let mut dialog = WeldDialog::default();
        dialog.panel.pick_type(kind);
        assert_eq!(params(&dialog).unwrap()["size"]["w"], "6.0", "{kind:?}");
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
        app.run("weld.create", p).unwrap();
        assert_eq!(app.session.doc.welds.len(), 1);
    }
    // Wrap corners round, set on an edge weld, is not sent for a butt weld (its toggle is hidden)
    dialog.panel.pick_type(WeldType::Edge);
    dialog.panel.wrap_corners = true;
    assert_eq!(params(&dialog).unwrap()["wrap_corners"], true);
    dialog.panel.pick_type(WeldType::Butt);
    assert_eq!(params(&dialog).unwrap()["wrap_corners"], false);
    dialog.panel.size.s = "2".into();
    assert!(params(&dialog).unwrap()["size"].get("s").is_none());
    dialog.panel.partial_penetration = true;
    assert_eq!(params(&dialog).unwrap()["size"]["s"], "2");
    for (groove, supported) in (0..9).map(|i| (i, i < 2)) {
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
    let p = params(&dialog).unwrap();
    assert_eq!((&p["face2"], &p["different_halves"]), (&json!("flat"), &json!(true)));
    assert!(p["size"].get("h2").is_none(), "a flat half has no height: {p}");
    assert_eq!(p["size"]["h"], "0.5", "the first half's height, at its default");
    let mut app = app();
    app.run("weld.create", p).unwrap();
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
    app.run("weld.create", p).unwrap();
    dialog.panel.pick_type(WeldType::Fillet);
    dialog.panel.different_halves = false;
    assert!(params(&dialog).unwrap()["size"].get("h").is_none(), "off: today's JSON");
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
    app.run("weld.create", p).unwrap();
    dialog.panel.size.h2.clear();
    dialog.panel.size.h1 = "0".into();
    dialog.panel.face = Face::Flat;
    dialog.panel.face2 = Face::Convex;
    let p = params(&dialog).unwrap();
    assert!(p["size"].get("h").is_none(), "{p}");
    assert_eq!(p["size"]["h2"], "0.5", "{p}");
    app.run("weld.create", p).unwrap();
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
    assert_eq!(names(&crate::open_meshing::drawn_world(&h.app.session)), ["Base", "Stem", "W1 bead"], "the viewport draws the bead");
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
