//! Contextual environments: each one's header pieces match its engine row, and entering and
//! leaving one opens its tab and goes back to the tab it was started from.
use super::*;
use crate::scenario::Harness;
use serde_json::json;

/// Every environment has an engine row, a tab with its own accent, and a Finish group on that
/// tab holding exactly the row's Finish and Cancel, which the ribbon captions Exit.
#[test]
fn every_environment_has_its_row_tab_and_finish_group() {
    for env in ENVIRONMENTS {
        let row = mode::row(env.mode()).unwrap_or_else(|| panic!("{} has no mode row", env.tab()));
        assert!(crate::workspace::TAB_ACCENTS.contains(env.tab()), "{} has no tab accent", env.tab());
        let finish = crate::workspace::SECTIONS
            .iter()
            .find(|section| section.tab == env.tab() && section.panel == env.finish_panel())
            .unwrap_or_else(|| panic!("{} has no {} group", env.tab(), env.finish_panel()));
        assert_eq!(finish.ids, [row.finish, row.cancel], "{}", env.tab());
        assert!(crate::toolbar::exit_panel(env.tab(), env.finish_panel()));
        assert!(is_tab(env.tab()) && is_finish_panel(env.tab(), env.finish_panel()));
        assert_eq!(of_context(env.context_key()).map(|e| e.tab()), Some(env.tab()));
    }
    // The tabs they are started from are not theirs.
    for tab in ["MODEL", "ASSEMBLE", "ANNOTATE", "SHEET METAL"] {
        assert!(!is_tab(tab), "{tab}");
    }
    assert!(of_context("sheet:Body1").is_none() && of_context("sheet_sketch:1:2").is_none() && of_context("frame:Body1").is_none());
}

/// Assemble mode opens its tab, styled as a contextual tab, and Finish and Cancel go back to the
/// tab it was started from.
#[test]
fn assemble_opens_its_tab_and_leaving_goes_back() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for leave in ["assemble.finish", "assemble.cancel"] {
        h.app.ui.tab = "INSPECT".into();
        h.frames(1);
        h.app.run("assemble.begin", json!({})).unwrap();
        h.frames(2);
        assert_eq!(open(&h.app).map(|env| env.tab()), Some(crate::workspace::ASSEMBLE_MODE_TAB));
        assert_eq!(h.app.ui.tab, crate::workspace::ASSEMBLE_MODE_TAB);
        assert_eq!(h.app.ui.ribbon_context.as_deref(), Some("assemble"));
        assert!(crate::toolbar::contextual_tab(&h.app, &h.app.ui.tab));
        assert!(crate::workspace::visible_tabs(&h.app).contains(&crate::workspace::ASSEMBLE_MODE_TAB));
        h.app.run(leave, json!({})).unwrap();
        h.frames(2);
        assert!(open(&h.app).is_none(), "{leave}");
        assert_eq!(h.app.ui.tab, "INSPECT", "{leave} goes back to the tab Assemble was started from");
        assert!(!crate::workspace::visible_tabs(&h.app).contains(&crate::workspace::ASSEMBLE_MODE_TAB));
    }
}

/// A sketch opened inside Assemble mode finishes the mode (its row says so) and shows SKETCH; a
/// double-click on the sketch's feature opens it again through the Sketch environment.
#[test]
fn a_sketch_feature_opens_in_the_sketch_environment() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.tab = "INSPECT".into();
    h.frames(1);
    h.app.run("assemble.begin", json!({})).unwrap();
    h.frames(2);
    let created = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let id = created["sketch"].as_u64().or(h.app.session.active_sketch).unwrap();
    h.frames(2);
    assert!(!h.app.session.assembling(), "entering a sketch finishes Assemble mode first");
    assert_eq!(open(&h.app).map(|env| env.tab()), Some("SKETCH"));
    assert_eq!(h.app.ui.tab, "SKETCH");
    assert_eq!(h.app.ui.ribbon_context, Some(format!("sketch:{id}")));
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(2);
    assert!(open(&h.app).is_none());
    assert_eq!(h.app.ui.tab, "INSPECT", "back to the tab the first environment was started from");

    let kind = h.app.session.doc.feature(id).map(|f| f.kind.clone()).unwrap();
    assert_eq!(for_feature(&kind).map(|env| env.tab()), Some("SKETCH"));
    h.app.edit_feature_at(id, None);
    h.frames(2);
    assert_eq!(h.app.session.active_sketch, Some(id));
    assert_eq!(h.app.ui.tab, "SKETCH");
}

/// Wait for the Form's Finish, which fits its patches beside the window.
fn finish_form(h: &mut Harness) {
    crate::test_support::click(h, "button:form.prototype.commit");
    for _ in 0..600 {
        if h.app.session.forms_prototype.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.session.forms_prototype.is_none(), "Finish Form ends the Form: {:?}", h.app.status);
}

/// One Form mode, two doors: Create Form is on the Model tab and on the Surface tab, and the tab
/// it is started from says what Finish makes, a solid or a surface. The card's Result row shows it.
#[test]
fn create_form_from_the_model_tab_makes_a_solid_and_from_the_surface_tab_a_surface() {
    let specs = solidcraft_engine_app::command_specs();
    for tab in ["MODEL", "SURFACE"] {
        let panel = if tab == "MODEL" { "CREATE" } else { "FORMS" };
        let (commands, _) = crate::workspace::layout(tab, panel, &specs).unwrap();
        assert!(commands.iter().any(|c| c.id == "form.prototype.create"), "Create Form is on {tab} > {panel}");
    }
    for (tab, made) in [("MODEL", solidcraft_engine::doc::forms::FormResult::Solid), ("SURFACE", solidcraft_engine::doc::forms::FormResult::Surface)]
    {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.tab = tab.into();
        h.frames(1);
        h.app.start("form.prototype.create");
        h.frames(3);
        let form = h.app.session.forms_prototype.as_ref().expect("Create Form opens a Form");
        assert_eq!(form.result, Some(made), "from {tab}");
        assert_eq!(open(&h.app).map(|env| env.tab()), Some(FORM_TAB), "the same Form mode from {tab}");
    }
}

/// Creating a Form opens Form mode in the main view: its FORM tab beside the other tabs, the
/// browser and timeline still shown, the cage tools and
/// Finish and Cancel (the Form panel repeats them, as the sketch panel does). Finish makes a closed
/// cage a solid, and leaving goes back to the tab Form was started from. A double-click on the
/// Form feature opens Form mode again, and Cancel leaves the design as it was.
#[test]
fn a_form_opens_form_mode_and_finish_makes_a_solid() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.tab = "SURFACE".into();
    h.frames(1);
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    crate::forms_prototype::opened(&mut h.app);
    h.frames(3);
    assert_eq!(open(&h.app).map(|env| env.tab()), Some(FORM_TAB));
    assert_eq!(h.app.ui.tab, FORM_TAB);
    let tabs = crate::workspace::visible_tabs(&h.app);
    assert!(
        tabs.contains(&FORM_TAB) && tabs.contains(&"MODEL") && tabs.contains(&"SURFACE"),
        "Form mode keeps the other tabs, as a sketch does: {tabs:?}"
    );
    assert!(h.app.shell.browser.is_some() && h.app.shell.history.is_some(), "the browser and timeline stay shown");
    // Form's rows are in the same options card a sketch's are, titled with the Form, with Cancel
    // and Finish at its foot.
    let card = crate::scenario::rect_of("sketch_palette:outer").expect("the options card is shown");
    let ribbon = crate::scenario::rect_of("ribbon:card").unwrap();
    let history = h.app.shell.history.unwrap();
    assert!(card.top() >= ribbon.bottom() - 1.0 && card.bottom() <= history.top() + 1.0, "{card:?} {ribbon:?} {history:?}");
    for handle in ["forms_pick_vertex", "forms_finish", "forms_cancel"] {
        assert!(card.contains(crate::scenario::handle_at(handle).unwrap()), "{handle} is in the card");
    }
    assert!(crate::toolbar::contextual_tab(&h.app, FORM_TAB));
    for id in [
        "form.surface",
        "form.pipe",
        "form.extrude",
        "form.revolve",
        "form.prototype.insert_edge",
        "form.prototype.weld",
        "form.prototype.validate",
        "form.prototype.commit",
        "form.prototype.close",
    ] {
        assert!(crate::scenario::handle_at(&format!("button:{id}")).is_some(), "{id} is in the header");
    }

    // A tool that would change the design waits for the Form; the Form stays open.
    h.app.start("solid.extrude");
    h.frames(1);
    assert!(h.app.dialog.is_none() && h.app.session.forms_prototype.is_some());
    assert_eq!(h.app.ui.tab, FORM_TAB, "a tool that waits leaves the ribbon where it was");
    assert!(h.app.status.as_ref().is_some_and(|(text, ..)| text.contains("Form first")), "{:?}", h.app.status);

    finish_form(&mut h);
    h.frames(2);
    assert!(open(&h.app).is_none());
    assert_eq!(h.app.ui.tab, "SURFACE", "Finish goes back to the tab Form was started from");
    let state = h.app.session.model.state();
    let body = state.bodies.iter().find(|b| !b.body.is_mesh()).expect("Finish made a body");
    assert!(!body.body.is_surface(), "a closed cage finishes as a solid");
    let feature = body.feature;
    let doc = serde_json::to_value(h.app.session.doc.as_ref()).unwrap();

    let kind = h.app.session.doc.feature(feature).map(|f| f.kind.clone()).unwrap();
    assert_eq!(for_feature(&kind).map(|env| env.tab()), Some(FORM_TAB));
    h.app.edit_feature_at(feature, None);
    h.frames(3);
    assert!(h.app.session.forms_prototype.as_ref().is_some_and(|f| f.editing_feature == Some(feature)));
    assert_eq!(h.app.ui.tab, FORM_TAB);
    crate::test_support::click(&mut h, "button:form.prototype.close");
    h.frames(2);
    assert!(h.app.session.forms_prototype.is_none() && open(&h.app).is_none());
    assert_eq!(serde_json::to_value(h.app.session.doc.as_ref()).unwrap(), doc, "Cancel leaves the design as it was");
}

/// An open cage (a box with a face taken away) finishes as a surface.
#[test]
fn an_open_form_finishes_as_a_surface() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    h.app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[0]})).unwrap();
    crate::forms_prototype::opened(&mut h.app);
    h.frames(3);
    finish_form(&mut h);
    let state = h.app.session.model.state();
    let body = state.bodies.iter().find(|b| !b.body.is_mesh()).expect("Finish made a body");
    assert!(body.body.is_surface(), "an open cage finishes as a surface");
}

/// Open the Form `form` from body `body`'s face at its least x (the Form's far side, which the
/// 30 mm box at the origin never reaches), as a double-click on that face does, and wait for its
/// context and ghosts.
fn open_from_far_face(h: &mut Harness, body: &str, form: u64) -> serde_json::Value {
    open_from_far_face_of(h, body, body, solidcraft_kernel::api::Vec3::ZERO, form)
}

/// [`open_from_far_face`] on a placement of a component: `world` is the name the view shows the
/// definition body `body` under, placed `shift` from the definition.
fn open_from_far_face_of(h: &mut Harness, body: &str, world: &str, shift: solidcraft_kernel::api::Vec3, form: u64) -> serde_json::Value {
    let state = h.app.session.model.state();
    let mesh = state.bodies.iter().find(|b| b.name == body).unwrap().mesh();
    let (triangle, point) = mesh
        .triangle_indices()
        .iter()
        .enumerate()
        .filter_map(|(i, t)| mesh.positions.get(t[0] as usize).map(|p| (i, *p)))
        .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
        .unwrap();
    assert!(point.x < -5.0, "a point on the Form's own surface: {point:?}");
    let face = mesh.tri_face[triangle] as usize;
    assert!(h.app.edit_feature_of_face(world, face, point + shift), "the face opens an editor");
    h.frames(3);
    assert_eq!(h.app.session.forms_prototype.as_ref().and_then(|f| f.editing_feature), Some(form), "the original Form is open");
    assert!(
        h.app.session.selection.contains(&solidcraft_engine::Sel::Feature { id: form }),
        "the Form being edited is picked out in the browser and timeline, as an open sketch is"
    );
    assert_eq!(open(&h.app).map(|env| env.tab()), Some(FORM_TAB));
    for _ in 0..600 {
        let context = &crate::forms_prototype::inspect(&h.app)["context"];
        if context["ready"] == true && context["ghosts"].as_u64().unwrap_or(0) > 0 {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    crate::forms_prototype::inspect(&h.app)["context"].clone()
}

/// The ghost is the finished part, not the Form's own result: it reaches the far side of the
/// 30 mm box joined to the Form (the bare 20 mm Form stops near x = 10).
fn assert_ghost_is_the_finished_part(context: &serde_json::Value) {
    assert_eq!(context["ready"], true, "{context}");
    assert_eq!(context["ghosts"], 1, "{context}");
    let max_x = context["ghost_bounds"][1][0].as_f64().unwrap_or(f64::NAN);
    assert!(max_x > 29.0, "the ghost reaches the joined box: {context}");
}

/// A double-click on a face a Form made, after a join and a fillet changed its body, opens Form
/// mode on that original Form feature, with what the later features made of it shown as ghosts.
#[test]
fn a_form_face_after_a_join_and_a_fillet_opens_the_original_form() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    let form = h.app.run("form.prototype.commit", json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
    let name = h.app.session.model.state().bodies.iter().find(|b| b.feature == form).map(|b| b.name.clone()).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":30,"corner":[0,0,0],"operation":"join","targets":[name]})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[30,15,30]],"radius":2})).unwrap();
    h.frames(2);
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    let context = open_from_far_face(&mut h, &name, form);
    assert_ghost_is_the_finished_part(&context);
    crate::test_support::click(&mut h, "button:form.prototype.close");
    assert!(h.app.session.forms_prototype.is_none());
}

/// The world name a placement at `path` shows definition body `body` under ("Body1 (Part:2)").
fn world_name(h: &Harness, body: &str, path: &[u64]) -> String {
    let model = h.app.session.model.state();
    let frames = h.app.session.placed_document().body_frames_with_source(&model);
    frames.into_iter().find(|(_, definition, _, at, _)| definition == body && at.as_slice() == path).map(|(world, ..)| world).unwrap()
}

/// A Form in a component placed twice, changed by `then` (a join and a fillet, or a Combine into
/// another body): the far face of the second placement, moved 100 mm along X and active, opens
/// the original Form (PF5567: the face is traced in the definition, not under its world name).
fn form_in_a_second_placement(then: impl Fn(&mut Harness, &str) -> String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let component = part["component"].as_u64().unwrap();
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    let form = h.app.run("form.prototype.commit", json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
    let name = h.app.session.model.state().bodies.iter().find(|b| b.feature == form).map(|b| b.name.clone()).unwrap();
    let body = then(&mut h, &name);
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component":component,"translate":[100,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":component,"occurrence":second,"path":[second]})).unwrap();
    h.frames(2);
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    let world = world_name(&h, &body, &[second]);
    assert_ne!(world, body, "the second placement has a name of its own");
    let context = open_from_far_face_of(&mut h, &body, &world, solidcraft_kernel::api::Vec3::new(100.0, 0.0, 0.0), form);
    // One ghost of the finished part per placement: the second reaches its box's far side.
    assert_eq!(context["ready"], true, "{context}");
    assert_eq!(context["ghosts"], 2, "{context}");
    let max_x = context["ghost_bounds"][1][0].as_f64().unwrap_or(f64::NAN);
    assert!(max_x > 129.0, "the ghosts reach the second placement's joined box: {context}");
    crate::test_support::click(&mut h, "button:form.prototype.close");
}

#[test]
fn a_form_face_of_a_second_placement_after_a_join_and_a_fillet_opens_the_original_form() {
    form_in_a_second_placement(|h, name| {
        h.app.run("solid.box", json!({"length":30,"width":30,"height":30,"corner":[0,0,0],"operation":"join","targets":[name]})).unwrap();
        h.app.run("solid.fillet", json!({"edges":[[30,15,30]],"radius":2})).unwrap();
        name.to_string()
    });
}

#[test]
fn a_form_face_of_a_second_placement_combined_as_a_tool_opens_the_original_form() {
    form_in_a_second_placement(|h, tool| {
        h.app.run("solid.box", json!({"length":30,"width":30,"height":30,"corner":[0,0,0],"operation":"new","body_name":"Tab"})).unwrap();
        h.app.run("solid.combine", json!({"target":"Tab","tools":[tool],"operation":"join"})).unwrap();
        "Tab".to_string()
    });
}

/// A Form joined as a TOOL into another body: the result keeps the other body's name, and the
/// Form's face still leads back to it, with the joined body as its ghost.
#[test]
fn a_form_combined_as_a_tool_into_another_body_is_ghosted() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    let form = h.app.run("form.prototype.commit", json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
    let tool = h.app.session.model.state().bodies.iter().find(|b| b.feature == form).map(|b| b.name.clone()).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":30,"corner":[0,0,0],"operation":"new","body_name":"Tab"})).unwrap();
    h.app.run("solid.combine", json!({"target":"Tab","tools":[tool],"operation":"join"})).unwrap();
    h.frames(2);
    let state = h.app.session.model.state();
    assert!(state.bodies.iter().all(|b| b.name != tool), "the Form's body was joined into Tab");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    let context = open_from_far_face(&mut h, "Tab", form);
    assert_ghost_is_the_finished_part(&context);
    crate::test_support::click(&mut h, "button:form.prototype.close");
}

/// Convert to Freeform, the owner's explicit step: with one face of a cylinder selected, the
/// button (and the face's right-click item, the same command) opens Form mode on the face's net,
/// the analytic face on its exact NURBS form. With nothing selected it asks for a face and opens
/// nothing.
#[test]
fn convert_to_freeform_opens_the_selected_face_s_net_in_form_mode() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
    h.frames(2);
    h.app.start("form.edit_face");
    h.frames(2);
    assert!(h.app.session.forms_prototype.is_none(), "nothing selected opens nothing");
    let index = h
        .app
        .session
        .model
        .state()
        .body("Can")
        .map(|b| solidcraft_engine::doc::appearance::one_face_at(b, solidcraft_kernel::api::Vec3::new(10.0, 0.0, 10.0)).unwrap())
        .unwrap();
    h.app.run("select.set", json!({"items": [{"type": "face", "body": "Can", "index": index, "point": [10, 0, 10]}]})).unwrap();
    h.app.start("form.edit_face");
    h.frames(3);
    let form = h.app.session.forms_prototype.as_ref().expect("Convert to Freeform opens Form mode");
    assert!(form.edit_face.as_ref().is_some_and(|f| f.freeform && f.body == "Can"));
    assert_eq!(open(&h.app).map(|env| env.tab()), Some(FORM_TAB));
    assert!(crate::scenario::handle_at("forms_result").is_none(), "Edit Face makes an Edit Face: no Solid/Surface Result row");
}

/// Form mode's panel is the compact, sketch-like one by default: Finish and Cancel, the
/// selection filter and the active tool's options. Making the Form and checking its CAD are on
/// the FORM tab, not in the panel.
#[test]
fn form_mode_panel_is_slim_like_a_sketch() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
    crate::forms_prototype::opened(&mut h.app);
    h.frames(3);
    let shown = crate::scenario::handle_at;
    assert!(shown("forms_finish").is_some() && shown("forms_cancel").is_some() && shown("forms_pick_vertex").is_some());
    assert!(shown("forms_result").is_some(), "a Form's card offers Solid or Surface");
    assert!(shown("forms_create_primitive").is_none() && shown("forms_create_surface").is_none() && shown("forms_create_pipe").is_none());
    assert!(shown("forms_check_cad").is_none(), "Check Form CAD is on the FORM tab");
    assert!(shown("button:form.prototype.validate").is_some() && shown("button:form.surface").is_some());
    crate::test_support::click(&mut h, "button:form.prototype.close");
}

/// The FORM tab's Check runs the same CAD check the card's old Check button ran, on the
/// background worker, and its report reaches `ui.inspect` (the browser smoke test clicks it).
#[test]
fn form_tab_check_runs_the_cad_check() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
    crate::forms_prototype::opened(&mut h.app);
    h.frames(3);
    crate::test_support::click(&mut h, "button:form.prototype.validate");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let diagnostics = loop {
        h.frames(1);
        let diagnostics = crate::forms_prototype::inspect(&h.app)["diagnostics"].clone();
        if !diagnostics["pending"].as_bool().unwrap() && (!diagnostics["report"].is_null() || !diagnostics["error"].is_null()) {
            break diagnostics;
        }
        assert!(std::time::Instant::now() < deadline, "the CAD check did not settle: {diagnostics}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(diagnostics["error"].is_null(), "{diagnostics}");
    assert_eq!(diagnostics["report"]["stage"], "complete", "{diagnostics}");
    crate::test_support::click(&mut h, "button:form.prototype.close");
}
