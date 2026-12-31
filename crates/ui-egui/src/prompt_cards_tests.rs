//! The confirmation and notice prompts share the kit's card: header (icon, title, close), body
//! and pinned footer. Each keeps its answers (buttons, close, Esc, Enter).
use serde_json::json;
use solidcraft_engine::Sel;

use crate::scenario::{self, Harness};

fn press(h: &mut Harness, widget: &str) {
    h.frames(3);
    h.step(&json!({"widget": widget})).unwrap_or_else(|e| panic!("{widget}: {e}"));
    h.frames(2);
}

fn card_is_drawn(h: &mut Harness) {
    h.frames(3);
    for key in ["dialog:header", "dialog:footer"] {
        let rect = scenario::rect_of(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(rect.is_finite() && rect.is_positive(), "{key}: {rect:?}");
    }
    assert!(scenario::handle_at("dialog:close").is_some() && scenario::handle_at("dialog:cancel").is_some());
}

/// A sketch with an extrude built on it: deleting the sketch takes another feature along.
fn with_dependent_feature() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"profile": {"sketch": "Base", "index": 0}, "distance": 5})).unwrap();
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    h.app.run("select.set", json!({"items": [Sel::Feature { id: sketch }]})).unwrap();
    crate::delete::delete_selection(&mut h.app);
    assert!(h.app.menu.confirm.is_some(), "deleting the sketch asks first");
    h
}

#[test]
fn delete_confirmation_deletes_on_the_primary_action_and_keeps_everything_otherwise() {
    let mut h = with_dependent_feature();
    let features = h.app.session.doc.features.len();
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:Delete").is_some(), "the primary action says what it does");
    press(&mut h, "Cancel");
    assert!(h.app.menu.confirm.is_none() && h.app.session.doc.features.len() == features);

    let mut h = with_dependent_feature();
    h.frames(3);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.confirm.is_none() && h.app.session.doc.features.len() == features, "Esc keeps everything");

    let mut h = with_dependent_feature();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:close"}})).unwrap();
    h.frames(2);
    assert!(h.app.menu.confirm.is_none() && h.app.session.doc.features.len() == features, "the close button keeps everything");

    let mut h = with_dependent_feature();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Delete"}})).unwrap();
    h.frames(2);
    assert!(h.app.menu.confirm.is_none() && h.app.session.doc.features.len() < features);
}

#[test]
fn legacy_delete_dialog_is_a_confirm_whose_primary_action_is_delete() {
    let mut h = with_dependent_feature();
    h.app.menu.confirm = None;
    h.app.dialog = Some(crate::dialogs::Dialog::confirm_delete(1, vec!["Extrude1".into()], vec!["Hole1".into()]));
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:Delete").is_some() && scenario::rect_of("dialog:note:confirm_detail").is_some());
    press(&mut h, "Cancel");
    assert!(h.app.dialog.is_none());
}

#[test]
fn measure_card_only_closes_and_rename_card_takes_a_name() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.step(&json!({"start": "inspect.measure"})).unwrap();
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:ok").is_none(), "Measure has nothing to confirm");
    assert!(scenario::rect_of("dialog:hint:measure").is_some(), "it says what to pick");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some(), "Enter does not close Measure");
    press(&mut h, "Close");
    assert!(h.app.dialog.is_none());

    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.dialog = Some(crate::dialogs::Dialog::rename(id, "Block"));
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:Name").is_some());
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "Housing"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "Enter accepts the name");
    assert!(h.app.session.doc.features.iter().any(|f| f.name == "Housing"));
}

#[test]
fn section_card_keeps_its_distance_and_flip() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.selection = vec![Sel::Plane { name: "XZ".into(), feature: None }];
    h.step(&json!({"start": "inspect.section"})).unwrap();
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:Distance").is_some());
    // The card flips through Keep now (its second option), no longer a Flip checkbox.
    h.step(&json!({"widget": "This side", "near": "Keep"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Other side"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { flip: true, .. })));
}

#[test]
fn save_prompt_moves_between_its_actions_with_the_arrow_keys() {
    use crate::documents::Answer;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.docs.closing = Some(h.app.docs.active);
    h.frames(3);
    card_is_drawn(&mut h);
    for label in ["Save", "Don't Save", "Cancel"] {
        assert!(scenario::handle_at(&format!("dialog:{label}")).is_some(), "{label}");
    }
    assert_eq!(h.app.docs.choice, Answer::Save);
    // The ghost action is at the left: Don't Save, Cancel, Save. Arrows follow that order.
    h.step(&json!({"key": "ArrowLeft"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.docs.choice, Answer::Cancel);
    h.step(&json!({"key": "ArrowRight"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.docs.choice, Answer::Save);
    h.step(&json!({"key": "ArrowLeft"})).unwrap();
    h.step(&json!({"key": "ArrowLeft"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.docs.choice, Answer::DontSave);
    h.step(&json!({"key": "ArrowRight"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.docs.choice, Answer::Cancel);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.docs.closing.is_none(), "Enter gave the picked Cancel");
    assert!(h.app.session.is_dirty(), "nothing was discarded");
}

/// A letter typed as a keyboard does it: the key, then its text, then the key let go.
fn type_letter(h: &mut Harness, key: egui::Key, letter: &str) {
    let press = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![press(true), egui::Event::Text(letter.into())]);
    h.frame_with(vec![press(false)]);
    h.frames(2);
}

/// A letter typed while "save changes?" is up is the card's, never a shortcut of the sketch behind it:
/// D does not start Dimension there, and with the first-letter buttons on, C answers Cancel without
/// starting Circle.
#[test]
fn a_letter_typed_at_the_save_prompt_starts_no_tool_in_the_sketch_behind_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.frames(2);
    for letter in ["D", "C"] {
        assert!(!crate::keymap::commands_for(&h.app, letter).is_empty(), "{letter} is a shortcut in the sketch");
    }
    assert!(h.app.tool.is_none());
    h.app.docs.closing = Some(h.app.docs.active);
    card_is_drawn(&mut h);
    type_letter(&mut h, egui::Key::D, "d");
    let card_up = h.app.docs.closing == Some(h.app.docs.active);
    let after_d = h.app.tool.take().map(|t| t.cmd);

    h.app.preferences.dialog_first_letter_buttons = true;
    h.frames(2);
    type_letter(&mut h, egui::Key::C, "c");
    let cancelled = h.app.docs.closing.is_none();
    let after_c = h.app.tool.as_ref().map(|t| t.cmd);
    // (card still up after D, the tool D started, C answered Cancel, the tool C started)
    assert_eq!((card_up, after_d, cancelled, after_c), (true, None, true, None));
    assert!(h.app.session.is_dirty(), "nothing was discarded");
}

/// With the first-letter buttons on, S at "save changes?" saves and closes the design. Search
/// Commands, whose key S is everywhere, stays shut.
#[test]
fn s_at_the_save_prompt_saves_instead_of_opening_search_commands() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.dialog_first_letter_buttons = true;
    let file = h.dir.join("Plate.sc");
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 2})).unwrap();
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    assert!(crate::keymap::commands_for(&h.app, "S").contains(&"ui.palette"), "S is Search Commands");
    h.app.docs.closing = Some(h.app.docs.active);
    card_is_drawn(&mut h);
    type_letter(&mut h, egui::Key::S, "s");
    crate::save_job::tick(&mut h.app, true);
    h.frames(2);
    let saved_and_closed = h.app.docs.closing.is_none() && !h.app.session.is_dirty();
    // (Search Commands open, S answered Save and the saved design closed)
    assert_eq!((h.app.ui.palette_open, saved_and_closed), (false, true));
    assert!(file.exists());
}

#[test]
fn capture_question_offers_capture_revert_and_cancel() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let body = h.app.session.model.state().bodies[0].name.clone();
    h.app.run("component.from_bodies", json!({"bodies": [body]})).unwrap();
    let occ = h.app.session.doc.occurrences[0].id;
    h.app.run("occurrence.ground", json!({"occurrence": occ, "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occ, "translate": [10, 0, 0], "capture": false})).unwrap();
    h.app.start("sketch.create");
    card_is_drawn(&mut h);
    press(&mut h, "Cancel");
    assert!(h.app.tree.capture_prompt.is_none() && !h.app.session.pending_moves.is_empty());
    h.app.start("sketch.create");
    press(&mut h, "Revert");
    assert!(h.app.session.pending_moves.is_empty() && h.app.dialog.is_some());
}

#[test]
fn settings_reset_notice_dismisses_or_opens_the_graphics_page() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.settings_reset = vec![crate::prefs::SettingReset::Msaa { requested: 8, reset: 4, supported: vec![1, 4] }];
    card_is_drawn(&mut h);
    press(&mut h, "OK");
    assert!(h.app.settings_reset.is_empty() && !h.app.prefs_window.shell.open);
    h.app.settings_reset = vec![crate::prefs::SettingReset::Msaa { requested: 8, reset: 4, supported: vec![1, 4] }];
    h.frames(3);
    press(&mut h, "Open Preferences");
    assert!(h.app.settings_reset.is_empty() && h.app.prefs_window.shell.open);
    assert_eq!(h.app.prefs_window.shell.section, crate::prefs::PAGE_GRAPHICS);
}

#[test]
fn object_properties_card_only_closes() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let v = h.app.run("inspect.measure", json!({})).unwrap();
    h.app.menu.props = Some(("Body1".into(), v));
    card_is_drawn(&mut h);
    assert!(scenario::handle_at("dialog:ok").is_none());
    assert!(scenario::rect_of("dialog:row:Mass").is_some() && scenario::rect_of("dialog:row:Volume").is_some());
    press(&mut h, "Close");
    assert!(h.app.menu.props.is_none());
}

#[test]
fn delete_confirm_resumes_after_the_issue_draft_closes() {
    let mut h = with_dependent_feature();
    h.frames(3);
    let features = h.app.session.doc.features.len();
    h.app.issue_report.draft = Some(crate::issue_report::draft_for(&h.app, None, None));
    // As in the report window's screenshot/layout tests, let the bounded review settle.
    h.frames(20);
    let [x, y] = h.widget("Close draft").unwrap();
    assert!(scenario::rect_of("dialog:cancel").unwrap().contains(egui::pos2(x as f32, y as f32)));
    h.step(&json!({"widget":"Close draft"})).unwrap();
    h.frames(3);
    assert!(h.app.issue_report.draft.is_none(), "the report can close while the confirmation is suspended");
    assert!(h.app.menu.confirm.is_some() && h.app.session.doc.features.len() == features);
    press(&mut h, "Cancel");
    assert!(h.app.menu.confirm.is_none() && h.app.session.doc.features.len() == features);
}

#[test]
fn save_prompt_frames_dont_save_and_clicking_it_discards_for_close_and_quit() {
    for quit in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        if quit {
            crate::documents::request_quit(&mut h.app);
        } else {
            let active = h.app.docs.active;
            crate::documents::close(&mut h.app, active, false);
        }
        h.ctx = crate::fonts::test_context();
        h.ctx.enable_accesskit();
        let mut textures = std::collections::HashMap::new();
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            output = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                },
            );
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
        }
        h.output = output.platform_output.clone();
        let discard = scenario::rect_of("dialog:apply").unwrap();
        assert!(discard.contains(scenario::handle_at("dialog:Don't Save").unwrap()));
        assert!(
            h.output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| { node.label() == Some("Don't Save") && node.role() == egui::accesskit::Role::Button }),
            "discard remains an accessible button"
        );
        let t = solidcraft_theme::Tokens::get();
        let mut framed = false;
        for shape in &output.shapes {
            crate::test_support::each_shape(&shape.shape, &mut |s| {
                framed |= matches!(s, egui::Shape::Rect(r) if r.rect == discard
                    && r.fill == t.control_fill && r.stroke.width > 0.0 && r.stroke.color == t.control_border);
            });
        }
        assert!(framed, "Don't Save needs a visible secondary button frame before hover or selection");
        if let Ok(dir) = std::env::var("SOLIDCRAFT_SAVE_PROMPT_EVIDENCE") {
            let bounds = scenario::rect_of("dialog:header").unwrap().union(scenario::rect_of("dialog:footer").unwrap()).expand(t.space_24);
            let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            std::fs::create_dir_all(&dir).unwrap();
            image.save(std::path::Path::new(&dir).join(if quit { "save-quit.png" } else { "save-close.png" })).unwrap();
        }
        h.step(&serde_json::json!({"click": {"handle": "dialog:Don't Save"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.closing.is_none());
        assert!(!h.app.session.is_dirty(), "the changes were discarded");
        assert_eq!(h.app.quit_requested, quit, "continue the requested close or quit");
        if !quit {
            assert!(h.app.session.doc.features.is_empty(), "closing the last tab leaves a blank design");
        }
    }
}

/// A box and the Custom Opacity card open for it.
fn custom_opacity(percent: u8) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("browser.opacity", json!({"percent": percent, "bodies": ["Block"]})).unwrap();
    let body = crate::context_menu::Target::Body { name: "Block".into() };
    let item = crate::context_menu::entries(&h.app, &body).into_iter().find(|i| i.label == "Custom Opacity").unwrap();
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    card_is_drawn(&mut h);
    h
}

/// The rows of the box's Opacity menu with the check.
fn checked_opacity(h: &Harness) -> Vec<String> {
    let body = crate::context_menu::Target::Body { name: "Block".into() };
    let opacity = crate::context_menu::items(&h.app, &body).into_iter().find(|i| i.label == "Opacity").unwrap();
    opacity.children.into_iter().filter(|i| i.checked == Some(true)).map(|i| i.label).collect()
}

fn block_opacity(h: &Harness) -> u8 {
    h.app.session.visibility.opacity.body("Block")
}

#[test]
fn custom_opacity_takes_a_whole_percentage_typed_over_the_current_one() {
    let mut h = custom_opacity(70);
    assert!(scenario::handle_at("dialog:Custom opacity %").is_some(), "the field says what it asks for");
    assert_eq!(h.app.menu.opacity.as_ref().map(|p| p.text.as_str()), Some("70"), "it starts at the current one");
    let undo = h.app.session.undo.len();
    h.step(&json!({"text": "35"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.menu.opacity.as_ref().map(|p| p.text.as_str()), Some("35"), "typing replaces it");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.opacity.is_none() && block_opacity(&h) == 35);
    assert_eq!(checked_opacity(&h), ["Custom Opacity"]);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

#[test]
fn custom_opacity_refuses_what_is_not_a_percentage_and_stays_open() {
    let mut h = custom_opacity(70);
    for wrong in ["101", "1.5", "-4", "abc"] {
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": wrong})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        assert!(h.app.menu.opacity.is_some() && block_opacity(&h) == 70, "{wrong}");
        assert!(scenario::rect_of("dialog:report:opacity_error").is_some(), "{wrong}: it says why");
    }
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "0"})).unwrap();
    press(&mut h, "OK");
    assert!(h.app.menu.opacity.is_none() && block_opacity(&h) == 0);
    assert_eq!(checked_opacity(&h), ["0%"], "typed or picked, a percentage with a row of its own checks that row");
}

#[test]
fn custom_opacity_is_left_alone_by_escape_cancel_close_and_another_design() {
    for leave in ["Escape", "Cancel", "close"] {
        let mut h = custom_opacity(70);
        h.step(&json!({"text": "20"})).unwrap();
        match leave {
            "Escape" => h.step(&json!({"key": "Escape"})).unwrap(),
            "close" => h.step(&json!({"click": {"handle": "dialog:close"}})).unwrap(),
            button => press(&mut h, button),
        }
        h.frames(3);
        assert!(h.app.menu.opacity.is_none() && block_opacity(&h) == 70, "{leave}");
    }
    let mut h = custom_opacity(70);
    h.app.run("file.new", json!({"name": "Other"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.opacity.is_none(), "it was asked for another design");
}

/// Started without a menu (the command search, a key) it asks for the selection, and with nothing
/// selected it says so; run with parameters it never asks.
#[test]
fn opacity_started_on_its_own_asks_for_the_selection() {
    let mut h = custom_opacity(70);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("browser.opacity");
    assert!(h.app.menu.opacity.is_none() && h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Block".into() }]})).unwrap();
    h.app.start("browser.opacity");
    assert!(h.app.menu.opacity.is_some());
    h.app.menu.opacity = None;
    h.app.run("browser.opacity", json!({"percent": 10, "bodies": ["Block"]})).unwrap();
    assert!(h.app.menu.opacity.is_none() && block_opacity(&h) == 10);
}

/// With a feature dialog open under the card, Escape and Enter answer the card alone.
#[test]
fn custom_opacity_over_a_feature_dialog_takes_escape_and_enter_for_itself() {
    // With the viewport's status off, nothing else keeps Escape from the dialog under a card.
    for (status, key, percent) in [(true, "Escape", 70), (true, "Enter", 25), (false, "Escape", 70), (false, "Enter", 25)] {
        let mut h = custom_opacity(70);
        h.app.menu.opacity = None;
        h.app.preferences.viewport_analysis_status = status;
        h.app.preferences.viewport_section_status = status;
        h.step(&json!({"start": "solid.fillet"})).unwrap();
        let item = {
            let body = crate::context_menu::Target::Body { name: "Block".into() };
            crate::context_menu::entries(&h.app, &body).into_iter().find(|i| i.label == "Custom Opacity").unwrap()
        };
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        card_is_drawn(&mut h);
        h.step(&json!({"text": "25"})).unwrap();
        h.frames(2);
        let features = h.app.session.doc.features.len();
        h.step(&json!({ "key": key })).unwrap();
        h.frames(3);
        assert!(h.app.menu.opacity.is_none(), "{key} answers the card");
        assert!(h.app.dialog.is_some(), "{key} leaves the dialog open (status {status})");
        assert_eq!((block_opacity(&h), h.app.session.doc.features.len()), (percent, features), "{key}");
    }
}

/// Opacity on a selection of a placement and another body sets both, and a body selected inside
/// the placement only through it.
#[test]
fn opacity_of_a_mixed_selection_sets_the_placement_and_the_other_bodies() {
    let mut h = custom_opacity(100);
    h.app.menu.opacity = None;
    let part = h.app.run("component.create", json!({"name": "K"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "body_name": "Inner"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let picked = vec![Sel::Body { name: "Block".into() }, Sel::Body { name: "Inner".into() }, Sel::Occurrence { path: vec![part] }];
    h.app.run("select.set", json!({ "items": picked })).unwrap();
    h.app.start("browser.opacity");
    card_is_drawn(&mut h);
    h.step(&json!({"text": "40"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    let set = &h.app.session.visibility.opacity;
    assert_eq!((set.body("Block"), set.body("Inner"), set.placement(&[part])), (40, 100, 40), "{set:?}");
}

#[test]
fn needs_capture_ignores_explode_show_and_prompts_for_driven_joints_with_revert_and_cancel() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Base", "grounded": true})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "BaseBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Arm", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 10], "body_name": "ArmBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app
        .run(
            "joint.as_built",
            json!({"type": "revolute", "name": "Hinge", "a": "Base:1", "b": "Arm:1", "at": {"occurrence": "Base:1", "point": [0, 0, 10], "z": [0, 0, 1]}}),
        )
        .unwrap();

    // Bug 3: active explode.show must NOT trigger needs_capture or sc_capture_prompt.
    h.app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": "Arm:1", "translate": [0, 0, 30]}]})).unwrap();
    h.app.run("explode.show", json!({"view": "Apart"})).unwrap();
    assert!(!h.app.session.pending_moves.is_empty());
    assert!(!crate::browser::needs_capture(&h.app, "sketch.create"));
    assert!(!crate::browser::needs_capture(&h.app, crate::browser::SAVE));
    h.app.start("sketch.create");
    h.frames(3);
    assert!(h.app.tree.capture_prompt.is_none(), "explode.show must not open sc_capture_prompt");
    assert!(h.app.dialog.is_some(), "sketch.create should start directly during explode.show");
    crate::dialogs::cancel(&mut h.app);
    h.app.run("explode.show", json!({})).unwrap();

    // Bug 4: uncaptured joint.drive triggers needs_capture and sc_capture_prompt; Cancel keeps driven pose, Revert restores baseline.
    h.app.run("joint.drive", json!({"joint": "Hinge", "value": 45})).unwrap();
    assert!(crate::browser::needs_capture(&h.app, "sketch.create"));
    assert!(crate::browser::needs_capture(&h.app, crate::browser::SAVE));
    h.app.start("sketch.create");
    card_is_drawn(&mut h);
    assert_eq!(h.app.tree.capture_prompt.as_deref(), Some("sketch.create"));
    press(&mut h, "Cancel");
    assert!(h.app.tree.capture_prompt.is_none());
    assert!(h.app.dialog.is_none());
    let hinge_val = |h: &Harness| h.app.session.doc.assembly.joints[0].values[0].to_degrees();
    assert!((hinge_val(&h) - 45.0).abs() < 1e-6);

    h.app.start("sketch.create");
    card_is_drawn(&mut h);
    press(&mut h, "Revert");
    assert!(h.app.tree.capture_prompt.is_none());
    assert!(h.app.dialog.is_some(), "Revert lets sketch.create start");
    assert!(hinge_val(&h).abs() < 1e-6, "Revert must put pre-capture driven joint back to 0 deg, got {}", hinge_val(&h));
    crate::dialogs::cancel(&mut h.app);
}

/// Joining, grounding and unjoining parts goes ahead without the Capture Position question while
/// a driven joint is not captured; modelling and saving still ask (#26617).
#[test]
fn joint_tools_start_without_the_capture_question_and_modelling_still_asks() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Base", "grounded": true})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "BaseBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Arm", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 10], "body_name": "ArmBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app
        .run(
            "joint.as_built",
            json!({"type": "revolute", "name": "Hinge", "a": "Base:1", "b": "Arm:1", "at": {"occurrence": "Base:1", "point": [0, 0, 10], "z": [0, 0, 1]}}),
        )
        .unwrap();
    h.app.run("joint.drive", json!({"joint": "Hinge", "value": 45})).unwrap();
    assert!(h.app.session.has_uncaptured_positions());

    for id in ["joint.create", "joint.as_built", "joint.edit", "joint.limits", "joint.rigid_group", "joint.delete", "occurrence.ground"] {
        assert!(!crate::browser::needs_capture(&h.app, id), "{id} must not ask for Capture Position");
    }
    for id in ["joint.create", "joint.as_built", "joint.rigid_group"] {
        h.app.start(id);
        h.frames(3);
        assert!(h.app.tree.capture_prompt.is_none(), "{id} opened the Capture Position question");
        assert!(h.app.dialog.is_some(), "{id} should open its dialog at once");
        crate::dialogs::cancel(&mut h.app);
    }
    let hinge = h.app.session.doc.assembly.joints[0].values[0].to_degrees();
    assert!((hinge - 45.0).abs() < 1e-6, "the driven pose stays as it was, got {hinge}");

    // #31977: a command that cannot edit the design does not ask; where the moved part sits makes
    // no difference to it. The buttons of the Inspect tab's Check panel:
    for id in [
        "inspect.measure",
        "inspect.center_of_mass",
        "component.properties",
        "inspect.interference",
        "inspect.draft",
        "inspect.accessibility",
        "contact.check",
        "inspect.zebra",
        "inspect.curvature_map",
        "inspect.curvature_comb",
        "inspect.isocurve",
        "document.inspect",
    ] {
        assert!(!crate::browser::needs_capture(&h.app, id), "{id} only reads the design and must not ask for Capture Position");
    }
    // Section and Note add an undo step (a saved plane, a note in the design) and still ask.
    for id in ["inspect.section", "note.add"] {
        assert!(crate::browser::needs_capture(&h.app, id), "{id} edits the design and asks");
    }
    // Other commands that add no undo step ask as before: they write the shown model out, or end
    // a mode that moved parts.
    for id in [
        "file.save",
        "file.save_as",
        "file.export",
        "doc.open",
        "assemble.finish",
        "assemble.cancel",
        "component.edit_in_place",
        "component.finish_edit",
        "drawing.save_file",
        "sheet.export_dxf",
        "frame.export_cope_dxf",
        "motion.export",
        "render.start",
        "library.export",
    ] {
        assert!(solidcraft_engine_app::find_command(id).is_some(), "{id} is a command");
        assert!(crate::browser::needs_capture(&h.app, id), "{id} asks");
    }
    h.app.start("inspect.measure");
    h.frames(3);
    assert!(h.app.tree.capture_prompt.is_none(), "Measure opened the Capture Position question");
    crate::dialogs::cancel(&mut h.app);

    // Modelling and saving still ask.
    assert!(crate::browser::needs_capture(&h.app, "sketch.create"));
    assert!(crate::browser::needs_capture(&h.app, crate::browser::SAVE));
    h.app.start("sketch.create");
    card_is_drawn(&mut h);
    assert_eq!(h.app.tree.capture_prompt.as_deref(), Some("sketch.create"));
    press(&mut h, "Cancel");
}

/// Click `row` in the Browser, press Delete, then Enter: the confirmation's Delete answers
/// Enter, not the Browser, which would open (activate) the row it last had the keyboard on
/// (#26051). Returns the harness once Enter is in, for the caller's checks.
fn delete_row_with_keys(mut h: Harness, row: &str) -> Harness {
    assert!(h.app.preferences.navigation.browser_arrow_keys, "the Browser takes the arrow keys and Enter by default");
    h.frames(3);
    assert!(scenario::handle_at(row).is_some(), "no {row}");
    h.step(&json!({"click": {"handle": row}})).unwrap();
    h.frames(3);
    h.step(&json!({"key": "Delete"})).unwrap();
    for _ in 0..40 {
        if h.app.menu.confirm.is_some() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.menu.confirm.is_some(), "deleting {row} asks first");
    card_is_drawn(&mut h);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.confirm.is_none(), "Enter answered the confirmation");
    h
}

#[test]
fn enter_in_the_delete_confirmation_deletes_a_component_or_body_picked_in_the_browser() {
    let (mut h, _, occurrence) = crate::test_support::component_box();
    h.app.home.open = false;
    let h = delete_row_with_keys(h, &format!("row:occurrence:{occurrence}"));
    assert!(!h.app.session.doc.occurrences.iter().any(|o| o.id == occurrence), "Enter deleted the component");
    assert_eq!(h.app.session.active_component, 0, "the deleted component was not activated");

    let mut h = Harness::new();
    h.app.home.open = false;
    // With the marker before the hole, removing the plate breaks the hole: the delete asks.
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 5, "name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [20, 10, -1], "radius": 2, "height": 10, "operation": "cut", "name": "Hole"})).unwrap();
    h.app.run("timeline.roll_to", json!({"position": 1})).unwrap();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    let h = delete_row_with_keys(h, &format!("row:{body}"));
    assert!(h.app.session.world_state().unwrap().bodies.is_empty(), "Enter deleted the body");
}

/// Once the confirmation is answered the Browser has its keys again: Esc keeps everything, and
/// the arrow keys then move the selection over the rows.
#[test]
fn esc_cancels_the_browser_delete_confirmation_and_the_arrow_keys_work_after() {
    let (mut h, _, occurrence) = crate::test_support::component_box();
    h.app.home.open = false;
    // A second row for the arrow keys to move to.
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "base": [30, 0, 0]})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": format!("row:occurrence:{occurrence}")}})).unwrap();
    h.frames(3);
    h.step(&json!({"key": "Delete"})).unwrap();
    for _ in 0..40 {
        if h.app.menu.confirm.is_some() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.menu.confirm.is_some());
    h.frames(3);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.confirm.is_none(), "Esc closed the confirmation");
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == occurrence), "Esc kept the component");
    let before = h.app.session.selection.clone();
    // The clicked row may be the first or the last one the keys can reach, and the keys stop on
    // the folders between items too, which select nothing: a few presses each way.
    'keys: for key in ["ArrowDown", "ArrowUp"] {
        for _ in 0..6 {
            h.step(&json!({"key": key})).unwrap();
            h.frames(3);
            if h.app.session.selection != before {
                break 'keys;
            }
        }
    }
    assert_ne!(h.app.session.selection, before, "the arrow keys move the Browser's selection again");
}

/// A 3D mouse's or a pen's button runs no command behind a card that asks a question, as no key
/// does: Undo behind "Save changes?" changed the design that Save then wrote. A button that types
/// Escape still answers the card.
#[test]
fn device_buttons_run_no_command_behind_a_question_card() {
    use crate::pen_buttons::{PenButton, PenJob};
    use crate::space_mouse::{ButtonJob, ButtonKey, ButtonSet, Buttons, buttons_hook};
    let device = "hid 046d:c62b".to_string();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.space_mouse.device = Some(device.clone());
    h.app.preferences.space_mouse_enabled = true;
    let jobs = [(1, ButtonJob::Command("edit.undo".into())), (2, ButtonJob::Settings), (3, ButtonJob::Key(ButtonKey::Esc))];
    h.app.preferences.space_mouse_buttons.insert(device.clone(), jobs.into());
    h.app.preferences.pen_buttons.insert(PenButton::Barrel, PenJob::Run(ButtonJob::Command("edit.undo".into())));
    let pen_press = |h: &mut Harness| {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        let at = egui::pos2(400.0, 300.0);
        for (phase, buttons) in [(Phase::Down, 2), (Phase::Up, 0)] {
            let mut frame = PointerFrame::default();
            frame.push(PointerEvent { buttons, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, phase, at, 0.0) });
            let mut raw = egui::RawInput::default();
            h.app.raw_input_hook_with_input(&h.ctx, &mut raw, frame);
            h.frame_with(raw.events);
            h.frames(2);
        }
    };
    let press = |h: &mut Harness, mask: u32| {
        let buttons = ButtonSet::from_mask(mask);
        let mut raw = egui::RawInput { focused: true, ..Default::default() };
        let seen = Buttons { device: Some(device.clone()), down: buttons, taps: buttons, ..Default::default() };
        buttons_hook(&mut h.app, &h.ctx, seen, &mut raw);
        h.frame_with(raw.events);
        h.frames(2);
        buttons_hook(&mut h.app, &h.ctx, Buttons { device: Some(device.clone()), ..Default::default() }, &mut egui::RawInput::default());
    };
    h.app.docs.closing = Some(h.app.docs.active);
    h.frames(3);
    card_is_drawn(&mut h);
    let undo = h.app.session.undo.len();
    press(&mut h, 0b01);
    assert_eq!(h.app.session.undo.len(), undo, "the 3D mouse's Undo did not run");
    press(&mut h, 0b10);
    assert!(!h.app.prefs_window.shell.open, "Preferences did not open over the card");
    pen_press(&mut h);
    assert_eq!(h.app.session.undo.len(), undo, "the pen's Undo did not run");
    press(&mut h, 0b100);
    assert!(h.app.docs.closing.is_none(), "Escape answered the card");
    press(&mut h, 0b01);
    assert_eq!(h.app.session.undo.len(), undo - 1, "with the card gone the button works");
}

/// Identification Color's More Colors card for two bodies, one marked already.
fn more_identification_colors() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Plate", 0), ("Stock", 30)] {
        let block = json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "body_name": name});
        h.app.run("solid.box", block).unwrap();
    }
    h.app.run("appearance.identification_color", json!({"body": "Plate", "color": "#ff0000"})).unwrap();
    let bodies = json!([{"type": "body", "name": "Plate"}, {"type": "body", "name": "Stock"}]);
    h.app.run("select.set", json!({"items": bodies})).unwrap();
    let body = crate::context_menu::Target::Body { name: "Stock".into() };
    let item = crate::context_menu::entries(&h.app, &body)
        .into_iter()
        .find(|i| i.id == "appearance.identification_color")
        .and_then(|menu| menu.children.into_iter().find(|i| i.id == "ui.identificationColor"))
        .unwrap();
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    card_is_drawn(&mut h);
    h
}

/// #45740: any colour for everything selected, by the same picker as Appearance, in one undo step.
#[test]
fn more_identification_colors_take_a_free_colour_on_ok_alone() {
    let marks = |h: &Harness| ["Plate", "Stock"].map(|name| h.app.session.doc.identification_body(name).map(|t| t.color));
    let red = Some([255, 0, 0]);
    let mut h = more_identification_colors();
    assert!(scenario::rect_of("dialog:report:identification_color_targets").is_some(), "it names what it colours");
    let undo = h.app.session.undo.len();
    h.app.menu.identification.as_mut().unwrap().color = [18, 52, 86];
    h.frames(2);
    assert_eq!(marks(&h), [red, None], "nothing changes before OK");
    press(&mut h, "OK");
    h.frames(3);
    assert!(h.app.menu.identification.is_none());
    assert_eq!(marks(&h), [Some([18, 52, 86]); 2]);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(marks(&h), [red, None]);

    for leave in ["Escape", "Cancel", "close"] {
        let mut h = more_identification_colors();
        h.app.menu.identification.as_mut().unwrap().color = [18, 52, 86];
        match leave {
            "Escape" => h.step(&json!({"key": "Escape"})).unwrap(),
            "close" => h.step(&json!({"click": {"handle": "dialog:close"}})).unwrap(),
            button => press(&mut h, button),
        }
        h.frames(3);
        assert!(h.app.menu.identification.is_none(), "{leave}");
        assert_eq!(marks(&h), [red, None], "{leave}");
    }
    let mut h = more_identification_colors();
    h.app.run("file.new", json!({"name": "Other"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.identification.is_none(), "it was asked for another design");
}
