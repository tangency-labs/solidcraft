use super::*;
use serde_json::json;

/// The vent and drain holes are read when asked: with the design's finish at hot dip galvanised the legend has a button
/// that reads them, and none once they are read. Its red says what else is a fault.
#[test]
fn the_legend_s_button_reads_the_vent_holes_w70() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let _ = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    app.run("inspect.weld_check", json!({"enabled": true})).unwrap();
    let buttons = |app: &SolveApp| legend(app).unwrap().actions.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert!(buttons(&app).is_empty() && legend(&app).unwrap().key[2].label.contains("closed space without a hole"));
    app.run("document.metadata.set", json!({"values": {"finish": "Hot dip galvanised"}})).unwrap();
    assert_eq!(buttons(&app), [VENTS[0]]);
    let ctx = egui::Context::default();
    crate::viewport_details::keep_click(&ctx, LEGEND, VENTS[0].to_owned());
    take_click(&mut app, &ctx);
    for _ in 0..12_000 {
        if buttons(&app) != [VENTS[1]] {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(buttons(&app).is_empty(), "read");
}

/// A row names its weld and says the value beside the limit it is past; its button selects the weld and frames its bead,
/// not while a dialog is open.
#[test]
fn a_finding_s_button_goes_to_its_weld_w69() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let _ = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 1);
    app.run("inspect.weld_check", json!({"enabled": true})).unwrap();
    let row = WeldFinding {
        weld: id,
        number: "W2".into(),
        label: None,
        rule: "gap".into(),
        grade: WeldGrade::Notice,
        value: Some(1.5),
        limit: Some(1.1),
        unit: "mm".into(),
        source: None,
        text: "The parts stand apart.".into(),
    };
    let shown = finding(&app, 3, &row);
    assert!(shown.label.starts_with(&app.session.doc.welds[1].name()) && shown.label.ends_with("The parts stand apart."), "{}", shown.label);
    assert!(shown.value.contains("1.5") && shown.value.contains(" / ") && shown.target && !shown.warning, "{}", shown.value);

    let ctx = egui::Context::default();
    let press = |app: &mut SolveApp| {
        crate::viewport_details::keep_click(&ctx, LEGEND, shown.id.clone());
        take_click(app, &ctx);
    };
    app.start("weld.create");
    let before = app.tree.selected_weld;
    press(&mut app);
    assert_eq!(app.tree.selected_weld, before, "the open panel keeps its picks");
    app.dialog = None;
    press(&mut app);
    assert_eq!(crate::browser::selected_welds(&app), [id]);
    assert!(app.pending_fit.take().is_some(), "its bead is framed");
    take_click(&mut app, &ctx);
    assert!(app.pending_fit.is_none(), "one press, once");
}

/// Information that says the same of 150 welds is one row, with their count and no button; a notice is a row for each
/// weld, and information on one weld names it.
#[test]
fn the_same_information_on_many_welds_is_one_row_w69() {
    let app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let row = |weld: u64, grade: WeldGrade, text: &str| WeldFinding {
        weld,
        number: format!("W{weld}"),
        label: None,
        rule: "record_empty".into(),
        grade,
        value: None,
        limit: None,
        unit: String::new(),
        source: None,
        text: text.into(),
    };
    let mut found = vec![row(1, WeldGrade::Notice, "The parts stand apart."), row(2, WeldGrade::Notice, "The parts stand apart.")];
    found.extend((1..=150).map(|weld| row(weld, WeldGrade::Ok, "Not filled in: WPS.")));
    found.push(row(151, WeldGrade::Ok, "Not filled in: process, WPS."));
    let shown: Vec<(String, bool)> = listed(&app, &found).into_iter().map(|row| (row.label, row.target)).collect();
    assert_eq!(shown.len(), 4, "{shown:?}");
    assert!(shown[0].0.starts_with("W1") && shown[1].0.starts_with("W2") && shown[0].1, "{shown:?}");
    assert!(shown[2].0.contains("150") && shown[2].0.contains("Not filled in: WPS.") && !shown[2].1, "{shown:?}");
    assert!(shown[3].0.starts_with("W151") && shown[3].1, "{shown:?}");
}

/// The Weld panel tells a weld whose ISO 5817 level is lower than the design's execution class asks for, and no other.
#[test]
fn the_panel_tells_a_level_below_the_design_s_class_w69() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    app.run("weld.edit", json!({"ids": [id], "set": {"quality": "ISO 5817-D"}})).unwrap();
    let told = |app: &SolveApp| {
        let notices = crate::dialogs_weld::built_notices(app, Some(id));
        notices.into_iter().find(|n| n.message == "ui.weld.notice.level_below_class").and_then(|n| n.text)
    };
    assert_eq!(told(&app), None);
    app.run("weld.execution_class", json!({"class": "EXC2"})).unwrap();
    assert!(told(&app).is_some_and(|text| text.contains("level D is lower than the level C") && text.contains("EXC2")), "{:?}", told(&app));
    app.run("weld.execution_class", json!({"class": "EXC1"})).unwrap();
    assert_eq!(told(&app), None);
}

/// The Weld panel tells lengths of 20 mm, under the 30 mm of EN 1993-1-8:2005 4.5.1(2) and 2024 6.5.1(2), and none of 40.
#[test]
fn the_panel_tells_lengths_too_short_t253() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let mut told = |length: f64| {
        let set = json!({"size": {"a": 3}, "spans": {"count": 1, "length_mm": length, "pitch_mm": 60}});
        app.run("weld.edit", json!({"ids": [id], "set": set})).unwrap();
        let notices = crate::dialogs_weld::built_notices(&app, Some(id));
        notices.into_iter().find(|n| n.message == "ui.weld.notice.lengths_short").and_then(|n| n.text)
    };
    assert!(told(20.0).is_some_and(|text| text.contains("20 mm") && text.contains("30 mm") && text.contains("4.5.1(2)")));
    assert_eq!(told(40.0), None);
    // one length of 20 from the start of a joint of 40 leaves its other end bare
    told(20.0);
    // (read from the bead as built, which the view builds)
    let _ = app.session.with_weld_beads(app.session.world_state().unwrap());
    let notices = crate::dialogs_weld::built_notices(&app, Some(id));
    assert!(notices.iter().any(|n| n.message == "ui.weld.notice.lengths_ends" && n.text.as_ref().is_some_and(|text| text.contains("4.3.2.2(4)"))));
}

/// The window draws a weld's bead in its grade's colour over the weld's own, with no process texture, and gives it back
/// when the view is turned off; the parts keep their colours. The legend counts the welds.
#[test]
fn the_window_colours_the_beads_by_their_grade_and_counts_them_w69() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let drawn = |app: &SolveApp, bead: bool| {
        let shown = app.session.with_weld_beads(app.session.world_state().unwrap());
        let body = shown.bodies.iter().find(|b| app.session.weld_of_body(&b.name).is_some() == bead).unwrap().clone();
        crate::viewport::body_face_rgba(app, &body).0
    };
    let (own, part) = (drawn(&app, true), drawn(&app, false));
    assert!(legend(&app).is_none());
    app.start("inspect.weld_check");
    assert!(app.session.weld_check(), "the button turns it on");
    let grade = app.session.weld_grades()[&id];
    let c = colour(&Tokens::get(), grade);
    assert_eq!(drawn(&app, true), [c.r(), c.g(), c.b(), 255]);
    assert_eq!(drawn(&app, false), part);
    let counts = legend(&app).unwrap().key.iter().map(|k| (k.colour == c, k.value.clone(), k.pattern)).collect::<Vec<_>>();
    assert_eq!(counts.iter().map(|(mine, n, _)| n == if *mine { "1" } else { "0" }).collect::<Vec<_>>(), [true; 3], "{counts:?}");
    assert_eq!(counts.iter().map(|(.., hatched)| *hatched).collect::<Vec<_>>(), [false, false, true], "red does not rest on its colour alone");
    app.run("inspect.weld_check", json!({"enabled": false})).unwrap();
    assert_eq!(drawn(&app, true), own);
    assert!(legend(&app).is_none());
}

/// A weld that lost its joint is drawn in the legend's red while the view is on, not in the theme's error red; and the
/// looks kept go when the colour vision mode gives the grades other colours.
#[test]
fn a_lost_weld_has_the_legend_s_red_in_every_colour_vision_mode_w69() {
    use solidcraft_theme::{ColorVision, set_vision};
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    for (name, width, height, corner) in [("Plate", 60, 8, [-50, -30, -8]), ("Stem", 8, 40, [-50, -4, 0])] {
        let params = json!({"length":100,"width":width,"height":height,"corner":corner,"operation":"new","name":name,"body_name":name});
        app.run("solid.box", params).unwrap();
    }
    let foot = app.session.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let line = json!([{"body":"Stem","index":foot,"edge":[0,-4,0]}]);
    app.run("weld.create", json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":line}})).unwrap();
    app.session.with_weld_beads(app.session.world_state().unwrap());
    app.run("timeline.edit", json!({"feature":"Stem","set":{"corner":[-50, -4, 15]}})).unwrap();
    let drawn = |app: &SolveApp| {
        let shown = app.session.with_weld_beads(app.session.world_state().unwrap());
        let bead = shown.bodies.iter().find(|b| app.session.weld_of_body(&b.name).is_some()).unwrap().clone();
        assert!(app.session.weld_beads_in_error().contains(&bead.name));
        crate::viewport::body_face_rgba(app, &bead).0
    };
    let rgba = |c: Color32| [c.r(), c.g(), c.b(), 255];
    assert_eq!((drawn(&app), colouring(&app.session)), (rgba(Tokens::get().error), 0), "off: the error colour");
    app.run("inspect.weld_check", json!({"enabled": true})).unwrap();
    let mut seen = Vec::new();
    for mode in [ColorVision::Off, ColorVision::Deutan] {
        set_vision(mode);
        seen.push((drawn(&app), rgba(colour(&Tokens::get(), WeldGrade::Fault)), colouring(&app.session)));
    }
    set_vision(ColorVision::Off);
    assert!(seen.iter().all(|(bead, legend, _)| bead == legend), "{seen:?}");
    assert!(seen[0].0 != seen[1].0 && seen[0].2 != seen[1].2, "{seen:?}");
}

/// W222: the counts are on a status pill, the colours and the findings in its card, whose buttons work as the legend's; a fault has the
/// pill's shape for attention. Its close turns the check off. With the analysis statuses off the legend lies in the view as before.
#[test]
fn the_counts_are_on_a_status_pill_and_the_legend_in_its_card_w222() {
    use crate::ui_kit::{DetailEvent, StatusKind};
    use solidcraft_engine::status_items::StatusId;
    // (the texts come with the app)
    let mut h = crate::scenario::Harness::new();
    let said = [
        ([0, 0, 0], None, "No welds"),
        ([3, 0, 0], None, "Nothing off"),
        ([3, 0, 0], Some(WeldVents::Unread), "Nothing off · Holes not read"),
        ([3, 0, 0], Some(WeldVents::Read), "Nothing off"),
        ([3, 2, 0], None, "Notices 2"),
        ([0, 2, 1], Some(WeldVents::Reading), "Faults 1 · Notices 2 · Holes not read"),
    ];
    for (grades, vents, want) in said {
        assert_eq!(counts(grades, vents, false), want, "{grades:?}, {vents:?}");
    }
    assert_eq!(counts([0; 3], None, true), "", "nothing is known of beads still being built");

    let pill = |h: &crate::scenario::Harness| {
        let effect = h.app.session.status_items().into_iter().find(|e| e.id == StatusId::WeldCheck)?;
        crate::viewport_status::presentation(&h.app, &effect).map(|item| (item, effect))
    };
    h.app.run("inspect.weld_check", json!({"enabled": true})).unwrap();
    assert_eq!(pill(&h).unwrap().0.setting, "No welds");
    let id = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
    h.app.dialog = None;
    h.settle();
    let (item, effect) = pill(&h).expect("a pill");
    let grade = h.app.session.weld_grades()[&id];
    let [ok, notice, fault] = [WeldGrade::Ok, WeldGrade::Notice, WeldGrade::Fault].map(|this| usize::from(grade == this));
    assert_eq!((item.name.as_str(), item.setting), ("Weld Check", counts([ok, notice, fault], None, false)));
    assert!(item.has_key && (item.kind == StatusKind::Attention) == (grade == WeldGrade::Fault), "{:?}", item.kind);

    let place = |name: &str| solidcraft_ui_registry::handle_at(name);
    let card = crate::viewport_details::description(&h.app, &effect);
    let shown = legend(&h.app).unwrap();
    assert_eq!(card.key.iter().map(|k| (k.colour, &k.value)).collect::<Vec<_>>(), shown.key.iter().map(|k| (k.colour, &k.value)).collect::<Vec<_>>());
    assert!(card.caption == shown.caption && card.findings.len() == shown.findings.len());
    // (a face analysis that is on as well has its own key, in its own card)
    h.app.run("inspect.draft", json!({"angle": 7})).unwrap();
    let beside = crate::viewport_details::description(&h.app, &pill(&h).expect("still a pill").1);
    assert_eq!(beside.key.iter().map(|k| &k.label).collect::<Vec<_>>(), shown.key.iter().map(|k| &k.label).collect::<Vec<_>>());
    h.app.run("inspect.draft", json!({"clear": true})).unwrap();
    assert!(place(LEGEND).is_none(), "not in the view as well");
    let owner = crate::viewport_status::identity(&effect);
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, DetailEvent::Target(format!("{id}:0")));
    assert_eq!(crate::browser::selected_welds(&h.app), [id], "a finding's button goes to its weld");

    h.app.preferences.viewport_analysis_status = false;
    h.settle();
    assert!(pill(&h).is_none() && place(LEGEND).is_some(), "the legend, with the statuses off");
    h.app.preferences.viewport_analysis_status = true;
    h.settle();
    h.step(&json!({"click": {"handle": format!("viewport_status:{owner}:close")}})).unwrap();
    assert!(!h.app.session.weld_check() && pill(&h).is_none(), "its close turns the check off");
}
