use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::geom::paper::{Dashes, Group, Item, ObjectKind, Scene};
use solidcraft_engine::{Sel, geom::Loop2Geom};

use super::*;
use crate::scenario::Harness;

/// One frame of `ctx` outside the harness. Its texture changes (glyphs, sheet pictures) have no
/// renderer here, so they are taken as applied: egui checks that none are dropped unhandled.
fn frame_on(ctx: &egui::Context, input: egui::RawInput, ui: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut out = ctx.run_ui(input, ui);
    out.textures_delta.clear();
    out
}

#[test]
fn cell_fit_keeps_paper_inside_tiny_and_odd_cells_and_preserves_manual_framing() {
    let paper = Vec2::new(420.0, 297.0);
    for size in [vec2(800.0, 600.0), vec2(120.0, 80.0), vec2(3.0, 2.0), vec2(1200.0, 61.0)] {
        let cell = Rect::from_min_size(pos2(17.0, 32.0), size);
        let (target, scale) = sheet_fit(cell, paper, None, 96.0 / 25.4, 24.0).unwrap();
        assert_eq!(target, paper * 0.5);
        assert!(scale.is_finite() && scale > 0.0);
        assert!(paper.x * scale <= f64::from(size.x) && paper.y * scale <= f64::from(size.y));
        let manual = (Vec2::new(32.0, 19.0), 8.0);
        assert_eq!(sheet_fit(cell, paper, Some(manual), 96.0 / 25.4, 24.0), Some(manual));
    }
    let cell = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
    for bad in [Vec2::ZERO, Vec2::new(f64::NAN, 297.0), Vec2::new(420.0, f64::INFINITY)] {
        assert!(sheet_fit(cell, bad, None, 1.0, 24.0).is_none());
    }
    assert!(sheet_fit(Rect::NOTHING, paper, None, 1.0, 24.0).is_none());
    assert!(sheet_fit(cell, paper, Some((Vec2::ZERO, f64::NAN)), 1.0, 24.0).is_none());
}

#[test]
fn sheet_page_cameras_are_independent_and_passive_paint_restores_the_command_receiver() {
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.home.open = false;
    let model = h.app.docs.views.active().id;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, sheet, size) = (drawing.id, drawing.sheets[0].id, drawing.sheets[0].sheet.size_mm().unwrap());
    let subject = crate::sheet_views::subject(drawing, sheet);
    let first = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject.clone()), false);
    let second = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject), false);
    let key = (sheet, [size.x.to_bits(), size.y.to_bits()]);
    for (id, scale, target) in [(first, 2.5, Vec2::new(21.0, 34.0)), (second, 6.0, Vec2::new(90.0, 120.0))] {
        activate_view(&mut h.app, id);
        select_sheet(&mut h.app, sheet);
        let page = &mut h.app.drawing_workspace.page;
        page.scale = scale;
        page.cam.target.x = target.x;
        page.cam.target.y = target.y;
        page.fitted = Some(key);
        page.fitted_on = None;
    }
    crate::documents::view_activate(&mut h.app, model);
    crate::sketch_view::sync(&mut h.app).unwrap();
    let receiver = (h.app.session.open_drawing, h.app.session.model_focus, h.app.ui.tab.clone());
    let focus = h.app.session.view_context.clone();
    let camera = h.app.cam;
    let descriptors = h.app.docs.views.views().to_vec();
    let compass = h.app.viewport.compass_view;
    let doc = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let ctx = h.ctx.clone();
    let _ = frame_on(&ctx, egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), ..Default::default() }, |ui| {
        for id in [first, second] {
            ui.push_id(id, |ui| {
                crate::documents::with_view_look(&mut h.app, id, |app| {
                    assert_eq!(app.viewport.compass_view, Some(id), "passive Sheet paint keeps its exact tile identity");
                    assert!(show_view(app, ui, id));
                });
            });
        }
    });
    assert_eq!((h.app.session.open_drawing, h.app.session.model_focus, h.app.ui.tab.clone()), receiver);
    assert_eq!(h.app.session.view_context, focus);
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.docs.views.views(), descriptors.as_slice(), "Sheet paint must not initialize or alter product camera descriptors");
    assert_eq!(h.app.viewport.compass_view, compass);
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc));
    assert_eq!(h.app.session.undo.len(), undo);
    activate_view(&mut h.app, first);
    assert!((h.app.drawing_workspace.page.scale - 2.5).abs() < 1e-9);
    assert_eq!(h.app.drawing_workspace.page.cam.target.x, 21.0);
    activate_view(&mut h.app, second);
    assert!((h.app.drawing_workspace.page.scale - 6.0).abs() < 1e-9);
    assert_eq!(h.app.drawing_workspace.page.cam.target.x, 90.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn sheet_page_cache_keeps_moved_and_hidden_views_but_retires_closed_views() {
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
    let first = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject.clone()), false);
    let second = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject), false);
    activate_view(&mut h.app, first);
    h.app.drawing_workspace.page.scale = 2.0;
    activate_view(&mut h.app, second);
    h.app.drawing_workspace.page.scale = 7.0;
    h.app.run("tab.view.move_to_window", json!({"view":first})).unwrap();
    activate_view(&mut h.app, 0);
    assert_eq!(h.app.drawing_workspace.pages.get(&first).unwrap().scale, 2.0);
    assert_eq!(h.app.drawing_workspace.pages.get(&second).unwrap().scale, 7.0);
    h.app.run("tab.view.close", json!({"id":second})).unwrap();
    activate_view(&mut h.app, 0);
    assert!(h.app.drawing_workspace.pages.contains_key(&first));
    assert!(!h.app.drawing_workspace.pages.contains_key(&second));
}

#[test]
fn passive_sheet_wheel_keeps_the_focused_other_drawings_annotation_selected() {
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({"name":"First drawing"})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let (first_drawing, first_sheet) = (drawing.id, drawing.sheets[0].id);
    let note = h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[50,50],"content":"Selected annotation"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    let first = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(crate::sheet_views::subject(first_drawing, first_sheet)), false);
    h.app.run("drawing.create", json!({"name":"Second drawing"})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let (second_drawing, second_sheet) = (drawing.id, drawing.sheets[0].id);
    assert_ne!(first_drawing, second_drawing);
    let second = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(crate::sheet_views::subject(second_drawing, second_sheet)), false);
    crate::documents::view_activate(&mut h.app, first);
    crate::sketch_view::sync(&mut h.app).unwrap();
    let selection = vec![solidcraft_engine::Sel::Drawing { drawing: first_drawing, object: note }];
    h.app.session.selection = selection.clone();
    let receiver = (h.app.session.open_drawing, h.app.session.model_focus, h.app.ui.tab.clone());
    let focus = h.app.session.view_context.clone();
    let ctx = h.ctx.clone();
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0));
    let mut frame = |time, events| {
        let _ = frame_on(&ctx, egui::RawInput { screen_rect: Some(canvas), focused: true, time: Some(time), events, ..Default::default() }, |ui| {
            ui.push_id(second, |ui| assert!(show_view(&mut h.app, ui, second)));
        });
        assert_eq!(h.app.session.selection, selection, "a passive drawing cannot prune the focused drawing's pick");
    };
    frame(0.0, Vec::new());
    let before = h.app.drawing_workspace.pages.get(&second).unwrap().scale;
    let events = vec![
        egui::Event::PointerMoved(canvas.center()),
        egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 120.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        },
    ];
    let _ = frame_on(&ctx, egui::RawInput { screen_rect: Some(canvas), focused: true, time: Some(1.0 / 60.0), events, ..Default::default() }, |ui| {
        ui.push_id(second, |ui| assert!(show_view(&mut h.app, ui, second)));
    });
    assert_ne!(h.app.drawing_workspace.pages.get(&second).unwrap().scale, before, "the passive wheel actually runs camera navigation");
    assert_eq!(h.app.session.selection, selection);
    assert_eq!((h.app.session.open_drawing, h.app.session.model_focus, h.app.ui.tab.clone()), receiver);
    assert_eq!(h.app.session.view_context, focus);
    assert!(h.app.session.doc.drawing(first_drawing).unwrap().has_object(note));
}

#[test]
fn two_sheet_cameras_share_drawing_view_selection() {
    use solidcraft_views::ViewKind;
    let (mut h, front) = plate_sheet();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, sheet) = (drawing.id, drawing.sheets[0].id);
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let subject = crate::sheet_views::subject(drawing, sheet);
    let first = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject.clone()), false);
    let second = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject), false);
    activate_view(&mut h.app, first);
    select_sheet(&mut h.app, sheet);
    h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Drawing { drawing, object: front }]})).unwrap();
    assert_eq!(selected_drawing_view(&h.app), Some(front));
    activate_view(&mut h.app, second);
    select_sheet(&mut h.app, sheet);
    assert_eq!(selected_drawing_view(&h.app), Some(front));
    h.app.run("select.clear", json!({})).unwrap();
    activate_view(&mut h.app, first);
    assert_eq!(selected_drawing_view(&h.app), None);
}

fn annotated_sheet_views() -> (Harness, u64, [(u64, u64, u64, u64); 3]) {
    fn note(app: &mut crate::SolveApp, sheet: u64) -> u64 {
        let made = app
            .run("drawing.note.add", json!({"anchor":{"sheet":solidcraft_engine::doc::ids::encode(sheet)},"at":[50,50],"content":"Annotation"}))
            .unwrap();
        solidcraft_engine::doc::ids::decode(made["note"].as_str().unwrap()).unwrap()
    }
    let mut h = Harness::new();
    h.app.home.open = false;
    let model = h.app.docs.views.active().id;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({"name":"First drawing"})).unwrap();
    let first = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, sheet) = (first.id, first.sheets[0].id);
    let first_note = note(&mut h.app, sheet);
    let added = h.app.run("drawing.sheet.add", json!({"name":"Other sheet"})).unwrap();
    let other = solidcraft_engine::doc::ids::decode(added["sheet"].as_str().unwrap()).unwrap();
    let other_note = note(&mut h.app, other);
    h.app.run("drawing.create", json!({"name":"Second drawing"})).unwrap();
    let last = h.app.session.drawing("drawing.inspect").unwrap();
    let (last_drawing, last_sheet) = (last.id, last.sheets[0].id);
    let last_note = note(&mut h.app, last_sheet);
    let mut records = [(drawing, sheet, first_note, 0), (drawing, other, other_note, 0), (last_drawing, last_sheet, last_note, 0)];
    for (drawing, sheet, note, view) in &mut records {
        *view =
            crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(crate::sheet_views::subject(*drawing, *sheet)), false);
        assert!(h.app.session.selection.is_empty(), "another sheet's annotation must not stay selected");
        h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing: *drawing, object: *note }];
    }
    (h, model, records)
}

#[test]
fn committed_sheet_focus_restores_exact_sheet_picks_and_keeps_model_selection_separate() {
    let (mut h, model, records) = annotated_sheet_views();
    for (drawing, sheet, note, view) in [records[0], records[1], records[2], records[0]] {
        assert!(crate::documents::view_activate(&mut h.app, view));
        assert_eq!(h.app.session.open_drawing, Some(drawing));
        assert_eq!(active_sheet(&h.app), Some(sheet));
        assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing, object: note }]);
        let copy =
            crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(crate::sheet_views::subject(drawing, sheet)), false);
        assert_ne!(copy, view);
        assert_eq!(
            h.app.session.selection,
            [solidcraft_engine::Sel::Drawing { drawing, object: note }],
            "two views of the same sheet share all picks"
        );
    }
    let (drawing, sheet, _, view) = records[1];
    crate::documents::view_activate(&mut h.app, view);
    let made = h
        .app
        .run("drawing.note.add", json!({"anchor":{"sheet":solidcraft_engine::doc::ids::encode(sheet)},"at":[80,80],"content":"Receiver check"}))
        .unwrap();
    let note = solidcraft_engine::doc::ids::decode(made["note"].as_str().unwrap()).unwrap();
    assert!(h.app.session.doc.drawing(drawing).unwrap().on_sheet(sheet).notes.contains(&note));
    crate::documents::view_activate(&mut h.app, model);
    let model_picks = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    h.app.session.selection = model_picks.clone();
    crate::documents::view_activate(&mut h.app, records[2].3);
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing: records[2].0, object: records[2].2 }]);
    crate::documents::view_activate(&mut h.app, model);
    assert_eq!(h.app.session.selection, model_picks);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn inactive_child_sheet_scope_restores_picks_focus_and_history_but_targeted_commands_adopt_its_sheet() {
    let (mut h, _, records) = annotated_sheet_views();
    let (drawing, _, note, view) = records[0];
    let (other, _, other_note, child_view) = records[2];
    crate::documents::view_activate(&mut h.app, view);
    h.app.run("tab.view.move_to_window", json!({"view":child_view})).unwrap();
    let window = h.app.docs.views.window_of(child_view).unwrap();
    // Moving a view commits focus to its new window. Explicitly return to the
    // root Sheet so this test really paints an inactive child receiver.
    crate::view_windows::focus_view(&mut h.app, view, Some(0)).unwrap();
    crate::sketch_view::sync(&mut h.app).unwrap();
    assert_eq!(crate::view_windows::focused_view(&h.app), view);
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing, object: note }]);
    let receiver = (h.app.session.open_drawing, h.app.session.model_focus, h.app.session.history_part());
    let focus = h.app.session.view_context.clone();
    let ctx = h.ctx.clone();
    let _ = frame_on(
        &ctx,
        egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), focused: false, ..Default::default() },
        |ui| {
            crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
                assert_eq!(
                    app.session.selection,
                    [solidcraft_engine::Sel::Drawing { drawing: other, object: other_note }],
                    "a command window borrows its correct sheet picks"
                );
                assert!(show_view(app, ui, child_view));
                Ok(())
            })
            .unwrap();
        },
    );
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing, object: note }]);
    assert_eq!((h.app.session.open_drawing, h.app.session.model_focus, h.app.session.history_part()), receiver);
    assert_eq!(h.app.session.view_context, focus);
    let other_sheet = records[2].1;
    let made = crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
        app.run(
            "drawing.note.add",
            json!({"anchor":{"sheet":solidcraft_engine::doc::ids::encode(other_sheet)},"at":[90,90],"content":"Explicit window receiver"}),
        )
    })
    .unwrap();
    let made = solidcraft_engine::doc::ids::decode(made["note"].as_str().unwrap()).unwrap();
    assert!(h.app.session.doc.drawing(other).unwrap().on_sheet(other_sheet).notes.contains(&made));
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing, object: note }]);
    crate::view_windows::focus_view(&mut h.app, child_view, Some(window)).unwrap();
    crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
        assert_eq!(app.session.open_drawing, Some(other));
        assert_eq!(app.session.history_part(), Some(other));
        assert_eq!(app.session.selection, [solidcraft_engine::Sel::Drawing { drawing: other, object: other_note }]);
        Ok(())
    })
    .unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn control_undo_and_sheet_tools_use_the_focused_child_after_returning_to_the_model_host() {
    let (mut h, model, records) = annotated_sheet_views();
    let (drawing, sheet, note, child) = records[2];
    h.app.run("tab.view.move_to_window", json!({"view":child})).unwrap();
    let window = h.app.docs.views.window_of(child).unwrap();
    crate::documents::view_activate(&mut h.app, model);
    crate::view_windows::focus_view(&mut h.app, child, Some(window)).unwrap();
    crate::sketch_view::sync(&mut h.app).unwrap();
    crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
        assert_eq!(app.session.open_drawing, Some(drawing));
        assert_eq!(app.session.history_part(), Some(drawing));
        Ok(())
    })
    .unwrap();
    assert_eq!(h.app.ui.tab, "MODEL", "the main host restores its own ribbon after the child scope");
    assert_eq!(h.app.session.view_context.focused(), child);
    let first_notes: Vec<_> = h.app.session.doc.drawing(records[0].0).unwrap().notes.iter().map(|note| note.id).collect();
    let reply = h.call("engine.execute", json!({"command":"edit.undo","params":{}}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!h.app.session.doc.drawing(drawing).unwrap().has_object(note), "Undo takes the focused drawing's note");
    assert_eq!(h.app.session.history_part(), Some(drawing));
    assert_eq!(h.app.session.doc.drawing(records[0].0).unwrap().notes.iter().map(|note| note.id).collect::<Vec<_>>(), first_notes);
    let reply = h.call(
        "engine.execute",
        json!({"command":"drawing.note.add","params":{
            "anchor":{"sheet":solidcraft_engine::doc::ids::encode(sheet)},"at":[100,100],"content":"Focused child receiver"
        }}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let added = solidcraft_engine::doc::ids::decode(reply["result"]["note"].as_str().unwrap()).unwrap();
    assert!(h.app.session.doc.drawing(drawing).unwrap().on_sheet(sheet).notes.contains(&added));
    h.app.apply_off_thread = None;
    h.app.run_heavy("edit.undo", json!({})).unwrap();
    assert!(!h.app.session.doc.drawing(drawing).unwrap().has_object(added), "heavy history binds its source before taking an ahead copy");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn control_drawing_open_and_new_sheet_stay_in_the_focused_child_and_explicit_root_scope_wins() {
    let (mut h, model, records) = annotated_sheet_views();
    let (drawing, sheet, _, _) = records[0];
    let child = records[2].3;
    h.app.run("tab.view.move_to_window", json!({"view":child})).unwrap();
    let window = h.app.docs.views.window_of(child).unwrap();
    crate::documents::view_activate(&mut h.app, model);
    crate::view_windows::focus_view(&mut h.app, child, Some(window)).unwrap();
    crate::sketch_view::sync(&mut h.app).unwrap();
    crate::view_windows::with_strip(&mut h.app, Some(window), |_| Ok(())).unwrap();
    h.app.docs.views.set_spec(model, solidcraft_viewport::ViewSpec::new(h.app.cam));
    let root_views = h.app.docs.views.views().to_vec();
    let root_layout = h.app.docs.views.tiles().cloned();
    let camera = h.app.cam;
    let subject = crate::sheet_views::subject(drawing, sheet);
    for _ in 0..2 {
        let reply = h.call("engine.execute", json!({"command":"drawing.open","params":{"drawing":solidcraft_engine::doc::ids::encode(drawing)}}));
        assert_eq!(reply["ok"], true, "{reply}");
        let child_views = h.app.docs.views.views_of(window).unwrap();
        assert_eq!(
            child_views.views().iter().filter(|view| view.subject.as_deref() == Some(subject.as_str())).count(),
            1,
            "reuse happens in the focused child"
        );
        assert_eq!(child_views.active().subject.as_deref(), Some(subject.as_str()));
        assert_eq!(h.app.docs.views.active().id, model);
        assert_eq!(h.app.docs.views.views(), root_views.as_slice());
        assert_eq!(h.app.docs.views.tiles(), root_layout.as_ref());
        assert_eq!(h.app.cam, camera);
    }
    let reply = h.call("engine.execute", json!({"command":"drawing.sheet.add","params":{"name":"Child sheet"}}));
    assert_eq!(reply["ok"], true, "{reply}");
    let added = solidcraft_engine::doc::ids::decode(reply["result"]["sheet"].as_str().unwrap()).unwrap();
    assert_eq!(h.app.docs.views.views_of(window).unwrap().active().subject.as_deref(), Some(crate::sheet_views::subject(drawing, added).as_str()));
    assert_eq!(h.app.docs.views.active().id, model);
    assert_eq!(h.app.docs.views.views(), root_views.as_slice());
    assert_eq!(h.app.docs.views.tiles(), root_layout.as_ref());
    assert_eq!(h.app.cam, camera);
    let child_count = h.app.docs.views.views_of(window).unwrap().len();
    crate::view_windows::with_strip(&mut h.app, Some(0), |app| {
        app.run("drawing.open", json!({"drawing":solidcraft_engine::doc::ids::encode(drawing)}))
    })
    .unwrap();
    assert_eq!(h.app.docs.views.active().subject.as_deref(), Some(subject.as_str()), "an explicit root scope overrides native child focus");
    assert_eq!(h.app.docs.views.views_of(window).unwrap().len(), child_count);
}

#[test]
fn public_drawing_open_effect_keeps_the_legacy_sheet_view_preference() {
    let mut h = Harness::new();
    h.app.preferences.design_sub_tab_sheets = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    let before = h.app.docs.views.to_json();
    h.app.run("drawing.create", json!({})).unwrap();
    assert_eq!(h.app.docs.views.to_json(), before);
    assert!(h.app.session.open_drawing.is_some());
}

/// #31548: `drawing.close` takes the drawing's Sheet views with it, so its focused tab cannot
/// bind the closed drawing open again and leave Drawing's undo refusing the model's steps.
/// New drawing… still keeps them: its setup page shows in place of the focused Sheet.
#[test]
fn public_drawing_close_takes_its_sheet_views_and_leaves_the_models_undo_alone() {
    use solidcraft_engine::doc::ids;
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.frames(3);
    let drawing_id = h.app.session.drawing("drawing.inspect").unwrap().id;
    let sheet_id = h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id;
    let subject = crate::sheet_views::subject(drawing_id, sheet_id);
    assert_eq!(h.app.session.open_drawing, Some(drawing_id));
    assert!(h.app.docs.views.views().iter().any(|view| view.kind == ViewKind::Sheet && view.subject.as_deref() == Some(subject.as_str())));

    let reply = h.app.run("drawing.close", json!({})).unwrap();
    assert_eq!(reply["closed"].as_str(), Some(ids::encode(drawing_id).as_str()), "the close names the drawing");
    assert_eq!(h.app.session.open_drawing, None, "the drawing is closed");
    assert!(
        !h.app.docs.views.views().iter().any(|view| view.subject.as_deref() == Some(subject.as_str())),
        "the closed drawing's Sheet view is gone"
    );

    // The model's steps are undoable again, as they are headless and with the tab closed by hand.
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap_or_else(|error| panic!("the model's undo must run after the close: {error}"));

    // A second close has no drawing to close: it answers null and keeps the views.
    assert_eq!(h.app.run("drawing.close", json!({})).unwrap()["closed"], Value::Null);
}

/// #31733: New drawing… on a drawing, then that drawing opened again by the `drawing.open`
/// command and closed: the close takes its Sheet views, as any close does, and the model's undo
/// runs. New drawing…'s mark of the drawing it left went with the open.
#[test]
fn a_drawing_opened_by_command_after_new_drawing_closes_fully() {
    use solidcraft_engine::doc::ids;
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.frames(3);
    let drawing_id = h.app.session.drawing("drawing.inspect").unwrap().id;
    let sheet_id = h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id;
    let subject = crate::sheet_views::subject(drawing_id, sheet_id);

    crate::drawing_workspace::new_drawing(&mut h.app);
    h.frames(2);
    assert_eq!(h.app.session.open_drawing, None, "New drawing… closes the drawing for its setup page");
    assert_eq!(h.app.drawing_workspace.return_to, Some(drawing_id));

    h.app.run("drawing.open", json!({"drawing": ids::encode(drawing_id)})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.open_drawing, Some(drawing_id));
    assert_eq!(h.app.drawing_workspace.return_to, None, "the open ends the setup page's way back");

    h.app.run("drawing.close", json!({})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.open_drawing, None, "the drawing is closed");
    assert!(
        !h.app.docs.views.views().iter().any(|view| view.kind == ViewKind::Sheet && view.subject.as_deref() == Some(subject.as_str())),
        "the closed drawing's Sheet view is gone"
    );
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap_or_else(|error| panic!("the model's undo must run after the close: {error}"));
    assert_eq!(h.app.run("drawing.close", json!({})).unwrap()["closed"], Value::Null, "a second close has nothing to close");
}

#[test]
fn narrow_sheet_detail_keeps_view_outlines_but_omits_hatch_groups() {
    let stroke = Item::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(20.0, 10.0) }], closed: false, width_mm: 0.25, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        fonts: Vec::new(),
        clips: Vec::new(),
        groups: vec![
            Group { object: 1, kind: ObjectKind::View, items: vec![stroke.clone()] },
            Group { object: 2, kind: ObjectKind::Fill, items: vec![stroke] },
        ],
    };
    assert_eq!(marks_detail(&scene, 0.01, true).unwrap().len(), 2);
    assert_eq!(marks_detail(&scene, 0.01, false).unwrap().len(), 1);
}

/// A 100 × 80 × 20 mm plate (W23's fixture without its bores) on ISO A3 at 1:2: its front view and
/// the view right of it, the front's top edge dimensioned, in the Drawing workspace, with every view
/// drawn. Returns the harness and the front view's id.
fn plate_sheet() -> (Harness, String) {
    block_sheet(20.0)
}

/// [`plate_sheet`] with the block `height` mm tall: its front view, at 1:2 and centred at y = 180 on
/// paper, stands from 180 - height / 4 to 180 + height / 4, and its top edge is dimensioned above it.
fn block_sheet(height: f64) -> (Harness, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": height, "body_name": "Plate"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    let front = front["view"].as_str().unwrap().to_owned();
    h.app.run("drawing.view.projected", json!({"parent": front, "side": "right"})).unwrap();
    h.app.run("drawing.dimension.add", json!({"view": front, "kind": {"length": {"edge": [50, 0, height]}}})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    (h, front)
}

#[test]
fn note_tool_places_text_on_the_active_sheet() {
    let (mut h, _) = plate_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.note"));
    h.frames(4);
    let field = crate::scenario::rect_of("drawing:note:text").unwrap().center();
    h.step(&json!({"click": [field.x, field.y]})).unwrap();
    h.step(&json!({"text": "Deburr all edges"})).unwrap();
    let paper = crate::scenario::rect_of("sheet:paper").unwrap().center();
    h.step(&json!({"click": [paper.x, paper.y]})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let note = &drawing.notes[0];
    assert_eq!(note.content.0, vec![solidcraft_engine::geom::cell::Part::Text("Deburr all edges".to_owned())]);
}

#[test]
fn drawing_canvas_places_and_moves_views_and_notes_outside_the_sheet() {
    let (mut h, _) = plate_sheet();
    // Leave room on both sides of A3 with the tool panel open.
    set_navigation_zoom(&mut h.app, 0.2);
    h.frames(3);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.view.base"));
    h.frames(4);
    let before: Vec<_> = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|v| v.id).collect();
    h.step(&json!({"click": on_screen(-75.0, 155.0)})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(drawing.views.len(), before.len() + 1);
    let view = drawing.views.iter().find(|v| !before.contains(&v.id)).unwrap().id;
    assert!(drawing.view_centre(view).unwrap().x < -70.0);
    crate::drawing_workspace::close_panel(&mut h.app);
    settle(&mut h);
    // Pick outside the paper, drag across its border, then back out.
    for x in [60.0, -75.0] {
        let centre = h.app.session.drawing("drawing.inspect").unwrap().view_centre(view).unwrap();
        h.step(&json!({"drag": [on_screen(centre.x, centre.y), on_screen(x, centre.y)], "steps": 6})).unwrap();
        settle(&mut h);
        assert!((h.app.session.drawing("drawing.inspect").unwrap().view_centre(view).unwrap().x - x).abs() < 2.0);
    }
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.note"));
    h.frames(4);
    let field = crate::scenario::rect_of("drawing:note:text").unwrap().center();
    h.step(&json!({"click": [field.x, field.y]})).unwrap();
    h.step(&json!({"text": "SPARE"})).unwrap();
    h.step(&json!({"click": on_screen(455.0, 120.0)})).unwrap();
    let note = h.app.session.drawing("drawing.inspect").unwrap().notes[0].id;
    crate::drawing_workspace::close_panel(&mut h.app);
    drag_placed(&mut h, note, ObjectKind::Note, Vec2::new(-80.0, 0.0));
    assert!(Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes[0].at).x < 420.0);
    drag_placed(&mut h, note, ObjectKind::Note, Vec2::new(80.0, 0.0));
    h.app.run("drawing.note.edit", json!({"note":solidcraft_engine::doc::ids::encode(note),"set":{"content":"CHECK"}})).unwrap();
    let read = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    let drawing = &read.drawings[0];
    assert!(drawing.view_centre(view).unwrap().x < -70.0);
    assert!(Vec2::from(drawing.notes.by_id(note).unwrap().at).x > 450.0);
    assert_eq!(drawing.notes[0].content.0, [solidcraft_engine::geom::cell::Part::Text("CHECK".into())]);
}

#[test]
fn an_open_note_editor_preserves_external_wrap_width_changes_and_saves_an_explicit_clear() {
    use solidcraft_engine::geom::cell::HAlign;
    let (mut h, _) = plate_sheet();
    let made = h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[60,40],"content":"Deburr all edges"})).unwrap();
    let id = solidcraft_engine::doc::ids::decode(made["note"].as_str().unwrap()).unwrap();
    let open = |h: &mut Harness| {
        crate::drawing_workspace::edit_object(&mut h.app, "note", id);
        h.frames(4);
    };
    let click = |h: &mut Harness, name: &str| {
        let at = crate::scenario::rect_of(name).unwrap().center();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.frames(2);
    };
    let external_width = |h: &mut Harness, width: f64| {
        h.app.run("drawing.note.edit", json!({"note":made["note"],"set":{"wrap_mm":width}})).unwrap();
        h.frames(3);
    };
    let saved = |h: &Harness| {
        let note = h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(id).unwrap();
        (note.wrap_mm, note.align)
    };
    // Before the card opens, save a width we can undo while it remains open.
    external_width(&mut h, 30.0);
    open(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    click(&mut h, "dialog:widget:Wrap width");
    h.step(&json!({"text":"25"})).unwrap();
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), (Some(25.0), Some(HAlign::Left)));

    open(&mut h);
    click(&mut h, "dialog:widget:Wrap width");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    external_width(&mut h, 40.0);
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), (None, Some(HAlign::Left)));

    // A width-only edit must leave an externally changed note's linked content and alignment intact.
    open(&mut h);
    click(&mut h, "dialog:widget:Wrap width");
    h.step(&json!({"text":"25"})).unwrap();
    let linked = json!([{"text":"Sheet "},{"field":{"source":"sheet","key":"number"}}]);
    h.app.run("drawing.note.edit", json!({"note":made["note"],"set":{"content":linked,"align":"right"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("drawing:note:text").is_none(), "linked content is read-only");
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), (Some(25.0), Some(HAlign::Right)));
    let note = h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(id).unwrap();
    assert!(
        matches!(note.content.0.as_slice(), [solidcraft_engine::geom::cell::Part::Text(prefix), solidcraft_engine::geom::cell::Part::Field { .. }] if prefix == "Sheet ")
    );
}

/// An existing sheet sketch crosses the front view. Shift takes both ends, Esc drops
/// the uncommitted line, and the next click chooses the side in one undoable step.
#[test]
fn shift_click_a_sheet_sketch_for_a_section_then_cancel_or_choose_the_side() {
    use solidcraft_engine::doc::drawing::view::ViewKind;
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let sheet = active_sheet(&h.app).unwrap();
    h.app.run("drawing.sketch.create", json!({"owner": solidcraft_engine::doc::ids::encode(sheet)})).unwrap();
    h.app.run("sketch.line", json!({"points": [[100,180],[180,180]], "infer": false})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    settle(&mut h);
    let (before, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    for cancel in [true, false] {
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        h.frames(3);
        h.step(&json!({"click": on_screen(140.0, 180.0), "shift": true})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo);
        if cancel {
            h.step(&json!({"key": "Escape"})).unwrap();
            assert!(!crate::drawing_workspace::placing_section(&h.app));
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }
    click_paper(&mut h, 140.0, 230.0);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let view = drawing.views.iter().find(|v| matches!(v.kind, ViewKind::Section { parent, .. } if parent == front)).unwrap();
    assert!(drawing.view_centre(view.id).unwrap().y > 180.0);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(!crate::drawing_workspace::placing_section(&h.app));
    let after = h.app.session.doc.to_json();
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), after);
}

/// Shift held from the first click, away from any straight line: the click starts the cut where it
/// was, as without Shift, and the second one is held level with it.
#[test]
fn a_shift_click_away_from_a_line_starts_the_section_there() {
    use solidcraft_engine::doc::drawing::view::ViewKind;
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let undo = h.app.session.undo.len();
    assert!(crate::drawing_workspace::start_section(&mut h.app, front));
    h.frames(3);
    // The front view is 50 mm wide about x = 140, so both clicks are beside it.
    h.step(&json!({"click": on_screen(105.0, 182.0), "shift": true})).unwrap();
    h.step(&json!({"click": on_screen(175.0, 184.0), "shift": true})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo, "nothing is made before the side is chosen");
    click_paper(&mut h, 140.0, 230.0);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let made: Vec<_> = drawing.views.iter().filter(|v| matches!(v.kind, ViewKind::Section { parent, .. } if parent == front)).collect();
    assert_eq!(made.len(), 1, "the three clicks make one section view");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(!crate::drawing_workspace::placing_section(&h.app));
}

/// The click that makes a section or a detail view is the tool's own: it never also selects the view
/// under it, nor opens that view's options. Both tools put themselves away on that click, so the page
/// asks whether they are in hand before they run, as it asks every other tool. A new detail opens its
/// own card, as Detail View does once it has placed one.
#[test]
fn the_click_that_makes_a_section_or_detail_view_selects_nothing() {
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let views = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().views.len();
    // A section of the front view (centred on (140, 180), 50 x 10 mm): the line across it, then
    // the side above the line, clicked on the front view itself.
    let before = views(&h);
    assert!(crate::drawing_workspace::start_section(&mut h.app, front));
    h.frames(2);
    click_paper(&mut h, 100.0, 180.0);
    click_paper(&mut h, 180.0, 180.0);
    click_paper(&mut h, 140.0, 183.0);
    assert_eq!(views(&h), before + 1, "the section is made");
    assert!(h.app.session.selection.is_empty(), "the section's last click selects nothing: {:?}", h.app.session.selection);
    assert!(!crate::drawing_workspace::inspector_visible(&h.app), "nor opens a view's options");
    // A detail of the front view, placed with a click on the front view too.
    let before = views(&h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.view.detail.planned"));
    h.frames(2);
    click_paper(&mut h, 130.0, 180.0);
    click_paper(&mut h, 133.0, 180.0);
    click_paper(&mut h, 150.0, 182.0);
    assert_eq!(views(&h), before + 1, "the detail is made");
    assert!(h.app.session.selection.is_empty(), "the detail's last click selects nothing: {:?}", h.app.session.selection);
    let card = crate::drawing_workspace::inspector_title(&h.app);
    assert_eq!(card, tr!("ui.drawing_detail.edit_title"), "the new detail's own card, not the front view's Edit View");
}

/// A note saved before alignments keeps its layout in the Notes tool's panel: its own entry is selected
/// and OK changes nothing; choosing Centre is per-line centring (`centre`), a different layout, and only
/// then does the edit set it. A note with an alignment has no such entry.
#[test]
fn a_note_saved_before_alignments_has_its_own_choice_in_the_notes_panel() {
    let (mut h, _) = plate_sheet();
    let added = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let id = solidcraft_engine::doc::ids::decode(added["note"].as_str().unwrap()).unwrap();
    let align = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(id).unwrap().align;
    let open = |h: &mut Harness| {
        crate::drawing_workspace::edit_object(&mut h.app, "note", id);
        settle(h);
        h.frames(3);
        assert!(crate::drawing_workspace::inspector_visible(&h.app), "the note's options are open");
    };
    let click = |h: &mut Harness, at: egui::Pos2| {
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(3);
    };
    // Where to click for an entry: its segment when the choice is a row of segments, and, when the kit
    // has turned it into a dropdown for want of room (as it may with the fourth entry), its place in the
    // list, which this opens.
    let entry = |h: &mut Harness, name: &str, key: &'static str| {
        if let Some(segment) = crate::scenario::rect_of(&format!("drawing:note:align:{name}")) {
            return Some(segment.center());
        }
        let widget = crate::scenario::rect_of("dialog:widget:Alignment")?.center();
        click(h, widget);
        solidcraft_ui_registry::handle_at(&format!("dialog:Alignment:{}", solidcraft_ui_text::tr_by_id(key)))
    };
    let ok = |h: &mut Harness| {
        let at = crate::scenario::rect_of("dialog:button::OK").expect("OK is drawn").center();
        click(h, at);
    };
    // A note with an alignment: its choices are Left, Center and Right, no entry for the old layout.
    open(&mut h);
    let shown = |name: &str| crate::scenario::rect_of(&format!("drawing:note:align:{name}")).is_some();
    assert!(shown("left") && shown("centre") && shown("right"), "the three choices are drawn");
    assert!(!shown("saved"), "no entry for the old layout on a note that has an alignment");
    crate::drawing_workspace::close_panel(&mut h.app);
    // The same note as an older drawing saved it.
    h.app
        .session
        .edit_drawing("drawing.note.edit", |d| {
            if let Some(at) = d.notes.index_of(id)
                && let Some(note) = d.notes.get_mut(at)
            {
                std::sync::Arc::make_mut(note).align = None;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(align(&h), None);
    open(&mut h);
    let saved = entry(&mut h, "saved", "ui.drawing_note.align_saved").expect("the old layout has its own entry");
    // Picking it, the entry that is selected, changes nothing, and neither does OK.
    click(&mut h, saved);
    let undo = h.app.session.undo.len();
    ok(&mut h);
    assert_eq!((align(&h), h.app.session.undo.len()), (None, undo), "choosing nothing changes nothing");
    open(&mut h);
    let centre = entry(&mut h, "centre", "ui.drawing_note.align_centre").expect("Center is an entry");
    click(&mut h, centre);
    ok(&mut h);
    assert_eq!(align(&h), Some(solidcraft_engine::geom::cell::HAlign::Centre), "Centre is per-line centring");
}

/// A right-click where a note lies on a view lists both under Select Other. The row the pointer is on
/// lights its object, the chosen one is selected, and the next right-click there is about it. Shift
/// adds, and nothing in the design changes (#37120).
#[test]
fn a_right_click_lists_every_object_under_the_pointer_and_keeps_the_chosen_one() {
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [135, 180], "content": "Over the view"})).unwrap();
    settle(&mut h);
    let note = h.app.session.drawing("drawing.inspect").unwrap().notes[0].id;
    let view_name = crate::drawing_workspace::browser::name_of(&h.app, front).unwrap();
    let middle = h.app.drawing_workspace.page.objects.iter().find(|o| o.object == note).unwrap().bounds_mm.center();
    let at = on_screen(middle.x, middle.y);
    // The menu's Select Other opens the list the model view has, where the right-click was.
    let others = |h: &mut Harness| -> Vec<String> {
        crate::context_menu::pick(&mut h.app, "Select Other…").unwrap();
        h.frames(3);
        listed_rows(h)
    };
    let picked = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
    };
    let right_click = |h: &mut Harness, at: [f32; 2], shift: bool| {
        h.step(&json!({"click": at, "button": "right", "shift": shift})).unwrap();
        h.frames(3);
    };
    let undo = h.app.session.undo.len();

    right_click(&mut h, at, false);
    assert_eq!(picked(&h), [note], "the right-click selects the note, the smaller of the two");
    assert_eq!(others(&mut h), ["Note 1".to_owned(), view_name.clone()]);
    assert!(picked(&h).is_empty(), "the list picks instead of the right-click");
    // The row under the pointer lights its object alone.
    h.step(&json!({"move": {"handle": "select_other:1"}})).unwrap();
    h.frames(2);
    assert_eq!(crate::select_other::hovered_on_sheet(&h.app), Some(&Under::Object(front)));
    choose_row(&mut h, 1, false);
    assert_eq!(picked(&h), [front], "the view beneath it is selected instead");
    assert!(!crate::select_other::is_open(&h.app));

    // The next right-click there is about the view, and still lists both.
    right_click(&mut h, at, false);
    assert_eq!(picked(&h), [front]);
    let first = crate::context_menu::describe(&h.app)["items"][0]["label"].clone();
    assert_eq!(first, "Edit View");
    assert_eq!(others(&mut h), ["Note 1".to_owned(), view_name.clone()]);
    choose_row(&mut h, 0, false);
    assert_eq!(picked(&h), [note]);

    // A press beside the list only closes it, as Esc does.
    let aside = on_screen(118.0, 177.0);
    right_click(&mut h, at, false);
    others(&mut h);
    h.step(&json!({"click": aside})).unwrap();
    h.frames(3);
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(picked(&h), [note]);
    right_click(&mut h, at, false);
    others(&mut h);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(picked(&h), [note]);

    // Elsewhere on the view, only the view is there.
    right_click(&mut h, aside, false);
    assert_eq!(picked(&h), [front]);
    assert_eq!(others(&mut h), std::slice::from_ref(&view_name));
    crate::select_other::close(&mut h.app);

    // The choice ends with its selection. The view selected later by a click of its own doesn't
    // take the note's right-click.
    right_click(&mut h, at, false);
    others(&mut h);
    choose_row(&mut h, 1, false);
    assert_eq!(picked(&h), [front]);
    h.app.session.selection.clear();
    h.frames(2);
    h.step(&json!({"click": aside})).unwrap();
    h.frames(3);
    assert_eq!(picked(&h), [front]);
    right_click(&mut h, at, false);
    assert_eq!(picked(&h), [note]);
    crate::context_menu::close(&mut h.app);

    // With Shift held at the right-click or at the click on the row, the chosen one joins what was
    // selected before.
    let dimension = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    for (at_the_menu, at_the_row) in [(true, false), (false, true)] {
        crate::viewport::select(&mut h.app, Some(Sel::Drawing { drawing, object: dimension }), false, false);
        h.frames(2);
        right_click(&mut h, at, at_the_menu);
        others(&mut h);
        choose_row(&mut h, 1, at_the_row);
        assert_eq!(picked(&h), [dimension, front]);
    }

    // The list belongs to its sheet.
    right_click(&mut h, at, false);
    others(&mut h);
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    h.frames(2);
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(h.app.session.undo.len(), undo, "nothing in the design changed");
}

/// What Select Other lists on the sheet.
fn listed_rows(h: &Harness) -> Vec<String> {
    let list = crate::select_other::describe(&h.app);
    list["rows"].as_array().into_iter().flatten().filter_map(|row| row["label"].as_str().map(str::to_owned)).collect()
}

/// Click row `i` of the open Select Other.
fn choose_row(h: &mut Harness, i: usize, shift: bool) {
    h.step(&json!({"click": {"handle": format!("select_other:{i}")}, "shift": shift})).unwrap();
    h.frames(3);
}

/// A right-click on the sheet opens the menu a sketch's right-click opens: it selects what is under
/// the pointer first, offers Edit and Delete for it, then the tools, then Undo and Redo. On empty
/// paper the selection stays, and a right-click with a tool in hand puts the tool down.
#[test]
fn right_click_opens_the_shared_menu_on_what_is_under_the_pointer() {
    use solidcraft_engine::Sel;
    let (mut h, _) = plate_sheet();
    let dimension = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let read = h.app.run("drawing.dimension.inspect", json!({"dimension": solidcraft_engine::doc::ids::encode(dimension)})).unwrap();
    let corners: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["text_boxes"][0].clone()).unwrap();
    let (x, y) = corners.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p[0] / 4.0, sum.1 + p[1] / 4.0));
    let screen = |x: f64, y: f64| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
    };
    let labels = |h: &Harness| -> Vec<String> {
        crate::context_menu::describe(&h.app)["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["label"].as_str().map(str::to_owned))
            .collect()
    };
    let picked = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
    };

    h.step(&json!({"click": screen(x, y), "button": "right"})).unwrap();
    h.frames(3);
    assert_eq!(picked(&h), [dimension], "the right-click selects the dimension under it");
    let rows = labels(&h);
    assert_eq!(&rows[..2], ["Edit Text", "Delete"], "{rows:?}");
    for row in ["Base View", "Dimension", "Center Mark", "Center Line", "Note", "Undo", "Redo"] {
        assert!(rows.iter().any(|label| label == row), "{row} is offered: {rows:?}");
    }
    let undo = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Delete").unwrap();
    h.frames(4);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().dimension(dimension).is_none(), "the menu's Delete is the Delete key's");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");

    // Empty paper: no Edit or Delete, the tools and Undo; Undo brings the dimension back.
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = labels(&h);
    assert_eq!(rows.first().map(String::as_str), Some("Base View"), "{rows:?}");
    crate::context_menu::pick(&mut h.app, "Undo").unwrap();
    h.settle();
    assert!(h.app.session.drawing("drawing.inspect").unwrap().dimension(dimension).is_some());

    // A view's menu edits it; the selection of several things keeps to Delete.
    h.step(&json!({"click": screen(140.0, 180.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = labels(&h);
    assert_eq!(
        &rows[..7],
        ["Edit View", "Rename", "Projected View", "Section View", "Move View to Sheet", "Copy View to Sheet", "Delete"],
        "{rows:?}"
    );
    crate::context_menu::pick(&mut h.app, "Edit View").unwrap();
    h.frames(3);
    assert!(crate::drawing_workspace::inspector_visible(&h.app), "Edit opens the view's options, as a double-click does");
    crate::drawing_workspace::close_panel(&mut h.app);
    h.step(&json!({"click": screen(140.0, 180.0), "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Section View").unwrap();
    h.frames(3);
    assert!(crate::drawing_workspace::placing_section(&h.app), "Section View opens the Section tool");
    crate::drawing_workspace::close_panel(&mut h.app);

    // The menu's tools start as their ribbon buttons do. With a tool in hand a right-click puts
    // it down, as it finishes a sketch tool.
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Note").unwrap();
    h.frames(3);
    assert!(crate::drawing_workspace::placing_note(&h.app));
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(!crate::drawing_workspace::placing_note(&h.app));
    assert_eq!(crate::context_menu::describe(&h.app)["open"], false, "and opens no menu");
    // The centre tools are there too, beside Dimension and Note (#25430).
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Center Mark").unwrap();
    h.frames(3);
    assert!(crate::drawing_workspace::placing_centre_mark(&h.app), "the menu's Center Mark starts the tool");
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(!crate::drawing_workspace::placing_centre_mark(&h.app));
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Center Line").unwrap();
    h.frames(3);
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "the menu's Center Line starts the tool");
    h.step(&json!({"click": screen(300.0, 60.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(!crate::drawing_workspace::placing_centre_line(&h.app));

    // `ui.menu` at a point opens the same menu on what is there.
    h.call("ui.menu", json!({"x": screen(140.0, 180.0)[0], "y": screen(140.0, 180.0)[1]}));
    h.frames(4);
    assert_eq!(labels(&h).first().map(String::as_str), Some("Edit View"));
    h.call("ui.menu", json!({"close": true}));

    // A turned view's Section View is shown but off: its cutting line isn't drawn on turned paper yet.
    let turned = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [300, 120]})).unwrap();
    h.app.run("drawing.view.edit", json!({"view": turned["view"], "set": {"rotation": 90}})).unwrap();
    settle(&mut h);
    h.step(&json!({"click": screen(300.0, 120.0), "button": "right"})).unwrap();
    h.frames(3);
    assert_eq!(labels(&h).first().map(String::as_str), Some("Edit View"), "the turned view is under the pointer");
    assert_eq!(crate::context_menu::pick(&mut h.app, "Section View").unwrap_err(), "`Section View` is disabled");
    h.call("ui.menu", json!({"close": true}));
}

/// The plate sheet and a second sheet, "Detail", with the plate sheet shown: the harness and the
/// front view's id, and the plate sheet's view (pane).
fn plate_and_detail_sheets() -> (Harness, u64, u64) {
    let (mut h, front) = plate_sheet();
    let plate = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    h.app.run("drawing.sheet.add", json!({"name": "Detail"})).unwrap();
    // Adding a sheet opens it as the focused view (#20937): the plate sheet is focused again.
    let drawing = h.app.session.open_drawing.unwrap();
    // The Detail sheet's view stays open beside it, so `pane` names the plate sheet's view.
    let pane = crate::sheet_views::open_in(&mut h.app, drawing, plate, false).unwrap();
    h.frames(8);
    (h, solidcraft_engine::doc::ids::decode(&front).unwrap(), pane)
}

/// The screen point of paper point (x, y) on the sheet in view `pane` (A3, 420 × 297 mm).
fn paper_point_in(pane: u64, x: f64, y: f64) -> [f32; 2] {
    let paper = crate::scenario::rect_of(&format!("sheet:paper:{pane}")).unwrap();
    [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
}

/// The name of the sheet view `view` is on.
fn sheet_of(h: &Harness, view: u64) -> String {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let sheet = drawing.view(view).unwrap().sheet;
    drawing.sheets.iter().find(|record| record.id == sheet).unwrap().name.clone()
}

fn select_drawing_objects(h: &mut Harness, objects: &[u64]) {
    let drawing = h.app.session.open_drawing.unwrap();
    h.app.session.selection = objects.iter().map(|object| solidcraft_engine::Sel::Drawing { drawing, object: *object }).collect();
}

fn status(h: &Harness) -> Option<&str> {
    h.app.status.as_ref().map(|(text, _, _)| text.as_str())
}

/// A selected view's sheet menu moves it to another sheet, or copies it there (#19027): Move View
/// to Sheet and Copy View to Sheet each open a flyout with a row per sheet. A move is one undo step,
/// its lined-up views go with it, and the status line says where it went. A dimension selected, or
/// two views, offers neither row.
#[test]
fn the_sheet_menu_moves_a_view_to_another_sheet_in_one_undo_step() {
    let (mut h, front, pane) = plate_and_detail_sheets();
    let right = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|view| view.id).find(|id| *id != front).unwrap();
    h.step(&json!({"click": paper_point_in(pane, 140.0, 180.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = crate::context_menu::describe(&h.app)["items"].as_array().cloned().unwrap_or_default();
    let labels: Vec<&str> = rows.iter().filter_map(|row| row["label"].as_str()).collect();
    assert_eq!(
        &labels[..7],
        ["Edit View", "Rename", "Projected View", "Section View", "Move View to Sheet", "Copy View to Sheet", "Delete"],
        "{labels:?}"
    );
    let sheets: Vec<&str> = rows[4]["children"].as_array().into_iter().flatten().filter_map(|row| row["label"].as_str()).collect();
    assert_eq!(sheets, ["Sheet 1", "Detail"], "a row per sheet");
    let undo = h.app.session.undo.len();
    // Move's flyout is listed before Copy's, so its Detail is the one picked.
    crate::context_menu::pick(&mut h.app, "Detail").unwrap();
    h.frames(3);
    assert_eq!((sheet_of(&h, front), sheet_of(&h, right)), ("Detail".into(), "Detail".into()), "the view lined up with it goes too");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert_eq!(status(&h), Some("Moved to Detail."));
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(sheet_of(&h, front), "Sheet 1", "one Undo puts it back");

    // A dimension, or two views, selected: neither row. The menu opens on empty paper, which
    // keeps the selection.
    let dimension = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    for chosen in [vec![dimension], vec![front, right]] {
        select_drawing_objects(&mut h, &chosen);
        h.step(&json!({"click": paper_point_in(pane, 300.0, 60.0), "button": "right"})).unwrap();
        h.frames(3);
        let rows = crate::context_menu::describe(&h.app)["items"].as_array().cloned().unwrap_or_default();
        assert!(
            rows.iter().all(|row| !matches!(row["label"].as_str(), Some("Move View to Sheet" | "Copy View to Sheet"))),
            "{chosen:?} selected: {rows:?}"
        );
        h.call("ui.menu", json!({"close": true}));
    }
}

/// The ribbon's Copy to sheet opens the same sheet list for the selected view; a copy takes the
/// views lined up with it, in one undo step. With no view selected it opens nothing and the
/// status line asks for one.
#[test]
fn the_ribbons_copy_to_sheet_copies_a_view_with_its_lined_up_views() {
    let (mut h, front, _) = plate_and_detail_sheets();
    let views_on = |h: &Harness, name: &str| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let sheet = drawing.sheets.iter().find(|record| record.name == name).unwrap().id;
        drawing.views.iter().filter(|view| view.sheet == sheet).count()
    };
    select_drawing_objects(&mut h, &[]);
    h.app.start("drawing.view.copy_to_sheet.planned");
    h.frames(2);
    assert_eq!(crate::context_menu::describe(&h.app)["open"], false, "no list without a view");
    assert_eq!(status(&h), Some("Select a view on the sheet first."));

    select_drawing_objects(&mut h, &[front]);
    h.app.start("drawing.view.copy_to_sheet.planned");
    h.frames(3);
    assert_eq!(h.app.menu.target, crate::context_menu::Target::ViewToSheet { copy: true });
    let undo = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Detail").unwrap();
    h.frames(3);
    assert_eq!((views_on(&h, "Sheet 1"), views_on(&h, "Detail")), (2, 2), "the view and the one lined up with it, copied");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert_eq!(status(&h), Some("Copied to Detail."));
}

/// Move to sheet offers the sheet a view is on as off, and a view lined up with its parent moves
/// to another sheet placed apart, its parent staying.
#[test]
fn move_to_sheet_keeps_a_view_off_its_own_sheet_and_moves_a_lined_up_view_apart() {
    use solidcraft_engine::doc::drawing::view::ViewPlace;
    let (mut h, front, _) = plate_and_detail_sheets();
    let right = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|view| view.id).find(|id| *id != front).unwrap();
    select_drawing_objects(&mut h, &[right]);
    h.app.start("drawing.view.move_to_sheet.planned");
    h.frames(3);
    let refused = crate::context_menu::pick(&mut h.app, "Sheet 1").unwrap_err();
    assert!(refused.contains("disabled"), "its own sheet is off: {refused}");
    crate::context_menu::pick(&mut h.app, "Detail").unwrap();
    h.frames(3);
    assert_eq!((sheet_of(&h, right), sheet_of(&h, front)), ("Detail".into(), "Sheet 1".into()));
    let place = h.app.session.drawing("drawing.inspect").unwrap().view(right).unwrap().place;
    assert!(!matches!(place, ViewPlace::Aligned(_)), "placed apart: {place:?}");
    assert_eq!(status(&h), Some("Moved to Detail."));
}

/// In German the sheet SolidCraft named reads "Blatt 1": in the Browser, on its sheet card, and in
/// the lists that name a sheet. A sheet someone named keeps its name, and the saved one is the
/// same in every language (#28975).
#[test]
fn a_default_sheet_name_is_shown_in_the_interface_language_and_saved_as_it_was() {
    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("de");
    let (mut h, front, pane) = plate_and_detail_sheets();
    // The app bar names the view, not the sheet: a view's own default name is "Sheet 1" too.
    assert!(crate::documents::view_rename(&mut h.app, pane, "Plate view"));
    h.app.ui.show_browser = true;
    h.app.preferences.language = "de".into();
    h.app.preferences.drawing_sheets_visibility = "multiple".into();
    h.frames(8);
    assert!(crate::drawing_workspace::sheets_visible(&h.app), "the sheet cards are shown");
    let shown = texts(&h.shapes);
    let times = |name: &str| shown.iter().filter(|text| *text == name).count();
    assert_eq!((times("Blatt 1"), times("Sheet 1")), (2, 0), "the Browser row and the sheet card: {shown:?}");
    assert_eq!(times("Detail"), 2, "a typed name stays: {shown:?}");

    let entries: Vec<String> = crate::sheet_views::menu_entries(&h.app).into_iter().map(|(_, label)| label).collect();
    assert!(entries[0].ends_with(" · Blatt 1") && entries[1].ends_with(" · Detail"), "{entries:?}");

    select_drawing_objects(&mut h, &[front]);
    h.app.start("drawing.view.move_to_sheet.planned");
    h.frames(3);
    let refused = crate::context_menu::pick(&mut h.app, "Blatt 1").unwrap_err();
    assert!(refused.contains("disabled"), "the list names the view's own sheet, off: {refused}");

    let saved: Vec<&str> = h.app.session.drawing("drawing.inspect").unwrap().sheets.iter().map(|sheet| sheet.name.as_str()).collect();
    assert_eq!(saved, ["Sheet 1", "Detail"]);
}

/// The plate sheet with a revision table whose outline's top left is at (60, 120) mm, and `rows`
/// revision rows described "First" and "Second": the harness and the table's id.
fn sheet_with_revision_table(rows: usize) -> (Harness, u64) {
    use solidcraft_engine::doc::drawing::table::Place;
    let (mut h, _) = plate_sheet();
    let set = json!({"place": serde_json::to_value(Place::At([60.0, 120.0])).unwrap()});
    let added = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "revision", "set": set})).unwrap();
    for description in ["First", "Second"].into_iter().take(rows) {
        h.app.run("drawing.revision.add", json!({"set": {"description": description}})).unwrap();
    }
    settle(&mut h);
    (h, solidcraft_engine::doc::ids::decode(added["table"].as_str().unwrap()).unwrap())
}

/// The drawing's revision rows as (description, designer, hidden), and their ids as the grid keys
/// them.
fn revision_rows(h: &Harness) -> (Vec<(String, String, bool)>, Vec<String>) {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let rows = drawing.revisions.rows();
    (
        rows.iter().map(|r| (r.description.clone(), r.designer.clone(), r.hidden)).collect(),
        rows.iter().map(|r| solidcraft_engine::doc::ids::encode(r.id)).collect(),
    )
}

/// The revision table's window is drawn: its grid's add-row control is on screen.
fn revision_page_open() -> bool {
    crate::scenario::handle_at("dialog:table:drawing_revision_rows:add").is_some()
}

/// The plate sheet with a parts list whose outline's top left is at (230, 120) mm: the harness and
/// the table's id.
fn sheet_with_parts_list() -> (Harness, u64) {
    use solidcraft_engine::doc::drawing::table::Place;
    let (mut h, _) = plate_sheet();
    let set = json!({"place": serde_json::to_value(Place::At([230.0, 120.0])).unwrap()});
    let added = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": set})).unwrap();
    settle(&mut h);
    (h, solidcraft_engine::doc::ids::decode(added["table"].as_str().unwrap()).unwrap())
}

/// The parts list's tool card is open, as on main since #19023: its fields are live (its row height).
/// The table window, which is the revision table's only, is not open.
fn parts_list_card_open() -> bool {
    crate::scenario::handle_at("drawing:parts_list:row_height").is_some() && !revision_page_open()
}

/// Where a click on the revision grid's `handle` lands as a user's would: the middle of the part of
/// it inside the grid's viewport.
fn on_revision_grid(handle: &str) -> [f32; 2] {
    let rect = crate::scenario::rect_of(handle).expect("the grid's handle");
    let viewport = crate::scenario::rect_of("dialog:table:drawing_revision_rows:viewport").expect("the grid's viewport");
    let seen = rect.intersect(viewport);
    assert!(seen.is_positive(), "{handle} is in view: {rect:?} in {viewport:?}");
    [seen.center().x, seen.center().y]
}

/// A double-click on a revision table opens its window. Its add-row control adds
/// the next revision, a cell typed and committed with Enter edits it, and Remove deletes a row:
/// one undo step each, and each Undo takes one back.
#[test]
fn a_revision_tables_page_adds_edits_and_removes_rows_one_undo_step_each() {
    let (mut h, _) = sheet_with_revision_table(1);
    let screen = |x: f64, y: f64| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
    };
    h.step(&json!({"click": screen(63.0, 110.0), "double": true})).unwrap();
    h.frames(4);
    assert!(revision_page_open(), "the double-click opens its window");
    let undo = h.app.session.undo.len();

    h.step(&json!({"click": on_revision_grid("dialog:table:drawing_revision_rows:add")})).unwrap();
    h.frames(3);
    let (rows, keys) = revision_rows(&h);
    assert_eq!(rows.len(), 2, "a row added");
    assert_eq!(h.app.session.undo.len(), undo + 1);

    let description = format!("grid:drawing_revision_rows:{}:description", keys[0]);
    h.run(&json!([{"click": on_revision_grid(&description)}, {"key": "A", "cmd": true}, {"text": "First issue"}, {"key": "Enter"}])).unwrap();
    h.frames(3);
    assert_eq!(revision_rows(&h).0[0].0, "First issue");
    assert_eq!(h.app.session.undo.len(), undo + 2);

    h.step(&json!({"click": {"handle": format!("drawing:revision:remove:{}", keys[1])}})).unwrap();
    h.frames(3);
    assert_eq!(revision_rows(&h).0.len(), 1, "the second row removed");
    assert_eq!(h.app.session.undo.len(), undo + 3);

    for (left, first) in [(2, "First issue"), (2, "First"), (1, "First")] {
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        let rows = revision_rows(&h).0;
        assert_eq!((rows.len(), rows[0].0.as_str()), (left, first), "each Undo takes one step back");
    }
}

/// A row added in the revision table's window is dated today. A row's Date opens a calendar: a day
/// picked there, a date typed above it and entered, or Today, is the row's date, one undo step each.
#[test]
fn a_revision_rows_date_is_picked_from_its_calendar_or_typed() {
    let (mut h, table) = sheet_with_revision_table(1);
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(4);
    let dates = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().revisions.rows().iter().map(|r| r.date.clone()).collect::<Vec<_>>();
    h.step(&json!({"click": on_revision_grid("dialog:table:drawing_revision_rows:add")})).unwrap();
    h.frames(3);
    assert_eq!(dates(&h), ["".to_string(), crate::revision_dialog::today_text(&h.app)], "Add row dates the new row today");

    let key = revision_rows(&h).1[0].clone();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:day:15")}})).unwrap();
    h.frames(3);
    let today = crate::revision_dialog::today();
    let picked = format!("{:04}-{:02}-15", today.year, today.month);
    assert_eq!(dates(&h)[0], picked, "the day picked");
    assert_eq!(h.app.session.undo.len(), undo + 1);

    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    h.run(&json!([{"click": {"handle": format!("calendar:revision_date:{key}:text")}}, {"key": "A", "cmd": true}, {"text": "2027-02-01"}, {"key": "Enter"}])).unwrap();
    h.frames(3);
    assert_eq!(dates(&h)[0], "2027-02-01", "the date typed");
    assert_eq!(h.app.session.undo.len(), undo + 2);

    // 01/02/2027 could be two days in this drawing (#22084): kept as typed, and a notice says which form is one.
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    h.run(&json!([{"click": {"handle": format!("calendar:revision_date:{key}:text")}}, {"key": "A", "cmd": true}, {"text": "01/02/2027"}, {"key": "Enter"}])).unwrap();
    h.frames(3);
    assert_eq!((dates(&h)[0].as_str(), h.app.session.undo.len()), ("01/02/2027", undo + 3));
    let status = h.app.status.clone().map(|(text, _, error)| (text, error));
    assert!(status.is_some_and(|(text, error)| !error && text.contains("01/02/2027") && text.contains("YYYY-MM-DD")));

    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert_eq!((dates(&h)[0].as_str(), h.app.session.undo.len()), ("2027-02-01", undo + 2), "back in February 2027");
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:today")}})).unwrap();
    h.frames(3);
    assert_eq!(dates(&h)[0], crate::revision_dialog::today_text(&h.app), "Today picks today from another month");
    assert_eq!(h.app.session.undo.len(), undo + 3);
    assert!(crate::scenario::handle_at(&format!("calendar:revision_date:{key}:today")).is_none(), "and closes the calendar");
}

/// The revision table's window shows and takes a row's date in the drawing's date format (#22084), as
/// the sheet prints it: a day picked from the calendar, or typed above it, is saved as a day.
#[test]
fn a_revision_rows_date_is_shown_and_picked_in_the_drawings_format() {
    let (mut h, table) = sheet_with_revision_table(1);
    h.app.run("drawing.set", json!({"dates": "day_month_year_slash"})).unwrap();
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(4);
    let key = revision_rows(&h).1[0].clone();
    h.app.run("drawing.revision.edit", json!({"row": key, "set": {"date": "2027-02-03"}})).unwrap();
    h.frames(3);
    assert!(h.widget("03/02/2027").is_some(), "the saved day in the drawing's format");
    let date = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().revisions.rows()[0].date.clone();

    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at(&format!("calendar:revision_date:{key}:day:28")).is_some(), "open on February 2027");
    assert!(crate::scenario::handle_at(&format!("calendar:revision_date:{key}:day:29")).is_none(), "open on February 2027");
    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:day:15")}})).unwrap();
    h.frames(3);
    assert_eq!(date(&h), "2027-02-15", "the day picked");
    assert!(h.widget("15/02/2027").is_some());

    h.step(&json!({"click": {"handle": format!("calendar:revision_date:{key}:cell")}})).unwrap();
    h.frames(3);
    h.run(&json!([{"click": {"handle": format!("calendar:revision_date:{key}:text")}}, {"key": "A", "cmd": true}, {"text": "01/04/2027"}, {"key": "Enter"}])).unwrap();
    h.frames(3);
    assert_eq!(date(&h), "2027-04-01", "the date typed, day first");
}

/// A double-click on a parts list on the sheet opens its tool card, as on main: the table window is
/// the revision table's only, and a parts list has one editor (#19023).
#[test]
fn a_double_click_on_a_parts_list_on_the_sheet_opens_its_tool_card_not_the_table_window() {
    let (mut h, _) = sheet_with_parts_list();
    // In its first row, below the heading, as the revision table's test clicks its own.
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let at = [paper.left() + paper.width() * 233.0 / 420.0, paper.bottom() - paper.height() * 110.0 / 297.0];
    assert!(!parts_list_card_open());

    h.step(&json!({"click": at, "double": true})).unwrap();
    h.frames(4);
    assert!(parts_list_card_open(), "the double-click opens the parts list's tool card");
}

/// A parts list's Browser row and the sheet menu's Edit open its tool card too, never the table
/// window.
#[test]
fn a_parts_lists_browser_row_and_the_sheet_menu_open_its_tool_card() {
    let (mut h, table) = sheet_with_parts_list();
    let id = solidcraft_engine::doc::ids::encode(table);
    let row = crate::scenario::handles("drawing:browser:").into_iter().find(|(name, _)| name.ends_with(&format!(":table:{id}")));
    let (_, at) = row.expect("the parts list's Browser row");
    h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
    h.frames(4);
    assert!(parts_list_card_open(), "the Browser row opens its tool card");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(!parts_list_card_open(), "Esc closes the card");

    crate::drawing_workspace::edit(&mut h.app, table, egui::pos2(-1.0, -1.0));
    h.frames(4);
    assert!(parts_list_card_open(), "the menu's Edit opens its tool card");
}

/// A row's Date is still text in the grid with its calendar: a date pasted into it, or typed after
/// F2, is the row's date, as before.
#[test]
fn a_revision_rows_date_still_takes_a_paste_or_typing() {
    let (mut h, table) = sheet_with_revision_table(2);
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(4);
    let state = crate::ui_kit::Grid::state_of("drawing_revision_rows");
    let keys = revision_rows(&h).1;
    let dates = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().revisions.rows().iter().map(|r| r.date.clone()).collect::<Vec<_>>();
    // Shown, Revision, Description, Drawn, Checked, then Date: column 5.
    crate::ui_kit::Grid::select(&h.ctx, state, &keys[0], 0, 5);
    h.frames(3);
    h.app.synthetic.push(egui::Event::Paste("03/03/2027".into()));
    h.frames(3);
    assert_eq!(dates(&h)[0], "2027-03-03", "a paste writes the date, saved as a day");
    crate::ui_kit::Grid::select(&h.ctx, state, &keys[1], 1, 5);
    h.frames(3);
    h.run(&json!([{"key": "F2"}, {"key": "A", "cmd": true}, {"text": "04/04/2027"}, {"key": "Enter"}])).unwrap();
    h.frames(3);
    assert_eq!(dates(&h)[1], "2027-04-04", "F2 then typing writes the date, saved as a day");
}

/// A block pasted over two rows' Description and Designer is one undo step, and one Undo takes
/// both rows back. A two-line revision is refused by the record's rule: nothing changes, and the
/// status line says why.
#[test]
fn a_pasted_block_of_revision_rows_is_one_undo_step() {
    let (mut h, table) = sheet_with_revision_table(2);
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(4);
    let state = crate::ui_kit::Grid::state_of("drawing_revision_rows");
    let keys = revision_rows(&h).1;
    // Shown comes first: Description is column 2.
    crate::ui_kit::Grid::select(&h.ctx, state, &keys[0], 0, 2);
    h.frames(3);
    let undo = h.app.session.undo.len();
    h.app.synthetic.push(egui::Event::Paste("Rework\tAna\r\nTolerances\tBo\r\n".into()));
    h.frames(3);
    let rows = revision_rows(&h).0;
    assert_eq!((rows[0].0.as_str(), rows[0].1.as_str()), ("Rework", "Ana"));
    assert_eq!((rows[1].0.as_str(), rows[1].1.as_str()), ("Tolerances", "Bo"));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one paste, one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    let descriptions: Vec<String> = revision_rows(&h).0.into_iter().map(|r| r.0).collect();
    assert_eq!(descriptions, ["First", "Second"], "one Undo takes both back");

    // Pasted from the last row down, the lines past it add rows with their texts, in the same step.
    crate::ui_kit::Grid::select(&h.ctx, state, &keys[1], 1, 2);
    h.frames(3);
    h.app.synthetic.push(egui::Event::Paste("Rework\tAna\r\nAdded\tCy\r\n".into()));
    h.frames(3);
    let rows = revision_rows(&h).0;
    assert_eq!(rows.len(), 3, "the second line adds a row");
    assert_eq!((rows[1].0.as_str(), rows[2].0.as_str(), rows[2].1.as_str()), ("Rework", "Added", "Cy"));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one paste, one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(revision_rows(&h).0.len(), 2, "one Undo takes the added row away too");

    // Revision is column 1: a two-line revision breaks the record's rule.
    crate::ui_kit::Grid::select(&h.ctx, state, &keys[0], 0, 1);
    h.frames(3);
    let undo = h.app.session.undo.len();
    h.app.synthetic.push(egui::Event::Paste("\"A\nB\"\r\n".into()));
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), undo, "nothing changes");
    assert!(!h.app.session.drawing("drawing.inspect").unwrap().revisions.rows()[0].revision.contains('\n'));
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
    assert!(status.as_ref().is_some_and(|(text, error)| *error && text.contains("one line")), "{status:?}");
}

/// A cell typed in and left open when Add row or a row's Remove is clicked keeps its text: the edit
/// runs first, as its own undo step, then the click's command.
#[test]
fn a_cell_left_open_by_add_row_or_remove_keeps_its_text() {
    let (mut h, table) = sheet_with_revision_table(2);
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(4);
    let keys = revision_rows(&h).1;
    let undo = h.app.session.undo.len();
    let description = |key: &str| format!("grid:drawing_revision_rows:{key}:description");
    h.run(&json!([{"click": on_revision_grid(&description(&keys[0]))}, {"key": "A", "cmd": true}, {"text": "Typed"}])).unwrap();
    h.step(&json!({"click": on_revision_grid("dialog:table:drawing_revision_rows:add")})).unwrap();
    h.frames(3);
    let (rows, keys) = revision_rows(&h);
    assert_eq!((rows.len(), rows[0].0.as_str()), (3, "Typed"), "the typed text and the new row both");
    assert_eq!(h.app.session.undo.len(), undo + 2, "the edit, then the add");

    h.run(&json!([{"click": on_revision_grid(&description(&keys[1]))}, {"key": "A", "cmd": true}, {"text": "Kept"}])).unwrap();
    h.step(&json!({"click": {"handle": format!("drawing:revision:remove:{}", keys[2])}})).unwrap();
    h.frames(3);
    let rows = revision_rows(&h).0;
    assert_eq!((rows.len(), rows[1].0.as_str()), (2, "Kept"), "the typed text kept and the third row removed");
}

/// A refused step takes back the steps before it, even with the undo history full: a full history
/// drops its oldest step as each new one comes, so its length never grows.
#[test]
fn a_refused_step_takes_back_the_ones_before_it_with_a_full_undo_history() {
    let (mut h, _) = sheet_with_revision_table(2);
    let keys = revision_rows(&h).1;
    let mut last = h.app.session.undo.len();
    for n in 0.. {
        h.app.run("drawing.revision.edit", json!({"row": keys[1], "set": {"designer": format!("D{n}")}})).unwrap();
        let now = h.app.session.undo.len();
        if now == last {
            break;
        }
        assert!(n < 10_000, "the history stops growing");
        last = now;
    }
    let steps = [
        ("drawing.revision.edit", json!({"row": keys[0], "set": {"description": "Changed"}})),
        ("drawing.revision.edit", json!({"row": keys[0], "set": {"revision": "A\nB"}})),
    ];
    assert!(h.app.run_as_one(&steps).is_err(), "a two-line revision is refused");
    assert_eq!(revision_rows(&h).0[0].0, "First", "the first step is taken back");
}

/// A gesture of more steps than the undo history holds is still all or none, and one undo step:
/// its steps run on a copy of the design, so nothing depends on the history's length.
#[test]
fn a_gesture_longer_than_the_undo_history_is_all_or_none_and_one_undo_step() {
    let (mut h, _) = sheet_with_revision_table(2);
    let keys = revision_rows(&h).1;
    let before = revision_rows(&h).0;
    let undo = h.app.session.undo.len();
    let designer = |n: usize| ("drawing.revision.edit", json!({"row": keys[1], "set": {"designer": format!("D{n}")}}));
    let mut steps: Vec<(&str, Value)> = (0..250).map(designer).collect();
    steps.push(("drawing.revision.edit", json!({"row": keys[0], "set": {"revision": "A\nB"}})));
    assert!(h.app.run_as_one(&steps).is_err(), "a two-line revision is refused");
    assert_eq!((revision_rows(&h).0, h.app.session.undo.len()), (before.clone(), undo), "all 250 steps taken back, the history as it was");

    steps.pop();
    h.app.run_as_one(&steps).unwrap();
    assert_eq!(revision_rows(&h).0[1].1, "D249", "all 250 steps ran");
    assert_eq!(h.app.session.undo.len(), undo + 1, "as one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(revision_rows(&h).0, before, "one Undo takes all 250 back");
}

/// The Browser's revision table row and the sheet menu's Edit open its window, showing the revision
/// table, and Esc closes it. Shown off hides the row from the table on paper, and its box shows it again.
/// During a cell edit, Esc cancels the edit first, and with a range of cells it collapses the range:
/// the window stays open.
#[test]
fn the_browsers_revision_table_row_and_the_sheet_menu_open_its_page() {
    let (mut h, table) = sheet_with_revision_table(1);
    let id = solidcraft_engine::doc::ids::encode(table);
    let row = crate::scenario::handles("drawing:browser:").into_iter().find(|(name, _)| name.ends_with(&format!(":table:{id}")));
    let (_, at) = row.expect("the table's Browser row");
    h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
    h.frames(4);
    assert!(revision_page_open(), "the Browser row opens its window");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!revision_page_open(), "Esc closes it");
    crate::drawing_workspace::edit(&mut h.app, table, egui::pos2(-1.0, -1.0));
    h.frames(4);
    assert!(revision_page_open() && !parts_list_card_open(), "the menu's Edit opens it too, showing the revision table");

    let key = revision_rows(&h).1[0].clone();
    // Shown is column 0. Its handle is the whole cell and its box a small target at the cell's left, so the
    // grid's own keys toggle it: the cursor on the cell, then Space.
    crate::ui_kit::Grid::select(&h.ctx, crate::ui_kit::Grid::state_of("drawing_revision_rows"), &key, 0, 0);
    h.frames(2);
    h.step(&json!({"key": "Space"})).unwrap();
    h.frames(3);
    assert!(revision_rows(&h).0[0].2, "Shown off hides the row");
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    assert!(drawing.revisions.table_rows(None, Default::default()).is_empty(), "the table on paper leaves it out");
    // The mouse too: a click on the box itself, which the kit checkbox draws at the cell's left edge, its
    // square centred half its side in (`ui_kit::checks`), shows the row again.
    let cell = crate::scenario::rect_of(&format!("grid:drawing_revision_rows:{key}:shown")).expect("the Shown cell");
    let viewport = crate::scenario::rect_of("dialog:table:drawing_revision_rows:viewport").expect("the grid's viewport");
    let at = egui::pos2(cell.left() + solidcraft_theme::Tokens::get().space_14 / 2.0, cell.center().y);
    assert!(viewport.contains(at), "the box is in view: {at:?} in {viewport:?}");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(!revision_rows(&h).0[0].2, "a click on Shown's box shows the row again");

    // Esc goes to the innermost thing open: during a cell edit it cancels only the edit, and the
    // window stays; the next Esc closes the window.
    let before = revision_rows(&h).0[0].0.clone();
    let description = format!("grid:drawing_revision_rows:{key}:description");
    h.run(&json!([{"click": on_revision_grid(&description)}, {"key": "A", "cmd": true}, {"text": "Not kept"}, {"key": "Escape"}])).unwrap();
    h.frames(3);
    assert_eq!(revision_rows(&h).0[0].0, before, "Esc cancels the cell edit");
    assert!(revision_page_open(), "and the window stays open");
    // A range of cells too: Esc collapses it to the cursor first, and the window stays.
    let grid = crate::ui_kit::Grid::state_of("drawing_revision_rows");
    h.step(&json!({"key": "ArrowRight", "shift": true})).unwrap();
    h.frames(2);
    let range = crate::ui_kit::Grid::selection(&h.ctx, grid);
    assert!(range.is_some_and(|(_, _, left, right)| left != right), "Shift+Right makes a range: {range:?}");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    let range = crate::ui_kit::Grid::selection(&h.ctx, grid);
    assert!(range.is_some_and(|(_, _, left, right)| left == right), "Esc collapses the range: {range:?}");
    assert!(revision_page_open(), "and the window stays open again");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!revision_page_open(), "the next Esc closes it");
}

/// Row controls at the edges, texts in the middle, nothing cut off: Shown is the first column, the
/// five texts follow, and the row's Remove comes last. The window is as wide as its grid, so every
/// column is in view.
#[test]
fn a_revision_tables_window_shows_every_column_with_its_row_controls_at_the_edges() {
    use solidcraft_engine::geom::revision::Field;
    let (mut h, table) = sheet_with_revision_table(1);
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(6);
    let key = revision_rows(&h).1[0].clone();
    let viewport = crate::scenario::rect_of("dialog:table:drawing_revision_rows:viewport").expect("the grid's viewport");
    let content = crate::scenario::count_of("dialog:table:drawing_revision_rows:content_width").expect("the grid's width") as f32;
    assert!(content <= viewport.width() + 1.0, "every column in view: {content} in {}", viewport.width());

    let cell = |column: &str| crate::scenario::rect_of(&format!("grid:drawing_revision_rows:{key}:{column}")).expect(column);
    let (shown, remove) = (cell("shown"), crate::scenario::handle_at(&format!("drawing:revision:remove:{key}")).expect("Remove"));
    let texts: Vec<egui::Rect> = Field::ALL.iter().map(|field| cell(field.key())).collect();
    assert!(texts.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "the texts in their order: {texts:?}");
    assert!(shown.right() <= texts[0].left(), "Shown first");
    assert!(texts[4].right() <= remove.x, "Remove last");
    assert!(viewport.contains(shown.center()) && viewport.contains(remove), "both edges in view");
}

/// A table's window belongs to the window it opened in, as the Add Sheet card does (#20937). Another
/// window showing the sheet draws no second copy, and asks no Esc for its cell edit; a window showing
/// a model does not close it. (The design it opened in keeps it: a design's drawing state goes with
/// it, `documents::DocView`.)
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_revision_tables_window_stays_in_the_window_it_opened_in() {
    let (mut h, table) = sheet_with_revision_table(1);
    let windows = other_windows(&mut h);
    crate::drawing_workspace::edit(&mut h.app, table, egui::pos2(-1.0, -1.0));
    h.frames(4);
    assert!(revision_page_open(), "the window opens in the main window");
    let description = format!("grid:drawing_revision_rows:{}:description", revision_rows(&h).1[0]);
    h.step(&json!({"click": on_revision_grid(&description)})).unwrap();
    h.frames(2);
    assert!(crate::drawing_workspace::table_window::editing(&h.app, &h.ctx), "a cell edit is open in it");
    // A child window paints as the app paints it: with its own view's workspace on the ribbon.
    let title = h.app.tr("ui.drawing_panel.revision_table").to_owned();
    for window in windows {
        let (editing, drawn) = paint_window(&mut h, window, &title);
        assert!(!editing, "window {window} has no cell edit for Esc to cancel");
        assert!(!drawn, "window {window} draws no copy of it");
    }
    h.frames(2);
    assert!(revision_page_open(), "and it is still open in the main window");
}

/// A Sheet view of the plate's drawing and a Model view, each moved into a window of its own, with
/// the main window focused again in the Drawing workspace: the two windows.
#[cfg(not(target_arch = "wasm32"))]
fn other_windows(h: &mut Harness) -> Vec<solidcraft_views::WindowId> {
    use solidcraft_views::ViewKind;
    let root = h.app.docs.views.active().id;
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
    let mut windows = Vec::new();
    for view in [
        crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject), false),
        crate::documents::view_open(&mut h.app, ViewKind::Model, None, false),
    ] {
        h.app.run("tab.view.move_to_window", json!({"view": view})).unwrap();
        windows.push(h.app.docs.views.window_of(view).unwrap());
    }
    crate::view_windows::focus_view(&mut h.app, root, Some(0)).unwrap();
    crate::sketch_view::sync(&mut h.app).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    windows
}

/// App window `window` painted as the app paints it, with its own view's workspace on the ribbon:
/// whether it has a table window's cell edit for Esc to cancel, and whether it draws `title`.
#[cfg(not(target_arch = "wasm32"))]
fn paint_window(h: &mut Harness, window: solidcraft_views::WindowId, title: &str) -> (bool, bool) {
    let ctx = h.ctx.clone();
    let (output, editing) = crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
        let tab = std::mem::replace(&mut app.ui.tab, crate::documents::view_workspace(app.docs.views.active().kind).into());
        let editing = crate::drawing_workspace::table_window::editing(app, &ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, ..Default::default() }, |_ui| {
            crate::drawing_workspace::show_add_sheet(app, &ctx)
        });
        app.ui.tab = tab;
        Ok((output, editing))
    })
    .unwrap();
    h.output = output.platform_output;
    h.shapes = output.shapes;
    (editing, h.widget(title).is_some())
}

/// The revision window gives Description the width the other texts leave. An empty table opens with
/// room to type a description. With a long one, each other text column is as wide as its heading or
/// its text, and Description shows the whole description. A row ends with Remove alone: a revision is
/// issued by command (`drawing.revise`), not from the window. With the description emptied, the room
/// left goes to Description alone; beside long names, it keeps its room to type in.
#[test]
fn the_revision_window_gives_description_the_room_left() {
    use solidcraft_engine::geom::revision::Field;
    let t = solidcraft_theme::Tokens::get();
    let (mut h, table) = sheet_with_revision_table(0);
    let heading = |h: &Harness, field: Field| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let columns = &drawing.tables.by_id(table).unwrap().table.columns;
        columns
            .iter()
            .find(|c| c.name == field.key())
            .map_or(field.key().to_owned(), |c| solidcraft_engine::paper_words::resolve(&drawing.language, &c.heading).into_owned())
    };
    crate::drawing_workspace::edit_object(&mut h.app, "revision_table", table);
    h.frames(6);
    let header = |h: &Harness, field: Field| {
        crate::scenario::rect_of(&format!("dialog:column:drawing_revision_rows:{}", heading(h, field))).expect("the column's heading")
    };
    let empty = header(&h, Field::Description).width();
    assert!(empty >= t.form_card_width - 1.0, "an empty table's Description has room to type in: {empty}");

    let long = "Added two mounting holes; material changed to 6082 aluminium";
    h.app.run("drawing.revision.add", json!({"set": {"description": long}})).unwrap();
    h.frames(6);
    let key = revision_rows(&h).1[0].clone();
    let measure = |h: &Harness, text: &str, font: egui::FontId| {
        h.ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE).size().x.ceil())
    };
    let mono = egui::FontId::monospace(t.font_label);
    let cell = |field: Field| {
        let column = field.key();
        crate::scenario::rect_of(&format!("grid:drawing_revision_rows:{key}:{column}")).expect(column)
    };
    let description = cell(Field::Description).width();
    assert!(description >= measure(&h, long, mono.clone()) + 2.0 * t.form_inset - 1.0, "the whole description shows: {description}");
    // A text column other than Description is as wide as its heading or its text, whichever is wider.
    let content = |h: &Harness, field: Field| {
        let row = h.app.session.drawing("drawing.inspect").unwrap().revisions.rows()[0].clone();
        let text = row.field(field.key()).unwrap_or_default().to_owned();
        let label = measure(h, solidcraft_ui_text::tr_label(&heading(h, field)), egui::FontId::proportional(t.font_label));
        label.max(measure(h, &text, mono.clone()) + 2.0 * t.form_inset)
    };
    for field in Field::ALL.into_iter().filter(|field| *field != Field::Description) {
        let content = content(&h, field);
        let width = cell(field).width();
        assert!(width <= content + 2.0, "{} is as wide as its content ({content}), not {width}", field.key());
        assert!(width < description, "Description is the widest text");
    }

    assert!(crate::scenario::handle_at(&format!("drawing:revision:remove:{key}")).is_some(), "the row's Remove");
    let issue = crate::scenario::handles("drawing:revision:issue:");
    assert!(issue.is_empty(), "no Issue button: {issue:?}");

    // The description emptied: the window keeps its width, and Description alone takes the room
    // the other columns leave, each of them still as wide as its heading or its text.
    h.app.run("drawing.revision.edit", json!({"row": key, "set": {"description": ""}})).unwrap();
    h.frames(6);
    for field in Field::ALL.into_iter().filter(|field| *field != Field::Description) {
        let content = content(&h, field);
        let width = cell(field).width();
        assert!(width <= content + 2.0, "{} stays as wide as its content ({content}), not {width}", field.key());
    }
    // Long names beside it: the window grows, and Description keeps its room to type in.
    let name = "Alexandra Featherstonehaugh-Ramsey";
    h.app.run("drawing.revision.edit", json!({"row": key, "set": {"designer": name, "checker": name}})).unwrap();
    h.frames(6);
    let description = cell(Field::Description).width();
    assert!(description >= t.form_card_width - 1.0, "Description keeps room to type in beside long names: {description}");
}

/// A double-click on a dimension or a note edits its text where it is, in the box a sketch
/// dimension's value is typed in: Enter changes it in one undo step, Esc leaves it, and the
/// number typed back (or nothing) shows the measured number again.
#[test]
fn double_click_edits_a_dimensions_or_a_notes_text_in_place() {
    let (mut h, _) = plate_sheet();
    h.frames(4);
    let encode = solidcraft_engine::doc::ids::encode;
    let dimension = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let screen = |x: f64, y: f64| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
    };
    let read = |h: &mut Harness| h.app.run("drawing.dimension.inspect", json!({"dimension": encode(dimension)})).unwrap();
    let text_at = |h: &mut Harness| {
        let corners: Vec<[f64; 2]> = serde_json::from_value(read(h)["layout"]["text_boxes"][0].clone()).unwrap();
        let (x, y) = corners.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p[0] / 4.0, sum.1 + p[1] / 4.0));
        screen(x, y)
    };
    let measured = read(&mut h)["text"].as_str().unwrap().to_owned();
    let type_over = |h: &mut Harness, at: [f32; 2], text: &str, end: &str| {
        h.step(&json!({"click": at, "double": true})).unwrap();
        h.frames(4);
        assert!(crate::dim_view::editing(), "the double-click opens the box");
        assert!(!crate::drawing_workspace::inspector_visible(&h.app), "not the side panel");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        if text.is_empty() {
            h.step(&json!({"key": "Delete"})).unwrap();
        } else {
            h.step(&json!({"text": text})).unwrap();
        }
        h.step(&json!({"key": end})).unwrap();
        h.frames(4);
        assert!(!crate::dim_view::editing(), "{end} closes the box");
    };

    let undo = h.app.session.undo.len();
    let at = text_at(&mut h);
    type_over(&mut h, at, "100 TYP", "Enter");
    assert_eq!(read(&mut h)["text"], "100 TYP");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let at = text_at(&mut h);
    type_over(&mut h, at, "nothing", "Escape");
    assert_eq!(read(&mut h)["text"], "100 TYP", "Esc leaves the text");
    // Another text over the first is one step back to the first; the measured number typed over
    // a text shows the number again, measured, not kept as a text of its own.
    let undo = h.app.session.undo.len();
    let at = text_at(&mut h);
    type_over(&mut h, at, "SEE NOTE", "Enter");
    assert_eq!(read(&mut h)["text"], "SEE NOTE");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.settle();
    assert_eq!(read(&mut h)["text"], "100 TYP", "undone in one step, to the text before");
    let at = text_at(&mut h);
    type_over(&mut h, at, &measured, "Enter");
    assert!(read(&mut h)["record"]["override_text"].is_null(), "the number typed over a text is measured again");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.settle();
    assert_eq!(read(&mut h)["text"], "100 TYP");
    // The box holds the text as a template: `{value}` is the measured number, live.
    let at = text_at(&mut h);
    type_over(&mut h, at, "4× {value} TYP", "Enter");
    assert_eq!(read(&mut h)["text"], format!("4× {measured} TYP").as_str());
    assert_eq!(read(&mut h)["status"], "ok", "it still measures");
    let at = text_at(&mut h);
    type_over(&mut h, at, "", "Enter");
    assert_eq!(read(&mut h)["text"], measured.as_str(), "an empty text shows the measured number again");
    assert!(read(&mut h)["record"]["override_text"].is_null());
    let undo = h.app.session.undo.len();
    let at = text_at(&mut h);
    type_over(&mut h, at, &measured, "Enter");
    assert!(read(&mut h)["record"]["override_text"].is_null(), "the number typed back stays measured");
    assert_eq!(h.app.session.undo.len(), undo, "and is no step");

    // A note: its text box is to the right of and below where it is placed.
    let bounds = {
        let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
        let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        view.objects.iter().find(|object| object.object == note).unwrap().bounds_mm
    };
    let at = screen((bounds.min.x + bounds.max.x) / 2.0, (bounds.min.y + bounds.max.y) / 2.0);
    type_over(&mut h, at, "DEBURR ALL EDGES", "Enter");
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(drawing.notes.by_id(note).unwrap().content.0, vec![solidcraft_engine::geom::cell::Part::Text("DEBURR ALL EDGES".to_owned())]);

    // A view has no one text: its options open, as before.
    h.step(&json!({"click": screen(140.0, 180.0), "double": true})).unwrap();
    h.frames(4);
    assert!(!crate::dim_view::editing() && crate::drawing_workspace::inspector_visible(&h.app));
}

/// The one thing selected shows its options in the right panel, where a tool shows its own, and
/// one Esc clears the selection and the panel with it, as in a sketch. A dimension's options apply:
/// its offset changes in one undo step.
#[test]
fn the_selected_object_shows_its_options_and_a_dimensions_apply() {
    let (mut h, _) = plate_sheet();
    let encode = solidcraft_engine::doc::ids::encode;
    let dimension = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let screen = |x: f64, y: f64| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
    };
    let read = |h: &mut Harness| h.app.run("drawing.dimension.inspect", json!({"dimension": encode(dimension)})).unwrap();
    let corners: Vec<[f64; 2]> = serde_json::from_value(read(&mut h)["layout"]["text_boxes"][0].clone()).unwrap();
    let (x, y) = corners.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p[0] / 4.0, sum.1 + p[1] / 4.0));
    assert!(!crate::drawing_workspace::inspector_visible(&h.app));

    h.step(&json!({"click": screen(x, y)})).unwrap();
    h.frames(4);
    assert!(crate::drawing_workspace::inspector_visible(&h.app), "the selected dimension's options show");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Dimension");
    let offset = read(&mut h)["record"]["offset_mm"].as_f64().unwrap();
    let field = h.widget(&format!("{offset} mm")).expect("the Offset field shows the dimension's offset");
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": field})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": format!("{}", offset * 2.0)})).unwrap();
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    h.frames(4);
    assert_eq!(read(&mut h)["record"]["offset_mm"].as_f64(), Some(offset * 2.0), "Apply moves the dimension line");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(crate::drawing_workspace::inspector_visible(&h.app), "Apply keeps the panel");

    // One Esc, as in a sketch: the selection goes, and its options with it.
    h.step(&json!({"click": screen(300.0, 250.0)})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(4);
    assert!(h.app.session.selection.is_empty());
    assert!(!crate::drawing_workspace::inspector_visible(&h.app));

    // A view's options likewise; two things selected have no one panel.
    h.step(&json!({"click": screen(140.0, 180.0)})).unwrap();
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Edit View");
    let corners: Vec<[f64; 2]> = serde_json::from_value(read(&mut h)["layout"]["text_boxes"][0].clone()).unwrap();
    let (x, y) = corners.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p[0] / 4.0, sum.1 + p[1] / 4.0));
    h.step(&json!({"click": screen(x, y), "shift": true})).unwrap();
    h.frames(4);
    assert_eq!(h.app.session.selection.len(), 2);
    assert!(!crate::drawing_workspace::inspector_visible(&h.app));

    // A tool in hand keeps its own panel whatever is selected.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.note"));
    h.frames(2);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Note");
    assert!(crate::drawing_workspace::placing_note(&h.app));
}

/// The Offset field shows four decimals at most, whatever a drag or a circle's radius left in the
/// record (#32741). Apply with the text as shown keeps the record's own digits, and a decimal comma
/// is read as one.
#[test]
fn a_dimensions_offset_shows_short_keeps_its_digits_and_takes_a_decimal_comma() {
    let (mut h, _) = plate_sheet();
    let dimension = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id);
    let read = |h: &mut Harness| h.app.run("drawing.dimension.inspect", json!({"dimension": dimension})).unwrap();
    for (stored, shown) in [(24.999999999999986, "25 mm"), (14.38271, "14.3827 mm")] {
        h.app.run("drawing.dimension.edit", json!({"dimension": dimension, "set": {"offset_mm": stored}})).unwrap();
        h.frames(4);
        let corners: Vec<[f64; 2]> = serde_json::from_value(read(&mut h)["layout"]["text_boxes"][0].clone()).unwrap();
        let (x, y) = corners.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p[0] / 4.0, sum.1 + p[1] / 4.0));
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let on_text = [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0];
        h.step(&json!({"click": on_text})).unwrap();
        h.frames(4);
        let field = h.widget(shown).unwrap_or_else(|| panic!("the Offset field shows {shown}"));
        let apply = h.widget("Apply").unwrap();
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": apply})).unwrap();
        h.frames(4);
        assert_eq!((read(&mut h)["record"]["offset_mm"].as_f64(), h.app.session.undo.len()), (Some(stored), undo), "nothing was typed");
        h.step(&json!({"click": field})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "12,5"})).unwrap();
        h.step(&json!({"click": apply})).unwrap();
        h.frames(4);
        assert_eq!(read(&mut h)["record"]["offset_mm"].as_f64(), Some(12.5), "a decimal comma");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(4);
    }
}

#[test]
fn edit_view_applies_thin_section_hatching_in_one_undo_step() {
    let (mut h, front) = plate_sheet();
    let line = json!({"kind": "full", "points": [[50, -10], [50, 30]], "arrows": "left"});
    let section = h.app.run("drawing.view.section", json!({"parent": front, "line": line})).unwrap();
    let view = solidcraft_engine::doc::ids::decode(section["view"].as_str().unwrap()).unwrap();
    let saved = |h: &Harness| h.app.session.drawing("test").unwrap().hatch_thin_faces(view);
    crate::drawing_workspace::edit_object(&mut h.app, "view", solidcraft_engine::doc::ids::decode(&front).unwrap());
    h.frames(4);
    assert!(h.widget("Hatch thin faces").is_none());
    crate::drawing_workspace::edit_object(&mut h.app, "view", view);
    h.frames(4);
    let tick = h.widget("Hatch thin faces").unwrap();
    h.step(&json!({"click": tick})).unwrap();
    h.frames(2);
    assert_eq!(saved(&h), Some(false));
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    settle(&mut h);
    assert_eq!(saved(&h), Some(true));
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert_eq!(saved(&h), Some(false));
    // The open editor must reread after undo, so another Apply doesn't re-enable it.
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    settle(&mut h);
    assert_eq!(saved(&h), Some(false));
}

/// The Edit View card reads a scale typed as one number or a fraction (#29971): `3` applies as 3:1
/// and `1/4` as 1:4. Text it can't read says how to write a scale, where Apply was only greyed out.
#[test]
fn the_edit_view_card_takes_a_scale_typed_as_a_number_or_a_fraction() {
    let (mut h, front) = plate_sheet();
    let scale = |h: &mut Harness| h.app.run("drawing.view.inspect", json!({"view": front})).unwrap()["settings"]["scale"]["value"].clone();
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let on_view = [paper.left() + paper.width() * 140.0 / 420.0, paper.bottom() - paper.height() * 180.0 / 297.0];
    h.step(&json!({"click": on_view})).unwrap();
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Edit View");
    let message = "Type the scale as 1:2, as a number such as 3 or 0.5, or as a fraction such as 1/4.";
    for (typed, applied) in [("3", "3:1"), ("1/4", "1:4"), ("x", "1:4")] {
        // The field in the Scale row, showing the view's scale as it is now.
        let shown = scale(&mut h).as_str().unwrap_or_default().to_owned();
        let field = h.widget_near(&shown, "Scale").unwrap_or_else(|| panic!("the Scale field showing {shown}"));
        h.step(&json!({"click": field})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": typed})).unwrap();
        h.frames(2);
        assert_eq!(h.widget(message).is_some(), typed == "x", "{typed:?}: the message shows only for text it can't read");
        let apply = h.widget("Apply").unwrap();
        h.step(&json!({"click": apply})).unwrap();
        h.frames(4);
        assert_eq!(scale(&mut h), applied, "{typed:?}");
    }
}

/// A double-click on a text cell of the title block edits what it shows, in the box a dimension's
/// text is typed in: Enter keeps the text over the cell's own value in one undo step, and nothing
/// typed shows the cell's own value again. The projection symbol's cell has no text to edit.
#[test]
fn double_click_edits_a_title_block_cells_text_in_place() {
    use solidcraft_engine::geom::title_block::CellKind;
    let (mut h, _) = plate_sheet();
    let centre = |h: &Harness, text: bool| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let record = &drawing.sheets[0];
        let (block, placed) = (record.title_block.as_ref().unwrap(), record.title_block_layout().unwrap().unwrap());
        let at =
            block.cells.iter().position(|cell| if text { cell.name == "title" } else { matches!(cell.kind, CellKind::ProjectionSymbol) }).unwrap();
        let rect = placed.cells[at].rect;
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let (x, y) = ((rect.min.x + rect.max.x) / 2.0, (rect.min.y + rect.max.y) / 2.0);
        [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
    };
    let typed = |h: &Harness| {
        let overrides = &h.app.session.drawing("drawing.inspect").unwrap().sheets[0].title_block_overrides;
        overrides.get("title").and_then(|text| text.typed_text()).map(str::to_owned)
    };
    let type_over = |h: &mut Harness, text: &str| {
        h.step(&json!({"click": centre(h, true), "double": true})).unwrap();
        h.frames(4);
        assert!(crate::dim_view::editing(), "the double-click opens the box on the Title cell");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        if text.is_empty() {
            h.step(&json!({"key": "Delete"})).unwrap();
        } else {
            h.step(&json!({"text": text})).unwrap();
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(4);
        assert!(!crate::dim_view::editing());
    };
    assert_eq!(typed(&h), None);
    let undo = h.app.session.undo.len();
    type_over(&mut h, "MOUNTING PLATE");
    assert_eq!(typed(&h).as_deref(), Some("MOUNTING PLATE"));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    type_over(&mut h, "MOUNTING PLATE");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the same text again is no step");
    type_over(&mut h, "");
    assert_eq!(typed(&h), None, "nothing typed shows the cell's own value again");

    h.step(&json!({"click": centre(&h, false), "double": true})).unwrap();
    h.frames(4);
    assert!(!crate::dim_view::editing(), "the projection symbol has no text");
}

/// ISO 7200's cells (#20121) are edited where the others are: a double-click on each of the six opens
/// the box, and Enter types the text over the cell, which shows it on the sheet.
#[test]
fn double_click_edits_each_iso_7200_cell_in_place() {
    let (mut h, _) = plate_sheet();
    h.app.run("drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "iso-7200"})).unwrap();
    settle(&mut h);
    for (name, text) in [
        ("scale", "NTS"),
        ("document_type", "Fabrication drawing"),
        ("document_status", "Released"),
        ("language", "DE"),
        ("revision", "C"),
        ("department", "Sheet metal"),
    ] {
        let at = {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let record = &drawing.sheets[0];
            let (block, placed) = (record.title_block.as_ref().unwrap(), record.title_block_layout().unwrap().unwrap());
            let i = block.cells.iter().position(|cell| cell.name == name).unwrap();
            let rect = placed.cells[i].rect;
            let paper = crate::scenario::rect_of("sheet:paper").unwrap();
            let (x, y) = ((rect.min.x + rect.max.x) / 2.0, (rect.min.y + rect.max.y) / 2.0);
            [paper.left() + paper.width() * x as f32 / 420.0, paper.bottom() - paper.height() * y as f32 / 297.0]
        };
        h.step(&json!({"click": at, "double": true})).unwrap();
        h.frames(4);
        assert!(crate::dim_view::editing(), "the double-click opens the box on the {name} cell");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": text})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(4);
        assert!(!crate::dim_view::editing());
        let overrides = &h.app.session.drawing("drawing.inspect").unwrap().sheets[0].title_block_overrides;
        assert_eq!(overrides.get(name).and_then(|typed| typed.typed_text()), Some(text), "{name}");
    }
}

/// A view just placed says so before its lines arrive: it is listed as waiting and shows its box
/// with Projecting…, and that goes once it is drawn. Placing the standard views and drawing them
/// evaluates the model no more times than it was evaluated before.
#[test]
fn a_view_waiting_for_its_first_lines_says_projecting() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.frames(2);
    let evaluations = h.app.session.evaluation_count();
    h.app.run("drawing.create", json!({"standard_views": true})).unwrap();
    let placed: Vec<String> =
        h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|view| solidcraft_engine::doc::ids::encode(view.id)).collect();
    assert_eq!(placed.len(), 4);
    // The first frame: one view's job has only just been asked for, so none is drawn yet.
    h.frame();
    let first = crate::drawing_sheet_page::inspect(&h.app);
    let waiting: Vec<&str> = first["waiting_views"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(waiting.len(), 4, "every placed view is waiting: {first}");
    for view in &placed {
        assert!(crate::scenario::rect_of(&format!("sheet:view:{view}:state")).is_some(), "view {view} says Projecting…");
    }
    settle(&mut h);
    assert_eq!(page(&mut h)["waiting_views"], json!([]), "none waits once they are drawn");
    assert_eq!(h.app.session.evaluation_count(), evaluations, "placing and drawing the views evaluates the model no further");
}

/// #41094: a deferred drawing with no lines (as after opening its file) works on none, so its views
/// say Needs update where they stand, not Projecting…, until the drawing is updated.
#[test]
fn a_deferred_drawing_without_lines_says_it_needs_an_update() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.app.run("drawing.create", json!({"standard_views": true})).unwrap();
    h.app.run("drawing.set", json!({"updates": "deferred"})).unwrap();
    settle(&mut h);
    let texts = |h: &mut Harness| {
        h.frame();
        let mut texts = Vec::new();
        for shape in &h.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                texts.push(text.galley.text().to_owned());
            }
        }
        texts
    };
    let said = |texts: &[String], word: &str| texts.iter().filter(|t| t.contains(word)).count();
    let shown = page(&mut h);
    assert_eq!((shown["waiting_views"].as_array().map(Vec::len), &shown["waiting_for_update"]), (Some(4), &json!(true)), "{shown}");
    let words = texts(&mut h);
    assert_eq!((said(&words, "Needs update"), said(&words, "Projecting")), (4, 0), "{words:?}");

    h.app.run("drawing.update", json!({})).unwrap();
    settle(&mut h);
    let shown = page(&mut h);
    assert_eq!((&shown["waiting_views"], &shown["waiting_for_update"]), (&json!([]), &json!(false)), "{shown}");
    let words = texts(&mut h);
    assert_eq!((said(&words, "Needs update"), said(&words, "Projecting")), (0, 0), "{words:?}");
}

#[test]
fn dimension_tool_places_text_below_the_paper() {
    let (mut h, front) = plate_sheet();
    set_navigation_zoom(&mut h.app, 0.2);
    h.frames(3);
    let first = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    click_paper(&mut h, 140.0, 175.0);
    click_paper(&mut h, 140.0, -30.0);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(drawing.dimensions.len(), 2);
    let placed = drawing.dimensions.iter().find(|dim| dim.id != first).unwrap();
    assert_eq!(solidcraft_engine::doc::ids::encode(placed.view), front);
    let placed = placed.id;
    let (text, _) = text_of(&mut h, placed);
    assert!(text.y < 0.0, "dimension text at {text:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), 1);
}

#[test]
fn dimension_tool_places_a_view_edge_length() {
    let (mut h, front) = plate_sheet();
    let existing = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let screen = |x: f32, y: f32| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0]
    };
    h.step(&json!({"click": screen(140.0, 175.0)})).unwrap();
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), 1);
    h.frames(4);
    // With Alt held it goes where the pointer is, not on the part offset 2 mm away.
    h.step(&json!({"click": screen(140.0, 163.0), "alt": true})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(drawing.dimensions.len(), 2);
    let placed = drawing.dimensions.iter().find(|dimension| dimension.id != existing).unwrap();
    assert_eq!(solidcraft_engine::doc::ids::encode(placed.view), front);
    assert!((placed.offset_mm.abs() - 12.0).abs() < 0.75, "offset was {} mm", placed.offset_mm);
}

/// A dimension being placed snaps as a placed one's drag does: clicked 0.8 mm off the part offset,
/// it lands on it exactly.
#[test]
fn dimension_tool_places_a_dimension_on_its_part_offset() {
    let (mut h, _) = holed_plate_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.0, 175.0);
    click_paper(&mut h, 125.0, 164.2);
    let read = added_dimension(&mut h, &before);
    assert!((number(&read["record"]["offset_mm"]).abs() - 10.0).abs() < 1e-9, "on the part offset: {read}");
}

/// The plate's sheet with a hole 12 across through the plate's middle, seen face on in the front
/// view: on paper (1:2, centred at 140, 180) the plate's bottom edge is y = 175, its top y = 185, its
/// left side x = 115 and the hole a circle of radius 3 about (140, 180). The Dimension tool is on.
fn holed_plate_dimensioning() -> (Harness, String) {
    let (mut h, front) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    let cut = json!({"radius": 6, "height": 100, "base": [50, -10, 10], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    h.app.run("solid.cylinder", cut).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    (h, front)
}

/// The same face-on plate in a nested component. STEP imports also put their bodies in
/// components, so their picks need a nonempty occurrence path all the way to the command.
fn component_plate_dimensioning() -> (Harness, Value) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let assembly = h.app.run("component.create", json!({"name": "Assembly"})).unwrap()["occurrence"].clone();
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].clone();
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    h.app
        .run("solid.cylinder", json!({"radius": 6, "height": 100, "base": [50, -10, 10], "axis": "Y", "operation": "cut", "targets": ["Plate"]}))
        .unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    let drawing = h.app.run("drawing.inspect", json!({})).unwrap();
    assert_eq!(drawing["sheets"][0]["size_mm"], json!([420.0, 297.0]), "the paper coordinates below are A3 landscape");
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    (h, json!([assembly, part]))
}

#[test]
fn dimension_tool_measures_a_nested_component_edge() {
    let (mut h, path) = component_plate_dimensioning();
    click_paper(&mut h, 125.0, 175.0);
    click_paper(&mut h, 140.0, 160.0);
    let read = added_dimension(&mut h, &[]);
    assert_eq!(read["status"], "ok", "{read}");
    assert!((number(&read["value"]) - 100.0).abs() < 1e-6, "{read}");
    assert_eq!(read["record"]["kind"]["length"]["edge"]["path"], path, "{read}");
}

#[test]
fn dimension_tool_measures_a_nested_component_hole() {
    let (mut h, path) = component_plate_dimensioning();
    click_paper(&mut h, 143.0, 180.0);
    click_paper(&mut h, 150.0, 192.0);
    let read = added_dimension(&mut h, &[]);
    assert_eq!(read["text"], "⌀12.00", "{read}");
    assert!((number(&read["value"]) - 12.0).abs() < 1e-6, "{read}");
    assert_eq!(read["record"]["kind"]["radial"]["edge"]["path"], path, "{read}");
}

#[test]
fn dimension_tool_measures_a_nested_component_centre_to_edge() {
    let (mut h, path) = component_plate_dimensioning();
    click_paper(&mut h, 143.0, 180.0);
    click_paper(&mut h, 115.0, 180.0);
    click_paper(&mut h, 125.0, 160.0);
    let read = added_dimension(&mut h, &[]);
    assert_eq!(read["status"], "ok", "{read}");
    assert!((number(&read["value"]) - 50.0).abs() < 1e-6, "{read}");
    for point in ["a", "b"] {
        assert_eq!(read["record"]["kind"]["linear"][point]["path"], path, "{point}: {read}");
    }
}

/// The silhouette's face needs the same occurrence path as a component's edges.
#[test]
fn dimension_tool_measures_a_nested_component_cylinder_outline() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let assembly = h.app.run("component.create", json!({"name": "Assembly"})).unwrap()["occurrence"].clone();
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].clone();
    h.app.run("solid.cylinder", json!({"radius": 6, "height": 100, "base": [0, 0, 0], "axis": "X", "body_name": "Rod"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let line = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [140, 183], "band_mm": 0.5})).unwrap();
    assert_eq!(line["line"]["source"]["kind"], "silhouette", "{line}");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 100.0, 180.0);
    let read = added_dimension(&mut h, &[]);
    assert_eq!(read["status"], "ok", "{read}");
    assert!((number(&read["value"]) - 12.0).abs() < 1e-6, "{read}");
    assert_eq!(read["text"], "⌀12.00", "{read}");
    assert_eq!(read["record"]["kind"]["cylinder"]["face"]["path"], json!([assembly, part]), "{read}");
}

/// A placing tool's panel ends with Finish, as D08 says and Base View's placement does, and Finish
/// leaves the tool.
fn finish_leaves(h: &mut Harness, placing: fn(&crate::SolveApp) -> bool) {
    assert!(placing(&h.app), "the tool is in hand");
    assert!(h.widget("Cancel").is_none(), "no Cancel: a placing tool ends with Finish (D08)");
    let finish = h.widget("Finish").expect("the panel's Finish");
    h.step(&json!({"click": finish})).unwrap();
    h.frames(2);
    assert!(!placing(&h.app), "Finish leaves the tool");
}

/// Whether a tool's options show in a tool card of their own (`dialog:card`), as Detail View's do,
/// and not in the drawing's docked panel (@Nathan-Dane on #25431).
fn in_a_card(h: &Harness) -> bool {
    crate::scenario::rect_of("dialog:card").is_some() && !crate::drawing_workspace::inspector_visible(&h.app)
}

/// The placing tools this branch adds (Center Mark, Insert Image, Balloon, Revision Tag) and a placed
/// balloon's and revision tag's options open as tool cards. Each placing card ends with Finish (D08),
/// which puts the tool away; an editor's Cancel closes it.
#[test]
fn the_new_drawing_tools_open_as_tool_cards() {
    let (mut h, [_, newest]) = revised_sheet();
    h.step(&json!({"make_image": "pic.png"})).unwrap();
    let placing: [(&str, fn(&crate::SolveApp) -> bool); 4] = [
        ("drawing.centre_mark", crate::drawing_workspace::placing_centre_mark),
        ("drawing.image", crate::drawing_workspace::placing_image),
        ("drawing.balloon", crate::drawing_workspace::placing_balloon),
        ("drawing.revision.tag.add.planned", crate::drawing_workspace::placing_revision_tag),
    ];
    for (command, in_hand) in placing {
        if command == "drawing.image" {
            h.step(&json!({"choose_file": "pic.png"})).unwrap();
        }
        assert!(crate::drawing_workspace::start(&mut h.app, command), "{command}");
        h.frames(4);
        assert!(in_a_card(&h), "{command}: a tool card, not the docked panel");
        finish_leaves(&mut h, in_hand);
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:card").is_none(), "{command}: Finish takes the card away");
    }

    tag_at(&mut h, newest, [300.0, 200.0]);
    h.frames(60);
    h.step(&json!({"click": on_screen(300.0, 200.0), "double": true})).unwrap();
    h.frames(3);
    assert!(in_a_card(&h), "a revision tag's options: a tool card");
    h.step(&json!({"widget": tr!("ui.cancel")})).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("dialog:card").is_none(), "Cancel closes it");

    let (mut h, part) = ballooned_plate();
    let encode = solidcraft_engine::doc::ids::encode;
    let view = h.app.session.drawing("drawing.inspect").unwrap().views[0].id;
    let params = json!({"view": encode(view), "edge": {"point": [50, 0, 0], "path": [part]}, "at": [-40, -30]});
    h.app.run("drawing.balloon.add", params).unwrap();
    settle(&mut h);
    h.step(&json!({"click": on_screen(100.0, 150.0)})).unwrap();
    h.frames(4);
    assert!(in_a_card(&h), "a selected balloon's options: a tool card");
}

/// A click at paper millimetres (`x`, `y`) of the A3 sheet, a frame drawn after it.
fn click_paper(h: &mut Harness, x: f32, y: f32) {
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let at = [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0];
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
}

/// The dimension the tool added last, as inspect reads it.
fn added_dimension(h: &mut Harness, before: &[u64]) -> Value {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(drawing.dimensions.len(), before.len() + 1, "one dimension was added");
    let id = drawing.dimensions.iter().map(|d| d.id).find(|id| !before.contains(id)).unwrap();
    h.app.run("drawing.dimension.inspect", json!({"dimension": solidcraft_engine::doc::ids::encode(id)})).unwrap()
}

/// With the Dimension tool in hand, the edge under the pointer is found before any click, to be
/// shaded as a sketch shades the curve under the pointer: a straight edge, a circle, nothing over
/// empty paper. It is the edge a click then picks, and it goes when the tool is put down.
#[test]
fn dimension_tool_shades_the_edge_under_the_pointer_before_the_click() {
    use crate::drawing_workspace::{
        dimension::picked_shapes,
        edge_pick::{Shape, hovered_shape},
    };
    let (mut h, _) = holed_plate_dimensioning();
    let hover = |h: &mut Harness, x: f32, y: f32| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        h.step(&json!({"move": [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0]})).unwrap();
        h.frames(2);
        hovered_shape(&h.app)
    };
    assert!(matches!(hover(&mut h, 125.0, 175.0), Some(Shape::Straight(_))), "the plate's bottom edge");
    assert!(picked_shapes(&h.app).is_empty(), "shaded, not picked");
    assert!(matches!(hover(&mut h, 143.0, 180.0), Some(Shape::Round(_))), "the hole's circle");
    assert_eq!(hover(&mut h, 128.0, 180.0), None, "empty paper inside the view");
    assert_eq!(hover(&mut h, 60.0, 60.0), None, "empty paper off the view");

    let shaded = hover(&mut h, 125.0, 175.0);
    click_paper(&mut h, 125.0, 175.0);
    assert_eq!(picked_shapes(&h.app).first().copied(), shaded, "a click picks the edge that was shaded");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert_eq!(hovered_shape(&h.app), None, "nothing stays shaded once the tool is down");
}

/// Two edges picked one after the other dimension the distance between them, as in a sketch: the
/// plate's bottom and top edges, parallel, read its 20 mm height, measured square to them
/// (vertical), with the line through the third click.
#[test]
fn dimension_tool_dimensions_between_two_parallel_edges() {
    let (mut h, _) = holed_plate_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.0, 175.0);
    click_paper(&mut h, 125.0, 185.0);
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Straight(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before.len(), "two picks place nothing yet");
    click_paper(&mut h, 100.0, 180.0);
    let read = added_dimension(&mut h, &before);
    assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "{read}");
    assert_eq!(read["record"]["kind"]["linear"]["direction"], "vertical", "{read}");
    assert!(picked_shapes(&h.app).is_empty(), "the tool starts again, as the sketch's does");
}

/// In a detail view, two parallel edges are measured from the ends inside its circle (#37054): one
/// of the plate's left end and one of its right end, each at 1:1 and cut through by the plate's
/// bottom and top edges, whose other ends lie 100 mm away. Both read the plate's 20 mm height.
#[test]
fn dimension_tool_measures_a_details_edges_from_the_ends_it_shows() {
    let (mut h, front) = plate_sheet();
    for (end, at) in [(115.0, 70.0), (165.0, 160.0)] {
        let boundary = json!({"circle": {"centre": [end, 180], "radius": 10}});
        let detail = json!({"parent": front, "boundary_mm": boundary, "scale": "1:1", "place": {"at": [at, 80]}});
        h.app.run("drawing.view.detail", detail).unwrap();
        settle(&mut h);
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
        h.frames(4);
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        // On the plate's side of its end, which is at the detail's middle.
        let x = if end < 140.0 { at + 6.0 } else { at - 6.0 };
        click_paper(&mut h, x, 70.0);
        click_paper(&mut h, x, 90.0);
        assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 2, "both edges are picked");
        click_paper(&mut h, if end < 140.0 { at - 5.0 } else { at + 5.0 }, 80.0);
        let read = added_dimension(&mut h, &before);
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "{read}");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
    }
}

/// Two edges that aren't parallel dimension the angle between them: the plate's bottom edge and its
/// left side, 90°.
#[test]
fn dimension_tool_dimensions_the_angle_between_two_edges() {
    let (mut h, _) = holed_plate_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.0, 175.0);
    click_paper(&mut h, 115.0, 179.0);
    click_paper(&mut h, 122.0, 181.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["angle"].is_object(), "{read}");
    assert!((number(&read["value"]) - 90.0).abs() < 1e-6, "{read}");
}

/// A sheet metal plate on A3 (#19754): rule T2 (2 mm, K-factor 0.5, inner radius 1 mm), 100 x 60
/// with a Ø10 cut-out at (30, 35) and a 20 mm flange bent up along y = 0, its flat pattern view at
/// 1:1 centred at (200, 150), with the drawing workspace open and the Dimension tool on. On paper the
/// flat's free edge is at y = 111.43, its bend line at y = 130.00 (the flat's own y + 128.57) and the
/// cut-out a circle of radius 5 about (180, 163.57).
fn flat_plate_dimensioning() -> Harness {
    flat_plate_with_holes(&[[30.0, 35.0]])
}

/// [`flat_plate_dimensioning`] with a Ø10 cut-out at each of `holes`.
fn flat_plate_with_holes(holes: &[[f64; 2]]) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    h.app.run("sheet.manage_rules", rule).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    for hole in holes {
        h.app.run("sketch.circle.center", json!({"center": hole, "radius": 5})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base", "body_name": "Plate"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20})).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    h.app.run("drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    h
}

/// On a flat pattern view the tool picks the flat's own lines (#19754): the flange's free edge and
/// its bend line give the distance between them, square across; the cut-out gives its Ø10.
#[test]
fn dimension_tool_dimensions_a_flat_pattern() {
    let mut h = flat_plate_dimensioning();
    let ids = |h: &Harness| -> Vec<u64> { h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect() };
    let before = ids(&h);
    click_paper(&mut h, 200.0, 111.43);
    click_paper(&mut h, 220.0, 130.0);
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Straight(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 270.0, 120.0);
    let read = added_dimension(&mut h, &before);
    let kind = &read["record"]["kind"]["flat_distance"];
    assert!(kind["a"]["edge"].is_object() && kind["b"]["bend"].is_object(), "{read}");
    assert!((number(&read["value"]) - 18.570796327).abs() < 1e-6, "{read}");
    let before = ids(&h);
    click_paper(&mut h, 185.0, 163.57);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Round(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 200.0, 180.0);
    let read = added_dimension(&mut h, &before);
    assert_eq!(read["text"], "⌀10.00", "{read}");
}

/// On a flat pattern view a length and the distance between two holes run the way the tool's card says
/// (#32740), as on any view: two holes 40 mm across and 10 mm up from each other with each of the card's
/// choices, and the flange's 100 mm free edge along 30 degrees. An angle that can't be read places nothing.
#[test]
fn a_flat_patterns_dimensions_run_the_way_the_tool_is_locked_to() {
    use crate::dim_view::DimensionOrientation::{Aligned, Auto, Horizontal, Vertical};
    use crate::drawing_workspace::dimension::{set_orientation, set_rotated};

    let mut h = flat_plate_with_holes(&[[30.0, 35.0], [70.0, 45.0]]);
    let (sin, cos) = cad_geom::det::sin_cos(30f64.to_radians());
    let holes: &[(f32, f32)] = &[(185.0, 163.57), (225.0, 173.57)];
    let edge: &[(f32, f32)] = &[(200.0, 111.43)];
    // Auto measures straight across while the text is between the holes. Past the second one it measures
    // level when the text is more above it than beside it, else upright. Each other choice has its text
    // where Auto would measure another way. No choice is Rotated by 30 degrees.
    let cases = [
        (Some(Auto), holes, (240.0, 215.0), "flat_distance", "horizontal", 40.0),
        (Some(Horizontal), holes, (250.0, 195.0), "flat_distance", "horizontal", 40.0),
        (Some(Vertical), holes, (240.0, 215.0), "flat_distance", "vertical", 10.0),
        (Some(Aligned), holes, (240.0, 215.0), "flat_distance", "aligned", 1700f64.sqrt()),
        (None, holes, (240.0, 215.0), "flat_distance", "along", 40.0 * cos + 10.0 * sin),
        (None, edge, (200.0, 100.0), "flat_length", "along", 100.0 * cos),
    ];
    for (choice, picks, text, kind, way, length) in cases {
        match choice {
            Some(orientation) => set_orientation(&mut h.app, orientation),
            None => set_rotated(&mut h.app, "30"),
        }
        let read = dimension_of(&mut h, picks, text);
        let direction = &read["record"]["kind"][kind]["direction"];
        match choice {
            Some(_) => assert_eq!(*direction, json!(way), "{read}"),
            None => assert!((number(&direction[way][0]) - cos).abs() < 1e-9, "{kind}: {read}"),
        }
        assert!((number(&read["value"]) - length).abs() < 1e-6, "{kind} {way}: {read}");
    }

    set_rotated(&mut h.app, "30 +");
    let before = dimension_ids(&h);
    for (x, y) in [holes[0], holes[1], (200.0, 200.0)] {
        click_paper(&mut h, x, y);
    }
    assert_eq!(dimension_ids(&h), before, "an angle that can't be read places nothing");
}

/// One round edge dimensions its size: the hole's rim, a whole circle, reads Ø12, its text where
/// the click placed it.
#[test]
fn dimension_tool_dimensions_a_holes_diameter() {
    let (mut h, _) = holed_plate_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 143.0, 180.0);
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Round(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 150.0, 192.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["radial"].is_object(), "{read}");
    assert_eq!(read["text"], "⌀12.00", "{read}");
}

/// A 30×20×10 box whose front and left top edges are filleted 2 mm, so that the fillets meet at
/// the front left corner, in a 1:1 front view centred at (140, 180), with the drawing workspace
/// open; and its sheet. The view puts model (x, z) on paper at (125 + x, 175 + z). Where the
/// fillets meet, the curve's point (0.586, 0.586, 9.414) is on paper at (125.586, 184.414).
fn fillets_meeting_at_a_corner() -> (Harness, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[15, 0, 10], [0, 10, 10]], "radius": 2, "tangent_chain": false})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    (h, sheet)
}

/// #25975: the curve where two corner fillets meet is a spline in the model, drawn as many short
/// lines. Seen along the left fillet's axis, as the front view sees it, those lines lie on that
/// fillet's circle, centre (2, 8) in the model and (127, 183) on paper. The tool picks the curve
/// as round, and places the radius the engine measures for it. In the model the curve is no
/// circle, but the view reads one, so it has that circle's centre to measure from (#35510): with
/// the box's bottom edge, at z = 0 and on paper at y = 175, it makes the distance across, 8.
#[test]
fn dimension_tool_dimensions_the_radius_where_two_fillets_meet() {
    let (mut h, sheet) = fillets_meeting_at_a_corner();
    let line = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [125.586, 184.414], "band_mm": 0.3})).unwrap();
    assert_eq!(line["line"]["source"]["kind"], "edge", "{line}");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.586, 184.414);
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    let picked = picked_shapes(&h.app);
    assert!(matches!(picked[..], [Shape::Round(c)] if c.dist(Vec2::new(127.0, 183.0)) < 1e-3), "{picked:?}");
    click_paper(&mut h, 140.0, 175.0);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Round(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 115.0, 179.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["linear"].is_object(), "{read}");
    assert!((number(&read["value"]) - 8.0).abs() < 1e-3, "{read}");

    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.586, 184.414);
    assert_eq!(picked_shapes(&h.app), picked);
    click_paper(&mut h, 115.0, 195.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["radial"].is_object(), "{read}");
    assert_eq!(read["text"], "R2.00", "{read}");
}

/// #22308's edge, picked with the tool: where a countersink meets its bore, the kernel holds the
/// edge as a spline too, one closed edge (#14424), drawn from above as short lines on the bore's
/// circle. The tool picks it as round, about the hole's centre, and places the diameter the engine
/// measures for a whole circle. The edge is a circle in the model too, so its centre also
/// measures to another edge: 15 to the box's left edge. A 60×40×10 box with a Ø4.5 hole
/// countersunk Ø9 at (15, 20), in a 1:1 top view centred at (140, 180): the hole's centre is on
/// paper at (125, 180), the points 45° and 225° round its Ø4.5 circle at (126.591, 181.591) and
/// (123.409, 178.409), and the box's left edge at x = 110.
#[test]
fn dimension_tool_dimensions_where_a_countersink_meets_its_bore() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Box"})).unwrap();
    let hole = json!({"position": [15, 20, 10], "diameter": 4.5, "type": "countersink", "cs_diameter": 9, "cs_angle": 90});
    h.app.run("solid.hole", hole).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 126.591, 181.591);
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    let picked = picked_shapes(&h.app);
    assert!(matches!(picked[..], [Shape::Round(c)] if c.dist(Vec2::new(125.0, 180.0)) < 1e-3), "{picked:?}");
    click_paper(&mut h, 135.0, 190.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["radial"].is_object(), "{read}");
    assert_eq!(read["text"], "⌀4.50", "{read}");

    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 123.409, 178.409);
    click_paper(&mut h, 110.0, 170.0);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Round(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 118.0, 210.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["linear"].is_object(), "{read}");
    assert!((number(&read["value"]) - 15.0).abs() < 1e-6, "{read}");
}

/// #26625, from #25975: the end of a variable fillet, seen face on. An 80×40×30 box whose top front
/// edge is filleted 5 at the left end, 5 halfway and 3 at the right end, in a 1:1 right view centred
/// at (140, 180), puts model (y, z) on paper at (120 + y, 165 + z). The R3 end is drawn as short
/// lines that keep to its ball's circle, centre (3, 27), only within 0.00064, so the stroke is no
/// circle on paper and the pointer shades it as a curve. The engine measures its radius all the
/// same, so a click picks it as round, about that centre, and places R3.00.
#[test]
fn dimension_tool_dimensions_the_end_of_a_variable_fillet() {
    use crate::drawing_workspace::{
        dimension::picked_shapes,
        edge_pick::{Shape, hovered_shape},
    };
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let fillet =
        json!({"edges": [[40, 0, 30]], "type": "variable", "radius": 5, "mid": [[0.5, 5]], "radius2": 3, "start": [0, 0, 30], "body": "Box"});
    h.app.run("solid.fillet", fillet).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "right", "scale": "1:1", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    // The middle of the R3 end: (3 - 3 / sqrt 2, 27 + 3 / sqrt 2) in the model.
    let (x, y) = (120.0_f32 + 3.0 - 2.12132, 165.0_f32 + 27.0 + 2.12132);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    h.step(&json!({"move": [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0]})).unwrap();
    h.frames(2);
    assert_eq!(hovered_shape(&h.app), Some(Shape::Other), "no circle on paper");
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, x, y);
    let picked = picked_shapes(&h.app);
    assert!(matches!(picked[..], [Shape::Round(c)] if c.dist(Vec2::new(123.0, 192.0)) < 0.01), "{picked:?}");
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before.len(), "the engine was asked, nothing added");
    click_paper(&mut h, 105.0, 210.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["radial"].is_object(), "{read}");
    assert_eq!(read["text"], "R3.00", "{read}");
}

/// #21034: in an isometric view the same curve is no circle on paper, and the engine measures
/// neither a length nor a size for it. The tool says so and picks nothing, rather than sending a
/// dimension the engine refuses. The curve is found there as the stroke drawn for the edge the
/// front view draws at (125.586, 184.414).
#[test]
fn dimension_tool_refuses_a_curve_it_cannot_dimension_with_a_reason() {
    let (mut h, sheet) = fillets_meeting_at_a_corner();
    let line = |h: &mut Harness, p: Vec2| h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [p.x, p.y], "band_mm": 0.01})).unwrap();
    let source = line(&mut h, Vec2::new(125.586, 184.414))["line"]["source"].clone();
    assert_eq!(source["kind"], "edge", "{source}");
    let iso = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:1", "position_mm": [300, 180]})).unwrap()["view"]
        .clone();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let shown = solidcraft_engine::drawing_scene::as_shown(&mut h.app.session, &drawing, drawing.sheets[0].id).unwrap();
    let middles: Vec<Vec2> = shown
        .scene
        .groups
        .iter()
        .flat_map(|g| &g.items)
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => match path.get(path.len() / 2) {
                Some(Seg2::Line { a, .. }) => Some(*a),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let at = middles
        .into_iter()
        .find(|p| {
            let hit = line(&mut h, *p);
            hit["line"]["view"] == iso && hit["line"]["source"] == source
        })
        .expect("the isometric view draws the curve");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before = h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    click_paper(&mut h, at.x as f32, at.y as f32);
    use crate::drawing_workspace::dimension::picked_shapes;
    assert!(picked_shapes(&h.app).is_empty(), "{:?}", picked_shapes(&h.app));
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(status.contains("can't be dimensioned"), "{status}");
    click_paper(&mut h, 100.0, 180.0);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before, "nothing is placed");
}

/// #33120: a circle the view shows as an ellipse (a tilted circle's edge) is a pick the Dimension tool
/// takes, and pairs by its centre with a straight edge. A 60 x 40 x 10 block from the origin with a
/// Ø16 boss on it centred at (30, 20): the isometric view draws the boss's top rim as an ellipse.
/// Its centre is the block's centre in plan. An isometric view is an orthographic one whose screen
/// axis runs along (x - y) / sqrt 2 or (x + y) / sqrt 2, and square to it the block's vertical
/// edges stand upright; the extreme ones are at the block's corners, which are 50 / sqrt 2 =
/// 35.36 from the centre either way (x - y runs -40 to 60 about the centre's 10, x + y runs 0 to
/// 100 about 50). So a linear dimension from the leftmost vertical edge to the ellipse's centre,
/// measured across the edge (horizontally), reads 35.36.
#[test]
fn dimension_tool_pairs_a_tilted_circle_by_its_centre_with_a_straight_edge() {
    use crate::drawing_workspace::dimension::{RoundEnd, picked_shapes, set_round_end};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 8, "height": 20, "base": [30, 20, 10], "axis": "Z", "operation": "join"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let view = json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:1", "position_mm": [200, 150]});
    let iso = h.app.run("drawing.view.base", view).unwrap()["view"].clone();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let shown = solidcraft_engine::drawing_scene::as_shown(&mut h.app.session, &drawing, drawing.sheets[0].id).unwrap();
    // Each stroke the view draws as an edge: a point on it, where it starts and ends, and its middle.
    let mut edges: Vec<(Vec2, Vec2, Vec2)> = Vec::new();
    for item in shown.scene.groups.iter().flat_map(|g| &g.items) {
        let Item::Stroke { path, .. } = item else { continue };
        let (Some(first), Some(last)) = (path.first(), path.last()) else { continue };
        let at = path[path.len() / 2].point_at(0.5);
        let hit = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [at.x, at.y], "band_mm": 0.01})).unwrap();
        if hit["line"]["view"] == iso && hit["line"]["source"]["kind"] == "edge" {
            edges.push((at, first.point_at(0.0), last.point_at(1.0)));
        }
    }
    // The boss's top rim: the highest stroke that closes on itself.
    let closed = edges.iter().filter(|(_, a, b)| a.dist(*b) < 1e-6);
    let rim = closed.max_by(|p, q| p.0.y.total_cmp(&q.0.y)).expect("the view draws the boss's rim as a closed curve").0;
    // The block's leftmost vertical edge.
    let upright = edges.iter().filter(|(_, a, b)| (a.x - b.x).abs() < 1e-6 && a.dist(*b) > 1.0);
    let edge = upright.min_by(|p, q| p.0.x.total_cmp(&q.0.x)).expect("the view draws the block's vertical edges").0;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, edge.x as f32, edge.y as f32);
    click_paper(&mut h, rim.x as f32, rim.y as f32);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(picked_shapes(&h.app).len(), 2, "the ellipse is picked as a second edge: {status}");
    assert!(!set_round_end(&mut h.app, RoundEnd::Near), "an ellipse has no near or far side to choose");
    click_paper(&mut h, 100.0, 150.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["linear"].is_object(), "{read}");
    assert_eq!(read["text"], format!("{:.2}", 50.0 / 2f64.sqrt()), "{read}");
}

/// #33120: two circles the view shows as ellipses, one straight above the other in the model, pair by
/// their centres. Ø16 cylinders 10 tall stand on the same axis, one on the ground and one 30 up,
/// in an isometric view that draws the model's vertical upright and foreshortened by sqrt(2/3). The
/// lower one's top rim (z = 10) is drawn closed, the upper one's bottom rim (z = 30) as an arc, its
/// far half hidden behind the body. The arc has no centre on paper that the tool reads, so it is
/// picked as `Shape::Ellipse(None)` (asserted: a centre guessed from three points of the arc would
/// make it `Some`), and the pair measures aligned, 20 sqrt(2/3) = 16.33 between the centres. The
/// text's placement alone does not tell the two apart, so the picked shape is what guards this.
/// A rim alone measures nothing, and the status bar asks for a second pick rather than the
/// engine's refusal.
#[test]
fn dimension_tool_pairs_two_tilted_circles_by_their_centres() {
    use crate::drawing_workspace::dimension::picked_shapes;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.cylinder", json!({"radius": 8, "height": 10, "base": [30, 20, 0], "axis": "Z", "body_name": "Low"})).unwrap();
    let high = json!({"radius": 8, "height": 10, "base": [30, 20, 30], "axis": "Z", "body_name": "High", "operation": "new"});
    h.app.run("solid.cylinder", high).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let view = json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:1", "position_mm": [200, 150]});
    let iso = h.app.run("drawing.view.base", view).unwrap()["view"].clone();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let shown = solidcraft_engine::drawing_scene::as_shown(&mut h.app.session, &drawing, drawing.sheets[0].id).unwrap();
    // Each stroke the view draws as an edge: a point in its middle, where it starts and ends.
    let mut edges: Vec<(Vec2, Vec2, Vec2)> = Vec::new();
    for item in shown.scene.groups.iter().flat_map(|g| &g.items) {
        let Item::Stroke { path, .. } = item else { continue };
        let (Some(first), Some(last)) = (path.first(), path.last()) else { continue };
        let at = path[path.len() / 2].point_at(0.5);
        let hit = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [at.x, at.y], "band_mm": 0.01})).unwrap();
        if hit["line"]["view"] == iso && hit["line"]["source"]["kind"] == "edge" {
            edges.push((at, first.point_at(0.0), last.point_at(1.0)));
        }
    }
    // The lower body's top rim: the lowest stroke on paper that closes on itself.
    let closed = edges.iter().filter(|(_, a, b)| a.dist(*b) < 1e-6);
    let low_top = closed.min_by(|p, q| p.0.y.total_cmp(&q.0.y)).expect("the view draws a rim as a closed curve").0;
    // The upper body's bottom rim: the highest arc, which is no line and does not close.
    let arcs = edges.iter().filter(|(_, a, b)| a.dist(*b) > 1.0 && (a.x - b.x).abs() > 1e-6);
    let high_bottom = arcs.max_by(|p, q| p.0.y.total_cmp(&q.0.y)).expect("the view draws a rim as an arc").0;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    // One rim alone: taken, with a hint, and nothing is placed.
    click_paper(&mut h, low_top.x as f32, low_top.y as f32);
    assert!(matches!(picked_shapes(&h.app)[..], [crate::drawing_workspace::edge_pick::Shape::Ellipse(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 100.0, 150.0);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(status.contains("Pick a second line"), "{status}");
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before.len(), "nothing is placed");
    click_paper(&mut h, high_bottom.x as f32, high_bottom.y as f32);
    assert_eq!(picked_shapes(&h.app).len(), 2, "the second rim is picked: {:?}", h.app.status);
    let shapes = picked_shapes(&h.app);
    assert!(matches!(shapes[0], crate::drawing_workspace::edge_pick::Shape::Ellipse(Some(_))), "a closed rim reads a centre: {shapes:?}");
    assert!(matches!(shapes[1], crate::drawing_workspace::edge_pick::Shape::Ellipse(None)), "an arc of a rim reads none: {shapes:?}");
    click_paper(&mut h, 100.0, 150.0);
    let read = added_dimension(&mut h, &before);
    assert_eq!(read["text"], format!("{:.2}", 20.0 * (2.0f64 / 3.0).sqrt()), "{read}");
}

/// A Ø12 rod 100 long along X, seen side on in a 1:2 front view centred at (140, 180) on A3: on paper
/// its two outline lines (silhouettes, not edges) run from x = 115 to 165 at y = 177 and 183, and its
/// ends, circles seen edge on, are the edges x = 115 and x = 165. The Dimension tool is on.
fn rod_dimensioning() -> Harness {
    side_on_dimensioning(
        &[("solid.cylinder", json!({"radius": 6, "height": 100, "base": [0, 0, 0], "axis": "X", "body_name": "Rod"}))],
        &[(140.0, 177.0), (140.0, 183.0)],
    )
}

/// The part `make` builds, seen in a 1:2 front view centred at (140, 180) on A3, with the
/// Dimension tool on; `outlines` are points in paper mm where an outline line (a silhouette, not an
/// edge) must be drawn.
fn side_on_dimensioning(make: &[(&str, Value)], outlines: &[(f64, f64)]) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    for (command, params) in make {
        h.app.run(command, params.clone()).unwrap();
    }
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    for &(x, y) in outlines {
        let line = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [x, y], "band_mm": 0.5})).unwrap();
        assert_eq!(line["line"]["source"]["kind"], "silhouette", "an outline line at ({x}, {y}): {line}");
    }
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    h
}

/// A cylinder seen side on is dimensioned by its outline, as on paper (ISO 129-1): the outline line
/// under the pointer is shaded, a click picks it, and the next click places the rod's Ø12 there.
#[test]
fn dimension_tool_dimensions_a_cylinders_diameter_from_one_outline() {
    use crate::drawing_workspace::{
        dimension::picked_shapes,
        edge_pick::{Shape, hovered_shape},
    };
    let mut h = rod_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    h.step(&json!({"move": [paper.left() + paper.width() * 140.0 / 420.0, paper.bottom() - paper.height() * 183.0 / 297.0]})).unwrap();
    h.frames(2);
    assert!(matches!(hovered_shape(&h.app), Some(Shape::Straight(_))), "the outline line is shaded: {:?}", hovered_shape(&h.app));
    click_paper(&mut h, 140.0, 183.0);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    // Past the rod's left end: the engine draws a Ø between outlines beyond their ends.
    click_paper(&mut h, 100.0, 180.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["cylinder"].is_object(), "{read}");
    assert_eq!(read["text"], "⌀12.00", "{read}");
}

/// A cone seen side on is dimensioned by its outline too: one of its outline lines, or both, gives
/// its included angle, never "isn't a cylinder" (#24658). A tapered cone r6 to r3 over 100 is
/// 2·atan(3/100) = 3.44°, a pointed one r10 over 60 is 2·atan(10/60) = 18.92°.
#[test]
fn dimension_tool_dimensions_a_cones_angle_from_its_outlines() {
    use crate::drawing_workspace::dimension::refusal;
    let tapered = json!({"radius": 6, "top_radius": 3, "height": 100, "base": [0, 0, 0], "axis": "X", "body_name": "Cone", "operation": "new"});
    let pointed = json!({"radius": 10, "top_radius": 0, "height": 60, "base": [0, 0, 0], "axis": "X", "body_name": "Cone", "operation": "new"});
    for (cone, outlines, text) in [(tapered, [(140.0, 182.25), (140.0, 177.75)], "3.44°"), (pointed, [(140.0, 182.5), (140.0, 177.5)], "18.92°")] {
        for picks in [&outlines[..1], &outlines[..]] {
            let mut h = side_on_dimensioning(&[("solid.cone", cone.clone())], &outlines);
            let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
            for &(x, y) in picks {
                click_paper(&mut h, x as f32, y as f32);
            }
            assert_eq!(refusal(&h.app), None, "{} outline(s) of {cone}", picks.len());
            click_paper(&mut h, 100.0, 180.0);
            let read = added_dimension(&mut h, &before);
            assert!(read["record"]["kind"]["cone"].is_object(), "{read}");
            assert_eq!(read["text"], text, "{read}");
        }
    }
}

/// One outline line of a cone with the dimension placed beside it, not past its end, still gives
/// the cone's included angle: the length a cylinder's line gives there (#23177) is not a cone's.
/// The tapered cone's upper outline runs from x = 115 to 165 at y = 182.25 on paper.
#[test]
fn dimension_tool_gives_a_cones_angle_beside_its_outline() {
    let tapered = json!({"radius": 6, "top_radius": 3, "height": 100, "base": [0, 0, 0], "axis": "X", "body_name": "Cone", "operation": "new"});
    let mut h = side_on_dimensioning(&[("solid.cone", tapered)], &[(140.0, 182.25)]);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 140.0, 182.25);
    click_paper(&mut h, 140.0, 195.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["cone"].is_object(), "{read}");
    assert_eq!(read["text"], "3.44°", "{read}");
}

/// The first point along `from` + k·`step` (k = 0..`steps`) where the sheet draws a line `is`
/// accepts, in paper mm.
fn first_line(h: &mut Harness, from: (f64, f64), step: (f64, f64), steps: usize, is: impl Fn(&Value) -> bool) -> (f32, f32) {
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    (0..=steps)
        .map(|k| (from.0 + k as f64 * step.0, from.1 + k as f64 * step.1))
        .find(|&(x, y)| {
            let line = h.app.run("drawing.scene.line", json!({"sheet": sheet, "point_mm": [x, y], "band_mm": 0.1}));
            line.is_ok_and(|l| is(&l["line"]["source"]))
        })
        .map(|(x, y)| (x as f32, y as f32))
        .unwrap_or_else(|| panic!("no line from {from:?} along {step:?}"))
}

/// A block with rounded vertical corners left of a torus, seen side on: the block's top edge, the
/// outline of its left corner (a quarter round) and the torus's top outline, on paper.
fn block_and_torus() -> (Harness, (f32, f32), (f32, f32), (f32, f32)) {
    let block = json!({"length": 20, "width": 10, "height": 10, "corner": [-100, -5, -5], "body_name": "Block"});
    let corners = json!({"edges": [[-100, -5, 0], [-80, -5, 0], [-100, 5, 0], [-80, 5, 0]], "radius": 3});
    let ring = json!({"major": 30, "minor": 8, "operation": "new", "body_name": "Ring"});
    let mut h = side_on_dimensioning(&[("solid.box", block), ("solid.fillet", corners), ("solid.torus", ring)], &[]);
    let silhouette = |s: &Value| s["kind"] == "silhouette";
    let edge = |s: &Value| s["kind"] == "edge";
    // The block's middle is x = -90, which the view puts at 140 + (-90 - (-31)) / 2 = 110.5.
    let top = first_line(&mut h, (110.5, 190.0), (0.0, -0.05), 300, edge);
    let corner = first_line(&mut h, (95.0, 180.0), (0.05, 0.0), 600, silhouette);
    let ring_top = first_line(&mut h, (155.5, 195.0), (0.0, -0.05), 400, silhouette);
    (h, top, corner, ring_top)
}

/// One outline of a torus reads the radius of its tube (#32589): a click on it picks it, as a
/// sphere's, and the next click places R8 for the ring with a tube of radius 8, seen square to its
/// axis. No second line pairs with it: after an edge, or after a rounded corner's outline, the
/// click on it is refused with the reason, the first pick stays, nothing is placed, and with an
/// edge first the next click places the edge's length. Before, the outline was refused alone too,
/// as having no size (#24658).
#[test]
fn dimension_tool_reads_a_torus_outline_as_its_tube_radius() {
    use crate::drawing_workspace::dimension::picked_shapes;
    let refused = || Some(tr!("ui.drawing_dimension_tool.measures_nothing").to_owned());
    let dims = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    let ids = |h: &Harness| -> Vec<u64> { h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect() };
    // Alone.
    let (mut h, _, _, ring_top) = block_and_torus();
    let before = ids(&h);
    click_paper(&mut h, ring_top.0, ring_top.1);
    assert_eq!(picked_shapes(&h.app).len(), 1, "the outline is picked");
    click_paper(&mut h, ring_top.0, ring_top.1 + 12.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["torus"].is_object(), "the next click places the tube's radius: {read}");
    assert!((read["value"].as_f64().unwrap() - 8.0).abs() < 1e-9, "{read}");
    // After an edge.
    let (mut h, top, _, ring_top) = block_and_torus();
    let before = dims(&h);
    click_paper(&mut h, top.0, top.1);
    click_paper(&mut h, ring_top.0, ring_top.1);
    assert_eq!(picked_shapes(&h.app).len(), 1, "the edge stays picked");
    assert_eq!(dims(&h), before, "the torus click places nothing");
    assert_eq!(h.app.status.as_ref().map(|s| s.0.clone()), refused());
    let before = ids(&h);
    click_paper(&mut h, top.0, top.1 + 12.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["length"].is_object(), "the next click places the edge's length: {read}");
    // After a rounded corner's outline.
    let (mut h, _, corner, ring_top) = block_and_torus();
    let before = dims(&h);
    click_paper(&mut h, corner.0, corner.1);
    assert_eq!(picked_shapes(&h.app).len(), 1, "the corner's outline is picked");
    click_paper(&mut h, ring_top.0, ring_top.1);
    assert_eq!(picked_shapes(&h.app).len(), 1);
    assert_eq!(dims(&h), before);
}

/// The drawing of the part `make` builds, seen from above in a 1:1 view centred at (140, 180) on A3 and
/// changed by `then` (turned, broken), with the Dimension tool on; and the view.
fn top_view_dimensioning(make: &[(&str, Value)], then: Option<(&str, Value)>) -> (Harness, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    for (command, params) in make {
        h.app.run(command, params.clone()).unwrap();
    }
    h.app.run("drawing.create", json!({})).unwrap();
    let view = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [140, 180]})).unwrap();
    let view = view["view"].as_str().unwrap().to_owned();
    if let Some((command, mut params)) = then {
        params["view"] = json!(view);
        h.app.run(command, params).unwrap();
    }
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    (h, view)
}

/// A plate `length` along x and `W` (20) wide with its top edge on the +y side filleted 2 mm, so that
/// side of it seen from above is the fillet's outline with no edge drawn under it, and a 6 mm hole.
fn filleted_plate(length: f64) -> Vec<(&'static str, Value)> {
    vec![
        ("parameters.change", json!({"name": "W", "expression": "20 mm"})),
        ("solid.box", json!({"length": length, "width": "W", "height": 8, "corner": [0, -10, 0], "body_name": "Plate"})),
        ("solid.fillet", json!({"edges": [[length / 2.0, 10, 8]], "radius": 2, "tangent_chain": false})),
        ("solid.hole", json!({"position": [15, 0, 8], "direction": [0, 0, -1], "diameter": 6})),
    ]
}

/// The plate's four lines on paper in its top view: the fillet's outline, the edge across from it, the
/// left end and the hole's rim.
struct PlateLines {
    outline: (f32, f32),
    edge: (f32, f32),
    end: (f32, f32),
    hole: (f32, f32),
}

fn plate_lines(h: &mut Harness) -> PlateLines {
    let silhouette = |s: &Value| s["kind"] == "silhouette";
    let edge = |s: &Value| s["kind"] == "edge";
    PlateLines {
        // The 40 long plate spans x 120 to 160 and y 170 to 190 on paper, its hole about (135, 180).
        outline: first_line(h, (150.0, 186.0), (0.0, 0.05), 200, silhouette),
        edge: first_line(h, (150.0, 174.0), (0.0, -0.05), 200, edge),
        end: first_line(h, (126.0, 176.0), (-0.05, 0.0), 200, edge),
        hole: first_line(h, (135.0, 180.0), (0.05, 0.0), 100, edge),
    }
}

fn dimension_ids(h: &Harness) -> Vec<u64> {
    h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect()
}

/// Clicks `picks`, then `place`, and reads the dimension added.
fn dimension_of(h: &mut Harness, picks: &[(f32, f32)], place: (f32, f32)) -> Value {
    let before = dimension_ids(h);
    for &(x, y) in picks {
        click_paper(h, x, y);
    }
    click_paper(h, place.0, place.1);
    assert_eq!(dimension_ids(h).len(), before.len() + 1, "no dimension placed: {:?}", status(h));
    added_dimension(h, &before)
}

/// #33716: a filleted round end seen along its axis draws the fillet's torus outline and no edge
/// under it, and the torus shows its radius only side on. The click takes the rim the outline traces,
/// so the arc reads Ø20, and it pairs with the far end by the rim's centre.
#[test]
fn dimension_tool_takes_the_rim_a_torus_outline_traces_seen_from_above() {
    let tongue = [
        ("solid.box", json!({"length": 30, "width": 20, "height": 8, "corner": [0, -10, 0], "body_name": "Tongue"})),
        ("solid.cylinder", json!({"radius": 10, "height": 8, "base": [0, 0, 0], "operation": "join", "targets": ["Tongue"]})),
        ("solid.fillet", json!({"edges": [[-10, 0, 8], [-10, 0, 0]], "radius": 2})),
    ];
    let outline = |h: &mut Harness| first_line(h, (116.0, 180.0), (0.05, 0.0), 200, |s| s["kind"] == "silhouette");
    let (mut h, _) = top_view_dimensioning(&tongue, None);
    let arc = outline(&mut h);
    let read = dimension_of(&mut h, &[arc], (105.0, 200.0));
    assert!(read["record"]["kind"]["radial"].is_object(), "{read}");
    assert_eq!(read["text"], "⌀20.00", "{read}");
    // Then the straight end: the distance from the rim's centre, 30.
    let (mut h, _) = top_view_dimensioning(&tongue, None);
    let arc = outline(&mut h);
    let end = first_line(&mut h, (164.0, 185.0), (-0.05, 0.0), 200, |s| s["kind"] == "edge");
    let read = dimension_of(&mut h, &[arc, end], (140.0, 210.0));
    assert!((number(&read["value"]) - 30.0).abs() < 1e-6, "{read}");
}

/// A fillet's outline picked with an edge or a hole is measured as the edge it traces: the distance to
/// the parallel edge (20), the angle with the end (90°) and the line to the hole's centre (10), in
/// either order. A dimension saved on that tangent edge, which no view draws, follows a rebuild.
#[test]
fn dimension_tool_pairs_a_fillets_outline_as_the_edge_it_traces() {
    for first in [true, false] {
        let pair = |a, b| if first { [a, b] } else { [b, a] };
        let (mut h, _) = top_view_dimensioning(&filleted_plate(40.0), None);
        let at = plate_lines(&mut h);
        let read = dimension_of(&mut h, &pair(at.outline, at.edge), (170.0, 180.0));
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "outline first: {first}: {read}");
        let (mut h, _) = top_view_dimensioning(&filleted_plate(40.0), None);
        let at = plate_lines(&mut h);
        let read = dimension_of(&mut h, &pair(at.outline, at.end), (126.0, 184.0));
        assert!((number(&read["value"]) - 90.0).abs() < 1e-6, "outline first: {first}: {read}");
        let (mut h, _) = top_view_dimensioning(&filleted_plate(40.0), None);
        let at = plate_lines(&mut h);
        let read = dimension_of(&mut h, &pair(at.outline, at.hole), (110.0, 186.0));
        assert!((number(&read["value"]) - 10.0).abs() < 1e-6, "outline first: {first}: {read}");
        // The plate grows to 30 wide about its -y side: the hole's centre is then 20 from the outline.
        let dimension = solidcraft_engine::doc::ids::encode(*dimension_ids(&h).last().unwrap());
        h.app.run("parameters.change", json!({"name": "W", "expression": "30 mm"})).unwrap();
        settle(&mut h);
        let read = h.app.run("drawing.dimension.inspect", json!({"dimension": dimension})).unwrap();
        assert_eq!(read["status"], "ok", "{read}");
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "{read}");
    }
}

/// Where the view is turned, broken or a detail, the outline still traces its edge.
#[test]
fn dimension_tool_finds_the_traced_edge_in_turned_broken_and_detail_views() {
    use cad_geom::det::DetMath;
    for turn in [30.0_f64, 90.0] {
        let (mut h, _) = top_view_dimensioning(&filleted_plate(40.0), Some(("drawing.view.edit", json!({"set": {"rotation": turn}}))));
        let (sin, cos) = turn.to_radians().det_sin_cos();
        // A point by its place from the view's centre on the view's own axes.
        let at = |x: f64, y: f64| ((140.0 + cos * x - sin * y) as f32, (180.0 + sin * x + cos * y) as f32);
        let read = dimension_of(&mut h, &[at(10.0, 10.0), at(10.0, -10.0)], at(30.0, 0.0));
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "turned {turn}: {read}");
    }
    // 200 long, its middle broken out: the outline past the break is the same edge.
    let bands = json!({"angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": 60, "end": 140, "gap_mm": 5}]});
    let (mut h, _) = top_view_dimensioning(&filleted_plate(200.0), Some(("drawing.view.break", bands)));
    // The plate is shortened by 75 on paper: x 0 to 200 is drawn from 40 to 165.
    let silhouette = |s: &Value| s["kind"] == "silhouette";
    let edge = |s: &Value| s["kind"] == "edge";
    let outline = first_line(&mut h, (150.0, 186.0), (0.0, 0.05), 200, silhouette);
    let across = first_line(&mut h, (150.0, 174.0), (0.0, -0.05), 200, edge);
    let read = dimension_of(&mut h, &[outline, across], (185.0, 180.0));
    assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "broken: {read}");
    // A detail of the plate's left end at 3:1.
    let (mut h, top) = top_view_dimensioning(&filleted_plate(40.0), None);
    let boundary = json!({"circle": {"centre": [2, 9], "radius": 8}});
    let detail = h.app.run("drawing.view.detail", json!({"parent": top, "boundary": boundary, "scale": "3:1", "place": {"at": [250, 120]}})).unwrap();
    settle(&mut h);
    assert!(detail["view"].is_string(), "{detail}");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let outline = first_line(&mut h, (255.0, 118.0), (0.0, 0.05), 800, silhouette);
    let end = first_line(&mut h, (250.0, 118.0), (-0.05, 0.0), 800, edge);
    let read = dimension_of(&mut h, &[outline, end], (end.0 + 6.0, outline.1 - 6.0));
    assert!((number(&read["value"]) - 90.0).abs() < 1e-6, "detail: {read}");
}

/// A cone's outline picked after an edge makes no dimension with it: the second pick is refused
/// with the reason, and the edge stays picked. A sphere's outline after a straight edge is taken
/// (#35223): the dimension runs from the flat face beside the edge to the sphere's far side. Part
/// of a cone (cut along its axis, one outline left) is refused by the engine as not a whole cone.
#[test]
fn dimension_tool_takes_a_sphere_outline_after_an_edge_but_refuses_a_cone_and_part_of_one() {
    use crate::drawing_workspace::dimension::{picked_shapes, refusal};
    let cone =
        ("solid.cone", json!({"radius": 6, "top_radius": 3, "height": 100, "base": [0, 0, 0], "axis": "X", "body_name": "Cone", "operation": "new"}));
    // The cone's large end is the edge at x = 115, its upper outline at y = 182.25.
    let mut h = side_on_dimensioning(std::slice::from_ref(&cone), &[(140.0, 182.25)]);
    click_paper(&mut h, 115.0, 180.0);
    click_paper(&mut h, 140.0, 182.25);
    assert_eq!(picked_shapes(&h.app).len(), 1, "the edge stays picked, the cone's outline is refused");
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some(tr!("ui.drawing_dimension_tool.measures_nothing")));
    assert_eq!(refusal(&h.app), None);
    // A sphere right of a block: the first edge from the left (the block's left end), then the
    // first outline from the right (the sphere's right side).
    let block = ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-40, -5, -5], "body_name": "Block"}));
    let ball = ("solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "new", "body_name": "Ball"}));
    let mut h = side_on_dimensioning(&[block, ball], &[]);
    let edge = first_line(&mut h, (100.0, 180.0), (0.05, 0.0), 600, |s| s["kind"] == "edge");
    let outline = first_line(&mut h, (150.0, 180.0), (-0.05, 0.0), 600, |s| s["kind"] == "silhouette");
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, edge.0, edge.1);
    click_paper(&mut h, outline.0, outline.1);
    let status = h.app.status.as_ref().map(|s| s.0.clone());
    assert_eq!(picked_shapes(&h.app).len(), 2, "the sphere's outline is taken after the edge: {status:?}");
    click_paper(&mut h, 140.0, 200.0);
    assert_eq!(refusal(&h.app), None);
    // The block's left face is at x = -40 and the ball of radius 10 at x = 0 reaches x = 10.
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["faces"].is_object(), "{read}");
    assert!((read["value"].as_f64().unwrap() - 50.0).abs() < 1e-9, "{read}");
    // Half a cone: cut along its axis, its upper outline left.
    let cut = ("solid.box", json!({"corner": [-5, -10, -10], "length": 110, "width": 20, "height": 10, "operation": "cut"}));
    let mut h = side_on_dimensioning(&[cone, cut], &[(140.0, 180.75)]);
    click_paper(&mut h, 140.0, 180.75);
    let why = refusal(&h.app).map(str::to_owned).unwrap_or_default();
    assert!(why.contains("isn't a whole cone in this view"), "{why}");
}

/// A sphere seen in a view is dimensioned by its outline: a whole ball's gives SØ20, the dome on the
/// end of a Ø16 rod (part of a sphere of radius 10) SR10 (#24658). Its text goes where the click
/// that places it is, wherever that is round the outline.
#[test]
fn dimension_tool_dimensions_a_sphere_from_its_outline() {
    use crate::drawing_workspace::dimension::refusal;
    let ball = [("solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "new", "body_name": "Ball"}))];
    // The rod runs x 0 to 30 and the ball x -10 to 10, so the view centres x = 10 at 140: the dome's
    // far left is at x = 140 + (-10 - 10) / 2 = 130 on paper.
    let dome = [
        ("solid.cylinder", json!({"radius": 8, "height": 30, "base": [0, 0, 0], "axis": "X", "operation": "new", "body_name": "Rod"})),
        ("solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "operation": "join", "targets": ["Rod"]})),
    ];
    for (whole_or_part, make, outline, text) in
        [("a whole ball", &ball[..], (135.0, 180.0), "S⌀20.00"), ("a dome", &dome[..], (130.0, 180.0), "SR10.00")]
    {
        for place in [(100.0f32, 200.0f32), (110.0, 160.0), (140.0, 215.0)] {
            let mut h = side_on_dimensioning(make, &[outline]);
            let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
            click_paper(&mut h, outline.0 as f32, outline.1 as f32);
            assert_eq!(refusal(&h.app), None, "{whole_or_part}");
            click_paper(&mut h, place.0, place.1);
            let read = added_dimension(&mut h, &before);
            assert!(read["record"]["kind"]["sphere"].is_object(), "{whole_or_part}: {read}");
            assert_eq!(read["text"], text, "{whole_or_part}: {read}");
            // The text's box, on paper, holds the click or lies within a text height of it.
            let corners: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["text_boxes"][0].clone()).unwrap();
            let (xs, ys): (Vec<f64>, Vec<f64>) = corners.iter().map(|c| (c[0], c[1])).unzip();
            let near = |v: f64, lo: f64, hi: f64| v >= lo - 4.0 && v <= hi + 4.0;
            let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
            let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
            assert!(near(place.0 as f64, x0, x1) && near(place.1 as f64, y0, y1), "{whole_or_part}, placed at {place:?}: text box {corners:?}");
        }
    }
}

/// Both outline lines of one cylinder, picked one after the other, are its diameter: one Ø12, not a
/// distance between two lines.
#[test]
fn dimension_tool_dimensions_a_cylinders_diameter_from_its_two_outlines() {
    use crate::drawing_workspace::{dimension::picked_shapes, edge_pick::Shape};
    let mut h = rod_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 140.0, 177.0);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Straight(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before.len(), "two picks place nothing yet");
    click_paper(&mut h, 100.0, 180.0);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["cylinder"].is_object(), "{read}");
    assert_eq!(read["text"], "⌀12.00", "{read}");
}

/// A cylinder's outline line and an edge measure as two edges do: the rod's outline, then its left
/// end, square to it, are both taken and the next click places the 90° between them. A cone's
/// outline with an edge is still refused with a reason
/// ([`dimension_tool_takes_a_sphere_outline_after_an_edge_but_refuses_a_cone_and_part_of_one`]).
#[test]
fn dimension_tool_measures_the_angle_between_an_outline_and_an_edge() {
    use crate::drawing_workspace::{
        dimension::{picked_shapes, refusal},
        edge_pick::Shape,
    };
    let mut h = rod_dimensioning();
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 115.0, 180.0);
    assert!(matches!(picked_shapes(&h.app)[..], [Shape::Straight(_), Shape::Straight(_)]), "{:?}", picked_shapes(&h.app));
    click_paper(&mut h, 130.0, 200.0);
    assert_eq!(refusal(&h.app), None);
    let read = added_dimension(&mut h, &before);
    assert!(read["record"]["kind"]["angle"].is_object(), "{read}");
    assert!((read["value"].as_f64().unwrap() - 90.0).abs() < 1e-9, "{read}");
}

/// A Ø between a cylinder's outline lines goes past one of its ends: with both picked and the
/// pointer inside the rod's length, the tool says so before the click, in the engine's words
/// without the command's name, rather than showing nothing (#20181). One line alone gives its
/// length there (#23177).
#[test]
fn dimension_tool_says_why_it_cannot_place_before_the_click() {
    use crate::drawing_workspace::dimension::refusal;
    let mut h = rod_dimensioning();
    let before = h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 140.0, 177.0);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    h.step(&json!({"move": [paper.left() + paper.width() * 140.0 / 420.0, paper.bottom() - paper.height() * 190.0 / 297.0]})).unwrap();
    h.frames(2);
    let why = refusal(&h.app).map(str::to_owned).unwrap_or_default();
    assert!(why.contains("Place it past an end") && !why.contains("drawing.dimension.add"), "{why:?}");
    // Past the left end it places, and the reason is gone.
    h.step(&json!({"move": [paper.left() + paper.width() * 100.0 / 420.0, paper.bottom() - paper.height() * 180.0 / 297.0]})).unwrap();
    h.frames(2);
    assert_eq!(refusal(&h.app), None);
    click_paper(&mut h, 100.0, 180.0);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before + 1);
}

/// Esc drops the tool's picks first and keeps the tool, as in a sketch; the next Esc leaves it.
#[test]
fn dimension_tool_escape_drops_picks_then_the_tool() {
    let (mut h, _) = holed_plate_dimensioning();
    click_paper(&mut h, 125.0, 175.0);
    assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(crate::drawing_workspace::dimension::picked_shapes(&h.app).is_empty());
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool stays on");
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(!crate::drawing_workspace::placing_dimension(&h.app));
}

/// The plate with four Ø3 holes on a 12 mm circle about its middle, seen face on in the front view
/// and in a second front view below it, at (140, 80). On paper (1:2) the front view's hole centres
/// are 3 mm from (140, 180), each rim a circle of radius 0.75: [`RIMS`] are a point on each. The
/// Center Line tool is on.
fn bolt_circle_plate() -> (Harness, String) {
    let (mut h, front) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    for (i, (x, z)) in [(56, 10), (50, 16), (44, 10), (50, 4)].into_iter().enumerate() {
        let cut = json!({"radius": 1.5, "height": 100, "base": [x, -10, z], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": format!("Hole {i}")});
        h.app.run("solid.cylinder", cut).unwrap();
    }
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 80]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    (h, front)
}

/// A point on each front-view hole's rim, on paper, as [`bolt_circle_plate`] lays them out.
const RIMS: [(f32, f32); 4] = [(143.75, 180.0), (140.75, 183.0), (137.75, 180.0), (140.75, 177.0)];

/// The open drawing's centre marks, lines and circles, counted.
fn centre_records(h: &Harness) -> (usize, usize, usize) {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    (drawing.centre_marks.len(), drawing.centre_lines.len(), drawing.centre_circles.len())
}

/// Four holes picked in one view make one pitch circle on OK, in one undo step, and the tool stays
/// in hand for the next holes.
#[test]
fn centre_line_tool_makes_a_pitch_circle_from_four_picked_holes() {
    use crate::drawing_workspace::centre_line::{apply, picked, result};
    let (mut h, _) = bolt_circle_plate();
    assert!(crate::drawing_workspace::placing_centre_line(&h.app));
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    assert_eq!(picked(&h.app), 4, "each click picks a hole");
    assert_eq!(result(&h.app).as_deref(), Some("4 holes: a pitch circle through them."));
    assert_eq!(centre_records(&h), (0, 0, 1), "each click places at once: from the third hole, one pitch circle");
    apply(&mut h.app);
    h.frames(2);
    assert_eq!(centre_records(&h), (0, 0, 1), "OK adds one pitch circle");
    assert_eq!(picked(&h.app), 0, "and the tool starts again");
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "still in hand");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].holes.len(), 3, "one undo step takes back the fourth hole");
}

/// The card's Lines from center runs a pitch circle's lines out from its centre, at once for the one
/// being made and for the next, and off again. It starts off (#33884).
#[test]
fn centre_line_tool_can_start_a_pitch_circles_lines_at_its_centre() {
    let (mut h, _) = bolt_circle_plate();
    let from_centre =
        |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().centre_circles.iter().map(|c| c.from_centre).collect::<Vec<_>>();
    let toggle = |h: &mut Harness| {
        let at = h.widget("Lines from center").unwrap();
        h.step(&json!({"click": at})).unwrap();
        settle(h);
        h.frames(4);
    };
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    assert_eq!(from_centre(&h), [false], "off unless asked for");
    toggle(&mut h);
    assert_eq!(from_centre(&h), [true], "the circle on the sheet follows");
    assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 4, "still being made");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(from_centre(&h), [false], "one undo step");
    h.app.run("edit.redo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(from_centre(&h), [true]);
    // The next circle takes the option as the card shows it.
    h.app.run("drawing.center_circle.remove", json!({"circle": first_circle(&h)})).unwrap();
    h.frames(30);
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    assert_eq!(from_centre(&h), [true], "kept while the tool is in hand");
    toggle(&mut h);
    assert_eq!(from_centre(&h), [false]);
}

/// Lines from center changes only where a pitch circle's lines start: an overshoot typed since the
/// holes were picked, even one that will be refused, waits for Apply (#33884).
#[test]
fn centre_line_tool_lines_from_center_leaves_a_typed_overshoot_for_apply() {
    use crate::drawing_workspace::centre_line::{apply, set_overshoot};
    let (mut h, _) = bolt_circle_plate();
    let circle = |h: &Harness| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.centre_circles.len(), 1);
        (drawing.centre_circles[0].from_centre, drawing.centre_circles[0].overshoot_mm)
    };
    let toggle = |h: &mut Harness| {
        let at = h.widget("Lines from center").unwrap();
        h.step(&json!({"click": at})).unwrap();
        settle(h);
        h.frames(4);
    };
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    assert_eq!(circle(&h), (false, 2.0));
    set_overshoot(&mut h.app, "5 mm");
    toggle(&mut h);
    assert_eq!(circle(&h), (true, 2.0), "the typed 5 mm is not applied by the switch");
    set_overshoot(&mut h.app, "-1 mm");
    toggle(&mut h);
    assert_eq!(circle(&h), (false, 2.0), "nor does a length that is refused stop it");
    set_overshoot(&mut h.app, "5 mm");
    toggle(&mut h);
    apply(&mut h.app);
    assert_eq!(circle(&h), (true, 5.0), "Apply takes both");
}

/// The open drawing's first pitch circle, by its id.
fn first_circle(h: &Harness) -> String {
    solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].id)
}

/// With the Dimension tool in hand, a pitch circle under the pointer is shaded, and picked, before
/// the holes' lines when it is nearer or as near: between the holes, and where it crosses a hole's
/// rim. Nearer a rim than the circle, the rim is the edge. The circle is picked alone, and the next
/// click places its PCD with the drawing's text for new ones (#32487).
#[test]
fn dimension_tool_picks_a_pitch_circle_over_the_holes_on_it() {
    use crate::drawing_workspace::dimension::{hovered_pitch_circle, picked_pitch, picked_shapes};
    use crate::drawing_workspace::edge_pick::{Shape, hovered_shape};
    let (mut h, _) = bolt_circle_plate();
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    h.frames(2);
    let circle = h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let hover = |h: &mut Harness, x: f32, y: f32| {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        h.step(&json!({"move": [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0]})).unwrap();
        h.frames(2);
        (hovered_pitch_circle(&h.app), hovered_shape(&h.app))
    };
    // On paper the circle is 3 mm about (140, 180); it crosses the first hole's rim (0.75 about
    // (143, 180)) where cos θ = 1 - 0.75² / 18.
    let crossing = (142.906_25, 180.744_12);
    assert_eq!(hover(&mut h, 142.121_32, 182.121_32).0, Some(circle), "between the holes: the circle");
    assert!(matches!(hover(&mut h, RIMS[0].0, RIMS[0].1), (None, Some(Shape::Round(_)))), "on a rim, off the circle: the rim");
    assert_eq!(hover(&mut h, crossing.0, crossing.1).0, Some(circle), "where they cross, as near: the circle");

    click_paper(&mut h, crossing.0, crossing.1);
    assert_eq!(picked_pitch(&h.app), Some(circle), "the circle is picked");
    assert!(picked_shapes(&h.app).is_empty(), "alone");
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 150.0, 190.0);
    let added = added_dimension(&mut h, &before);
    assert_eq!(added["record"]["kind"]["pitch"]["circle"], solidcraft_engine::doc::ids::encode(circle), "{added}");
    assert_eq!(added["text"], "⌀12.00 PCD", "{added}");
    assert_eq!(picked_pitch(&h.app), None, "placed: the tool starts again");
}
/// Tab takes the other of two overlapping picks (#32487). Where the pitch circle crosses a hole's rim
/// the circle is shaded and a click picks it. After Tab the rim is shaded and picked instead. Tab
/// again takes the circle back, and moving the pointer on forgets the choice.
#[test]
fn tab_picks_the_model_line_under_a_centre_annotation_and_back() {
    use crate::drawing_workspace::dimension::{picked_pitch, picked_shapes};
    use crate::drawing_workspace::edge_pick::Shape;
    let (mut h, _) = bolt_circle_plate();
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    h.frames(2);
    let circle = h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let to = |x: f32, y: f32| json!({"move": [paper.left() + paper.width() * x / 420.0, paper.bottom() - paper.height() * y / 297.0]});
    let crossing = (142.906_25, 180.744_12);
    let tab = |h: &mut Harness| {
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
    };
    h.step(&to(crossing.0, crossing.1)).unwrap();
    h.frames(2);

    tab(&mut h);
    click_paper(&mut h, crossing.0, crossing.1);
    assert!(matches!(picked_shapes(&h.app).as_slice(), [Shape::Round(_)]), "after Tab the rim: {:?}", picked_shapes(&h.app));
    assert_eq!(picked_pitch(&h.app), None);
    h.step(&json!({"key": "Escape"})).unwrap();
    tab(&mut h);
    click_paper(&mut h, crossing.0, crossing.1);
    assert_eq!(picked_pitch(&h.app), Some(circle), "Tab again: the circle");

    h.step(&json!({"key": "Escape"})).unwrap();
    tab(&mut h);
    h.step(&to(150.0, 190.0)).unwrap();
    h.frames(2);
    h.step(&to(crossing.0, crossing.1)).unwrap();
    h.frames(2);
    click_paper(&mut h, crossing.0, crossing.1);
    assert_eq!(picked_pitch(&h.app), Some(circle), "moved on and back: the choice is forgotten");
}

/// The Dimension tool picks a centre mark and a centre line over the model lines under them, and
/// places the distance between them, square to the line. A model line picked first takes a centre
/// line as its second pick the same way (#32487).
#[test]
fn dimension_tool_measures_between_a_centre_mark_a_centre_line_and_an_edge() {
    use crate::drawing_workspace::dimension::{picked_centres, picked_shapes};
    use solidcraft_engine::drawing_scene::CentreObject;
    let (mut h, _) = bolt_circle_plate();
    // A centre line through the side holes' centres, (137, 180) to (143, 180) on paper.
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    // A centre mark on the top hole, its arms 2.75 mm about (140, 183). The line put a mark on each
    // side hole, so the top hole's is the one this click adds.
    let marks = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().centre_marks.iter().map(|m| m.id).collect::<Vec<_>>();
    let side_marks = marks(&h);
    click_paper(&mut h, RIMS[1].0, RIMS[1].1);
    let added: Vec<u64> = marks(&h).into_iter().filter(|id| !side_marks.contains(id)).collect();
    let [mark] = added[..] else { panic!("one mark added on the top hole: {added:?}") };
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);

    click_paper(&mut h, 142.5, 183.0);
    assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::Mark(mark))], "the mark's arm, over the hole");
    click_paper(&mut h, 140.0, 180.0);
    assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::Mark(mark)), Some(CentreObject::Line(line))]);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 150.0, 190.0);
    let added = added_dimension(&mut h, &before);
    assert_eq!(added["record"]["kind"]["centres"]["b"]["line"], solidcraft_engine::doc::ids::encode(line), "{added}");
    assert_eq!(added["text"], "6.00", "3 mm on paper at 1:2, square to the line: {added}");
    assert!(picked_centres(&h.app).is_empty(), "placed: the tool starts again");

    click_paper(&mut h, 150.0, 185.0);
    assert_eq!(picked_shapes(&h.app).len(), 1, "the plate's top edge");
    click_paper(&mut h, 140.0, 180.0);
    assert_eq!(picked_centres(&h.app), vec![None, Some(CentreObject::Line(line))], "the edge, then the centre line");
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 170.0, 182.0);
    let added = added_dimension(&mut h, &before);
    assert_eq!(added["text"], "10.00", "between the parallel edge and line: {added}");
}

/// After a centre line, "Prefer hidden lines" chooses the second end as it chooses the first (#35591).
/// A cover's top edge hides part of the plate's. Unticked, the cover's is shaded and picked. Ticked,
/// the plate's is, and the placed dimension names it.
#[test]
fn dimension_tool_takes_a_covered_edge_after_a_centre_line() {
    use crate::drawing_workspace::dimension::{picked_centres, set_prefer_hidden};
    use crate::drawing_workspace::edge_pick::hovered_body;
    use solidcraft_engine::drawing_scene::CentreObject;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    let cover = json!({"corner": [15, -10, 0], "length": 45, "width": 5, "height": 20, "body_name": "Cover", "operation": "new"});
    h.app.run("solid.box", cover).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    // On paper the plate is 115 to 165 across and 175 to 185 high, and the cover hides 122.5 to 145 of it.
    let base = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [140, 180], "visual_style": "visible_hidden"});
    let front = h.app.run("drawing.view.base", base).unwrap()["view"].clone();
    let sides = json!({"view": front, "a": [80, 0, 0], "b": [80, 0, 20], "overshoot_mm": 2.0});
    h.app.run("drawing.center_line.between", sides).unwrap();
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    for (ticked, body) in [(false, "Cover"), (true, "Plate")] {
        set_prefer_hidden(&mut h.app, ticked);
        click_paper(&mut h, 155.0, 180.0);
        assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::Line(line))], "ticked {ticked}");
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let edge = [paper.left() + paper.width() * 130.0 / 420.0, paper.bottom() - paper.height() * 185.0 / 297.0];
        h.step(&json!({"move": edge})).unwrap();
        h.frames(2);
        assert_eq!(hovered_body(&h.app), Some(body), "shaded, ticked {ticked}");
        click_paper(&mut h, 130.0, 185.0);
        assert_eq!(picked_centres(&h.app).len(), 2, "ticked {ticked}");
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        click_paper(&mut h, 180.0, 183.0);
        let added = added_dimension(&mut h, &before);
        assert_eq!(added["record"]["kind"]["centres"]["b"]["edge"]["body"], body, "{added}");
        assert_eq!(added["text"], "10.00", "{added}");
        h.app.run("edit.undo", json!({})).unwrap();
        settle(&mut h);
    }
}

/// On a centre line's own end, its point at a hole's centre and not where its overshoot ends, the
/// Dimension tool picks that end, and the distance from it to a centre mark is placed from the line's
/// end (#32487).
#[test]
fn dimension_tool_picks_a_centre_lines_own_end() {
    use crate::drawing_workspace::dimension::picked_centres;
    use solidcraft_engine::drawing_scene::CentreObject;
    let (mut h, _) = bolt_circle_plate();
    // A centre line between the side holes' centres, (137, 180) and (143, 180), with a mark on each
    // side hole; which of its ends is `a` is the line's own order, not the clicks'.
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    let marks = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().centre_marks.iter().map(|m| m.id).collect::<Vec<_>>();
    let side_marks = marks(&h);
    click_paper(&mut h, RIMS[1].0, RIMS[1].1);
    let added: Vec<u64> = marks(&h).into_iter().filter(|id| !side_marks.contains(id)).collect();
    let [mark] = added[..] else { panic!("one mark added on the top hole: {added:?}") };
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);

    click_paper(&mut h, 137.0, 180.0);
    let end = match picked_centres(&h.app).as_slice() {
        [Some(CentreObject::LineEnd(picked, end))] if *picked == line => *end,
        picks => panic!("the line's own end over the left hole: {picks:?}"),
    };
    click_paper(&mut h, 142.5, 183.0);
    assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::LineEnd(line, end)), Some(CentreObject::Mark(mark))]);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 150.0, 190.0);
    let added = added_dimension(&mut h, &before);
    let ends = &added["record"]["kind"]["centres"];
    assert_eq!(ends["a"]["line_end"], json!({"line": solidcraft_engine::doc::ids::encode(line), "end": end}), "{added}");
    assert_eq!(added["status"], "ok", "{added}");
    // Measured from the left hole's centre, where the clicked end is: an extension line starts
    // there, a small gap (1 mm on paper) off it, and none starts at the right hole's centre.
    let near = |x: f64| {
        added["layout"]["extension_lines"].as_array().into_iter().flatten().flat_map(|line| line.as_array().into_iter().flatten()).any(|p| {
            let (px, py) = (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN));
            (px - x).abs() <= 1.5 && (py - 180.0).abs() < 1.0
        })
    };
    assert!(near(137.0) && !near(143.0), "from the left hole's centre: {added}");
}

/// A centre dimension the drawing refuses keeps the tool and its picks, and the status line says why
/// (#32487). A centre mark on a hole and a centre line through that hole's centre are 0 apart, so
/// `drawing.dimension.add` refuses the distance between them. Nothing is added, the tool stays in
/// hand with both picks, and Esc then drops the picks, not the tool.
#[test]
fn a_refused_centre_dimension_keeps_the_tool_and_its_picks_and_says_why() {
    use crate::drawing_workspace::dimension::picked_centres;
    use solidcraft_engine::drawing_scene::CentreObject;
    let (mut h, _) = bolt_circle_plate();
    // A centre line through the side holes' centres, (137, 180) to (143, 180) on paper, with a centre
    // mark on each of the two holes: the right hole's mark is centred at (143, 180), on the line.
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let marks: Vec<u64> = drawing.centre_marks.iter().map(|mark| mark.id).collect();
    let (line, dimensions) = (drawing.centre_lines[0].id, drawing.dimensions.len());
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);

    // The right hole's mark by its upright arm, 2.5 mm above its centre, then the line between the holes.
    click_paper(&mut h, 143.0, 182.5);
    click_paper(&mut h, 140.0, 180.0);
    let picks = picked_centres(&h.app);
    assert!(
        matches!(picks.as_slice(), [Some(CentreObject::Mark(mark)), Some(CentreObject::Line(picked))] if marks.contains(mark) && *picked == line),
        "a mark of the set, then the line: {picks:?}"
    );
    click_paper(&mut h, 150.0, 190.0);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), dimensions, "nothing is added");
    let why = status(&h).unwrap_or_default().to_owned();
    assert!(why.contains("has no length"), "the status line gives the command's refusal: {why:?}");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool stays in hand");
    assert_eq!(picked_centres(&h.app), picks, "with both picks");
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(picked_centres(&h.app).is_empty(), "Esc drops the picks");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "and keeps the tool");
}

/// With automatic centre marks on, the Dimension tool picks a mark's arm as the hole centre it marks,
/// over the hole's own rim, and the distance between two such centres is placed between the holes'
/// own centres, saved as model points (#32487): automatic marks have no records to name.
#[test]
fn dimension_tool_measures_between_two_automatic_centre_marks() {
    use crate::drawing_workspace::dimension::picked_centres;
    use solidcraft_engine::drawing_scene::CentreObject;
    let (mut h, top, c) = flat_plate_with_through_holes();
    h.app.run("drawing.auto_center_mark.set", json!({"view": solidcraft_engine::doc::ids::encode(top), "enabled": true})).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    // The middle hole's arm and the right one's, 1 mm off each rim: each circle is 1.5 mm round on
    // paper and its arms run 2 mm past it.
    click_paper(&mut h, (c.x + 2.5) as f32, c.y as f32);
    click_paper(&mut h, (c.x + 12.5) as f32, c.y as f32);
    let picked = picked_centres(&h.app);
    assert!(matches!(picked.as_slice(), [Some(CentreObject::Automatic(..)), Some(CentreObject::Automatic(..))]), "{picked:?}");
    assert_ne!(picked.first(), picked.get(1), "two marks");
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, (c.x + 5.0) as f32, (c.y + 8.0) as f32);
    let added = added_dimension(&mut h, &before);
    let ends = &added["record"]["kind"]["centres"];
    assert_eq!((ends["a"]["point"]["centre"].clone(), ends["b"]["point"]["centre"].clone()), (json!(true), json!(true)), "{added}");
    assert_eq!(added["text"], "20.00", "the holes 20 mm apart: {added}");
    assert_eq!(added["status"], "ok", "{added}");
}

/// The Dimension tool's lock says which way the distance between two centre marks runs too (#32740):
/// Horizontal with the pointer beside the holes, where Auto reads it as vertical, and Rotated at 30
/// degrees. Pick edge, pressed after the marks are picked, takes the plate's edge for its way and
/// keeps both marks.
#[test]
fn dimension_tools_lock_applies_between_two_centre_marks() {
    use crate::dim_view::DimensionOrientation;
    use crate::drawing_workspace::dimension::{picked_centres, set_orientation, set_rotated};
    let (mut h, top, c) = flat_plate_with_through_holes();
    h.app.run("drawing.auto_center_mark.set", json!({"view": solidcraft_engine::doc::ids::encode(top), "enabled": true})).unwrap();
    settle(&mut h);
    for (lock, text) in [("horizontal", "20.00"), ("rotated", "17.32"), ("along the edge", "20.00")] {
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
        h.frames(4);
        click_paper(&mut h, (c.x + 2.5) as f32, c.y as f32);
        click_paper(&mut h, (c.x + 12.5) as f32, c.y as f32);
        assert_eq!(picked_centres(&h.app).len(), 2, "{lock}: two marks");
        match lock {
            "horizontal" => set_orientation(&mut h.app, DimensionOrientation::Horizontal),
            "rotated" => set_rotated(&mut h.app, "30"),
            _ => {
                // Upright, the distance is nothing: only the way taken from the edge gives 20.
                set_rotated(&mut h.app, "90");
                h.frames(2);
                h.step(&json!({"widget": "Pick edge"})).unwrap();
                h.frames(2);
                click_paper(&mut h, c.x as f32, (c.y + 20.0) as f32);
                assert_eq!(picked_centres(&h.app).len(), 2, "both marks are still picked: {:?}", status(&h));
            }
        }
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        click_paper(&mut h, (c.x + 32.0) as f32, (c.y + 5.0) as f32);
        assert_eq!(added_dimension(&mut h, &before)["text"], text, "{lock}: {:?}", status(&h));
    }
}

/// Rotated opens at 0 degrees and an emptied Angle field says nothing; what isn't an angle is refused
/// in the card's own words, never the engine's, and a formula or a decimal comma reads (#32740).
#[test]
fn dimension_tools_angle_field_speaks_up_only_for_what_isnt_an_angle() {
    use crate::drawing_workspace::dimension::{choose_rotated, set_rotated};
    let (mut h, ..) = flat_plate_with_through_holes();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    choose_rotated(&mut h.app);
    h.frames(4);
    let refused = |h: &mut Harness| {
        h.frames(2);
        crate::scenario::rect_of("dialog:report:ui.drawing_dimension_tool.not_an_angle").is_some()
    };
    assert!(!refused(&mut h), "Rotated opens without a message");
    for (typed, wrong) in
        [("", false), (" ", false), ("thirty", true), ("22.5", false), ("22,5", false), ("90 / 4", false), ("a = 30", true), ("5 mm", true)]
    {
        set_rotated(&mut h.app, typed);
        assert_eq!(refused(&mut h), wrong, "{typed:?}");
    }
}

/// The Dimension tool picks a pitch circle's radial line through a hole as that hole's radius, over
/// the hole's rim and the plate's edge, and two radii give the angle at the circle's centre (#32487).
#[test]
fn dimension_tool_measures_the_angle_between_two_radii_of_a_pitch_circle() {
    use crate::drawing_workspace::dimension::picked_centres;
    use solidcraft_engine::drawing_scene::CentreObject;
    let (mut h, _) = bolt_circle_plate();
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    h.frames(2);
    let circle = h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    // Each hole's radial line runs 2.75 mm either side of its centre: the right hole's along y = 180,
    // the top hole's along x = 140, up past the plate's top edge at y = 185.
    click_paper(&mut h, 145.5, 180.0);
    assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::Radius(circle, 0))], "the right hole's radius");
    click_paper(&mut h, 140.0, 185.5);
    assert_eq!(picked_centres(&h.app), vec![Some(CentreObject::Radius(circle, 0)), Some(CentreObject::Radius(circle, 1))]);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 152.0, 188.0);
    let added = added_dimension(&mut h, &before);
    assert_eq!(added["record"]["kind"]["centre_angle"]["b"]["radius"]["circle"], solidcraft_engine::doc::ids::encode(circle), "{added}");
    assert!((added["value"].as_f64().unwrap() - 90.0).abs() < 1e-6, "{added}");
}
/// With two radii of a pitch circle picked, the pointer on the far side of the centre from the holes
/// places the reflex angle round the other side, 270° for holes a quarter turn apart (#32487).
#[test]
fn dimension_tool_places_the_reflex_angle_at_a_pitch_circles_centre() {
    let (mut h, _) = bolt_circle_plate();
    for (x, y) in RIMS {
        click_paper(&mut h, x, y);
    }
    crate::drawing_workspace::centre_line::apply(&mut h.app);
    h.frames(2);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    click_paper(&mut h, 145.5, 180.0);
    click_paper(&mut h, 140.0, 185.5);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 132.0, 172.0);
    let added = added_dimension(&mut h, &before);
    assert_eq!(added["record"]["kind"]["centre_angle"]["other_side"], true, "{added}");
    assert!((added["value"].as_f64().unwrap() - 270.0).abs() < 1e-6, "{added}");
}

/// Enter with the sheet taking keys is the Center Line tool's OK (#19942's hands-on check): with one
/// hole picked it does nothing; with four it adds the pitch circle in one undo step, and the tool
/// starts again, still in hand.
#[test]
fn centre_line_tool_enter_on_the_sheet_is_ok() {
    use crate::drawing_workspace::centre_line::picked;
    let (mut h, _) = bolt_circle_plate();
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!((centre_records(&h), picked(&h.app)), ((0, 0, 0), 1), "one hole: Enter adds nothing and keeps the pick");
    for (x, y) in &RIMS[1..] {
        h.frames(30);
        click_paper(&mut h, *x, *y);
    }
    assert_eq!(picked(&h.app), 4);
    let undo = h.app.session.undo.len();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(centre_records(&h), (0, 0, 1), "Enter keeps the pitch circle, as OK does");
    assert_eq!(h.app.session.undo.len(), undo, "the clicks placed it: Enter adds no undo step");
    assert_eq!(picked(&h.app), 0, "the tool starts again");
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "still in hand");
}

/// Two holes make a centre mark on each and one centre line between their centres, in one undo
/// step (#19942). One hole makes nothing. A click on a picked hole drops it (a double-click picks it
/// once), and a hole in another view is not taken.
#[test]
fn centre_line_tool_joins_two_holes_and_drops_a_hole_clicked_again() {
    use crate::drawing_workspace::centre_line::{apply, picked, result};
    let (mut h, front) = bolt_circle_plate();
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    assert_eq!(picked(&h.app), 1, "the second click of a double-click is not the tool's, as in the Dimension tool");
    // Wait out the double-click time.
    h.frames(30);
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    assert_eq!(picked(&h.app), 0, "a second click on a hole drops it");
    h.frames(30);
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[0].0, RIMS[0].1 - 100.0);
    assert_eq!(picked(&h.app), 1, "the same hole in the view below is not taken");
    assert_eq!(result(&h.app).as_deref(), Some("1 hole: pick another for a center line."));
    apply(&mut h.app);
    assert_eq!(centre_records(&h), (0, 0, 0), "one hole makes nothing");
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    assert_eq!(result(&h.app).as_deref(), Some("2 holes: a center mark on each and a center line between them."));
    apply(&mut h.app);
    assert_eq!(centre_records(&h), (2, 1, 0), "two holes: a mark on each and one centre line");
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    let read = h.app.run("drawing.center_line.inspect", json!({"line": solidcraft_engine::doc::ids::encode(line)})).unwrap();
    assert_eq!(read["view"], json!(front), "on the front view: {read}");
    assert_eq!(read["status"], json!("ok"), "both ends name a hole's centre: {read}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(centre_records(&h), (0, 0, 0), "one undo step takes the marks and the line back");
}

/// An open arc seen obliquely draws as a piece of an ellipse, and is still a hole to the Center Line
/// tool, as it is to the Center Mark tool (#35593 with #32487): two notches in the plate's top front
/// edge, clicked at the bottom of each in an isometric view, make a mark on each and one line between.
#[test]
fn centre_line_tool_takes_open_arcs_seen_obliquely_as_holes() {
    use solidcraft_engine::geom::drawing_view::NamedView;
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_kernel::api::record::Vec3;
    let (mut h, _) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    for x in [30, 70] {
        let cut = json!({"radius": 4, "height": 100, "base": [x, -10, 20], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": format!("Notch {x}")});
        h.app.run("solid.cylinder", cut).unwrap();
    }
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:2", "position_mm": [140, 80]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    let iso = NamedView::IsoFrontRight.basis();
    let middle = iso.to_local(Vec3::new(50.0, 40.0, 10.0));
    for (picks, x) in [(1, 30.0), (2, 70.0)] {
        let at = (iso.to_local(Vec3::new(x, 0.0, 16.0)) - middle) * 0.5;
        click_paper(&mut h, 140.0 + at.x as f32, 80.0 + at.y as f32);
        assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), picks, "{:?}", status(&h));
    }
    assert_eq!(centre_records(&h), (2, 1, 0), "a mark on each notch and one line between them");
    let (ends, _) = only_centre_line(&mut h);
    let near = ends.iter().zip([[30.0, 20.0], [70.0, 20.0]]).all(|(got, want)| (got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6);
    assert!(near, "from one notch's centre to the other's: {ends:?}");
}

/// Regression for #35481: on the Center Line placing card (no OK button), Apply stays disabled
/// with 0 or 1 picked holes, becomes enabled once 2 holes are picked, and clicking the card's
/// Apply button keeps the centerline and clears the picks for the next set.
#[test]
fn centre_line_tool_enables_apply_button_once_two_holes_are_picked() {
    use crate::drawing_workspace::centre_line::picked;
    let (mut h, _) = bolt_circle_plate();
    h.frames(2);
    assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(0.0), "0 holes: Apply disabled");
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    h.frames(2);
    assert_eq!(picked(&h.app), 1);
    assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(0.0), "1 hole: Apply disabled");
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    h.frames(2);
    assert_eq!(picked(&h.app), 2);
    assert_eq!(centre_records(&h), (2, 1, 0));
    assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(1.0), "2 holes: Apply enabled");
    let apply_rect = crate::scenario::rect_of("dialog:apply").expect("Apply button is drawn on the card");
    h.step(&json!({"click": [apply_rect.center().x, apply_rect.center().y]})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h.app), 0, "clicking Apply keeps the set and starts the next one");
    assert_eq!(centre_records(&h), (2, 1, 0), "the centerline and marks stay on the sheet");
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "Center Line tool stays in hand");
    assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(0.0), "after Apply: disabled until next 2 picks");
}

/// Picks stand only for the sheet and design revision they were made on: after an undo or on
/// another sheet, OK makes nothing from them. A refusal is cleared by the next OK that works.
#[test]
fn centre_line_tool_drops_stale_picks_and_clears_an_old_refusal() {
    use crate::drawing_workspace::centre_line::{apply, picked, result, set_overshoot};
    let (mut h, _) = bolt_circle_plate();
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    assert_eq!(picked(&h.app), 2);
    // An edit and its undo that leave the views where they are, so the rims below are where they were.
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    apply(&mut h.app);
    assert_eq!((picked(&h.app), centre_records(&h)), (0, (2, 1, 0)), "picks from before the undo make nothing more");

    h.frames(30);
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    for typed in ["-1 mm", "wide", "w = 3"] {
        h.frames(30);
        set_overshoot(&mut h.app, typed);
        click_paper(&mut h, RIMS[1].0, RIMS[1].1);
        let refused = result(&h.app).unwrap_or_default();
        assert_eq!(
            (picked(&h.app), centre_records(&h)),
            (2, (4, 2, 0)),
            "the card's overshoot goes to the next hole; a refusal keeps the set: {refused}"
        );
        assert_eq!(refused, tr!("ui.drawing_centre_line_tool.not_a_length"), "{typed:?} is refused in the card's own words");
    }
    set_overshoot(&mut h.app, "2 mm");
    h.frames(30);
    click_paper(&mut h, RIMS[1].0, RIMS[1].1);
    assert_eq!(centre_records(&h), (2, 1, 1), "the third hole turns the line into a pitch circle");
    assert_eq!(result(&h.app).as_deref(), Some("3 holes: a pitch circle through them."), "the old refusal is gone");
    set_overshoot(&mut h.app, "");
    apply(&mut h.app);
    let circles = &h.app.session.drawing("drawing.inspect").unwrap().centre_circles;
    assert_eq!((circles.len(), circles[0].overshoot_mm), (1, 0.0), "an emptied Overshoot is 0, not an error");
}

/// Finish and Apply keep a set at the Overshoot field's length, even one typed after its holes were
/// picked: the line and its marks are placed again at it. A length the engine refuses keeps the set
/// and the tool, and says why.
#[test]
fn centre_line_tool_keeps_a_set_at_the_overshoot_typed_after_its_holes() {
    use crate::drawing_workspace::centre_line::{apply, picked, set_overshoot};
    let lengths = |h: &Harness| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let lines: Vec<f64> = drawing.centre_lines.iter().map(|line| line.overshoot_mm).collect();
        let marks: Vec<f64> = drawing.centre_marks.iter().map(|mark| mark.overshoot_mm).collect();
        (lines, marks)
    };
    let (mut h, _) = bolt_circle_plate();
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    set_overshoot(&mut h.app, "-1 mm");
    assert!(!crate::drawing_workspace::finish_tool(&mut h.app), "Finish with a set keeps the tool");
    assert_eq!(picked(&h.app), 2, "a refused length keeps the set");
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "and says why: {:?}", h.app.status);
    assert_eq!(lengths(&h), (vec![2.0], vec![2.0, 2.0]), "nothing changed");

    set_overshoot(&mut h.app, "5 mm");
    crate::drawing_workspace::finish_tool(&mut h.app);
    assert_eq!(picked(&h.app), 0, "Finish keeps the set");
    assert_eq!(lengths(&h), (vec![5.0], vec![5.0, 5.0]), "the line and both marks at the 5 mm typed after the holes");

    h.frames(30);
    click_paper(&mut h, RIMS[1].0, RIMS[1].1);
    click_paper(&mut h, RIMS[3].0, RIMS[3].1);
    set_overshoot(&mut h.app, "3 mm");
    apply(&mut h.app);
    let (lines, marks) = lengths(&h);
    assert_eq!(picked(&h.app), 0, "Apply keeps the set");
    assert_eq!(
        (lines.iter().filter(|mm| **mm == 3.0).count(), marks.iter().filter(|mm| **mm == 3.0).count()),
        (1, 2),
        "Apply places the new set's line and marks at 3 mm: {lines:?} {marks:?}"
    );
}

/// An Esc whose removal the engine refuses keeps the set, so it is still tracked and the next Esc
/// can try again; nothing is left on the sheet with no set to take it off.
#[test]
fn centre_line_tool_escape_keeps_a_set_whose_removal_is_refused() {
    use crate::drawing_workspace::centre_line::{picked, refuse_removal};
    let (mut h, _) = bolt_circle_plate();
    click_paper(&mut h, RIMS[0].0, RIMS[0].1);
    click_paper(&mut h, RIMS[2].0, RIMS[2].1);
    refuse_removal(&mut h.app);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert_eq!((picked(&h.app), centre_records(&h)), (2, (2, 1, 0)), "the set and its records stay together");
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "the refusal is said: {:?}", h.app.status);
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "the tool stays on");
}

/// Esc drops the tool's picks first and keeps the tool, as in a sketch; the next Esc leaves it.
#[test]
fn centre_line_tool_escape_drops_picks_then_the_tool() {
    use crate::drawing_workspace::centre_line::picked;
    let (mut h, _) = bolt_circle_plate();
    click_paper(&mut h, RIMS[1].0, RIMS[1].1);
    assert_eq!(picked(&h.app), 1);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert_eq!(picked(&h.app), 0);
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "the tool stays on");
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(!crate::drawing_workspace::placing_centre_line(&h.app));
}

/// The plate's sheet with a window 20 x 10 mm cut through it right of its middle and a hole 6 across
/// left of it, both seen face on in the front view: on paper (1:2, centred at 140, 180) the
/// window's sides are x = 150 and 160, from y = 177.5 to 182.5, and the hole's rim a circle of
/// radius 1.5 about (127.5, 180). The plate's top edge is y = 185 and its right side x = 165. The
/// Center Line tool is on.
fn windowed_plate() -> Harness {
    let (mut h, _) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    let window = json!({"length": 20, "width": 82, "height": 10, "corner": [70, -1, 5], "operation": "cut", "targets": ["Plate"], "name": "Window"});
    h.app.run("solid.box", window).unwrap();
    let hole = json!({"radius": 3, "height": 100, "base": [25, -10, 10], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    h.app.run("solid.cylinder", hole).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    h
}

/// The x and z of the open drawing's one centre line's ends in the model, in order, as inspect reads
/// them, and its saved record.
fn only_centre_line(h: &mut Harness) -> (Vec<[f64; 2]>, Value) {
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    let read = h.app.run("drawing.center_line.inspect", json!({"line": solidcraft_engine::doc::ids::encode(line)})).unwrap();
    assert_eq!(read["status"], "ok", "{read}");
    let mut ends: Vec<[f64; 2]> = (0..2).map(|i| [read["points"][i][0].as_f64().unwrap(), read["points"][i][2].as_f64().unwrap()]).collect();
    ends.sort_by(|p, q| p.partial_cmp(q).unwrap());
    (ends, read["record"].clone())
}

/// Two straight edges clicked in one view make one centre line between them, in one undo step, and
/// the set ends with the tool still in hand (#32487): the window's two sides give the line midway
/// between them, and the plate's top edge and right side the 45 degree line out of their corner,
/// as far as the shorter side reaches along it. A hole in a set of edges, or an edge in a set of
/// holes, is refused, saying why, and the set stays as it was.
#[test]
fn center_line_between_two_clicked_edges_places_a_midline_and_a_bisector() {
    use crate::drawing_workspace::centre_line::{picked, result};
    let near = |got: &[[f64; 2]], want: [[f64; 2]; 2]| got.iter().zip(want).all(|(g, w)| (g[0] - w[0]).abs() < 1e-6 && (g[1] - w[1]).abs() < 1e-6);
    let mut h = windowed_plate();
    click_paper(&mut h, 150.0, 180.0);
    assert_eq!(picked(&h.app), 1, "one edge waits for another");
    assert_eq!(result(&h.app).as_deref(), Some("1 edge: pick another straight edge for a center line between them."));
    assert_eq!(centre_records(&h), (0, 0, 0));
    let undo = h.app.session.undo.len();
    click_paper(&mut h, 160.0, 180.0);
    assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 1, 0), undo + 1), "the second edge places the line in one undo step");
    assert_eq!(picked(&h.app), 0, "and the set ends");
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "the tool stays in hand");
    let (ends, record) = only_centre_line(&mut h);
    assert!(near(&ends, [[80.0, 5.0], [80.0, 15.0]]), "midway between the window's sides: {ends:?}");
    assert_eq!(record["between"].as_array().map(Vec::len), Some(2), "{record}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(centre_records(&h), (0, 0, 0), "one undo step takes the line back");

    click_paper(&mut h, 130.0, 185.0);
    click_paper(&mut h, 165.0, 178.0);
    assert_eq!(centre_records(&h), (0, 1, 0));
    let (ends, _) = only_centre_line(&mut h);
    assert!(near(&ends, [[90.0, 10.0], [100.0, 20.0]]), "out of the corner, as far as the right side reaches: {ends:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);

    click_paper(&mut h, 129.0, 180.0);
    click_paper(&mut h, 150.0, 180.0);
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.mixed_holes")));
    assert_eq!((picked(&h.app), centre_records(&h)), (1, (0, 0, 0)), "the hole stays picked, alone");
    h.step(&json!({"key": "Escape"})).unwrap();
    // Wait out the double-click time: the window's side was the last click too.
    h.frames(30);
    click_paper(&mut h, 150.0, 180.0);
    click_paper(&mut h, 129.0, 180.0);
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.mixed_edges")));
    assert_eq!((picked(&h.app), centre_records(&h)), (1, (0, 0, 0)), "the edge stays picked, alone");
}

/// One click on a cylinder's outline, seen from the side, places its axis (#32487): the centre line
/// from one rim's centre to the other's, run past each by the tool's overshoot, in one undo step,
/// with the tool still in hand. The Ø12 rod's rims are its ends at x = 0 and x = 100 on its axis.
/// A rounded corner's outline (part of a cylinder) and a torus's are refused, saying why, and so is
/// an outline clicked into a set already started.
#[test]
fn center_line_on_a_cylinder_outline_places_its_axis() {
    let mut h = rod_dimensioning();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    let undo = h.app.session.undo.len();
    click_paper(&mut h, 140.0, 183.0);
    assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 1, 0), undo + 1), "one click, one line, one undo step ({:?})", status(&h));
    assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 0, "it starts no set");
    assert!(crate::drawing_workspace::placing_centre_line(&h.app), "the tool stays in hand");
    let (ends, record) = only_centre_line(&mut h);
    let on_axis = ends.iter().zip([[0.0, 0.0], [100.0, 0.0]]).all(|(got, want)| (got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6);
    assert!(on_axis, "rim centre to rim centre, on the axis: {ends:?}");
    assert_eq!(record["overshoot_mm"], 2.0, "{record}");
    assert!(record["a"]["centre"] == true && record["b"]["centre"] == true, "each end is a rim's centre: {record}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(30);
    // The rod's left end, a rim seen edge on, starts a set of edges: an outline then is refused.
    click_paper(&mut h, 115.0, 180.0);
    assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 1);
    click_paper(&mut h, 140.0, 183.0);
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.mixed_edges")));
    assert_eq!(centre_records(&h), (0, 0, 0));

    let (mut h, _, corner, ring_top) = block_and_torus();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    let undo = h.app.session.undo.len();
    for (what, at) in [("a rounded corner", corner), ("a torus", ring_top)] {
        h.app.status = None;
        h.frames(30);
        click_paper(&mut h, at.0, at.1);
        assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.not_axis")), "{what}");
        assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 0, 0), undo), "{what}: nothing changes");
    }
}

/// Hidden lines are picked as visible ones are: in a view that draws them dashed, one click on a side
/// of a hole bored down through the plate places its axis, and a click on each of two walls of a
/// pocket sunk behind the front face the line midway between them. With hidden lines off, there is
/// nothing to pick at any of those points.
#[test]
fn center_line_tool_takes_a_hidden_hole_side_and_two_hidden_edges() {
    let (mut h, front) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    let hole = json!({"radius": 3, "height": 30, "base": [25, 40, -5], "axis": "Z", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    h.app.run("solid.cylinder", hole).unwrap();
    let pocket = json!({"length": 20, "width": 20, "height": 20, "corner": [70, 30, 5], "operation": "cut", "targets": ["Plate"], "name": "Pocket"});
    h.app.run("solid.box", pocket).unwrap();
    // On paper the hole's sides are x = 126 and 129, and the pocket's walls x = 150 and 160.
    let (side, walls) = ((126.0, 180.0), [(150.0, 181.0), (160.0, 181.0)]);
    let found = |h: &mut Harness, (x, y): (f32, f32)| {
        let at = json!({"sheet": "Sheet 1", "point_mm": [x, y], "band_mm": 0.5});
        h.app.run("drawing.scene.line", at).unwrap()["line"].clone()
    };
    for at in [side, walls[0], walls[1]] {
        assert_eq!(found(&mut h, at), Value::Null, "no visible line at {at:?}");
    }
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"visual_style": "visible_hidden"}})).unwrap();
    assert_eq!(found(&mut h, side)["source"]["kind"], "silhouette", "the hole's side is drawn hidden");
    for at in walls {
        assert_eq!(found(&mut h, at)["source"]["kind"], "edge", "a wall of the pocket is drawn hidden at {at:?}");
    }
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    let near = |got: &[[f64; 2]], want: [[f64; 2]; 2]| got.iter().zip(want).all(|(g, w)| (g[0] - w[0]).abs() < 1e-6 && (g[1] - w[1]).abs() < 1e-6);

    click_paper(&mut h, side.0, side.1);
    assert_eq!(centre_records(&h), (0, 1, 0), "one click places the hole's axis: {:?}", status(&h));
    let (ends, _) = only_centre_line(&mut h);
    assert!(near(&ends, [[25.0, 0.0], [25.0, 20.0]]), "from one end of the hole to the other: {ends:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(30);

    click_paper(&mut h, walls[0].0, walls[0].1);
    assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 1, "one hidden edge waits for another: {:?}", status(&h));
    click_paper(&mut h, walls[1].0, walls[1].1);
    assert_eq!(centre_records(&h), (0, 1, 0), "the second places the line: {:?}", status(&h));
    let (ends, _) = only_centre_line(&mut h);
    assert!(near(&ends, [[80.0, 5.0], [80.0, 20.0]]), "midway between the pocket's walls: {ends:?}");
}

/// Before any pick the card says what the tool takes, holes or edges. In German at 150% the hint
/// wraps inside the card, and the row's label shows whole.
#[test]
fn center_line_card_says_what_to_pick_and_wraps_it_in_german() {
    use crate::drawing_workspace::centre_line::result;
    let (mut h, _) = plate_sheet();
    crate::fonts::setup_fonts(&h.ctx);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    assert_eq!(result(&h.app).as_deref(), Some("Pick holes to join, one side of a hole for its axis, or two edges for the line between them."));
    assert!(crate::scenario::rect_of("dialog:row:Holes or edges").is_some(), "the row names both");

    h.app.preferences.language = "de".into();
    h.app.preferences.ui_scale = 1.5;
    h.frames(6);
    // The card reads it while a frame draws in the app's language; here no frame is running.
    let hint = {
        let _german = solidcraft_ui_text::scope("de");
        result(&h.app).unwrap()
    };
    assert!(hint.starts_with("Wählen Sie Bohrungen zum Verbinden"), "{hint}");
    let tokens = solidcraft_theme::Tokens::get();
    let one_line = |text: &str, size: f32| {
        let font = egui::FontId::proportional(size);
        h.ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE).size())
    };
    let card = crate::scenario::rect_of("dialog:card").unwrap();
    let shown = crate::scenario::rect_of("dialog:hint:drawing:center_line:result").unwrap();
    let line = one_line(&hint, tokens.font_body);
    assert!(card.contains_rect(shown), "the hint {shown:?} is inside the card {card:?}");
    assert!(line.x > shown.width() && shown.height() > line.y * 1.5, "it wraps: {shown:?}, {line:?} on one line");
    let label = crate::scenario::rect_of("dialog:label:Löcher, Kanten").unwrap();
    assert!(one_line("Löcher, Kanten", tokens.font_label).x <= label.width(), "the row's label is not cut off: {label:?}");
}

/// A click that would draw a centre line its view already has places nothing and says so (#32740):
/// either outline of a rod whose axis has its line, and the same two edges picked the other way
/// round. Before, each click put one more line on top. With the line undone, the click places it.
#[test]
fn center_line_tool_does_not_repeat_a_line_its_view_has() {
    let already = || Some(tr!("ui.drawing_centre_line_tool.already"));
    let mut h = rod_dimensioning();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    click_paper(&mut h, 140.0, 183.0);
    assert_eq!(centre_records(&h), (0, 1, 0), "{:?}", status(&h));
    let undo = h.app.session.undo.len();
    for y in [183.0, 177.0] {
        h.app.status = None;
        h.frames(30);
        click_paper(&mut h, 140.0, y);
        assert_eq!(status(&h), already(), "the outline at {y}");
        assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 1, 0), undo), "the outline at {y}: nothing changes");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(30);
    click_paper(&mut h, 140.0, 177.0);
    assert_eq!(centre_records(&h), (0, 1, 0), "with the line gone it is placed again: {:?}", status(&h));

    let mut h = windowed_plate();
    click_paper(&mut h, 150.0, 180.0);
    click_paper(&mut h, 160.0, 180.0);
    assert_eq!(centre_records(&h), (0, 1, 0), "{:?}", status(&h));
    let undo = h.app.session.undo.len();
    h.frames(30);
    click_paper(&mut h, 160.0, 180.0);
    click_paper(&mut h, 150.0, 180.0);
    assert_eq!(status(&h), already(), "the window's sides, the other way round");
    assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 1, 0), undo), "nothing changes");
    assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 1, "the first edge waits for another");
}

/// A plate 100 × 80 × 20 mm in component Part, placed once, seen face on in a 1:2 front view centred
/// at (140, 180) on A3, with a parts list, in the Drawing workspace: on paper the plate's bottom edge
/// is y = 175 from x = 115 to 165. The harness and Part's occurrence.
fn ballooned_plate() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    (h, part)
}

/// The Balloon tool points a balloon at the part whose edge is clicked: the first click picks the
/// edge, the next places the balloon there in one undo step, numbered by its part's row in the parts
/// list. The tool stays in hand for the next one; Esc drops a pick first, then leaves the tool, as
/// the Dimension tool's does. Its panel's Finish leaves the tool too.
#[test]
fn balloon_tool_points_a_balloon_at_the_part_clicked_and_stays_in_hand() {
    let (mut h, part) = ballooned_plate();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.balloon"));
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Balloon");
    let undo = h.app.session.undo.len();
    click_paper(&mut h, 125.0, 175.0);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().balloons.is_empty(), "the first click picks the edge and places nothing");
    assert!(crate::drawing_workspace::balloon::has_pick(&h.app));
    click_paper(&mut h, 100.0, 150.0);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    assert_eq!(drawing.balloons.len(), 1, "the second click places one");
    let balloon = drawing.balloons[0].clone();
    assert_eq!(balloon.edge.path, [part], "it numbers the part whose edge was clicked");
    assert_eq!(balloon.view, drawing.views[0].id);
    let centre = drawing.view_centre(balloon.view).unwrap();
    let [x, y] = balloon.at;
    assert!((x - (100.0 - centre.x)).abs() < 1.0 && (y - (150.0 - centre.y)).abs() < 1.0, "its centre is where the click was: {:?}", balloon.at);
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    let read = h.app.run("drawing.balloon.inspect", json!({"balloon": solidcraft_engine::doc::ids::encode(balloon.id)})).unwrap();
    assert_eq!((&read["status"], &read["row_status"], &read["item"]), (&json!("ok"), &json!("ok"), &json!("1")), "{read}");
    assert!(!crate::drawing_workspace::balloon::has_pick(&h.app), "the tool starts again");
    assert!(crate::drawing_workspace::placing_balloon(&h.app), "and stays in hand for the next balloon");

    click_paper(&mut h, 125.0, 175.0);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::drawing_workspace::balloon::has_pick(&h.app), "the first Esc drops the pick");
    assert!(crate::drawing_workspace::placing_balloon(&h.app), "and keeps the tool");
    click_paper(&mut h, 100.0, 120.0);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().balloons.len(), 1, "with no pick, a click on empty paper adds nothing");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::drawing_workspace::placing_balloon(&h.app), "the next Esc leaves the tool");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.balloon"));
    h.frames(4);
    finish_leaves(&mut h, crate::drawing_workspace::placing_balloon);
}

/// In a drawing of a plain part, with no components, the Balloon tool refuses the edge at the first
/// click, in plain words, and keeps no pick (#25430's hands-on check): before, it took the click and
/// the engine refused at the second click in its own words. Nothing changes, so undo still takes the
/// step before.
#[test]
fn balloon_tool_refuses_an_edge_of_the_designs_own_body_at_the_first_click() {
    let (mut h, _) = plate_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.balloon"));
    h.frames(4);
    let undo = h.app.session.undo.len();
    click_paper(&mut h, 125.0, 175.0);
    assert!(!crate::drawing_workspace::balloon::has_pick(&h.app), "the edge is not picked");
    let said = h.app.status.clone().map(|(text, _, error)| (text, error));
    assert_eq!(said, Some(("A balloon needs a part placed as a component. This edge is on the design's own body.".into(), true)));
    click_paper(&mut h, 100.0, 150.0);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().balloons.is_empty(), "nothing is placed");
    assert_eq!(h.app.session.undo.len(), undo, "and no step is added");
    assert!(crate::drawing_workspace::placing_balloon(&h.app), "the tool stays in hand");
}

/// The Center Mark tool marks the centre of the circle or arc clicked (#25430): one mark in one undo
/// step, on that edge of that view, with the automatic marks' overshoot, and the tool stays in hand
/// for the next. A click on a straight edge adds nothing and says why. Its panel ends with Finish
/// (D08), which leaves the tool; so does Esc.
#[test]
fn center_mark_tool_marks_a_clicked_circle_and_stays_in_hand() {
    let (mut h, front) = holed_plate_dimensioning();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Center Mark");
    let undo = h.app.session.undo.len();
    let marks = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().centre_marks.iter().map(|m| (**m).clone()).collect::<Vec<_>>();
    click_paper(&mut h, 125.0, 175.0);
    assert!(marks(&h).is_empty(), "a straight edge has no centre");
    assert_eq!(status(&h), Some("Pick a circle or arc."));
    assert_eq!(h.app.session.undo.len(), undo);
    click_paper(&mut h, 143.0, 180.0);
    let made = marks(&h);
    assert_eq!(made.len(), 1, "the hole's edge is marked");
    let view = solidcraft_engine::doc::ids::decode(&front).unwrap();
    assert_eq!((made[0].view, made[0].overshoot_mm), (view, solidcraft_engine::drawing_scene::CENTRE_MARK_OVERSHOOT_MM));
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    finish_leaves(&mut h, crate::drawing_workspace::placing_centre_mark);
    assert_eq!(marks(&h).len(), 1, "and keeps the mark it made");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::drawing_workspace::placing_centre_mark(&h.app), "Esc leaves the tool");
}

/// The Center Mark and Center Line tools start from the drawing's centre style (#32487). With none
/// of its own, the Center Line card starts at today's 2 mm. With the style's extension set to 4 mm,
/// a clicked hole's mark runs 4 mm past it, and the Center Line card starts at 4 mm.
#[test]
fn center_mark_and_center_line_tools_start_from_the_drawings_centre_style() {
    let (mut h, _) = holed_plate_dimensioning();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    assert_eq!(crate::drawing_workspace::centre_line::overshoot(&h.app).as_deref(), Some("2 mm"));
    finish_leaves(&mut h, crate::drawing_workspace::placing_centre_line);

    h.app.run("drawing.center_style.set", json!({"extension_mm": 4.0})).unwrap();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    click_paper(&mut h, 143.0, 180.0);
    let marks: Vec<f64> = h.app.session.drawing("drawing.inspect").unwrap().centre_marks.iter().map(|m| m.overshoot_mm).collect();
    assert_eq!(marks, [4.0], "the hole's mark runs the style's 4 mm past it");
    finish_leaves(&mut h, crate::drawing_workspace::placing_centre_mark);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_line"));
    h.frames(4);
    assert_eq!(crate::drawing_workspace::centre_line::overshoot(&h.app).as_deref(), Some("4 mm"));
}

/// Align to Edge (#32487) on the plate's sheet with the hole through its middle and its top right
/// edge chamfered 10 along the top and 5 down the side: the front view (1:2) draws the chamfer's
/// edge from (160, 185) to (165, 182.5) on paper. With the hole's mark selected, the sheet's menu
/// offers Align to Edge, and no Align to Sheet while the mark lies on the sheet's axes. Align to
/// Edge opens the Center Mark tool to pick the edge: a click on the round hole changes nothing and
/// says what to pick; a click on the chamfer's edge aligns the mark to it in one undo step and puts
/// the tool away. The menu then offers Align to Sheet, which puts the mark back in one step.
#[test]
fn align_marks_to_a_clicked_edge() {
    let (mut h, front) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    let cut = json!({"radius": 6, "height": 100, "base": [50, -10, 10], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    h.app.run("solid.cylinder", cut).unwrap();
    h.app.run("solid.chamfer", json!({"edges": [[100, 40, 20]], "distance": 10, "distance2": 5, "body": "Plate"})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    let added = h.app.run("drawing.center_mark.add", json!({"view": front, "edge": [56, 0, 10], "overshoot_mm": 2.0})).unwrap();
    let mark = solidcraft_engine::doc::ids::decode(added["mark"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let along = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().centre_mark(mark).unwrap().along.clone();
    let labels = |h: &Harness| -> Vec<String> {
        let menu = crate::context_menu::describe(&h.app);
        menu["items"].as_array().into_iter().flatten().filter_map(|item| item["label"].as_str().map(str::to_owned)).collect()
    };

    select_drawing_objects(&mut h, &[mark]);
    right_click_paper(&mut h);
    let rows = labels(&h);
    assert!(rows.iter().any(|row| row == "Align to Edge") && !rows.iter().any(|row| row == "Align to Sheet"), "{rows:?}");
    crate::context_menu::pick(&mut h.app, "Align to Edge").unwrap();
    h.frames(4);
    assert!(crate::drawing_workspace::placing_centre_mark(&h.app), "the Center Mark tool picks the edge");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Center Mark");

    let undo = h.app.session.undo.len();
    click_paper(&mut h, 143.0, 180.0);
    assert_eq!((along(&h), status(&h)), (None, Some(tr!("ui.drawing_centre_mark_tool.align_pick"))), "a round edge");
    assert_eq!(h.app.session.undo.len(), undo);
    click_paper(&mut h, 162.5, 183.75);
    let edge = along(&h).unwrap_or_else(|| panic!("not aligned: {:?}", status(&h)));
    assert!(edge.body == "Plate" && !edge.name.is_empty(), "{edge:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(!crate::drawing_workspace::placing_centre_mark(&h.app), "and the tool is put away");

    select_drawing_objects(&mut h, &[mark]);
    right_click_paper(&mut h);
    crate::context_menu::pick(&mut h.app, "Align to Sheet").unwrap();
    h.frames(2);
    assert_eq!(along(&h), None, "back on the sheet's axes");
    assert_eq!(h.app.session.undo.len(), undo + 2, "in one undo step");
}

/// #25975's curve where two fillets meet is round as the front view draws it, but no circle in the
/// model, so it has no centre to mark. Center Mark passes over it as it does a straight edge: the
/// click says what to pick and marks nothing.
#[test]
fn the_centre_mark_tool_passes_over_a_curve_with_no_model_centre() {
    let (mut h, _) = fillets_meeting_at_a_corner();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    let undo = h.app.session.undo.len();
    click_paper(&mut h, 125.586, 184.414);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().centre_marks.is_empty());
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_mark_tool.not_round")));
    assert_eq!(h.app.session.undo.len(), undo);
}

/// A round disc, 20 across and 6 high, with its top edge filleted 2 mm, seen from above in a 1:1 top
/// view centred at (140, 180); the Center Mark tool is on. The disc's rim is a circle of radius 10
/// about (140, 180) on paper, which the fillet's torus face also outlines: two strokes at the same
/// place, the outline painted later.
fn filleted_disc_centre_marking() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 6, "base": [0, 0, 0], "axis": "Z", "body_name": "Disc"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[10, 0, 6]], "radius": 2, "tangent_chain": false})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [140, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    h
}

/// #33115: a filleted edge draws strokes almost on top of each other, and the Center Mark tool took
/// the nearest one and gave up when that was the fillet's outline. Anywhere on the disc's rim, a
/// click marks that circle's centre: where the rim is drawn as an edge as well as the torus's
/// outline, the edge is taken though the outline is nearer; where only the outline is drawn, the
/// rim the outline traces is. A click beside the rim, on neither, marks nothing.
#[test]
fn center_mark_tool_marks_a_circle_beside_a_fillets_outline() {
    // The rim at 90, 135, 180 and 270 degrees about the disc's centre, in paper millimetres.
    for (deg, (x, y)) in [(90, (140.0, 190.0)), (135, (132.93, 187.07)), (180, (130.0, 180.0)), (270, (140.0, 170.0))] {
        let mut h = filleted_disc_centre_marking();
        let line = h.app.run("drawing.scene.line", json!({"sheet": "Sheet 1", "point_mm": [x, y], "band_mm": 0.3})).unwrap();
        let undo = h.app.session.undo.len();
        click_paper(&mut h, x, y);
        let marks = h.app.session.drawing("drawing.inspect").unwrap().centre_marks.len();
        assert_eq!((marks, status(&h)), (1, None), "a click at {deg} degrees marks the rim; the nearest line there is {line}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    }
    let mut h = filleted_disc_centre_marking();
    click_paper(&mut h, 150.0, 195.0);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().centre_marks.is_empty(), "paper beside the disc has no circle");
}

/// The rim a fillet's outline traces is marked in a turned view too: a rounded end seen along its
/// axis, where no edge is drawn under the outline. (A broken view takes no center marks.)
#[test]
fn center_mark_tool_marks_the_traced_rim_in_turned_views() {
    let tongue = [
        ("solid.box", json!({"length": 30, "width": 20, "height": 8, "corner": [0, -10, 0], "body_name": "Tongue"})),
        ("solid.cylinder", json!({"radius": 10, "height": 8, "base": [0, 0, 0], "operation": "join", "targets": ["Tongue"]})),
        ("solid.fillet", json!({"edges": [[-10, 0, 8], [-10, 0, 0]], "radius": 2})),
    ];
    // Where the round end's far point is on paper, to search for it from: 20 left of the view's
    // centre, turned about it.
    for (turn, from, step) in [(30.0, (119.21, 168.0), (0.0433, 0.025)), (90.0, (140.0, 156.0), (0.0, 0.05))] {
        let (mut h, _) = top_view_dimensioning(&tongue, Some(("drawing.view.edit", json!({"set": {"rotation": turn}}))));
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
        h.frames(4);
        let (x, y) = first_line(&mut h, from, step, 200, |s| s["kind"] == "silhouette");
        click_paper(&mut h, x, y);
        let marks = h.app.session.drawing("drawing.inspect").unwrap().centre_marks.len();
        assert_eq!((marks, status(&h)), (1, None), "turned {turn}");
    }
}

/// A plate 100 × 80 × 20 mm lying flat, as plates are usually drawn, with five Ø6 through holes
/// along Z: one in the middle, at (50, 40), and four 20 mm round it, at (30, 40), (70, 40), (50, 20)
/// and (50, 60). The 1:2 front view at (140, 180) shows no hole; the view projected above it shows
/// each as a circle of radius 1.5 on paper: one at its centre, the others 10 mm left of, right of,
/// below and above it, whichever side the drawing's projection shows there. In the Drawing
/// workspace with no tool in hand. The harness, the projected view and its centre.
fn flat_plate_with_through_holes() -> (Harness, u64, Vec2) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
    for (i, (x, y)) in [(30, 40), (70, 40), (50, 20), (50, 60), (50, 40)].into_iter().enumerate() {
        let cut = json!({"radius": 3, "height": 40, "base": [x, y, -10], "axis": "Z", "operation": "cut", "targets": ["Plate"], "name": format!("Hole {i}")});
        h.app.run("solid.cylinder", cut).unwrap();
    }
    h.app.run("drawing.create", json!({})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap()["view"].clone();
    let top = h.app.run("drawing.view.projected", json!({"parent": front, "side": "above"})).unwrap();
    let top = solidcraft_engine::doc::ids::decode(top["view"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let centre = h.app.session.drawing("drawing.inspect").unwrap().view_centre(top).unwrap();
    (h, top, centre)
}

/// The right-hand point of a rim of [`flat_plate_with_through_holes`]'s projected view, on paper:
/// the hole at its centre (`[0, 0]`), or the one 10 mm right of it (`[1, 0]`), left (`[-1, 0]`),
/// above (`[0, 1]`) or below (`[0, -1]`).
fn rim(centre: Vec2, [x, y]: [f64; 2]) -> (f32, f32) {
    ((centre.x + 10.0 * x + 1.5) as f32, (centre.y + 10.0 * y) as f32)
}

/// Starts drawing tool `id` with a click on its ribbon button, as Cam did.
fn from_the_ribbon(h: &mut Harness, id: &str) {
    h.app.ui.tab = "DRAWING ANNOTATE".into();
    h.frames(4);
    h.step(&json!({"click": {"handle": format!("button:{id}")}})).unwrap();
    h.frames(4);
}

/// A right-click on empty paper, below the views.
fn right_click_paper(h: &mut Harness) {
    h.step(&json!({"click": on_screen(100.0, 120.0), "button": "right"})).unwrap();
    h.frames(2);
}

/// Cam's case (v0.64.0): Center Mark from the ribbon, on a plate lying flat whose through holes are
/// circles only in the view projected from the front view. Each click on a hole's rim marks it at
/// once, each mark its own undo step as each placed balloon or note is, and the tool stays in hand.
/// A right-click is Finish: it keeps the marks, puts the tool away and opens no menu.
#[test]
fn center_mark_from_the_ribbon_marks_each_hole_clicked_in_a_projected_view_at_once() {
    let (mut h, top, c) = flat_plate_with_through_holes();
    from_the_ribbon(&mut h, "drawing.centre_mark");
    assert!(crate::drawing_workspace::placing_centre_mark(&h.app), "the ribbon's Center Mark is in hand");
    let undo = h.app.session.undo.len();
    for (n, side) in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0]].into_iter().enumerate() {
        h.frames(30);
        let (x, y) = rim(c, side);
        click_paper(&mut h, x, y);
        let marks = &h.app.session.drawing("drawing.inspect").unwrap().centre_marks;
        assert_eq!(marks.len(), n + 1, "click {n} marks its hole at once ({:?})", status(&h));
        assert!(marks.iter().all(|mark| mark.view == top), "on the projected view");
        assert_eq!(h.app.session.undo.len(), undo + n + 1, "one undo step for each mark");
        assert!(crate::drawing_workspace::placing_centre_mark(&h.app), "the tool stays in hand");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(centre_records(&h), (2, 0, 0), "an undo takes back the last mark only");

    right_click_paper(&mut h);
    assert!(!crate::drawing_workspace::placing_centre_mark(&h.app), "a right-click puts the tool away");
    assert!(menu_labels(&h).is_empty(), "and opens no menu: {:?}", menu_labels(&h));
    assert_eq!(centre_records(&h), (2, 0, 0), "the marks made stay");
}

/// Clicks the rim of the flat plate's hole at `side` ([`rim`]), after the double-click time.
fn click_hole(h: &mut Harness, centre: Vec2, side: [f64; 2]) {
    h.frames(30);
    let (x, y) = rim(centre, side);
    click_paper(h, x, y);
}

/// Presses the tool card's Finish.
fn press_finish(h: &mut Harness) {
    let at = h.widget("Finish").expect("the card's Finish");
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
}

/// Center Line from the ribbon, in the flat plate's projected view (Cam, 14 Dec): the second hole
/// makes a centre line at once, in one undo step. Finish, or a right-click, keeps the line and the
/// tool in hand for the next one; with nothing started it puts the tool away, opening no menu.
/// Escape drops a line being made, taking it off the sheet; with nothing started it puts the tool
/// away.
#[test]
fn center_line_finish_keeps_each_line_and_the_tool_until_nothing_is_started() {
    use crate::drawing_workspace::{centre_line::picked, placing_centre_line};
    let (mut h, _, c) = flat_plate_with_through_holes();
    from_the_ribbon(&mut h, "drawing.centre_line");
    assert!(placing_centre_line(&h.app), "the ribbon's Center Line is in hand");
    let undo = h.app.session.undo.len();
    click_hole(&mut h, c, [1.0, 0.0]);
    assert_eq!(centre_records(&h), (0, 0, 0), "one hole makes nothing yet");
    click_hole(&mut h, c, [-1.0, 0.0]);
    assert_eq!(centre_records(&h), (2, 1, 0), "the second hole makes a mark on each and a centre line at once ({:?})", status(&h));
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");

    right_click_paper(&mut h);
    assert!(placing_centre_line(&h.app), "a right-click keeps the line and the tool");
    assert!(menu_labels(&h).is_empty(), "and opens no menu: {:?}", menu_labels(&h));
    assert_eq!((centre_records(&h), picked(&h.app)), ((2, 1, 0), 0), "the next hole starts a new line");
    right_click_paper(&mut h);
    assert!(!placing_centre_line(&h.app), "a second right-click, with nothing started, puts the tool away");
    assert!(menu_labels(&h).is_empty(), "with no menu: {:?}", menu_labels(&h));

    from_the_ribbon(&mut h, "drawing.centre_line");
    click_hole(&mut h, c, [0.0, 1.0]);
    click_hole(&mut h, c, [0.0, -1.0]);
    press_finish(&mut h);
    assert!(placing_centre_line(&h.app), "Finish keeps the line and the tool");
    assert_eq!((centre_records(&h), picked(&h.app)), ((4, 2, 0), 0));
    press_finish(&mut h);
    assert!(!placing_centre_line(&h.app), "Finish with nothing started puts the tool away");
    assert_eq!(centre_records(&h), (4, 2, 0));

    from_the_ribbon(&mut h, "drawing.centre_line");
    click_hole(&mut h, c, [1.0, 0.0]);
    click_hole(&mut h, c, [0.0, 1.0]);
    assert_eq!(centre_records(&h), (6, 3, 0));
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(placing_centre_line(&h.app), "Escape drops the line being made and keeps the tool");
    assert_eq!((centre_records(&h), picked(&h.app)), ((4, 2, 0), 0), "taking it off the sheet");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!placing_centre_line(&h.app), "Escape with nothing started puts the tool away");
    assert_eq!(centre_records(&h), (4, 2, 0), "and keeps the lines finished before");
}

/// The model length of the open drawing's first centre line: the distance between the
/// hole centres it joins.
fn first_line_length(h: &mut Harness) -> f64 {
    let line = h.app.session.drawing("drawing.inspect").unwrap().centre_lines[0].id;
    let read = h.app.run("drawing.center_line.inspect", json!({"line": solidcraft_engine::doc::ids::encode(line)})).unwrap();
    let [a, b]: [[f64; 3]; 2] = serde_json::from_value(read["points"].clone()).unwrap();
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt()
}

/// Cam's rule (14 Dec), with real clicks on the flat plate: a hole in line with a centre line's
/// holes makes the line longer, through it; a third hole off the line turns the set into a pitch
/// circle, which a fourth hole on it joins; a hole on neither is refused, saying why, and the set
/// stays as it was. Each change is one undo step.
#[test]
fn center_line_grows_a_line_turns_three_holes_into_a_pitch_circle_and_refuses_a_hole_on_neither() {
    use crate::drawing_workspace::centre_line::{picked, result};
    let (mut h, _, c) = flat_plate_with_through_holes();
    from_the_ribbon(&mut h, "drawing.centre_line");
    let undo = h.app.session.undo.len();
    click_hole(&mut h, c, [0.0, 0.0]);
    click_hole(&mut h, c, [1.0, 0.0]);
    assert_eq!(centre_records(&h), (2, 1, 0), "two holes: a centre line ({:?})", status(&h));
    assert!((first_line_length(&mut h) - 20.0).abs() < 1e-6, "between the middle hole and the right one");
    click_hole(&mut h, c, [-1.0, 0.0]);
    assert_eq!(centre_records(&h), (3, 1, 0), "a hole in line: one longer line, a mark on each hole");
    assert!((first_line_length(&mut h) - 40.0).abs() < 1e-6, "between the end holes, through the middle one");
    assert_eq!(result(&h.app).as_deref(), Some("3 holes in line: a center mark on each and a center line through them."));
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step for each change");
    click_hole(&mut h, c, [0.0, 1.0]);
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.on_neither")), "a hole off a line of three is on no circle with them");
    assert_eq!((centre_records(&h), picked(&h.app), h.app.session.undo.len()), ((3, 1, 0), 3, undo + 2), "the line stays as it was");

    right_click_paper(&mut h);
    click_hole(&mut h, c, [-1.0, 0.0]);
    click_hole(&mut h, c, [0.0, 1.0]);
    assert_eq!(centre_records(&h), (5, 2, 0), "a new set: a centre line");
    click_hole(&mut h, c, [1.0, 0.0]);
    assert_eq!(centre_records(&h), (3, 1, 1), "a third hole off the line: a pitch circle instead");
    assert_eq!(result(&h.app).as_deref(), Some("3 holes: a pitch circle through them."));
    click_hole(&mut h, c, [0.0, -1.0]);
    let circles = &h.app.session.drawing("drawing.inspect").unwrap().centre_circles;
    assert_eq!((circles.len(), circles[0].holes.len()), (1, 4), "a fourth hole on the circle joins it");
    let undo = h.app.session.undo.len();
    click_hole(&mut h, c, [0.0, 0.0]);
    assert_eq!(status(&h), Some(tr!("ui.drawing_centre_line_tool.on_neither")), "the middle hole is on neither");
    assert_eq!((centre_records(&h), picked(&h.app), h.app.session.undo.len()), ((3, 1, 1), 4, undo), "the circle stays as it was");

    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().centre_circles[0].holes.len(), 3, "an undo takes back the fourth hole");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(centre_records(&h), (5, 2, 0), "the next takes back the circle, leaving the line");
}

/// A click with Center Mark or Center Line that picks nothing says why on the status line and
/// changes nothing: no hole's edge there (empty paper, or a view's lines out of reach), a view
/// shaded with no edges, and the tool's own card, which takes a click meant for the sheet under it.
#[test]
fn centre_tools_say_why_a_click_picked_nothing() {
    let (mut h, top, c) = flat_plate_with_through_holes();
    let view = solidcraft_engine::doc::ids::encode(top);
    h.app.run("drawing.view.edit", json!({"view": view, "set": {"visual_style": "shaded"}})).unwrap();
    settle(&mut h);
    for tool in ["drawing.centre_mark", "drawing.centre_line"] {
        from_the_ribbon(&mut h, tool);
        let undo = h.app.session.undo.len();
        let said = |h: &mut Harness, at: (f32, f32)| {
            h.app.status = None;
            h.frames(30);
            click_paper(h, at.0, at.1);
            status(h).map(str::to_owned)
        };
        assert_eq!(said(&mut h, rim(c, [1.0, 0.0])).as_deref(), Some(tr!("ui.drawing_hole_pick.shaded")), "{tool}: on the shaded view");
        assert_eq!(said(&mut h, (140.0, 180.0)).as_deref(), Some(tr!("ui.drawing_hole_pick.no_hole")), "{tool}: inside the front view");
        assert_eq!(said(&mut h, (100.0, 120.0)).as_deref(), Some(tr!("ui.drawing_hole_pick.no_hole")), "{tool}: on empty paper");
        h.app.status = None;
        h.step(&json!({"click": {"handle": "dialog:title"}})).unwrap();
        h.frames(2);
        assert_eq!(status(&h), Some(tr!("ui.drawing_tool_card.covers_sheet")), "{tool}: on the tool's card");
        assert_eq!((centre_records(&h), h.app.session.undo.len()), ((0, 0, 0), undo), "{tool}: nothing changes");
        assert_eq!(crate::drawing_workspace::centre_line::picked(&h.app), 0, "{tool}: nothing is picked");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
    }
}

/// Insert Image (#19031): the button asks for a picture, whose frame then follows the pointer at its
/// own size, its pixels at the sheet's resolution. A click places it centred there in one undo step
/// and ends the tool. Its panel's Finish leaves the tool and places nothing. The scenario's picture is
/// 200 x 100 pixels.
#[test]
fn insert_image_places_a_chosen_picture_at_its_size_where_clicked() {
    let (mut h, _) = plate_sheet();
    h.step(&json!({"make_image": "pic.png"})).unwrap();
    h.step(&json!({"choose_file": "pic.png"})).unwrap();
    let undo = h.app.session.undo.len();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.image"));
    h.frames(4);
    assert!(crate::drawing_workspace::placing_image(&h.app), "the picture follows the pointer");
    let dpi = h.app.session.drawing("drawing.inspect").unwrap().sheets[0].dpi;
    let (w, ht) = (200.0 * 25.4 / dpi, 100.0 * 25.4 / dpi);
    click_paper(&mut h, 300.0, 100.0);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    assert_eq!(drawing.sheet_images.len(), 1, "one picture is placed");
    let [x0, y0, x1, y1] = drawing.sheet_images[0].rect_mm;
    let want = [300.0 - w / 2.0, 100.0 - ht / 2.0, 300.0 + w / 2.0, 100.0 + ht / 2.0];
    for (got, want) in [x0, y0, x1, y1].into_iter().zip(want) {
        assert!((got - want).abs() < 0.5, "centred where clicked, at its size: {:?} for {want:?}", drawing.sheet_images[0].rect_mm);
    }
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(!crate::drawing_workspace::placing_image(&h.app), "and the tool ends");
    h.step(&json!({"choose_file": "pic.png"})).unwrap();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.image"));
    h.frames(4);
    finish_leaves(&mut h, crate::drawing_workspace::placing_image);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheet_images.len(), 1, "Finish places nothing");
}

/// A title block text cell's right-click menu (#19031): Logo... puts the chosen picture in that cell
/// of that sheet, one undo step, and then offers Remove Logo, which shows the cell's text again.
#[test]
fn a_title_block_cells_menu_sets_and_removes_its_logo() {
    use solidcraft_engine::geom::title_block::CellKind;
    let (mut h, _) = plate_sheet();
    h.app.run("drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "built-in"})).unwrap();
    settle(&mut h);
    let logo = |h: &Harness, name: &str| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let block = drawing.sheets[0].title_block.as_ref().unwrap();
        block.cells.iter().find(|cell| cell.name == name).and_then(|cell| match &cell.kind {
            CellKind::Text(text) => text.image,
            CellKind::ProjectionSymbol => None,
        })
    };
    let (name, centre) = {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let record = &drawing.sheets[0];
        let layout = record.title_block_layout().unwrap().unwrap();
        let cells = record.title_block.as_ref().unwrap().cells.iter().zip(&layout.cells);
        let (cell, placed) = cells.into_iter().find(|(cell, _)| matches!(cell.kind, CellKind::Text(_))).unwrap();
        (cell.name.clone(), placed.rect.center())
    };
    h.step(&json!({"make_image": "logo.png"})).unwrap();
    h.step(&json!({"click": on_screen(centre.x, centre.y), "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert!(rows.iter().any(|row| row == "Logo\u{2026}") && !rows.iter().any(|row| row == "Remove Logo"), "{rows:?}");
    let undo = h.app.session.undo.len();
    h.step(&json!({"choose_file": "logo.png"})).unwrap();
    crate::context_menu::pick(&mut h.app, "Logo\u{2026}").unwrap();
    h.frames(4);
    assert!(logo(&h, &name).is_some(), "the cell shows the picture");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    h.step(&json!({"click": on_screen(centre.x, centre.y), "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Remove Logo").unwrap();
    h.frames(3);
    assert_eq!(logo(&h, &name), None, "Remove Logo shows its text again");
    assert_eq!(h.app.session.undo.len(), undo + 2);
}

/// A balloon's panel: selecting the balloon alone shows it, with the number its parts list gives it.
/// With two lists it reads none until one is chosen, and OK chooses it in one undo step. The menu's
/// Edit Balloon opens the same panel, and Delete and Ctrl+Z take the balloon away and back, as for
/// anything on the sheet.
#[test]
fn a_balloons_panel_shows_its_number_and_chooses_its_parts_list() {
    use crate::drawing_workspace::balloon::number_shown;
    let (mut h, part) = ballooned_plate();
    let encode = solidcraft_engine::doc::ids::encode;
    h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let lists: Vec<u64> = drawing
        .tables
        .iter()
        .filter(|table| matches!(table.kind, solidcraft_engine::doc::drawing::table::Kind::PartsList(_)))
        .map(|table| table.id)
        .collect();
    assert_eq!(lists.len(), 2);
    // On the plate's bottom front edge, its centre at (140 - 40, 180 - 30) on paper.
    let params = json!({"view": encode(drawing.views[0].id), "edge": {"point": [50, 0, 0], "path": [part]}, "at": [-40, -30]});
    let added = h.app.run("drawing.balloon.add", params).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let read = |h: &mut Harness| h.app.run("drawing.balloon.inspect", json!({"balloon": encode(balloon)})).unwrap();
    let named = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon).map(|b| b.parts_list);
    assert_eq!(read(&mut h)["row_status"], "no_list", "two lists: it reads none until it names one");

    h.step(&json!({"click": on_screen(100.0, 150.0)})).unwrap();
    h.frames(4);
    assert!(in_a_card(&h), "the selected balloon's options show, in its card");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Balloon");
    assert_eq!(number_shown(&h.app), Some(None), "no number to show yet");
    h.step(&json!({"click": {"handle": "drawing:balloon:parts_list"}})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Parts list 1 · Sheet 1"})).unwrap();
    h.frames(2);
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    assert_eq!(named(&h), Some(lists.first().copied()), "OK names the list chosen");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert_eq!(read(&mut h)["item"], "1", "{}", read(&mut h));
    assert!(crate::scenario::rect_of("dialog:card").is_none(), "OK closes the card");

    h.step(&json!({"click": on_screen(100.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows: Vec<String> = crate::context_menu::describe(&h.app)["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(&rows[..2], ["Edit Balloon", "Delete"], "{rows:?}");
    crate::context_menu::pick(&mut h.app, "Edit Balloon").unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Balloon", "Edit opens its options");
    assert_eq!(number_shown(&h.app), Some(Some("1".to_owned())), "with its number");

    let undo = h.app.session.undo.len();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(4);
    assert_eq!(named(&h), None, "Delete takes the selected balloon away");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    assert_eq!(named(&h), Some(lists.first().copied()), "Ctrl+Z brings it back");
}

/// A balloon's panel keeps its parts-list choice by list, not by row (CodeRabbit on #25431): with
/// lists A, B and C and the panel open on a balloon that names B, deleting A leaves B chosen, and
/// OK changes nothing.
#[test]
fn a_balloons_parts_list_choice_survives_a_list_deleted_before_it() {
    let (mut h, part) = ballooned_plate();
    let encode = solidcraft_engine::doc::ids::encode;
    for _ in 0..2 {
        h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    }
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let lists: Vec<u64> = drawing
        .tables
        .iter()
        .filter(|table| matches!(table.kind, solidcraft_engine::doc::drawing::table::Kind::PartsList(_)))
        .map(|table| table.id)
        .collect();
    assert_eq!(lists.len(), 3);
    let params = json!({"view": encode(drawing.views[0].id), "edge": {"point": [50, 0, 0], "path": [part]}, "at": [-40, -30]});
    let added = h.app.run("drawing.balloon.add", params).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    h.app.run("drawing.balloon.edit", json!({"balloon": encode(balloon), "set": {"parts_list": encode(lists[1])}})).unwrap();
    settle(&mut h);
    let named = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon).map(|b| b.parts_list);
    h.step(&json!({"click": on_screen(100.0, 150.0)})).unwrap();
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Balloon");
    h.app.run("drawing.table.delete", json!({"table": encode(lists[0])})).unwrap();
    h.frames(4);
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    assert_eq!(named(&h), Some(Some(lists[1])), "the balloon still names B");
    assert_eq!(h.app.session.undo.len(), undo, "OK had nothing to change");
}

/// A balloon's panel reads the list the balloon names again when the design changes under it, so
/// an untouched OK doesn't put back a list changed elsewhere (CodeRabbit on #19943). An undo
/// changes the selection, which the panel follows, so it closes the panel instead.
#[test]
fn a_balloons_panel_rereads_its_list_when_the_balloon_changes() {
    let (mut h, part) = ballooned_plate();
    let encode = solidcraft_engine::doc::ids::encode;
    h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let lists: Vec<u64> = drawing
        .tables
        .iter()
        .filter(|table| matches!(table.kind, solidcraft_engine::doc::drawing::table::Kind::PartsList(_)))
        .map(|table| table.id)
        .collect();
    let params = json!({"view": encode(drawing.views[0].id), "edge": {"point": [50, 0, 0], "path": [part]}, "at": [-40, -30]});
    let added = h.app.run("drawing.balloon.add", params).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    h.app.run("drawing.balloon.edit", json!({"balloon": encode(balloon), "set": {"parts_list": encode(lists[0])}})).unwrap();
    settle(&mut h);
    let named = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon).map(|b| b.parts_list);
    h.step(&json!({"click": on_screen(100.0, 150.0)})).unwrap();
    h.frames(4);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), "Balloon");
    h.step(&json!({"click": {"handle": "drawing:balloon:parts_list"}})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Parts list 2 · Sheet 1"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames(4);
    assert_eq!(named(&h), Some(Some(lists[1])), "Apply names list 2");
    // The list changes outside the panel, which stays open on the balloon.
    h.app.run("drawing.balloon.edit", json!({"balloon": encode(balloon), "set": {"parts_list": encode(lists[0])}})).unwrap();
    h.frames(4);
    assert!(in_a_card(&h), "the card stays open");
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    assert_eq!(named(&h), Some(Some(lists[0])), "an untouched OK keeps the list the balloon names now");
    assert_eq!(h.app.session.undo.len(), undo, "and adds no step");
}

/// A dimension's record without its id: two placed alike have the same one.
fn record_of(read: &Value) -> Value {
    let mut record = read["record"].clone();
    record.as_object_mut().unwrap().remove("id");
    record
}

#[test]
fn dimension_placement_defaults_to_the_docked_panel() {
    let (mut h, _) = holed_plate_dimensioning();
    assert!(crate::drawing_workspace::inspector_visible(&h.app));
    assert!(crate::scenario::rect_of("dialog:card").is_none());
    let before = h.app.session.undo.len();
    click_paper(&mut h, 125.0, 175.0);
    assert!(crate::drawing_workspace::dimension::has_picks(&h.app));
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(2);
    assert!(!crate::drawing_workspace::placing_dimension(&h.app));
    assert_eq!(h.app.session.undo.len(), before);
}

#[test]
fn dimension_finish_waits_for_a_preview_then_places_it_once() {
    use crate::drawing_workspace::{dimension, finish_tool, placing_dimension};
    let (mut h, _) = holed_plate_dimensioning();
    h.app.preferences.drawing_dimension_card = true;
    let count = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    let before = (count(&h), h.app.session.undo.len());
    click_paper(&mut h, 125.0, 175.0);
    // Changing the option invalidates the preview until the pointer returns to the sheet.
    assert!(dimension::set_overall(&mut h.app, true));
    h.app.status = None;
    assert!(!finish_tool(&mut h.app));
    assert!(placing_dimension(&h.app) && dimension::has_picks(&h.app));
    assert_eq!(status(&h), Some(tr!("ui.drawing_dimension_tool.place")));
    assert_eq!((count(&h), h.app.session.undo.len()), before);

    h.step(&json!({"move": on_screen(140.0, 160.0)})).unwrap();
    h.frames(2);
    finish_leaves(&mut h, placing_dimension);
    assert_eq!((count(&h), h.app.session.undo.len()), (before.0 + 1, before.1 + 1));
}

#[test]
fn dimension_finish_keeps_both_picks_and_reports_a_refused_preview() {
    use crate::drawing_workspace::{dimension, placing_dimension};
    let mut h = rod_dimensioning();
    h.app.preferences.drawing_dimension_card = true;
    let before = h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 140.0, 177.0);
    h.step(&json!({"move": on_screen(140.0, 190.0)})).unwrap();
    h.frames(2);
    let why = dimension::refusal(&h.app).unwrap().to_owned();
    h.app.status = None;
    crate::test_support::click(&mut h, "dialog:cancel"); // The placing card's Finish.
    assert!(placing_dimension(&h.app) && in_a_card(&h));
    assert_eq!(dimension::picked_shapes(&h.app).len(), 2);
    assert_eq!(status(&h), Some(why.as_str()));
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before);
}

/// The Dimension card has the docked panel's direction rows, in the same order, and they set the same
/// way: Rotated along the plate's left edge, picked for it, measures that edge's 20 mm.
#[test]
fn dimension_card_measures_the_way_its_direction_rows_say_as_the_docked_panel_does() {
    for card in [false, true] {
        let (mut h, _) = holed_plate_dimensioning();
        h.app.preferences.drawing_dimension_card = card;
        h.frames(3);
        assert_eq!(in_a_card(&h), card);
        assert!(h.widget("Pick edge").is_none(), "only Rotated has its angle and Pick edge");
        h.step(&json!({"widget": "Auto"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Rotated"})).unwrap();
        h.frames(3);
        let rows = ["Rotated", "Angle", "Pick edge", tr!("ui.drawing_dimension_tool.prefer_hidden")];
        let down: Vec<f64> = rows.iter().map(|row| h.widget(row).unwrap_or_else(|| panic!("card {card}: no {row}"))[1]).collect();
        assert!(down.is_sorted_by(|a, b| a < b), "card {card}: {down:?}");

        let told = |id: &str| crate::scenario::rect_of(&format!("dialog:report:{id}")).is_some();
        assert!(!told("ui.drawing_dimension_tool.not_an_angle"));
        h.step(&json!({"widget": "Pick edge"})).unwrap();
        h.frames(2);
        click_paper(&mut h, 115.0, 180.0);
        assert!(!crate::drawing_workspace::dimension::has_picks(&h.app), "card {card}: the edge gives the way, it isn't picked");
        let read = dimension_of(&mut h, &[(115.0, 180.0)], (105.0, 180.0));
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "card {card}: {read}");
    }
}

/// The Dimension card's Angle field takes what is typed: words are refused in the card and by
/// Finish, which keeps the pick, and 30 degrees measures the plate's 100 mm edge along that way.
#[test]
fn dimension_card_takes_a_typed_angle() {
    use crate::drawing_workspace::dimension::choose_rotated;
    let (mut h, _) = holed_plate_dimensioning();
    h.app.preferences.drawing_dimension_card = true;
    choose_rotated(&mut h.app);
    h.frames(3);
    click_paper(&mut h, 125.0, 175.0);
    let before = dimension_ids(&h);
    for (typed, wrong) in [("thirty", true), ("30", false)] {
        h.run(&json!([{"click": {"handle": "drawing:dimension:angle"}}, {"key": "A", "cmd": true}, {"text": typed}])).unwrap();
        h.frames(3);
        assert_eq!(crate::scenario::rect_of("dialog:report:ui.drawing_dimension_tool.not_an_angle").is_some(), wrong, "{typed}");
        if wrong {
            h.app.status = None;
            crate::test_support::click(&mut h, "dialog:cancel"); // The placing card's Finish.
            assert_eq!(status(&h), Some(tr!("ui.drawing_dimension_tool.not_an_angle")));
            assert!(crate::drawing_workspace::dimension::has_picks(&h.app) && in_a_card(&h));
            assert_eq!(dimension_ids(&h), before);
        }
    }
    click_paper(&mut h, 140.0, 160.0);
    let read = added_dimension(&mut h, &before);
    assert!((number(&read["value"]) - 100.0 * cad_geom::det::sin_cos(30f64.to_radians()).1).abs() < 1e-6, "{read}");
}

/// Enter places the dimension the picks make where its preview is, as a click there does (#22661):
/// the plate's bottom edge, then Enter with the pointer above the view, off every edge. It is the
/// same dimension a click at that place adds, the picks are gone and the tool is still in hand.
#[test]
fn dimension_tool_enter_places_the_dimension_where_its_preview_is() {
    use crate::drawing_workspace::dimension::picked_shapes;
    let (mut h, _) = holed_plate_dimensioning();
    let mut before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.0, 175.0);
    h.step(&json!({"move": on_screen(140.0, 160.0)})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    let by_enter = added_dimension(&mut h, &before);
    assert!(picked_shapes(&h.app).is_empty(), "the tool starts again");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool is still in hand");
    before = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    click_paper(&mut h, 125.0, 175.0);
    click_paper(&mut h, 140.0, 160.0);
    let by_click = added_dimension(&mut h, &before);
    assert_eq!(record_of(&by_enter), record_of(&by_click), "Enter places what a click there places");
}

/// Where the engine won't place the dimension, Enter does what a click does: it adds nothing, keeps
/// the picks and says why in the engine's words (#20181). The rod's two outlines, with the pointer
/// inside the rod's length.
#[test]
fn dimension_tool_enter_where_it_cannot_place_adds_nothing_and_says_why() {
    use crate::drawing_workspace::dimension::{picked_shapes, refusal};
    let mut h = rod_dimensioning();
    let before = h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    click_paper(&mut h, 140.0, 183.0);
    click_paper(&mut h, 140.0, 177.0);
    h.step(&json!({"move": on_screen(140.0, 190.0)})).unwrap();
    h.frames(2);
    assert!(refusal(&h.app).is_some(), "the panel already says why");
    // The status bar is cleared first, so the reason below is the one Enter gives.
    h.app.status = None;
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), before, "nothing is placed");
    assert_eq!(picked_shapes(&h.app).len(), 2, "the picks stay");
    let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
    assert!(status.contains("Place it past an end"), "{status}");
    // The message log holds the reason once: `run` reports it, and nothing writes it again.
    let logged: u32 = h.app.messages.iter().filter(|m| m.text.contains("Place it past an end")).map(|m| m.count).sum();
    assert_eq!(logged, 1, "the reason is logged once");
}

/// Enter places nothing without a pick, and leaves a focused button its own Enter: the tool takes
/// it only while a placeable preview shows and the keyboard is free.
#[test]
fn dimension_tool_enter_without_a_dimension_changes_nothing() {
    let (mut h, _) = holed_plate_dimensioning();
    let count = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    let before = count(&h);
    h.step(&json!({"move": on_screen(140.0, 160.0)})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(count(&h), before, "no pick, nothing placed");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool is still in hand");

    click_paper(&mut h, 125.0, 175.0);
    h.step(&json!({"move": on_screen(140.0, 160.0)})).unwrap();
    h.frames(2);
    // Give the tool's Cancel button the keyboard through egui's accessibility Focus request, the way
    // a screen reader or Tab hands it over. Tab alone reached no button in this harness.
    h.ctx.enable_accesskit();
    h.frames(2);
    let cancel = tr!(h.app, "ui.cancel").to_owned();
    let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
    let node = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::Button && !n.is_disabled() && n.label() == Some(cancel.as_str()))
        .map(|(id, _)| *id)
        .expect("the tool shows its Cancel button");
    h.app.synthetic.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Focus,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: node,
        data: None,
    }));
    h.frames(2);
    let focused = h.ctx.memory(|m| m.focused());
    // egui counts any focused widget as wanting the keyboard, so the check is that a button, not a text field, has it.
    assert!(focused.is_some() && !h.ctx.text_edit_focused(), "Cancel has the keyboard, focused {focused:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(count(&h), before, "the focused button takes Enter, not the tool");
    assert!(!crate::drawing_workspace::placing_dimension(&h.app), "Enter on the focused Cancel closes the tool, as a click on it does");
}

/// Paper millimetres (`x`, `y`) of the A3 sheet on screen.
fn on_screen(x: f64, y: f64) -> [f32; 2] {
    on_sheet(Vec2::new(420.0, 297.0), x, y)
}

/// Paper millimetres (`x`, `y`) on screen, for a sheet `size` millimetres across and high. Reads only
/// the paper's last rectangle, so it runs no frame and can be called in the middle of a drag.
fn on_sheet(size: Vec2, x: f64, y: f64) -> [f32; 2] {
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    [paper.left() + paper.width() * (x / size.x) as f32, paper.bottom() - paper.height() * (y / size.y) as f32]
}

/// The text centre of drawing dimension `id`, as inspect lays it out, and the whole answer.
fn text_of(h: &mut Harness, id: u64) -> (Vec2, Value) {
    let read = h.app.run("drawing.dimension.inspect", json!({"dimension": solidcraft_engine::doc::ids::encode(id)})).unwrap();
    let corners: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["text_boxes"][0].clone()).unwrap();
    let centre = corners.iter().fold(Vec2::ZERO, |sum, p| sum + Vec2::new(p[0], p[1])) * 0.25;
    (centre, read)
}

/// With the Dimension tool in hand a placed dimension still drags, as in a sketch: its text
/// follows the pointer in one undo step, the tool stays in hand, and nothing is picked or added.
/// Over the dimension's text it is the dimension that lights up, not the edge under it.
#[test]
fn a_placed_dimension_drags_while_the_dimension_tool_is_in_hand() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let (from, before) = text_of(&mut h, id);
    h.step(&json!({"move": on_screen(from.x, from.y)})).unwrap();
    h.frames(2);
    assert_eq!(page(&mut h)["hover"]["object"], solidcraft_engine::doc::ids::encode(id), "the dimension is what lights up");
    assert_eq!(crate::drawing_workspace::edge_pick::hovered_shape(&h.app), None, "no edge is shaded under its text");
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(from.x + 15.0, from.y + 12.0)], "steps": 6})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    let (to, after) = text_of(&mut h, id);
    assert!((to - (from + Vec2::new(15.0, 12.0))).len() < 1.0, "the text followed the pointer: {from:?} -> {to:?}");
    assert!(number(&after["record"]["offset_mm"]) > number(&before["record"]["offset_mm"]) + 10.0, "{before}\n{after}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool is still in hand");
    assert!(crate::drawing_workspace::dimension::picked_shapes(&h.app).is_empty(), "nothing was picked");
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), 1, "and no dimension was added");

    // A click on an edge still picks for a new dimension: the edge the placed dimension measures
    // too, which lies inside its box but is not its text.
    click_paper(&mut h, 150.0, 185.0);
    assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1, "the top edge, under the dimension's lines");
}

/// With the Dimension tool in hand a double-click changes no mode. On a placed dimension's text it
/// opens the box its text is typed in, and the tool is still in hand after Enter and after Esc. On
/// an edge it is one pick, not a pick and a dimension dropped on the edge. On a view's inside and
/// on empty paper it does nothing.
#[test]
fn a_double_click_with_the_dimension_tool_in_hand_changes_no_mode() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let tool = |h: &Harness| crate::drawing_workspace::placing_dimension(&h.app) && crate::drawing_workspace::inspector_title(&h.app) == "Dimension";
    let count = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();
    let double = |h: &mut Harness, x: f64, y: f64| {
        h.step(&json!({"move": on_screen(x, y)})).unwrap();
        h.frames(2);
        h.step(&json!({"click": on_screen(x, y), "double": true})).unwrap();
        h.frames(4);
    };

    // Its text: the box, with the tool kept through Enter and through Esc.
    let (text, _) = text_of(&mut h, id);
    double(&mut h, text.x, text.y);
    assert!(crate::dim_view::editing() && tool(&h), "the box opens and the tool stays");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "100 REF"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(4);
    assert_eq!(text_of(&mut h, id).1["text"], "100 REF");
    assert!(!crate::dim_view::editing() && tool(&h), "Enter keeps the tool");
    let (text, _) = text_of(&mut h, id);
    double(&mut h, text.x, text.y);
    assert!(crate::dim_view::editing());
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(4);
    assert!(!crate::dim_view::editing() && tool(&h), "Esc closes the box and keeps the tool");
    assert_eq!(count(&h), 1);

    // An edge: picked once, and nothing placed on it.
    double(&mut h, 140.0, 175.0);
    assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1, "one pick");
    assert_eq!(count(&h), 1, "no dimension dropped on the edge");
    assert!(tool(&h));
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(tool(&h) && crate::drawing_workspace::dimension::picked_shapes(&h.app).is_empty(), "Esc dropped the pick only");

    // A view's inside and empty paper: nothing at all.
    for (x, y) in [(140.0, 180.0), (300.0, 60.0)] {
        double(&mut h, x, y);
        assert!(tool(&h) && !crate::dim_view::editing(), "({x}, {y}): still the tool, no editor");
        assert!(crate::drawing_workspace::dimension::picked_shapes(&h.app).is_empty() && count(&h) == 1, "({x}, {y}): nothing picked or added");
        assert!(h.app.session.selection.is_empty(), "({x}, {y}): nothing selected");
    }
}

/// The part's overall size (#20123): the plate's bottom edge picked, then the panel's option set, and
/// the dimension placed reads the plate's 100 between its two end faces, a `faces` dimension, where
/// the edge alone is a `length`. The option is set directly (the checkbox's state); the harness's
/// double-click is not a user's, so a double-click's own frames are covered by the frame unit test.
#[test]
fn the_overall_size_option_makes_the_dimension_the_parts_width() {
    let (mut h, _) = plate_sheet();
    // Drawing ids are not in the order they were made in, so the new dimension is the one that wasn't here.
    let before = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let [x, y] = on_screen(140.0, 175.0);
    h.step(&json!({"move": [x, y]})).unwrap();
    h.frames(2);
    h.step(&json!({"click": [x, y]})).unwrap();
    h.frames(2);
    assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1, "one pick");
    assert!(crate::drawing_workspace::dimension::set_overall(&mut h.app, true), "a lone straight edge offers it");
    h.step(&json!({"click": on_screen(300.0, 60.0)})).unwrap();
    h.frames(2);
    let dimensions = &h.app.session.drawing("drawing.inspect").unwrap().dimensions;
    assert_eq!(dimensions.len(), 2, "the dimension was placed");
    let placed = dimensions.iter().find(|d| d.id != before).expect("a new dimension").id;
    let id = solidcraft_engine::doc::ids::encode(placed);
    let read = h.app.run("drawing.dimension.inspect", json!({"dimension": id})).unwrap();
    assert!(read["record"]["kind"].get("faces").is_some(), "{read}");
    assert!((read["value"].as_f64().unwrap() - 100.0).abs() < 1e-6, "{read}");
}

/// On a view turned on its sheet, clicks dimension the part as they do on the unturned view (#27445):
/// the plate's bottom and top edges read its 20 mm height, and its bottom edge with the overall size
/// option its 100 mm width.
#[test]
fn dimension_tool_measures_a_view_turned_on_its_sheet() {
    use crate::drawing_workspace::dimension::{picked_shapes, set_overall};
    for turn in [30.0_f64, 90.0] {
        let (mut h, front) = plate_sheet();
        h.app.run("drawing.view.edit", json!({"view": front, "set": {"rotation": turn}})).unwrap();
        settle(&mut h);
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
        h.frames(4);
        // A click at paper millimetres (x, y) from the view's centre on its own axes: the plate is 50 × 10 there.
        let (sin, cos) = turn.to_radians().det_sin_cos();
        let click = |h: &mut Harness, x: f64, y: f64| click_paper(h, (140.0 + cos * x - sin * y) as f32, (180.0 + sin * x + cos * y) as f32);
        let known = |h: &Harness| -> Vec<u64> { h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect() };

        let before = known(&h);
        click(&mut h, -15.0, -5.0);
        click(&mut h, -15.0, 5.0);
        assert_eq!(picked_shapes(&h.app).len(), 2, "turned {turn}: both edges are picked");
        click(&mut h, -40.0, 0.0);
        let read = added_dimension(&mut h, &before);
        assert!((number(&read["value"]) - 20.0).abs() < 1e-6, "turned {turn}: {read}");

        settle(&mut h);
        let before = known(&h);
        click(&mut h, 5.0, -5.0);
        assert_eq!(picked_shapes(&h.app).len(), 1, "turned {turn}: the bottom edge is picked");
        assert!(set_overall(&mut h.app, true), "turned {turn}: the overall size is offered");
        click_paper(&mut h, 300.0, 60.0);
        let read = added_dimension(&mut h, &before);
        assert!((number(&read["value"]) - 100.0).abs() < 1e-6, "turned {turn}: {read}");
    }
}

/// The overall size is offered only for an edge that runs across or up the sheet (#20123): along it, as
/// the view shows it, a slanted edge has no overall width or height, so the option isn't offered rather
/// than placing the edge's own length with the option ticked.
#[test]
fn the_overall_option_is_offered_only_for_an_edge_across_or_up_the_sheet() {
    use crate::drawing_workspace::dimension::overall_direction;
    let at = |x, y| cad_values::Vec2::new(x, y);
    assert_eq!(overall_direction(at(0.0, 0.0), at(10.0, 0.0)), Some("horizontal"));
    assert_eq!(overall_direction(at(10.0, 5.0), at(0.0, 5.0)), Some("horizontal"), "either way along");
    assert_eq!(overall_direction(at(3.0, 0.0), at(3.0, -7.0)), Some("vertical"));
    assert_eq!(overall_direction(at(0.0, 0.0), at(10.0, 3.0)), None, "slanted");
    assert_eq!(overall_direction(at(0.0, 0.0), at(5.0, 5.0)), None, "diagonal");
}

/// The frames a user's double-click gives the Dimension tool (#20123): the first click only picks (no
/// double-click, so no toggle); the second, where egui answers `clicked` and `double_clicked` both, is
/// the double-click alone (no click to place with), and only offers the option (a hint; it sets
/// nothing) on a draft that offers it and on the edge it picked.
#[test]
fn a_double_click_offers_the_overall_option_only_on_the_picked_edge() {
    use crate::drawing_workspace::dimension::Clicks;
    let first = Clicks::of_frame(true, false);
    let second = Clicks::of_frame(true, true);
    assert_eq!((first.clicked, first.double), (true, false));
    assert_eq!((second.clicked, second.double), (false, true), "the second click is the double-click alone");
    assert!(!first.offers_overall(true, || true), "a first click never offers it");
    assert!(second.offers_overall(true, || true));
    assert!(!second.offers_overall(false, || true), "a draft that doesn't offer it");
    assert!(!second.offers_overall(true, || false), "off the picked edge");
    assert!(!Clicks::of_frame(false, false).offers_overall(true, || true), "a quiet frame");
}

/// A placed dimension's text drags, as a sketch dimension's does: it follows the pointer by the
/// same drag (`dim_view`), and the whole drag is one undo step.
#[test]
fn a_drawing_dimensions_text_drags_like_a_sketch_dimensions() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (from, before) = text_of(&mut h, id);
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(from.x + 15.0, from.y + 12.0)], "steps": 6})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    let (to, after) = text_of(&mut h, id);
    assert!((to - (from + Vec2::new(15.0, 12.0))).len() < 1.0, "the text followed the pointer: {from:?} -> {to:?}\n{after}");
    assert!(number(&after["record"]["offset_mm"]) > number(&before["record"]["offset_mm"]) + 10.0, "{before}\n{after}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
    h.app.run("edit.undo", json!({})).unwrap();
    let (back, _) = text_of(&mut h, id);
    assert!((back - from).len() < 1e-6, "undo puts it back: {from:?} {back:?}");
}

/// A dimension's text dragged near its part offset lands on it exactly, while it slides freely
/// along; with Alt held it goes where the pointer goes. Each drag is one undo step.
#[test]
fn a_dragged_dimension_snaps_to_its_part_offset_and_alt_drags_it_freely() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (from, before) = text_of(&mut h, id);
    let part_offset = number(&before["record"]["offset_mm"]);
    let undo = h.app.session.undo.len();
    let to = from + Vec2::new(12.0, 0.8);
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(to.x, to.y)], "steps": 6})).unwrap();
    h.frames(2);
    let (snapped, after) = text_of(&mut h, id);
    assert!((number(&after["record"]["offset_mm"]) - part_offset).abs() < 1e-9, "on the part offset: {after}");
    assert!((snapped.x - to.x).abs() < 0.5, "free along: {from:?} -> {snapped:?}");
    let to = snapped + Vec2::new(12.0, 0.8);
    h.step(&json!({"drag": [on_screen(snapped.x, snapped.y), on_screen(to.x, to.y)], "steps": 6, "alt": true})).unwrap();
    h.frames(2);
    let (_, free) = text_of(&mut h, id);
    assert!((number(&free["record"]["offset_mm"]) - (part_offset + 0.8)).abs() < 0.2, "Alt drags freely: {free}");
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step a drag");
}

/// A dimension's text dragged across its part snaps on the other side too: its line lands on the
/// part offset there. The drag is one undo step.
#[test]
fn a_dimension_dragged_across_its_part_snaps_on_its_other_side() {
    // A block 60 tall, 30 on paper: from y = 165 to 195. Its top edge is measured.
    let (mut h, _) = block_sheet(60.0);
    let (top, bottom) = (195.0, 165.0);
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (from, before) = text_of(&mut h, id);
    let part_offset = number(&before["record"]["offset_mm"]).abs();
    let line_at = |read: &Value| number(&read["layout"]["dimension_lines"][0][0][1]);
    let line = line_at(&before);
    assert!((line - (top + part_offset)).abs() < 1e-9, "on the part offset above: {before}");
    // Past the block's bottom edge as far as it stood above the top, and 0.8 more.
    let to = Vec2::new(from.x + 12.0, from.y + (bottom - (line - top) - 0.8 - line));
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(to.x, to.y)], "steps": 12})).unwrap();
    h.frames(2);
    let (back, after) = text_of(&mut h, id);
    let moved = line_at(&after);
    // One part offset clear of the outline on that side, not of the edge it measures.
    assert!((bottom - moved - part_offset).abs() < 1e-6, "one part offset under the block: {after}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    // And back over the top: one part offset above it again.
    let again = Vec2::new(back.x, back.y + (top + part_offset + 0.8 - moved));
    h.step(&json!({"drag": [on_screen(back.x, back.y), on_screen(again.x, again.y)], "steps": 12})).unwrap();
    h.frames(2);
    let (_, over) = text_of(&mut h, id);
    assert!((line_at(&over) - (top + part_offset)).abs() < 1e-6, "one part offset above the block: {over}");
}
/// A dimension's snaps are asked when its drag picks it up, then again only when it crosses what
/// it measures: frames moving on one side ask nothing, and one crossing asks once. The drag is a
/// lag fix (#32722), so its snaps must not cost a question per frame.
#[test]
fn a_dimension_drag_asks_its_snaps_only_when_it_crosses_its_part() {
    use super::text_snap::asks;
    // A block 60 tall, 30 on paper: from y = 165 to 195. Its top edge is measured, above it.
    let (mut h, _) = block_sheet(60.0);
    let bottom = 165.0;
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (from, before) = text_of(&mut h, id);
    let line = number(&before["layout"]["dimension_lines"][0][0][1]);
    let at = |p: Vec2| {
        let [x, y] = on_screen(p.x, p.y);
        egui::pos2(x, y)
    };
    let moved = |h: &mut Harness, p: Vec2| h.frame_with(vec![egui::Event::PointerMoved(at(p))]);
    moved(&mut h, from);
    h.frames(2);
    let press = egui::Event::PointerButton { pos: at(from), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(at(from)), press]);
    // Along and up, away from the part: the drag starts past egui's click distance.
    let above = |k: u32| from + Vec2::new(f64::from(k), 0.5 * f64::from(k));
    let mut k = 0;
    while crate::dim_view::preview().is_none() && k < 10 {
        k += 1;
        moved(&mut h, above(k));
    }
    assert!(crate::dim_view::preview().is_some(), "the dimension drags");
    assert!(asks::take() <= 1, "asked once at most, to pick it up");
    for k in k + 1..=k + 20 {
        moved(&mut h, above(k));
    }
    assert_eq!(asks::take(), 0, "twenty frames on one side ask nothing");
    // In one step to 20 under the part, then twenty frames on further down there.
    let last = above(k + 20);
    let under = |j: u32| last + Vec2::new(0.0, bottom - 20.0 - (line + last.y - from.y) - 0.5 * f64::from(j));
    moved(&mut h, under(0));
    assert_eq!(asks::take(), 1, "one crossing asks once");
    for j in 1..=20 {
        moved(&mut h, under(j));
    }
    assert_eq!(asks::take(), 0, "twenty frames on the other side ask nothing");
    release(&mut h, at(under(20)));
    let (_, after) = text_of(&mut h, id);
    assert!(number(&after["layout"]["dimension_lines"][0][0][1]) < bottom, "it went under the part: {after}");
}

/// A dimension's text let go near the middle of its line is centred there, so it follows the
/// model; the drag and the centring are one undo step.
#[test]
fn a_dimension_text_let_go_on_the_middle_is_centred_in_one_undo_step() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (middle, _) = text_of(&mut h, id);
    // Off to one side and up, away from every snap: the text sits at a point of its own.
    let aside = middle + Vec2::new(20.0, 6.0);
    h.step(&json!({"drag": [on_screen(middle.x, middle.y), on_screen(aside.x, aside.y)], "steps": 6})).unwrap();
    h.frames(2);
    let (aside, placed) = text_of(&mut h, id);
    assert!(placed["record"]["text"].get("at").is_some(), "{placed}");
    let undo = h.app.session.undo.len();
    let near = Vec2::new(middle.x + 1.0, aside.y);
    h.step(&json!({"drag": [on_screen(aside.x, aside.y), on_screen(near.x, near.y)], "steps": 6})).unwrap();
    h.frames(2);
    let (centred, read) = text_of(&mut h, id);
    assert_eq!(read["record"]["text"], "centred", "{read}");
    assert!((centred.x - middle.x).abs() < 1e-6, "on the middle: {middle:?} {centred:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the drag and the centring are one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    let (back, read) = text_of(&mut h, id);
    assert!(read["record"]["text"].get("at").is_some() && (back - aside).len() < 1e-6, "undo puts it back: {read}");
}

/// A command run while the button is held keeps its own undo step: the move and the centring fold
/// into one step above it, found by the steps' designs rather than the depth at pickup.
#[test]
fn a_centred_release_keeps_a_command_run_during_the_drag_as_its_own_undo_step() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (middle, _) = text_of(&mut h, id);
    let aside = middle + Vec2::new(20.0, 6.0);
    h.step(&json!({"drag": [on_screen(middle.x, middle.y), on_screen(aside.x, aside.y)], "steps": 6})).unwrap();
    h.frames(2);
    let (aside, _) = text_of(&mut h, id);
    let (undo, notes) = (h.app.session.undo.len(), h.app.session.drawing("drawing.inspect").unwrap().notes.len());
    let near = Vec2::new(middle.x + 1.0, aside.y);
    let [fx, fy] = on_screen(aside.x, aside.y);
    let [tx, ty] = on_screen(near.x, near.y);
    drag_in_frames(&mut h, pos2(fx, fy), pos2(tx, ty) - pos2(fx, fy), 6);
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    assert!(crate::dim_view::dragged().is_some(), "the drag is still held");
    release(&mut h, pos2(tx, ty));
    let (_, read) = text_of(&mut h, id);
    assert_eq!(read["record"]["text"], "centred", "{read}");
    assert_eq!(h.app.session.undo.len(), undo + 2, "the note's step, then the drag's one step");
    h.app.run("edit.undo", json!({})).unwrap();
    let (back, read) = text_of(&mut h, id);
    assert!((back - aside).len() < 1e-6, "one undo takes the move and the centring back: {read}");
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().notes.len(), notes + 1, "and keeps the note");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().notes.len(), notes, "the next undo takes the note");
}

/// A note drags by the same drag: it follows the pointer, a sheet's note and a view's alike, and
/// the whole drag is one undo step.
#[test]
fn a_note_drags_like_a_sketch_dimensions_text() {
    let (mut h, front) = plate_sheet();
    let encode = solidcraft_engine::doc::ids::encode;
    let on_sheet = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let on_view = h.app.run("drawing.note.add", json!({"anchor": {"view": front}, "at": [10, 60], "content": "SEE DETAIL"})).unwrap();
    for note in [on_sheet, on_view] {
        let id = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
        settle(&mut h);
        let at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(id).unwrap().at);
        let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
        let bounds = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects.iter().find(|object| object.object == id).unwrap().bounds_mm;
        let grab = (bounds.min + bounds.max) * 0.5;
        let (from, undo) = (at(&h), h.app.session.undo.len());
        h.step(&json!({"drag": [on_screen(grab.x, grab.y), on_screen(grab.x + 20.0, grab.y - 15.0)], "steps": 6})).unwrap();
        h.frames(2);
        assert!(crate::dim_view::dragged().is_none(), "the drag ended");
        let to = at(&h);
        assert!((to - (from + Vec2::new(20.0, -15.0))).len() < 1.0, "note {} followed the pointer: {from:?} -> {to:?}", encode(id));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((at(&h) - from).len() < 1e-9, "undo puts it back");
        h.app.run("edit.redo", json!({})).unwrap();
    }
}

/// Drags what the sheet draws as `object` of `kind` by `by` on paper, from the middle of what it
/// draws, after checking that it is what lights up under the pointer there: one undo step.
fn drag_placed(h: &mut Harness, object: u64, kind: ObjectKind, by: Vec2) {
    settle(h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let drawn = objects.iter().find(|one| one.object == object && one.kind == kind).unwrap_or_else(|| panic!("no {kind:?} drawn"));
    let grab = (drawn.bounds_mm.min + drawn.bounds_mm.max) * 0.5;
    h.step(&json!({"move": on_screen(grab.x, grab.y)})).unwrap();
    h.frames(2);
    let hover = page(h)["hover"].clone();
    assert_eq!(hover["object"], solidcraft_engine::doc::ids::encode(object), "{kind:?} is what is under the pointer: {hover}");
    assert_eq!(hover["lit"], true, "{kind:?} lights up: {hover}");
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(grab.x, grab.y), on_screen(grab.x + by.x, grab.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    assert_eq!(h.app.session.undo.len(), undo + 1, "{kind:?}: one undo step for the whole drag");
}

/// The Feature Control Frame tool on a turned part's Ø dimension (#35504): the type list offers
/// runout there, and Finish adds the frame on the dimension.
#[test]
fn the_frame_tool_offers_runout_on_a_diameter_dimension() {
    use solidcraft_engine::{doc::drawing::gdt::Controls, geom::gdt::Characteristic};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("solid.cylinder", json!({"diameter": 20, "height": 40})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "2:1", "position_mm": [140, 180]})).unwrap()["view"].clone();
    let dimension = h.app.run("drawing.dimension.add", json!({"view": front, "kind": {"cylinder": {"face": [10, 0, 20]}}})).unwrap();
    let dimension = solidcraft_engine::doc::ids::decode(dimension["dimension"].as_str().unwrap()).unwrap();
    h.app.run("drawing.gdt.datum.add", json!({"view": front, "controls": {"edge": [0, -10, 0]}, "at": [0, -60]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.gdt"));
    h.frames(4);
    let (text, _) = text_of(&mut h, dimension);
    h.step(&json!({"click": on_screen(text.x, text.y)})).unwrap();
    h.step(&json!({"click": on_screen(230.0, 200.0)})).unwrap();
    h.frames(4);
    let press = |h: &mut Harness, name: &str| {
        let at = crate::scenario::rect_of(name).unwrap_or_else(|| panic!("missing {name}")).center();
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(4);
    };
    press(&mut h, "drawing:gdt:type");
    h.step(&json!({"text": "runout"})).unwrap();
    h.frames(4);
    press(&mut h, "drawing:gdt:type:circular_runout");
    press(&mut h, "drawing:gdt:datum:0");
    press(&mut h, "drawing:gdt:datum:0:A");
    press_finish(&mut h);
    h.frames(4);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let frames: Vec<_> = drawing.feature_frames.iter().map(|f| (f.controls.clone(), f.characteristic)).collect();
    assert_eq!(frames, [(Controls::Dimension(dimension), Characteristic::CircularRunout)]);
}

/// Adds a fillet symbol to the plate's front view, its arrow on the front top edge.
fn add_weld_symbol(h: &mut Harness, view: &str, at: [f64; 2]) -> u64 {
    let side = json!({"kind": "fillet", "size": {"kind": "leg", "mm": 5}, "length_mm": null, "intermittent": null, "contour": null});
    let weld = json!({"arrow_side": side, "other_side": null, "all_round": false, "field": false, "tail": null});
    let params = json!({"view": view, "controls": {"edge": [50, 0, 20]}, "at": at, "weld": weld});
    let added = h.app.run("drawing.manual_weld.add", params).unwrap();
    solidcraft_engine::doc::ids::decode(added["weld"].as_str().unwrap()).unwrap()
}

/// Everything placed on a sheet drags by itself as a note does, by the drag a sketch dimension's
/// text drags by: a GD&T feature control frame, a datum feature and a weld symbol (their leaders
/// still end on the edge they control), a revision table (its anchor kept), a revision tag and a view's label. Each
/// lights up under the pointer, follows it in one undo step, and the undo puts it back.
#[test]
fn every_placed_annotation_drags_like_a_note() {
    use solidcraft_engine::doc::drawing::{Drawing, table::Place};
    let (mut h, front) = plate_sheet();
    let decode = |v: &Value, key: &str| solidcraft_engine::doc::ids::decode(v[key].as_str().unwrap()).unwrap();
    let datum = h.app.run("drawing.gdt.datum.add", json!({"view": front, "controls": {"edge": [50, 0, 20]}, "at": [0, 30]})).unwrap();
    let datum = decode(&datum, "datum");
    let frame = json!({"view": front, "controls": {"edge": [50, 0, 20]}, "at": [40, 40], "characteristic": "flatness", "tolerance_mm": 0.05});
    let frame = decode(&h.app.run("drawing.gdt.frame.add", frame).unwrap(), "frame");
    let weld = add_weld_symbol(&mut h, &front, [-60.0, 40.0]);
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = decode(&h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap(), "table");
    let row = h.app.run("drawing.revision.add", json!({"set": {}})).unwrap()["row"].clone();
    let tag = decode(&h.app.run("drawing.revision.tag.add", json!({"row": row, "sheet": sheet, "at": [330.0, 110.0]})).unwrap(), "tag");
    // The right view placed apart from its projection place is given its letter, and its label shows.
    let front_id = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let right = h.app.session.drawing("drawing.inspect").unwrap().views.iter().find(|view| view.id != front_id).unwrap().id;
    h.app.run("drawing.view.edit", json!({"view": solidcraft_engine::doc::ids::encode(right), "set": {"place": {"at": [330, 200]}}})).unwrap();

    type Place2 = fn(&Drawing, u64) -> [f64; 2];
    let datum_at: Place2 = |d, id| d.datum_feature(id).unwrap().at;
    let frame_at: Place2 = |d, id| d.feature_frame(id).unwrap().at;
    let weld_at: Place2 = |d, id| d.weld_annotation(id).unwrap().at;
    let tag_at: Place2 = |d, id| d.revisions.tags().iter().find(|tag| tag.id == id).unwrap().at;
    let table_at: Place2 = |d, id| match d.tables.by_id(id).unwrap().place {
        Place::Anchor { offset_mm, .. } => offset_mm,
        Place::At(at) => at,
    };
    let label_at: Place2 = |d, id| d.view(id).unwrap().label.as_ref().unwrap().offset.unwrap_or([f64::NAN; 2]);
    let by = Vec2::new(12.0, 8.0);
    for (object, kind, at) in [
        (frame, ObjectKind::FeatureFrame, frame_at),
        (datum, ObjectKind::DatumFeature, datum_at),
        (weld, ObjectKind::WeldAnnotation, weld_at),
        (table, ObjectKind::RevisionTable, table_at),
        (tag, ObjectKind::RevisionTag, tag_at),
    ] {
        let read = |h: &Harness| Vec2::from(at(h.app.session.drawing("drawing.inspect").unwrap(), object));
        let from = read(&h);
        drag_placed(&mut h, object, kind, by);
        let to = read(&h);
        assert!((to - (from + by)).len() < 1.0, "{kind:?} followed the pointer: {from:?} -> {to:?}");
        if kind == ObjectKind::RevisionTable {
            let place = h.app.session.drawing("drawing.inspect").unwrap().tables.by_id(table).unwrap().place;
            assert!(matches!(place, Place::Anchor { .. }), "the table keeps its anchor: {place:?}");
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((read(&h) - from).len() < 1e-9, "{kind:?}: undo puts it back");
        h.app.run("edit.redo", json!({})).unwrap();
    }
    // The frame's leader still ends on the edge it controls: the frame moved, not what it points at.
    let frame_read = h.app.run("drawing.gdt.frame.inspect", json!({"frame": solidcraft_engine::doc::ids::encode(frame)})).unwrap();
    assert_eq!(frame_read["status"], "ok", "{frame_read}");

    // A view's label: its middle, kept from its view's centre, follows the pointer; the view stays.
    let centre = h.app.session.drawing("drawing.inspect").unwrap().view_centre(right).unwrap();
    drag_placed(&mut h, right, ObjectKind::ViewLabel, by);
    let moved = Vec2::from(label_at(h.app.session.drawing("drawing.inspect").unwrap(), right));
    assert!(moved.is_finite(), "the label has a place of its own now");
    assert!((h.app.session.drawing("drawing.inspect").unwrap().view_centre(right).unwrap() - centre).len() < 1e-9, "the view stays");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.drawing("drawing.inspect").unwrap().view(right).unwrap().label.as_ref().unwrap().offset.is_none(), "undo puts it back");
}

/// #39113: what a drag moves stays where the button came up, though the pointer went on in that same
/// frame, as it does on a slow frame: a balloon's tip and a view, each as with a release alone.
#[test]
fn a_drag_ends_where_the_button_came_up_not_where_the_pointer_went_next() {
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    let occ = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let view = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 150]})).unwrap();
    let view = view["view"].as_str().unwrap().to_string();
    let added = h.app.run("drawing.balloon.add", json!({"view": view, "edge": {"point": [20, 0, 20], "path": [occ]}, "at": [45, 35]})).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    let view_id = solidcraft_engine::doc::ids::decode(&view).unwrap();
    let by = egui::vec2(-20.0, 25.0);
    for object in [balloon, view_id] {
        let mut placed = Vec::new();
        for moves_on in [false, true] {
            h.app.session.selection = vec![Sel::Drawing { drawing, object }];
            settle(&mut h);
            let from = if object == balloon {
                let sheet = active_sheet(&h.app).unwrap();
                let balloons = drawing_scene::extract(&mut h.app.session, sheet).unwrap().balloons;
                let tip = balloons.iter().find(|b| b.balloon == balloon).unwrap().tip_mm.unwrap();
                OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(tip)
            } else {
                view_edge(&mut h, &view)
            };
            let undo = h.app.session.undo.len();
            drag_in_frames(&mut h, from, by, 20);
            let mut events = vec![egui::Event::PointerButton {
                pos: from + by,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }];
            if moves_on {
                events.push(egui::Event::PointerMoved(from + by + egui::vec2(70.0, 40.0)));
            }
            h.frame_with(events);
            h.frames(2);
            assert_eq!(h.app.session.undo.len(), undo + 1, "the drag is one undo step");
            let record = h.app.session.drawing("drawing.inspect").unwrap();
            placed.push(if object == balloon {
                Vec2::from(record.balloons.by_id(balloon).unwrap().tip.unwrap())
            } else {
                record.view_centre(view_id).unwrap()
            });
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert!((placed[0] - placed[1]).len() < 1e-6, "let go alone and with the pointer moving on: {placed:?}");
    }
}

/// A balloon drags as a note does, its leader still on the part it numbers: one undo step, and the
/// undo puts it back.
#[test]
fn a_balloon_drags_like_a_note() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let made = h.app.run("component.create", json!({"name": "Bracket"})).unwrap();
    let occurrence = made["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    let balloon =
        h.app.run("drawing.balloon.add", json!({"view": front["view"], "edge": {"point": [40, 0, 0], "path": [occurrence]}, "at": [60, 40]}));
    let balloon = solidcraft_engine::doc::ids::decode(balloon.unwrap()["balloon"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    let at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon).unwrap().at);
    let from = at(&h);
    let by = Vec2::new(-15.0, 10.0);
    drag_placed(&mut h, balloon, ObjectKind::Balloon, by);
    assert!((at(&h) - (from + by)).len() < 1.0, "the balloon followed the pointer: {from:?} -> {:?}", at(&h));
    let read = h.app.run("drawing.balloon.inspect", json!({"balloon": solidcraft_engine::doc::ids::encode(balloon)})).unwrap();
    assert_eq!(read["status"], "ok", "its leader still ends on its part: {read}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((at(&h) - from).len() < 1e-9, "undo puts it back");
}

/// Symbol "Lot mark" defined in `h`'s drawing and placed on its first sheet, its insertion point at paper
/// point (260, 240): a level 8 mm line from there, and with `prompted` a text above it that asks for
/// `LOT`, answered by `answers`. The placement's id.
fn placed_symbol(h: &mut Harness, prompted: bool, answers: Value) -> u64 {
    let mut pieces = vec![json!({"stroke": {"path": [{"type": "line", "a": [0, 0], "b": [8, 0]}], "line": "visible"}})];
    if prompted {
        pieces.push(json!({"text": {"at": [0, 2], "content": [{"field": {"source": "prompt", "key": "LOT"}}]}}));
    }
    let symbol = h.app.run("drawing.symbol.define", json!({"name": "Lot mark", "pieces": pieces})).unwrap()["symbol"].clone();
    let placed = json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [260, 240], "answers": answers});
    let placed = h.app.run("drawing.symbol.place", placed).unwrap();
    settle(h);
    solidcraft_engine::doc::ids::decode(placed["placement"].as_str().unwrap()).unwrap()
}

/// Placement `id` of `h`'s drawing as it is now.
fn placement(h: &Harness, id: u64) -> solidcraft_engine::doc::drawing::symbol::PlacedSymbol {
    h.app.session.drawing("drawing.inspect").unwrap().placed_symbols.by_id(id).unwrap().clone()
}

/// A double-click on the middle of what the sheet draws for placement `id`; its card opens.
fn open_placed_symbol(h: &mut Harness, id: u64) {
    settle(h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let drawn = objects.iter().find(|one| one.object == id).unwrap().bounds_mm;
    let middle = (drawn.min + drawn.max) * 0.5;
    // Clear of the clicks before, so egui reads two clicks, not three.
    h.frames(60);
    h.step(&json!({"click": on_screen(middle.x, middle.y), "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.placed_symbol"));
}

/// A placed symbol drags by itself as a note does (#32740): it lights up under the pointer, follows it
/// in one undo step (`drawing.object.move`), and the undo puts it back.
#[test]
fn a_placed_symbol_drags_alone_in_one_undo_step() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    let at = |h: &Harness| Vec2::from(placement(h, id).at);
    let (from, by) = (at(&h), Vec2::new(12.0, 8.0));
    drag_placed(&mut h, id, ObjectKind::PlacedSymbol, by);
    assert!((at(&h) - (from + by)).len() < 1.0, "the symbol followed the pointer: {from:?} -> {:?}", at(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((at(&h) - from).len() < 1e-9, "undo puts it back");
}

/// A double-click on a placed symbol opens its card (#32740): its scale, its angle in degrees and the
/// answer to its prompt. OK sends what was typed over as one `drawing.symbol.placed.edit`, one undo
/// step; an untouched OK sends nothing; an answer emptied leaves the prompt unanswered. Each open after
/// the first is the double-click's alone: the selection, which opens the card too, doesn't change.
#[test]
fn double_clicking_a_placed_symbol_opens_its_card() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, true, json!({"LOT": "A1"}));
    let ok = |h: &mut Harness| {
        h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
        h.frames(2);
    };
    let steps = h.app.session.undo.len();
    open_placed_symbol(&mut h, id);
    retype(&mut h, "drawing:placed_symbol:scale", "2");
    retype(&mut h, "drawing:placed_symbol:angle", "30");
    retype(&mut h, "drawing:placed_symbol:answer:LOT", "B2");
    ok(&mut h);
    let edited = placement(&h, id);
    assert_eq!((edited.scale, edited.angle, edited.answers.get("LOT").map(String::as_str)), (2.0, 30f64.to_radians(), Some("B2")));
    assert_eq!((edited.at, h.app.session.undo.len()), ([260.0, 240.0], steps + 1), "its place stays; one undo step for all three");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("cmd.drawing_sheet_set"), "OK closes the card");

    open_placed_symbol(&mut h, id);
    ok(&mut h);
    assert_eq!((placement(&h, id), h.app.session.undo.len()), (edited, steps + 1), "an untouched OK sends nothing");

    open_placed_symbol(&mut h, id);
    h.step(&json!({"click": {"handle": "drawing:placed_symbol:answer:LOT"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Backspace"})).unwrap();
    ok(&mut h);
    assert!(placement(&h, id).answers.is_empty(), "the prompt is unanswered");
    assert_eq!(h.app.session.undo.len(), steps + 2);
}

/// A scale or an angle that is no number is refused in a placed symbol's card, in the card's words,
/// before anything is sent: OK waits and the card stays open. A number the drawing's rules refuse (a
/// scale over 100) is sent, refused in the engine's words on the status line, and the card stays open
/// with what was typed.
#[test]
fn a_placed_symbols_scale_or_angle_that_is_no_number_is_refused_in_its_card() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    let steps = h.app.session.undo.len();
    open_placed_symbol(&mut h, id);
    let why = format!("dialog:status:{}", solidcraft_ui_text::tr_label("Not a number"));
    for (field, bad) in [("scale", "abc"), ("scale", "NaN"), ("scale", "inf"), ("scale", " "), ("angle", "30 deg"), ("angle", "1e400")] {
        retype(&mut h, "drawing:placed_symbol:scale", "1");
        retype(&mut h, "drawing:placed_symbol:angle", "0");
        retype(&mut h, &format!("drawing:placed_symbol:{field}"), bad);
        assert!(crate::scenario::rect_of(&why).is_some(), "{field} {bad:?}: the card says why");
        h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
        h.frames(2);
        assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.placed_symbol"), "{field} {bad:?}: OK waits");
        assert_eq!((placement(&h, id).scale, h.app.session.undo.len(), status(&h)), (1.0, steps, None), "{field} {bad:?}");
    }
    retype(&mut h, "drawing:placed_symbol:angle", "45°");
    retype(&mut h, "drawing:placed_symbol:scale", "500");
    h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
    h.frames(2);
    // The status names the tool and says why in plain words, not the command's own (#40129).
    let why = status(&h).unwrap_or_default();
    assert!(why.contains("0.01 to 100") && !why.contains("invalid parameters"), "{why}");
    assert_eq!((placement(&h, id).angle, h.app.session.undo.len()), (0.0, steps), "nothing changed");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.placed_symbol"), "the card stays open");
}

/// A placed symbol's card takes a decimal comma as a decimal point (#32741), as the drawing's other
/// number fields do.
#[test]
fn a_placed_symbols_card_takes_a_decimal_comma() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    for (scale, angle, want) in [("1,5", "22,5", (1.5, 22.5f64)), ("2.5", "7,25°", (2.5, 7.25))] {
        let steps = h.app.session.undo.len();
        open_placed_symbol(&mut h, id);
        retype(&mut h, "drawing:placed_symbol:scale", scale);
        retype(&mut h, "drawing:placed_symbol:angle", angle);
        h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
        h.frames(2);
        let now = placement(&h, id);
        assert!((now.scale - want.0).abs() < 1e-9 && (now.angle - want.1.to_radians()).abs() < 1e-9, "{scale} and {angle}: {now:?}");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    }
}

/// Screen point `p` turned `degrees` anticlockwise on the paper about screen point `centre`.
fn turned_on_screen(centre: [f32; 2], p: egui::Pos2, degrees: f32) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    let (x, y) = (p.x - centre[0], p.y - centre[1]);
    // The screen's y runs down, the paper's up.
    [centre[0] + x * cos + y * sin, centre[1] - x * sin + y * cos]
}

/// A placed symbol selected alone shows a turn grip above it and a scale grip on the corner of its
/// box farthest from its insertion point; with nothing selected it shows none (#32740). On a view its
/// insertion point is from the view's centre, as the sheet draws it.
#[test]
fn a_selected_placed_symbol_shows_turn_and_scale_grips() {
    let (mut h, front) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    let grips = || crate::scenario::handles("symbol_").into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert!(grips().is_empty(), "nothing selected: {:?}", grips());
    select_only(&mut h, id);
    assert_eq!(grips(), ["symbol_turn", "symbol_scale"]);
    let [turn, scale] = ["symbol_turn", "symbol_scale"].map(|name| crate::scenario::handle_at(name).unwrap());
    let ([_, top], [end_x, end_y]) = (on_screen(264.0, 240.0), on_screen(268.0, 240.0));
    assert!(turn.y < top - 20.0, "the turn grip above the symbol: {turn:?}");
    assert!((scale.x - end_x).abs() < 2.0 && (scale.y - end_y).abs() < 2.0, "the scale grip at the line's far end: {scale:?}");

    // The front view's centre is (140, 180): placed 60 right and 40 up of it, the line ends at (208, 220).
    let symbol = solidcraft_engine::doc::ids::encode(placement(&h, id).symbol);
    let on_view = h.app.run("drawing.symbol.place", json!({"symbol": symbol, "anchor": {"view": front}, "at": [60, 40], "answers": {}}));
    let on_view = solidcraft_engine::doc::ids::decode(on_view.unwrap()["placement"].as_str().unwrap()).unwrap();
    settle(&mut h);
    select_only(&mut h, on_view);
    let (scale, [end_x, end_y]) = (crate::scenario::handle_at("symbol_scale").unwrap(), on_screen(208.0, 220.0));
    assert!((scale.x - end_x).abs() < 2.0 && (scale.y - end_y).abs() < 2.0, "from the view's centre: {scale:?}");
}

/// A placed symbol's turn grip turns it about its insertion point (#32740): one
/// `drawing.symbol.placed.edit` of its angle on release, one undo step, its place and its scale
/// kept, and Undo turns it back. With Shift held the angle snaps to a multiple of 15°.
#[test]
fn a_placed_symbols_turn_grip_turns_it_and_shift_snaps_to_15_degrees() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    let pivot = on_screen(260.0, 240.0);
    let undo = h.app.session.undo.len();
    select_only(&mut h, id);
    let grip = crate::scenario::handle_at("symbol_turn").expect("the turn grip");
    h.step(&json!({"drag": [{"handle": "symbol_turn"}, turned_on_screen(pivot, grip, 90.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let turned = placement(&h, id);
    assert!((turned.angle.to_degrees() - 90.0).abs() < 0.5, "a quarter turn: {}°", turned.angle.to_degrees());
    assert_eq!((turned.at, turned.scale, h.app.session.undo.len()), ([260.0, 240.0], 1.0, undo + 1), "place and scale kept; one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(placement(&h, id).angle, 0.0, "Undo turns it back");

    settle(&mut h);
    select_only(&mut h, id);
    let grip = crate::scenario::handle_at("symbol_turn").expect("the turn grip");
    h.step(&json!({"drag": [{"handle": "symbol_turn"}, turned_on_screen(pivot, grip, 50.0)], "steps": 6, "shift": true})).unwrap();
    settle(&mut h);
    assert_eq!(placement(&h, id).angle, 45f64.to_radians(), "Shift snaps 50° to 45°");
}

/// A placed symbol's scale grip scales it about its insertion point (#32740): dragged out to twice its
/// distance from there, the symbol is twice the size, in one undo step, its place and angle kept.
#[test]
fn a_placed_symbols_scale_grip_scales_it_about_its_insertion_point() {
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    let undo = h.app.session.undo.len();
    select_only(&mut h, id);
    let ([x, y], grip) = (on_screen(260.0, 240.0), crate::scenario::handle_at("symbol_scale").expect("the scale grip"));
    h.step(&json!({"drag": [{"handle": "symbol_scale"}, [x + 2.0 * (grip.x - x), y + 2.0 * (grip.y - y)]], "steps": 6})).unwrap();
    settle(&mut h);
    let scaled = placement(&h, id);
    assert!((scaled.scale - 2.0).abs() < 0.01, "twice the size: {}", scaled.scale);
    assert_eq!((scaled.at, scaled.angle, h.app.session.undo.len()), ([260.0, 240.0], 0.0, undo + 1), "place and angle kept; one undo step");
}

/// A scale the drawing refuses is never sent (#32740): a placed symbol's scale grip dragged almost
/// onto its insertion point asks for a scale under 0.01. Letting go sends nothing; the status line
/// gives the rule's words, and the symbol keeps its size.
#[test]
fn a_refused_placed_symbol_scale_sends_nothing_and_says_why() {
    let (mut h, _) = plate_sheet();
    // A 200 mm bar from (110, 150): its scale grip is far enough out to drag to a two-hundredth.
    let bar = json!({"stroke": {"path": [{"type": "line", "a": [0, 0], "b": [200, 0]}], "line": "visible"}});
    let symbol = h.app.run("drawing.symbol.define", json!({"name": "Bar", "pieces": [bar]})).unwrap()["symbol"].clone();
    let placed = h.app.run("drawing.symbol.place", json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [110, 150], "answers": {}}));
    let id = solidcraft_engine::doc::ids::decode(placed.unwrap()["placement"].as_str().unwrap()).unwrap();
    settle(&mut h);
    select_only(&mut h, id);
    let undo = h.app.session.undo.len();
    let ([x, y], grip) = (on_screen(110.0, 150.0), crate::scenario::handle_at("symbol_scale").expect("the scale grip"));
    h.step(&json!({"drag": [{"handle": "symbol_scale"}, [x + (grip.x - x) / 200.0, y + (grip.y - y) / 200.0]], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!((placement(&h, id).scale, h.app.session.undo.len()), (1.0, undo), "nothing sent");
    let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(said, crate::friendly_error("drawing.symbol.placed.edit", "its scale is 0.01 to 100"));
}

/// A placed symbol's grip runs no command until it is let go (#32740): mid-drag the drawing is as it
/// was; the release runs one.
#[test]
fn a_placed_symbol_grip_runs_no_command_until_release() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let (mut h, _) = plate_sheet();
    let id = placed_symbol(&mut h, false, json!({}));
    select_only(&mut h, id);
    let (doc, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
    let from = crate::scenario::handle_at("symbol_scale").expect("the scale grip");
    h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
    for step in 1..=5 {
        h.frame_with(vec![egui::Event::PointerMoved(from + egui::vec2(4.0 * step as f32, 0.0))]);
    }
    h.frames(2);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision), (doc, undo, revision), "nothing runs mid-drag");
    h.frame_with(vec![button(from + egui::vec2(20.0, 0.0), false)]);
    settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "the release runs one");
    assert!(placement(&h, id).scale > 1.0, "dragged away from its insertion point, it grew");
}

/// A placed symbol has a Browser row under its sheet (#32740): a click selects it, a double-click
/// opens its card, and the row's menu deletes it in one undo step.
#[test]
fn a_placed_symbols_browser_row_selects_opens_and_deletes_it() {
    let (mut h, _) = plate_sheet();
    h.app.ui.show_browser = true;
    let id = placed_symbol(&mut h, false, json!({}));
    h.frames(4);
    let row = format!("{}:placed_symbol:{}", browser_sheet_key(&h), solidcraft_engine::doc::ids::encode(id));
    let label = solidcraft_ui_text::format("ui.drawing_browser_placed_symbol", &[("number", "1")]);
    assert!(crate::scenario::handle_at(&row).is_some() && crate::scenario::handle_at(&format!("row:{label}")).is_some(), "{row} as {label}");
    h.step(&json!({"click": {"handle": row}})).unwrap();
    h.frames(3);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: id }], "a click selects it");

    crate::drawing_workspace::close_panel(&mut h.app);
    h.app.session.selection.clear();
    // Clear of the click before, so egui reads two clicks, not three.
    h.frames(60);
    h.step(&json!({"click": {"handle": row}, "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.placed_symbol"), "a double-click opens its card");

    let undo = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": row}, "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Delete").unwrap();
    h.frames(4);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().placed_symbols.by_id(id).is_none(), "the menu's Delete deletes it");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// The workspace's one table of kinds answers as the lists it replaced did (#32740): for every kind of
/// group the sheet draws, whether a press drags it by itself and whether a double-click opens its editor;
/// and the page that edits one record of each kind that has one, and none for a kind that has none. Only
/// a placed symbol answers otherwise: it drags by itself and opens its own card now.
#[test]
fn the_kind_table_answers_as_before() {
    use crate::drawing_workspace::{kinds, page_for};
    // (drags by itself, a double-click opens it), as before but for a placed symbol.
    let before = |kind: ObjectKind| match kind {
        ObjectKind::View => (false, true),
        ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable
        | ObjectKind::RevisionTag
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature
        | ObjectKind::PlacedSymbol => (true, true),
        ObjectKind::SheetImage | ObjectKind::ViewLabel | ObjectKind::WeldAnnotation => (true, false),
        ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::CentreMark
        | ObjectKind::CentreLine
        | ObjectKind::Sketch
        | ObjectKind::Fill
        | ObjectKind::Provenance => (false, false),
    };
    let every = [
        ObjectKind::SheetBorder,
        ObjectKind::DrawingBorder,
        ObjectKind::TitleBlock,
        ObjectKind::PartsList,
        ObjectKind::RevisionTable,
        ObjectKind::SheetImage,
        ObjectKind::View,
        ObjectKind::Dimension,
        ObjectKind::Note,
        ObjectKind::CentreMark,
        ObjectKind::CentreLine,
        ObjectKind::ViewLabel,
        ObjectKind::Balloon,
        ObjectKind::RevisionTag,
        ObjectKind::Sketch,
        ObjectKind::Fill,
        ObjectKind::PlacedSymbol,
        ObjectKind::FeatureFrame,
        ObjectKind::DatumFeature,
        ObjectKind::WeldAnnotation,
        ObjectKind::Provenance,
    ];
    for kind in every {
        assert_eq!((view_tools::placed(kind), kinds::double_click_opens(kind)), before(kind), "{kind:?}");
    }

    let (mut h, front) = plate_sheet();
    let decode = |v: &Value, key: &str| solidcraft_engine::doc::ids::decode(v[key].as_str().unwrap()).unwrap();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let datum = h.app.run("drawing.gdt.datum.add", json!({"view": front, "controls": {"edge": [50, 0, 20]}, "at": [0, 30]})).unwrap();
    let frame = json!({"view": front, "controls": {"edge": [50, 0, 20]}, "at": [40, 40], "characteristic": "flatness", "tolerance_mm": 0.05});
    let frame = h.app.run("drawing.gdt.frame.add", frame).unwrap();
    let parts = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    let revisions = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "revision"})).unwrap();
    let row = h.app.run("drawing.revision.add", json!({"set": {}})).unwrap()["row"].clone();
    let tag = h.app.run("drawing.revision.tag.add", json!({"row": row, "sheet": sheet, "at": [330.0, 110.0]})).unwrap();
    let line = json!({"view": front, "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0});
    let line = h.app.run("drawing.center_line.add", line).unwrap();
    let stroke = json!([{"stroke": {"path": [{"type": "line", "a": [0, 0], "b": [8, 0]}], "line": "visible"}}]);
    let symbol = h.app.run("drawing.symbol.define", json!({"name": "Mark", "pieces": stroke})).unwrap()["symbol"].clone();
    let placed = h.app.run("drawing.symbol.place", json!({"symbol": symbol, "anchor": {"sheet": sheet}, "at": [20, 20]})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    for (object, page) in [
        (front, Some("view")),
        (drawing.dimensions[0].id, Some("dimension")),
        (decode(&note, "note"), Some("note")),
        (decode(&parts, "table"), Some("parts_list")),
        (decode(&revisions, "table"), Some("revision_table")),
        (decode(&tag, "tag"), Some("revision_tag")),
        (decode(&frame, "frame"), Some("feature_frame")),
        (decode(&datum, "datum"), Some("datum_feature")),
        (decode(&line, "line"), None),
        (decode(&placed, "placement"), Some("placed_symbol")),
        (drawing.sheets[0].id, None),
    ] {
        assert_eq!(page_for(&drawing, object), page, "{}", solidcraft_engine::doc::ids::encode(object));
    }
}

/// Each editor's page, command and whether it opens when its record is selected alone; each kind's
/// Browser row under its sheet; and which kinds keep a double-click from the title block's cell under
/// them: all read the workspace's one table of kinds, and answer as the lists they replaced did (#32740).
#[test]
fn the_browser_selection_and_title_cell_lists_answer_as_before() {
    use crate::drawing_workspace::kinds::{self, BrowserRow, Editor};
    use solidcraft_engine::doc::drawing::RecordKind;
    // (editor, its page, its command and the parameter naming the record, whether it opens on a selection).
    let editors = [
        (Editor::View, "view", ("drawing.view.edit", "view"), true),
        (Editor::Dimension, "dimension", ("drawing.dimension.edit", "dimension"), true),
        (Editor::Note, "note", ("drawing.note.edit", "note"), true),
        (Editor::Balloon, "balloon", ("drawing.balloon.edit", "balloon"), true),
        (Editor::PartsList, "parts_list", ("drawing.table.edit", "table"), false),
        (Editor::RevisionTable, "revision_table", ("drawing.table.edit", "table"), false),
        (Editor::RevisionTag, "revision_tag", ("drawing.revision.tag.edit", "tag"), true),
        (Editor::FeatureFrame, "feature_frame", ("drawing.gdt.frame.edit", "frame"), true),
        (Editor::DatumFeature, "datum_feature", ("drawing.gdt.datum.edit", "datum"), true),
        (Editor::PlacedSymbol, "placed_symbol", ("drawing.symbol.placed.edit", "placement"), true),
    ];
    for (editor, page, command, on_select) in editors {
        assert_eq!((editor.page(), editor.command(), editor.opens_on_select()), (page, command, on_select), "{editor:?}");
    }

    let row = |order, name, icon| Some(BrowserRow { order, name, icon });
    let browser = |kind: RecordKind| match kind {
        RecordKind::Table => row(0, "table", "drawing_edit_table"),
        RecordKind::Dimension => row(1, "dimension", "dimension"),
        RecordKind::Balloon => row(2, "balloon", ""),
        RecordKind::Note => row(3, "note", ""),
        RecordKind::SheetImage => row(4, "image", ""),
        RecordKind::RevisionTag => row(5, "revision_tag", ""),
        // Listed since #32740's c5b, its Open the symbol's card.
        RecordKind::PlacedSymbol => row(6, "placed_symbol", ""),
        RecordKind::View => None,
        // As before: a GD&T frame and a datum have no Browser row, so no Open there, though both have an
        // editor. A bug, kept here as it is; a later commit of #32740 lists them.
        RecordKind::FeatureFrame | RecordKind::DatumFeature => None,
        // A weld symbol (#33763) has no row on main either.
        RecordKind::WeldAnnotation => None,
        RecordKind::CentreMark | RecordKind::CentreLine | RecordKind::CentreCircle | RecordKind::Sketch | RecordKind::Fill => None,
    };
    let records = [
        RecordKind::View,
        RecordKind::Dimension,
        RecordKind::Balloon,
        RecordKind::Note,
        RecordKind::CentreMark,
        RecordKind::CentreLine,
        RecordKind::CentreCircle,
        RecordKind::PlacedSymbol,
        RecordKind::SheetImage,
        RecordKind::RevisionTag,
        RecordKind::FeatureFrame,
        RecordKind::DatumFeature,
        RecordKind::WeldAnnotation,
        RecordKind::Table,
        RecordKind::Sketch,
        RecordKind::Fill,
    ];
    for kind in records {
        assert_eq!(kinds::browser_row(kind), browser(kind), "{kind:?}");
    }

    let drawn = [
        ObjectKind::SheetBorder,
        ObjectKind::DrawingBorder,
        ObjectKind::TitleBlock,
        ObjectKind::PartsList,
        ObjectKind::RevisionTable,
        ObjectKind::SheetImage,
        ObjectKind::View,
        ObjectKind::Dimension,
        ObjectKind::Note,
        ObjectKind::CentreMark,
        ObjectKind::CentreLine,
        ObjectKind::ViewLabel,
        ObjectKind::Balloon,
        ObjectKind::RevisionTag,
        ObjectKind::Sketch,
        ObjectKind::Fill,
        ObjectKind::PlacedSymbol,
        ObjectKind::FeatureFrame,
        ObjectKind::DatumFeature,
        ObjectKind::WeldAnnotation,
        ObjectKind::Provenance,
    ];
    for kind in drawn {
        let before = matches!(kind, ObjectKind::PartsList | ObjectKind::RevisionTable);
        assert_eq!(kinds::covers_title_cells(kind), before, "{kind:?}");
    }
}

/// A drag from one of several selected things moves them all together by the pointer's way, as
/// a sketch drags its selected geometry, in one undo step: here a view, a note on the sheet and a
/// dimension on another view. The view's own dimension goes with it once, not twice.
#[test]
fn a_selection_drags_together_in_one_undo_step() {
    use solidcraft_engine::Sel;
    let (mut h, front) = plate_sheet();
    let decode = |v: &Value, key: &str| solidcraft_engine::doc::ids::decode(v[key].as_str().unwrap()).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let front_id = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let right = drawing.views.iter().find(|view| view.id != front_id).unwrap().id;
    let on_front = drawing.dimensions[0].id;
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let note = decode(&note, "note");
    let side =
        h.app.run("drawing.dimension.add", json!({"view": solidcraft_engine::doc::ids::encode(right), "kind": {"length": {"edge": [100, 40, 20]}}}));
    let side = decode(&side.unwrap(), "dimension");
    settle(&mut h);
    h.app.session.selection = [front_id, note, side].map(|object| Sel::Drawing { drawing: drawing.id, object }).to_vec();
    let centre = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view_centre(front_id).unwrap();
    let note_at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).unwrap().at);
    let (front_from, note_from, side_from, own_from) = (centre(&h), note_at(&h), text_of(&mut h, side).0, text_of(&mut h, on_front).0);
    let undo = h.app.session.undo.len();
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let bounds = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects.iter().find(|object| object.object == note).unwrap().bounds_mm;
    let grab = (bounds.min + bounds.max) * 0.5;
    let by = Vec2::new(20.0, -15.0);
    h.step(&json!({"drag": [on_screen(grab.x, grab.y), on_screen(grab.x + by.x, grab.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    let moved = |what: &str, from: Vec2, to: Vec2| assert!((to - (from + by)).len() < 1.0, "{what} moved by {:?}, not {by:?}", to - from);
    moved("the view", front_from, centre(&h));
    moved("the note", note_from, note_at(&h));
    moved("the other view's dimension", side_from, text_of(&mut h, side).0);
    moved("the view's own dimension", own_from, text_of(&mut h, on_front).0);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((centre(&h) - front_from).len() < 1e-9 && (note_at(&h) - note_from).len() < 1e-9, "one undo puts them all back");
    assert!((text_of(&mut h, side).0 - side_from).len() < 1e-6, "and the dimension");
}

/// Presses at `from` and drags by `by` on screen, one pointer step a frame for `steps` frames, with
/// the button still down at the end: what [`release`] or an Esc then ends.
fn drag_in_frames(h: &mut Harness, from: egui::Pos2, by: egui::Vec2, steps: usize) {
    let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(from), press]);
    for k in 1..=steps {
        h.frame_with(vec![egui::Event::PointerMoved(from + by * (k as f32 / steps as f32))]);
    }
}

/// Lets the button go at `at`.
fn release(h: &mut Harness, at: egui::Pos2) {
    h.frame_with(vec![egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.frames(2);
}

/// Where the middle of what the sheet draws for `object` is on screen.
fn screen_of(h: &mut Harness, object: u64) -> egui::Pos2 {
    settle(h);
    let sheet = active_sheet(&h.app).unwrap();
    let bounds = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects.iter().find(|one| one.object == object).unwrap().bounds_mm;
    OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen((bounds.min + bounds.max) * 0.5)
}

/// A drag of a table, a note or a selection of a view and a note goes as a view's does (#30731): the
/// sheet shows it where it goes, and nothing runs until the pointer lets go. A move every frame
/// rebuilt the sheet every frame, which with a parts list on the sheet lagged by a tenth of a second
/// a step. Then one `drawing.object.move` by the whole way, the same drawing as that one command
/// gives, one undo step, and one undo puts it back.
#[test]
fn a_placed_drag_moves_nothing_until_release_then_moves_once() {
    use solidcraft_engine::Sel;
    let (mut h, front) = plate_sheet();
    let decode = |v: &Value, key: &str| solidcraft_engine::doc::ids::decode(v[key].as_str().unwrap()).unwrap();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = decode(&h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap(), "table");
    let note =
        decode(&h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap(), "note");
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let encode = solidcraft_engine::doc::ids::encode;
    for (what, grab, objects) in [("table", table, vec![table]), ("note", note, vec![note]), ("view and note", note, vec![front, note])] {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
        h.app.session.selection = objects.iter().map(|&object| Sel::Drawing { drawing, object }).collect();
        let from = screen_of(&mut h, grab);
        let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let by = egui::vec2(60.0, -40.0);
        drag_in_frames(&mut h, from, by, 120);
        assert!(crate::dim_view::preview().is_some(), "{what}: the drag shows where it goes");
        assert_eq!(h.app.session.doc.to_json(), original, "{what}: nothing has moved before the pointer lets go");
        assert_eq!(h.app.session.undo.len(), undo, "{what}: no command has run");
        // The drag's own way on paper: the pointer's, or where a table's snap holds it (#32741).
        let (_, _, way) = crate::dim_view::preview().unwrap();
        let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
        let pointer = at.paper(from + by) - at.paper(from);
        assert!(what == "table" || way.dist(pointer) < 1e-9, "{what}: it follows the pointer: {way:?} against {pointer:?}");
        release(&mut h, from + by);
        assert!(crate::dim_view::dragged().is_none(), "{what}: the drag ended");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{what}: one command, one undo step");
        let moved = h.app.session.doc.to_json();
        assert_ne!(moved, original, "{what}: it moved on release");
        // The same as one move by the whole way, from where it was.
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original, "{what}: one undo puts it back");
        let objects: Vec<String> = objects.iter().map(|&id| encode(id)).collect();
        h.app.run("drawing.object.move", json!({"objects": objects, "by_mm": [way.x, way.y]})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), moved, "{what}: the drag gives what one move by its way gives");
        h.app.run("edit.undo", json!({})).unwrap();
    }
}

/// The plate sheet with its dimension selected: the harness, the dimension, and where on screen its
/// text's middle is.
fn plate_dimension_selected() -> (Harness, u64, egui::Pos2) {
    let (mut h, _) = plate_sheet();
    let d = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, id) = (d.id, d.dimensions[0].id);
    h.app.session.selection = vec![Sel::Drawing { drawing, object: id }];
    let (text, _) = text_of(&mut h, id);
    let [x, y] = on_screen(text.x, text.y);
    (h, id, pos2(x, y))
}

/// A dimension's text drags as a table does: the sheet shows the dimension laid out where it goes,
/// and nothing runs until the pointer lets go: no command, and the sheet isn't put together again.
/// Then one `drawing.object.move` by the whole way, the same drawing as that one command gives, one
/// undo step. A move every frame laid the sheet out again every frame.
#[test]
fn a_dimension_drag_moves_nothing_until_release_then_moves_once() {
    let (mut h, id, from) = plate_dimension_selected();
    let (text, _) = text_of(&mut h, id);
    let (original, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
    let generation = inspect_now(&h)["generation"].clone();
    let by = egui::vec2(60.0, -40.0);
    drag_in_frames(&mut h, from, by, 120);
    assert!(crate::dim_view::preview().is_some(), "the drag shows where it goes");
    assert_eq!(h.app.session.doc.to_json(), original, "nothing has moved before the pointer lets go");
    assert_eq!((h.app.session.undo.len(), h.app.session.revision), (undo, revision), "no command has run");
    assert_eq!(inspect_now(&h)["generation"], generation, "the sheet wasn't put together again");
    release(&mut h, from + by);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one command, one undo step");
    let moved = h.app.session.doc.to_json();
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), original, "one undo puts it back");
    let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
    let way = at.paper(from + by) - at.paper(from);
    h.app.run("drawing.object.move", json!({"objects": [solidcraft_engine::doc::ids::encode(id)], "by_mm": [way.x, way.y]})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), moved, "the drag gives what one move by its way gives");
    let (to, _) = text_of(&mut h, id);
    assert!((to - (text + way)).len() < 1.0, "the text went where the pointer went: {text:?} -> {to:?}, by {way:?}");
}

/// How many points of `shapes` painted in `colour` lie inside `area`.
fn painted_inside(shapes: &[egui::epaint::ClippedShape], colour: Color32, area: Rect) -> usize {
    fn walk(shape: &egui::Shape, colour: Color32, area: Rect) -> usize {
        let inside = |points: &[Pos2]| points.iter().filter(|p| area.contains(**p)).count();
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| walk(s, colour, area)).sum(),
            egui::Shape::Path(p) if p.fill == colour || matches!(p.stroke.color, egui::epaint::ColorMode::Solid(c) if c == colour) => {
                inside(&p.points)
            }
            egui::Shape::LineSegment { points, stroke } if stroke.color == colour => inside(points),
            egui::Shape::Mesh(mesh) => mesh.vertices.iter().filter(|v| v.color == colour && area.contains(v.pos)).count(),
            _ => 0,
        }
    }
    shapes.iter().map(|s| walk(&s.shape, colour, area)).sum()
}

/// While a dimension drags, the frame shows it laid out where it goes, in the accent: its marks are
/// the ones `DimensionDrag::scene` lays out there, at the sheet's own tolerance, and the release
/// draws that very group. Nothing shows where it was: the sheet's kept ink leaves it out, nothing
/// in the accent lies in its text's old box (it isn't lit there), and it isn't moved as a picture.
#[test]
fn a_dragged_dimension_is_drawn_where_it_goes_and_not_where_it_was() {
    let (mut h, id, from) = plate_dimension_selected();
    let (_, read) = text_of(&mut h, id);
    let corners: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["text_boxes"][0].clone()).unwrap();
    let old_box = corners.iter().fold(Rect::NOTHING, |r, [x, y]| {
        let [x, y] = on_screen(*x, *y);
        r.union(Rect::from_min_max(pos2(x, y), pos2(x, y)))
    });
    let by = egui::vec2(60.0, -40.0);
    drag_in_frames(&mut h, from, by, 20);
    let accent = solidcraft_theme::Tokens::get().accent;
    assert_eq!(painted_inside(&h.shapes, accent, old_box), 0, "nothing in the accent where its text was: {old_box:?}");
    assert!(painted_inside(&h.shapes, accent, old_box.translate(by)) > 0, "its text in the accent where it goes");
    let scene = {
        let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
        let way = at.paper(from + by) - at.paper(from);
        let (shown, live) = h.app.drawing_workspace.page.view_tools.live_shown(id).expect("the dimension is laid out where it goes");
        assert!((shown - way).len() * at.scale < 1e-3, "laid out for where the pointer is: {shown:?}, {way:?}");
        let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
        let scene = solidcraft_engine::cmd::DimensionDrag::new(&h.app.session, id).unwrap().scene(shown).unwrap();
        let laid = Marks::of(&scene, 0, marks.tolerance);
        assert!(live.expect("a place it can go").iter().eq(laid.iter()), "the frame shows the dimension laid out there");
        let of_it = |g: usize| marks.groups.get(g).is_some_and(|group| group.owner == id);
        let ink = marks.ink.lock().unwrap();
        let runs = &ink.as_ref().expect("the sheet's ink is kept").runs;
        assert!(runs.iter().flat_map(|run| &run.marks).all(|&(g, _)| !of_it(g)), "the sheet's ink leaves it out");
        let dragged = marks.dragged.lock().unwrap();
        let owners = dragged.as_ref().and_then(|ink| ink.key.only.clone()).map(|(owners, _)| owners).unwrap_or_default();
        assert!(!owners.contains(&id), "it isn't moved as a picture of where it was: {owners:?}");
        scene
    };
    release(&mut h, from + by);
    let [placed] = &scene.groups[..] else { panic!("one group: {}", scene.groups.len()) };
    assert_eq!(drawn_items(placed), drawn_items(&drawn_group(&mut h, id)), "the release draws what the drag showed");
}

/// A dragged dimension is laid out again only when the pointer has gone a point past where it was
/// last laid out for: about once a frame for a pointer going 3 points a frame, never on the frame it
/// is picked up, never while the pointer is held still, and never for a move of half a point. The
/// first frames held let the drag rest, which moves the dimension and makes it ready again.
#[test]
fn a_dimension_drag_lays_out_only_when_the_pointer_moves() {
    use super::view_tools::live_layouts;
    let (mut h, _, from) = plate_dimension_selected();
    let by = egui::vec2(60.0, -40.0);
    live_layouts::take();
    drag_in_frames(&mut h, from, by, 20);
    let moving = live_layouts::take();
    assert!((15..=20).contains(&moving), "a layout a frame the pointer went 3 points: {moving}");
    h.frames(5);
    live_layouts::take();
    h.frames(30);
    assert_eq!(live_layouts::take(), 0, "none while the pointer is held still");
    let nudged = from + by + egui::vec2(0.4, 0.3);
    h.frame_with(vec![egui::Event::PointerMoved(nudged)]);
    assert_eq!(live_layouts::take(), 0, "none for a move of half a point");
    release(&mut h, nudged);
}

/// With the Dimension tool in hand a placed dimension drags by its text, and the drag asks nothing:
/// its text's box is kept while nothing changes, so no `drawing.dimension.inspect` runs as the
/// pointer moves. A move every frame changed the drawing every frame, and each change looked the
/// box up again.
#[test]
fn a_dimension_drag_with_the_dimension_tool_in_hand_runs_no_inspect() {
    use super::view_tools::inspects;
    let (mut h, _, from) = plate_dimension_selected();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    h.frame_with(vec![egui::Event::PointerMoved(from)]);
    h.frames(2);
    let undo = h.app.session.undo.len();
    let by = egui::vec2(40.0, -30.0);
    let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(from), press]);
    inspects::take();
    let step = |h: &mut Harness, k: u32| h.frame_with(vec![egui::Event::PointerMoved(from + by * (k as f32 / 20.0))]);
    // The drag starts once the pointer has moved past egui's click distance; picking the dimension up
    // may read its text's box once then.
    let mut k = 0;
    while crate::dim_view::preview().is_none() && k < 10 {
        k += 1;
        step(&mut h, k);
    }
    assert!(crate::dim_view::preview().is_some(), "the dimension drags");
    assert!(inspects::take() <= 1, "at most one read to pick it up");
    for k in k + 1..=20 {
        step(&mut h, k);
    }
    assert_eq!(inspects::take(), 0, "no inspect while the pointer moves");
    release(&mut h, from + by);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool is still in hand");
}

/// A view dragged with its own dimension takes the dimension along as it is: the dimension isn't
/// laid out alone, it moves with the view as one picture, and the release is one move of both.
#[test]
fn a_selection_of_a_view_and_its_dimension_drags_the_dimension_with_the_view() {
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let d = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, id) = (d.id, d.dimensions[0].id);
    h.app.session.selection = [front, id].map(|object| Sel::Drawing { drawing, object }).to_vec();
    let (text, _) = text_of(&mut h, id);
    let [x, y] = on_screen(text.x, text.y);
    let from = pos2(x, y);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let by = egui::vec2(40.0, 30.0);
    drag_in_frames(&mut h, from, by, 20);
    assert!(crate::dim_view::preview().is_some(), "the selection drags");
    assert!(h.app.drawing_workspace.page.view_tools.live_shown(id).is_none(), "the dimension isn't laid out alone");
    {
        // Each moved view goes as its own group (#30731), the first group being what goes the whole way.
        let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
        let mut groups: Vec<Vec<u64>> =
            marks.dragged.lock().unwrap().iter().filter_map(|ink| ink.key.only.clone()).map(|(owners, _)| owners).collect();
        groups.extend(marks.dragged_more.lock().unwrap().iter().flatten().filter_map(|ink| ink.key.only.clone()).map(|(owners, _)| owners));
        assert!(
            groups.iter().any(|owners| owners.contains(&id) && owners.contains(&front)),
            "the view and its dimension move as one picture: {groups:?}"
        );
    }
    assert_eq!(h.app.session.doc.to_json(), original, "nothing has moved before the pointer lets go");
    release(&mut h, from + by);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one command, one undo step");
    let moved = h.app.session.doc.to_json();
    h.app.run("edit.undo", json!({})).unwrap();
    let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
    let way = at.paper(from + by) - at.paper(from);
    let objects = [front, id].map(solidcraft_engine::doc::ids::encode);
    h.app.run("drawing.object.move", json!({"objects": objects, "by_mm": [way.x, way.y]})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), moved, "the drag gives what one move of both by its way gives");
}

/// A dimension dragged with a view that isn't its own is laid out where it goes only while its view
/// stays. The front view dragged sideways leaves the right view where it is, so the right view's
/// dimension is laid out alone. Dragged up, the right view follows it (#30731), so the dimension goes
/// with the right view as it is. Each drag is one move on release.
#[test]
fn a_dimension_on_a_view_that_follows_a_dragged_view_goes_with_that_view() {
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let d = h.app.session.drawing("drawing.inspect").unwrap();
    let right = d.views.iter().map(|view| view.id).find(|&view| view != front).unwrap();
    let edge = json!({"length": {"edge": [100, 40, 20]}});
    h.app.run("drawing.dimension.add", json!({"view": solidcraft_engine::doc::ids::encode(right), "kind": edge})).unwrap();
    settle(&mut h);
    let d = h.app.session.drawing("drawing.inspect").unwrap();
    let (drawing, id) = (d.id, d.dimensions.iter().find(|dimension| dimension.view == right).unwrap().id);
    for (what, by, alone) in [("sideways", egui::vec2(60.0, 0.0), true), ("up", egui::vec2(0.0, -40.0), false)] {
        h.app.session.selection = [front, id].map(|object| Sel::Drawing { drawing, object }).to_vec();
        let (text, _) = text_of(&mut h, id);
        let [x, y] = on_screen(text.x, text.y);
        let (from, undo) = (pos2(x, y), h.app.session.undo.len());
        drag_in_frames(&mut h, from, by, 20);
        assert!(crate::dim_view::preview().is_some(), "{what}: the selection drags");
        let shown = h.app.drawing_workspace.page.view_tools.live_shown(id).is_some();
        assert_eq!(shown, alone, "{what}: the dimension is laid out alone only while its view stays");
        release(&mut h, from + by);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{what}: one command, one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        settle(&mut h);
    }
}

/// The plate sheet with a hole through its middle and a horizontal chain across the front view's bottom/// corners and the hole's centre: the harness and the chain.
fn plate_chain_sheet() -> (Harness, u64) {
    let (mut h, front) = plate_sheet();
    let hole = json!({"radius": 4, "height": 82, "base": [50, -1, 10], "axis": "Y", "operation": "cut", "targets": ["Plate"]});
    h.app.run("solid.cylinder", hole).unwrap();
    let kind = json!({"chain": {"points": [[0, 0, 0], {"centre": [54, 0, 10]}, [100, 0, 0]], "direction": "horizontal"}});
    let added = h.app.run("drawing.dimension.add", json!({"view": front, "kind": kind})).unwrap();
    let id = solidcraft_engine::doc::ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    settle(&mut h);
    (h, id)
}

/// A chain's texts sit on its members, so a drag from one of them moves its line: shown laid out
/// where it goes while nothing runs, then one move by the whole way on release, one undo step.
#[test]
fn a_chains_line_drags_live_and_moves_once_on_release() {
    let (mut h, id) = plate_chain_sheet();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object: id }];
    let (text, _) = text_of(&mut h, id);
    let [x, y] = on_screen(text.x, text.y);
    let from = pos2(x, y);
    let (original, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
    let by = egui::vec2(20.0, 30.0);
    drag_in_frames(&mut h, from, by, 60);
    assert!(crate::dim_view::preview().is_some(), "the drag shows where it goes");
    assert_eq!(h.app.session.doc.to_json(), original, "nothing has moved before the pointer lets go");
    assert_eq!((h.app.session.undo.len(), h.app.session.revision), (undo, revision), "no command has run");
    let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
    let way = at.paper(from + by) - at.paper(from);
    {
        let (shown, live) = h.app.drawing_workspace.page.view_tools.live_shown(id).expect("the chain is laid out where it goes");
        assert!((shown - way).len() * at.scale <= 1.0, "laid out within a point of the pointer: {shown:?}, {way:?}");
        let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
        let scene = solidcraft_engine::cmd::DimensionDrag::new(&h.app.session, id).unwrap().scene(shown).unwrap();
        let laid = Marks::of(&scene, 0, marks.tolerance);
        assert!(live.expect("a chain's line goes anywhere").iter().eq(laid.iter()), "the frame shows the chain laid out there");
    }
    release(&mut h, from + by);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one command, one undo step");
    let moved = h.app.session.doc.to_json();
    assert_ne!(moved, original, "its line moved on release");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), original, "one undo puts it back");
    h.app.run("drawing.object.move", json!({"objects": [solidcraft_engine::doc::ids::encode(id)], "by_mm": [way.x, way.y]})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), moved, "the drag gives what one move by its way gives");
}

/// With the Dimension tool in hand a chain drags by its members' texts, as any dimension drags by its
/// text: a press on a member's text drags its whole line, in one undo step, and the tool stays in
/// hand. A press on its extension line is the tool's, and drags nothing.
#[test]
fn a_chains_line_drag_with_the_dimension_tool_in_hand_starts_on_a_members_text() {
    let (mut h, id) = plate_chain_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let (text, read) = text_of(&mut h, id);
    let offset = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimension(id).unwrap().offset_mm;
    let by = egui::vec2(20.0, 30.0);

    let extension: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["extension_lines"][0].clone()).unwrap();
    let (Some(start), Some(end)) = (extension.first(), extension.last()) else { panic!("an extension line: {read}") };
    let [x, y] = on_screen((start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5);
    let press = pos2(x, y);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    h.frame_with(vec![egui::Event::PointerMoved(press)]);
    h.frames(2);
    drag_in_frames(&mut h, press, by, 20);
    assert!(crate::dim_view::dragged().is_none(), "a press on its extension line drags nothing");
    release(&mut h, press + by);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (original, undo), "nothing moved");

    let [x, y] = on_screen(text.x, text.y);
    let from = pos2(x, y);
    let before = offset(&h);
    h.frame_with(vec![egui::Event::PointerMoved(from)]);
    h.frames(2);
    drag_in_frames(&mut h, from, by, 20);
    assert_eq!(crate::dim_view::dragged(), Some(crate::dim_view::Dragged::Drawing(id)), "a press on a member's text drags the chain");
    release(&mut h, from + by);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!((offset(&h) - before).abs() > 5.0, "its line moved across: {before} -> {}", offset(&h));
    assert!(crate::drawing_workspace::placing_dimension(&h.app), "the tool is still in hand");
}

/// The meshes of each run of the sheet's kept ink, in order (none for a run not made yet), and the
/// objects it leaves out. Held, so a mesh made later can't take one's address.
fn still_ink(h: &Harness) -> (Vec<Vec<std::sync::Arc<egui::Mesh>>>, Vec<u64>) {
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    let kept = marks.ink.lock().unwrap();
    let ink = kept.as_ref().expect("the sheet's ink is kept");
    let mesh = |shape: &egui::Shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None };
    let runs = ink
        .runs
        .iter()
        .map(|run| {
            run.made
                .as_ref()
                .map_or_else(Vec::new, |made| ink.meshes[made.lines.clone()].iter().chain(&ink.meshes[made.fills.clone()]).filter_map(mesh).collect())
        })
        .collect();
    (runs, ink.key.except.clone())
}

/// For each run of the sheet's kept ink, whether it holds marks of object `id`'s, and of others'.
fn runs_holding(h: &Harness, id: u64) -> Vec<(bool, bool)> {
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    let kept = marks.ink.lock().unwrap();
    let of_it = |&(g, _): &(usize, usize)| marks.groups[g].owner == id;
    kept.as_ref().unwrap().runs.iter().map(|run| (run.marks.iter().any(of_it), !run.marks.iter().all(of_it))).collect()
}

/// From the first frame that leaves a dragged dimension out of the sheet's kept ink, every frame of
/// the drag paints the same kept ink, and that ink keeps every mesh the sheet had before the drag
/// but those of the runs that held the dimension. Before, the first frame made the whole sheet's ink
/// again.
#[test]
fn a_dimension_drag_keeps_the_sheets_ink_from_its_first_frame() {
    let (mut h, id, from) = plate_dimension_selected();
    settle(&mut h);
    let (before, _) = still_ink(&h);
    let untouched: Vec<_> = before.iter().zip(runs_holding(&h, id)).filter(|(_, (it, _))| !it).flat_map(|(run, _)| run.clone()).collect();
    assert!(!untouched.is_empty(), "the sheet has ink besides the dimension");
    let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(from), press]);
    let by = egui::vec2(60.0, -40.0);
    let mut first: Option<Vec<std::sync::Arc<egui::Mesh>>> = None;
    for k in 1..=40 {
        h.frame_with(vec![egui::Event::PointerMoved(from + by * (k as f32 / 40.0))]);
        let (runs, except) = still_ink(&h);
        if except != [id] {
            assert!(first.is_none(), "frame {k}: the dimension stays out of the sheet's ink once left out: {except:?}");
            continue;
        }
        let now: Vec<_> = runs.into_iter().flatten().collect();
        match &first {
            None => {
                let kept = untouched.iter().all(|mesh| now.iter().any(|one| std::sync::Arc::ptr_eq(mesh, one)));
                assert!(kept, "frame {k}: the first frame without the dimension keeps the sheet's other meshes");
                first = Some(now);
            }
            Some(first) => assert!(same_meshes(first, &now), "frame {k}: the same kept ink as the first frame without the dimension"),
        }
    }
    assert!(first.is_some(), "the drag left the dimension out of the sheet's ink");
    release(&mut h, from + by);
}

/// The frame that leaves a dragged dimension out of the sheet's kept ink makes again only the runs
/// that held its marks beside others': a run of only its marks goes, and every other run keeps its
/// very meshes. Before, it made every run again: the whole sheet tessellated on the drag's pickup.
#[test]
fn a_dimension_drags_pickup_remakes_only_the_runs_that_hold_it() {
    let (mut h, id, from) = plate_dimension_selected();
    settle(&mut h);
    let (before, _) = still_ink(&h);
    let before: Vec<_> = before.into_iter().flatten().collect();
    let holding = runs_holding(&h, id);
    assert!(holding.iter().any(|&(it, _)| it), "the sheet's ink holds the dimension");
    let shared = holding.iter().filter(|&&(it, others)| it && others).count();
    let by = egui::vec2(30.0, -20.0);
    drag_in_frames(&mut h, from, by, 10);
    let (runs, except) = still_ink(&h);
    assert_eq!(except, [id], "the drag left the dimension out of the sheet's ink");
    let old = |mesh: &std::sync::Arc<egui::Mesh>| before.iter().any(|one| std::sync::Arc::ptr_eq(one, mesh));
    let shown: Vec<_> = runs.iter().filter(|run| !run.is_empty()).collect();
    let made = shown.iter().filter(|run| run.iter().all(|mesh| !old(mesh))).count();
    let kept = shown.iter().filter(|run| run.iter().all(old)).count();
    assert_eq!(made, shared, "the runs made again are those that held the dimension beside other marks");
    assert_eq!(made + kept, shown.len(), "every other run keeps its very meshes");
    assert!(made < holding.len(), "not every run is made again: {made} of {}", holding.len());
    release(&mut h, from + by);
}

/// Esc during a dimension drag puts the sheet's kept ink back as it was before the drag: the very
/// meshes of every run, none made again. The ink with the dimension in it was kept aside meanwhile.
#[test]
fn esc_during_a_dimension_drag_puts_its_ink_back_without_tessellating() {
    let (mut h, id, from) = plate_dimension_selected();
    settle(&mut h);
    let (before, _) = still_ink(&h);
    let by = egui::vec2(60.0, -40.0);
    drag_in_frames(&mut h, from, by, 20);
    assert_eq!(still_ink(&h).1, [id], "the drag left the dimension out of the sheet's ink");
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![esc]);
    assert!(crate::dim_view::dragged().is_none(), "Esc ended the drag");
    release(&mut h, from + by);
    let (after, except) = still_ink(&h);
    assert!(except.is_empty(), "the sheet's ink holds the dimension again: {except:?}");
    assert_eq!(after.len(), before.len(), "the runs kept before the drag");
    assert!(before.iter().zip(&after).all(|(a, b)| same_meshes(a, b)), "the very meshes kept before the drag, none made again");
}

/// A selection with a view in it is shown where the move on release puts it, and nothing moves
/// before (#30731). Moving a view also moves the views lined up with it and what sits on it, and a
/// view lined up with its parent keeps to its free axis. On the last frame of the drag, each thing
/// the preview shows goes as far as the release then moves it: the front view with a note (the right
/// view follows it up and down, the front view's dimension and weld symbol go with it), and the right view with a
/// note (along its free axis only, the front view and what sits on it staying).
#[test]
fn a_drag_of_a_view_and_a_note_shows_each_thing_where_the_move_puts_it() {
    use solidcraft_engine::doc::drawing::Drawing;
    let (mut h, front) = plate_sheet();
    let weld = add_weld_symbol(&mut h, &front, [-60.0, 40.0]);
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let decode = |v: &Value| solidcraft_engine::doc::ids::decode(v["note"].as_str().unwrap()).unwrap();
    let note = decode(&h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap());
    let drawn = |h: &Harness| -> Drawing { (**h.app.session.drawing("drawing.inspect").unwrap()).clone() };
    let d = drawn(&h);
    let (right, dimension, sheet) = (d.views.iter().map(|v| v.id).find(|&id| id != front).unwrap(), d.dimensions[0].id, d.sheets[0].id);
    for (what, view) in [("front and note", front), ("right and note", right)] {
        let before = drawn(&h);
        h.app.session.selection = vec![Sel::Drawing { drawing: before.id, object: view }, Sel::Drawing { drawing: before.id, object: note }];
        let from = screen_of(&mut h, note);
        let undo = h.app.session.undo.len();
        let by = egui::vec2(60.0, -40.0);
        drag_in_frames(&mut h, from, by, 30);
        let (items, way, _) = crate::dim_view::preview().unwrap_or_else(|| panic!("{what}: the drag shows where it goes"));
        assert_eq!(h.app.session.undo.len(), undo, "{what}: nothing moved before the pointer lets go");
        let owners: Vec<u64> =
            items.iter().filter_map(|(item, _)| if let crate::dim_view::Dragged::Drawing(id) = item { Some(*id) } else { None }).collect();
        let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
        let shown = view_tools::preview_moves(&before, &objects, &owners, way);
        let shift = |object: u64| shown.iter().find(|(_, group)| group.contains(&object)).map(|(went, _)| *went);
        release(&mut h, from + by);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{what}: one undo step");
        let after = drawn(&h);
        let went = |v: u64| Some(after.view_centre(v).unwrap() - before.view_centre(v).unwrap()).filter(|moved| *moved != Vec2::ZERO);
        let near = |a: Option<Vec2>, b: Option<Vec2>| match (a, b) {
            (Some(a), Some(b)) => a.dist(b) < 1e-9,
            (a, b) => a.is_none() && b.is_none(),
        };
        for v in [front, right] {
            assert!(near(shift(v), went(v)), "{what}: view {v} shown going {:?}, moved {:?}", shift(v), went(v));
        }
        for on_front in [dimension, weld] {
            assert!(near(shift(on_front), went(front)), "{what}: {on_front} goes with the front view: {:?}", shift(on_front));
        }
        let note_went = Vec2::from(after.notes.by_id(note).unwrap().at) - Vec2::from(before.notes.by_id(note).unwrap().at);
        assert!(near(shift(note), Some(note_went)), "{what}: the note shown going {:?}, moved {note_went:?}", shift(note));
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(30);
    }
}

/// A view's sketch goes as its view goes in a drag's preview (#30731), though no object of it is on
/// the sheet: the front view and a note dragged, the right view lined up with the front view follows
/// it up and down, and the right view's sketch, with no strokes yet, goes the same way as the right view.
#[test]
fn a_sketch_on_a_view_that_follows_a_dragged_view_goes_with_it() {
    let (mut h, front) = plate_sheet();
    let decode = solidcraft_engine::doc::ids::decode;
    let front = decode(&front).unwrap();
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let note = decode(note["note"].as_str().unwrap()).unwrap();
    let right = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|v| v.id).find(|&id| id != front).unwrap();
    let made = h.app.run("drawing.sketch.create", json!({"owner": solidcraft_engine::doc::ids::encode(right)})).unwrap();
    let sketch = decode(made["sketch"].as_str().unwrap()).unwrap();
    let d = (**h.app.session.drawing("drawing.inspect").unwrap()).clone();
    // The sheet's objects, as the drag passes them: a view that only follows is found among them.
    let objects = drawing_scene::extract(&mut h.app.session, d.sheets[0].id).unwrap().objects;
    let shown = view_tools::preview_moves(&d, &objects, &[front, note], Vec2::new(30.0, -20.0));
    let shift = |object: u64| shown.iter().find(|(_, group)| group.contains(&object)).map(|(went, _)| *went);
    let followed = shift(right).expect("the right view follows the front view");
    assert_eq!(followed.x, 0.0, "the right view keeps to its free axis: {followed:?}");
    assert_eq!(shift(sketch), Some(followed), "the right view's sketch goes with it");
}

/// A centre mark is never moved by itself, so a drag's preview shows it only as its view goes
/// (#30731), as the release moves it. With the right view and the front view's centre mark dragged,
/// the front view stays and so does its mark; with the front view and its mark, the mark goes with
/// the front view.
#[test]
fn a_dragged_centre_mark_is_shown_going_only_as_its_view_goes() {
    let (mut h, front) = holed_plate_dimensioning();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    click_paper(&mut h, 143.0, 180.0);
    let d = (**h.app.session.drawing("drawing.inspect").unwrap()).clone();
    let mark = d.centre_marks.first().expect("the hole's edge is marked").id;
    let right = d.views.iter().map(|v| v.id).find(|&id| id != front).unwrap();
    let way = Vec2::new(30.0, -20.0);
    let shift = |shown: &[(Vec2, Vec<u64>)], object: u64| shown.iter().find(|(_, group)| group.contains(&object)).map(|(went, _)| *went);
    let shown = view_tools::preview_moves(&d, &[], &[right, mark], way);
    assert_eq!(shift(&shown, front), None, "the front view isn't moved");
    assert_eq!(shift(&shown, mark), None, "nor its centre mark, dragged or not");
    let shown = view_tools::preview_moves(&d, &[], &[front, mark], way);
    assert_eq!(shift(&shown, mark), shift(&shown, front), "the mark goes with the front view");
    assert!(shift(&shown, mark).is_some());
}

/// A balloon on a view that keeps to its free axis is shown as that view goes, and so is its arrow
/// (#30731): with the right view and its balloon dragged across and down, the right view goes only
/// down, and the arrow's head goes with the balloon and its tip with the view, not the whole way.
#[test]
fn a_balloon_arrow_is_shown_as_far_as_its_balloon_and_view_go() {
    let (mut h, part) = ballooned_plate();
    let encode = solidcraft_engine::doc::ids::encode;
    let front = h.app.session.drawing("drawing.inspect").unwrap().views[0].id;
    h.app.run("drawing.view.projected", json!({"parent": encode(front), "side": "right"})).unwrap();
    let right = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|v| v.id).find(|&id| id != front).unwrap();
    let params = json!({"view": encode(right), "edge": {"point": [100, 40, 0], "path": [part]}, "at": [-40, -30]});
    let added = h.app.run("drawing.balloon.add", params).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    let d = (**h.app.session.drawing("drawing.inspect").unwrap()).clone();
    let way = Vec2::new(30.0, -20.0);
    let shown = view_tools::preview_moves(&d, &[], &[right, balloon], way);
    let went = shown.iter().find(|(_, group)| group.contains(&right)).map(|(went, _)| *went).unwrap();
    assert_ne!(went, way, "the right view keeps to its free axis");
    let tip = Vec2::new(200.0, 150.0);
    let head = d.view_centre(right).unwrap() + Vec2::from(d.balloons.by_id(balloon).unwrap().at);
    assert_eq!(view_tools::balloon_arrow(&d, &shown, balloon, tip), Some([tip + went, head + went]));
}

/// A selection with a view in it, dragged, runs nothing until the pointer lets go (#30731). No frame
/// of the drag runs a command or makes the sheet again, and each group it shows (the note dragged
/// with the view; the front view with its dimension; the right view lined up with it) keeps the
/// meshes it made once, moved each frame. The release is the one move, one undo step, and the sheet
/// is made again. Work counted, not timed.
#[test]
fn a_view_drag_runs_nothing_and_makes_nothing_again_until_release() {
    let (mut h, front) = plate_sheet();
    let front = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let decode = |v: &Value| solidcraft_engine::doc::ids::decode(v["note"].as_str().unwrap()).unwrap();
    let dragged = decode(&h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "MOVED"})).unwrap());
    settle(&mut h);
    let generation = |h: &Harness| h.app.drawing_workspace.page.marks.as_ref().unwrap().generation;
    // Each group's meshes by the address of its first: the same address frame after frame is the same
    // meshes, made once and moved.
    let kept = |h: &Harness| -> Vec<Option<usize>> {
        let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
        let first = |ink: &Option<KeptInk>| {
            ink.as_ref()?
                .meshes
                .iter()
                .find_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(std::sync::Arc::as_ptr(mesh) as usize) } else { None })
        };
        std::iter::once(first(&marks.dragged.lock().unwrap())).chain(marks.dragged_more.lock().unwrap().iter().map(first)).collect()
    };
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object: front }, Sel::Drawing { drawing, object: dragged }];
    let (from, by) = (screen_of(&mut h, dragged), egui::vec2(60.0, -40.0));
    let (original, revision, undo, was) = (h.app.session.doc.to_json(), h.app.session.revision, h.app.session.undo.len(), generation(&h));
    let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(from), press]);
    let at = |k: usize| from + by * (k as f32 / 30.0);
    for k in 1..=5 {
        h.frame_with(vec![egui::Event::PointerMoved(at(k))]);
    }
    let first = kept(&h);
    assert!(first.len() == 3 && first.iter().all(Option::is_some), "three groups shown, each tessellated: {first:?}");
    for k in 6..=30 {
        h.frame_with(vec![egui::Event::PointerMoved(at(k))]);
        assert!(crate::dim_view::preview().is_some(), "frame {k}: the drag shows where it goes");
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), (revision, undo), "frame {k}: no command ran");
        assert_eq!(generation(&h), was, "frame {k}: the sheet wasn't made again");
        assert_eq!(kept(&h), first, "frame {k}: each group shows the meshes it made once");
    }
    assert_eq!(h.app.session.doc.to_json(), original, "nothing moved before the pointer lets go");
    release(&mut h, at(30));
    assert_eq!(h.app.session.undo.len(), undo + 1, "the release is the one move, one undo step");
    settle(&mut h);
    assert_ne!(generation(&h), was, "and the sheet is made again for it");
}
/// Which meshes a sheet drag shows, by the address of its first: the same address frame after frame
/// is the same meshes, made once and moved.
fn dragged_mesh(h: &Harness) -> Option<usize> {
    let marks = h.app.drawing_workspace.page.marks.as_ref()?;
    let ink = marks.dragged.lock().ok()?;
    ink.as_ref()?.meshes.iter().find_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(std::sync::Arc::as_ptr(mesh) as usize) } else { None })
}

/// Every kind of table drags the one way (#30731): shown where it goes, its marks tessellated once
/// and moved, and one move on release. Nothing in the drag asks a table's kind, so a new kind gets
/// the same drag with no code of its own; `added_as` names each kind, and a kind it doesn't name
/// stops this test from building until it is added here and dragged too.
#[test]
fn every_table_kind_drags_as_a_placed_preview_with_its_marks_tessellated_once() {
    use solidcraft_engine::doc::drawing::table::Kind;
    fn added_as(kind: &Kind) -> &'static str {
        match kind {
            Kind::PartsList(_) => "parts_list",
            Kind::Revision => "revision",
        }
    }
    let mut h = assembly_sheet();
    let decode = |v: &Value| solidcraft_engine::doc::ids::decode(v["table"].as_str().unwrap()).unwrap();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    for name in ["parts_list", "revision"] {
        let table = decode(&h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": name})).unwrap());
        settle(&mut h);
        let d = h.app.session.drawing("drawing.inspect").unwrap();
        let record = d.tables.iter().find(|t| t.id == table).unwrap();
        assert_eq!(added_as(&record.kind), name, "the table added is the kind asked for");
        h.app.session.selection = vec![Sel::Drawing { drawing: d.id, object: table }];
        let from = screen_of(&mut h, table);
        let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let by = egui::vec2(40.0, 30.0);
        drag_in_frames(&mut h, from, by, 30);
        assert!(crate::dim_view::preview().is_some(), "{name}: the drag shows where it goes");
        assert_eq!(h.app.session.doc.to_json(), original, "{name}: nothing has moved before the pointer lets go");
        let kept = dragged_mesh(&h);
        assert!(kept.is_some(), "{name}: its marks were tessellated");
        // The pointer keeps moving, so nothing rests: each frame shows the same meshes moved.
        for k in 1..=10 {
            h.frame_with(vec![egui::Event::PointerMoved(from + by + egui::vec2(k as f32, 0.0))]);
            assert_eq!(dragged_mesh(&h), kept, "{name}: frame {k} reuses the meshes made once");
        }
        let by = by + egui::vec2(10.0, 0.0);
        release(&mut h, from + by);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{name}: one command, one undo step");
        assert_ne!(h.app.session.doc.to_json(), original, "{name}: it moved on release");
    }
}
/// Esc during a sheet drag shown as a preview ends it with nothing moved and no undo step, and
/// letting go after it runs nothing; after a rest that moved it, Esc puts it back.
#[test]
fn esc_during_a_placed_drag_moves_nothing() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let from = screen_of(&mut h, table);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let by = egui::vec2(50.0, 30.0);
    drag_in_frames(&mut h, from, by, 30);
    assert!(crate::dim_view::preview().is_some(), "the drag shows where it goes");
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![esc.clone()]);
    assert!(crate::dim_view::dragged().is_none(), "Esc ended the drag");
    release(&mut h, from + by);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (original.clone(), undo), "nothing moved, no undo step");

    // A pointer that rests mid-drag moves the table there; Esc then puts it back where it was.
    drag_in_frames(&mut h, from, by, 30);
    h.frames(3);
    assert_ne!(h.app.session.doc.to_json(), original, "the rest moved the table");
    h.frame_with(vec![esc]);
    release(&mut h, from + by);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (original, undo), "Esc put it back, no undo step");
}

/// Ctrl+Z with a drag held on the sheet ends the drag and takes back the last step. Going on, the
/// release moved what was dragged, and the step just taken back could no longer be redone. A drag
/// the sheet has already moved while the pointer rested goes back where it began.
#[test]
fn ctrl_z_during_a_sheet_drag_ends_it_and_leaves_the_step_to_redo() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let placed = h.app.session.doc.to_json();
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [50, 50], "content": "Last step"})).unwrap();
    let noted = h.app.session.doc.to_json();
    let from = screen_of(&mut h, table);
    let by = egui::vec2(40.0, 25.0);
    let ctrl_z = egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    drag_in_frames(&mut h, from, by, 20);
    assert!(crate::dim_view::preview().is_some(), "the drag is going");
    h.frame_with_modifiers(vec![ctrl_z.clone()], egui::Modifiers::COMMAND);
    assert!(crate::dim_view::dragged().is_none(), "Ctrl+Z ended the drag");
    release(&mut h, from + by);
    assert_eq!(h.app.session.doc.to_json(), placed, "the note is taken back and the table stays");
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), noted, "the note can be redone");

    let from = screen_of(&mut h, table);
    drag_in_frames(&mut h, from, by, 20);
    h.frames(3);
    assert_ne!(h.app.session.doc.to_json(), noted, "the rest moved the table");
    h.frame_with_modifiers(vec![ctrl_z], egui::Modifiers::COMMAND);
    release(&mut h, from + by);
    assert_eq!(h.app.session.doc.to_json(), noted, "the table is back where the drag began");
}

/// A drag that goes on after a command ran with the button held moves in a step after that
/// command's: the command's own step stays, so one undo takes back the drag's later move alone.
#[test]
fn a_command_run_during_a_rested_drag_keeps_its_own_undo_step() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [50, 50], "content": "Other"})).unwrap()["note"].clone();
    let from = screen_of(&mut h, table);
    let undo = h.app.session.undo.len();
    let (first, second) = (egui::vec2(40.0, 25.0), egui::vec2(-20.0, 30.0));
    drag_in_frames(&mut h, from, first, 20);
    h.frames(3);
    h.app.run("drawing.note.delete", json!({"note": note})).unwrap();
    let deleted = h.app.session.doc.to_json();
    for k in 1..=10 {
        h.frame_with(vec![egui::Event::PointerMoved(from + first + second * (k as f32 / 10.0))]);
    }
    h.frames(3);
    assert_ne!(h.app.session.doc.to_json(), deleted, "the second rest moved the table on");
    release(&mut h, from + first + second);
    assert_eq!(h.app.session.undo.len(), undo + 3, "the first rest's step, the delete's and the later move's");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), deleted, "one undo takes back the later move, and the note stays deleted");
}

/// On a provisional design (its tab still rebuilding), a resting drag moves nothing: commands
/// asked of it wait for the rebuild, where Esc couldn't take them back. Esc leaves no move
/// waiting, and a release leaves one move for the whole way.
#[test]
fn a_drag_on_a_provisional_design_moves_only_on_release() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let from = screen_of(&mut h, table);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let by = egui::vec2(40.0, 25.0);
    // The moves waiting for the rebuild (picking the table may queue its selection too).
    let moves = |h: &Harness| h.app.rebuild_queue.iter().filter(|(_, id, _)| id == "drawing.object.move").count();
    h.app.session.provisional = true;
    drag_in_frames(&mut h, from, by, 20);
    h.frames(3);
    assert_eq!(moves(&h), 0, "a rest queues no move: {:?}", h.app.rebuild_queue);
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![esc]);
    release(&mut h, from + by);
    assert_eq!(moves(&h), 0, "Esc left no move waiting for the rebuild");
    h.app.session.provisional = false;
    crate::file_load::run_after_rebuild(&mut h.app);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (original.clone(), undo), "nothing moved");

    // Rested, then let go: one move waits, for the whole way, and runs as one step.
    h.app.session.provisional = true;
    drag_in_frames(&mut h, from, by, 20);
    h.frames(3);
    release(&mut h, from + by);
    assert_eq!(moves(&h), 1, "one move waits for the rebuild: {:?}", h.app.rebuild_queue);
    h.app.session.provisional = false;
    crate::file_load::run_after_rebuild(&mut h.app);
    assert_eq!(h.app.session.undo.len(), undo + 1, "it ran as one step");
    assert_ne!(h.app.session.doc.to_json(), original, "the table moved");
}

/// A drag that rests, moves on and is let go is still one undo step, and ends where one move by the
/// whole way puts the table: the rest moved part of the way, the release the rest. One undo puts the
/// table back exactly where it was.
#[test]
fn a_rested_drag_then_moved_on_and_let_go_is_one_undo_step_and_one_way() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let from = screen_of(&mut h, table);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let (first, second) = (egui::vec2(30.0, 20.0), egui::vec2(25.0, -35.0));
    drag_in_frames(&mut h, from, first, 20);
    h.frames(3);
    let rested = h.app.session.doc.to_json();
    assert_ne!(rested, original, "the rest moved the table");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the rest is the drag's one undo step");
    for k in 1..=20 {
        h.frame_with(vec![egui::Event::PointerMoved(from + first + second * (k as f32 / 20.0))]);
    }
    assert_eq!(h.app.session.doc.to_json(), rested, "moving on runs nothing");
    // The drag's own way on paper: the pointer's, or where the table's snap holds it (#32741).
    let (_, _, way) = crate::dim_view::preview().unwrap();
    release(&mut h, from + first + second);
    assert_eq!(h.app.session.undo.len(), undo + 1, "the rest and the release are one undo step");
    let moved = h.app.session.doc.to_json();
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), original, "one undo puts it back exactly");
    h.app.run("drawing.object.move", json!({"objects": [solidcraft_engine::doc::ids::encode(table)], "by_mm": [way.x, way.y]})).unwrap();
    assert!(same_places(&moved, &h.app.session.doc.to_json()), "the drag ends where one move by its way puts the table");
}

/// A drag that holds a dimension runs nothing while the pointer rests, nor as it moves on after: the
/// sheet already shows the dimension laid out where it goes, and a move at each rest laid the whole
/// sheet out again. On release one move by the whole way, one undo step, the same as one
/// `drawing.object.move` by that way. The same for a chain's line. A table's drag still moves where
/// it rests (the test above).
#[test]
fn a_resting_dimension_drag_runs_nothing_until_release() {
    // Each half of each way is a place its first drag tests already take.
    for (what, half) in [("dimension", egui::vec2(30.0, -20.0)), ("chain", egui::vec2(10.0, 15.0))] {
        let (mut h, id) = if what == "chain" {
            plate_chain_sheet()
        } else {
            let (h, id, _) = plate_dimension_selected();
            (h, id)
        };
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
        h.app.session.selection = vec![Sel::Drawing { drawing, object: id }];
        let (text, _) = text_of(&mut h, id);
        let [x, y] = on_screen(text.x, text.y);
        let from = pos2(x, y);
        let (original, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
        let unchanged = |h: &Harness, when: &str| {
            assert_eq!(h.app.session.doc.to_json(), original, "{what}: nothing has moved {when}");
            assert_eq!((h.app.session.undo.len(), h.app.session.revision), (undo, revision), "{what}: no command has run {when}");
        };
        drag_in_frames(&mut h, from, half, 20);
        assert!(crate::dim_view::preview().is_some(), "{what}: the drag shows where it goes");
        h.frames(10);
        unchanged(&h, "while the pointer rests");
        for k in 1..=20 {
            h.frame_with(vec![egui::Event::PointerMoved(from + half + half * (k as f32 / 20.0))]);
        }
        unchanged(&h, "as the pointer moves on");
        let end = from + half + half;
        release(&mut h, end);
        assert!(crate::dim_view::dragged().is_none(), "{what}: the drag ended");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{what}: one command, one undo step");
        let moved = h.app.session.doc.to_json();
        assert_ne!(moved, original, "{what}: it moved on release");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), original, "{what}: one undo puts it back");
        let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
        let way = at.paper(end) - at.paper(from);
        h.app.run("drawing.object.move", json!({"objects": [solidcraft_engine::doc::ids::encode(id)], "by_mm": [way.x, way.y]})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), moved, "{what}: the drag gives what one move by its way gives");
    }
}

/// Whether the sheet's kept ink is what a fresh build of its marks gives: its runs hold every mark
/// the sheet inks, once each and in the sheet's order, and each run made holds the meshes its marks
/// tessellate to now. Ink kept over a scene change is right only so.
fn kept_ink_is_fresh(h: &Harness) -> bool {
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    let kept = marks.ink.lock().unwrap();
    let ink = kept.as_ref().expect("the sheet's ink is kept");
    let ppp = f32::from_bits(ink.key.ppp);
    let fresh = marks.ink_runs(Vec::new(), &ink.made_at, ppp, None, &ink.key.except, false);
    let marks_of = |runs: &[InkRun]| runs.iter().flat_map(|run| run.marks.clone()).collect::<Vec<_>>();
    fn drawn<'a>(shapes: impl Iterator<Item = &'a egui::Shape>) -> Vec<(Vec<(Pos2, Pos2, Color32)>, Vec<u32>)> {
        let mesh = |shape: &egui::Shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None };
        shapes.filter_map(mesh).map(|mesh| (mesh.vertices.iter().map(|v| (v.pos, v.uv, v.color)).collect(), mesh.indices.clone())).collect()
    }
    let made_now = ink.runs.iter().all(|run| {
        let Some(made) = &run.made else { return true };
        let mut dash_budget = MAX_POINTS;
        let (shapes, fills) = marks.shapes_of(&run.marks, &ink.made_at, ALL_PAPER, ink.key.colours, 1.0 / ppp.max(0.1), &mut dash_budget);
        let mut now = tessellated(shapes, made.clip, ppp, ink.key.options);
        now.extend((!fills.is_empty()).then(|| egui::Shape::mesh(fills)));
        drawn(ink.meshes[made.lines.clone()].iter().chain(&ink.meshes[made.fills.clone()])) == drawn(now.iter())
    });
    marks_of(&ink.runs[..]) == marks_of(&fresh[..]) && made_now
}

/// A dimension drag's release makes again only the runs of the sheet's kept ink that hold the
/// dimension, where it was and where it went: every other run keeps its very meshes, and the ink is
/// what a fresh build of the new marks gives. Before, the release's new scene made the whole sheet's
/// ink again.
#[test]
fn a_release_retessellates_only_the_runs_that_changed() {
    let (mut h, id, from) = plate_dimension_selected();
    settle(&mut h);
    let (before, _) = still_ink(&h);
    let holding = runs_holding(&h, id);
    let untouched: Vec<_> = before.iter().zip(&holding).filter(|(_, (it, _))| !it).flat_map(|(run, _)| run.clone()).collect();
    assert!(!untouched.is_empty(), "the sheet has ink besides the dimension");
    let undo = h.app.session.undo.len();
    let by = egui::vec2(60.0, -40.0);
    drag_in_frames(&mut h, from, by, 20);
    release(&mut h, from + by);
    settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "the release moved the dimension");
    let (after, except) = still_ink(&h);
    assert!(except.is_empty(), "the sheet's ink holds the dimension again: {except:?}");
    let now: Vec<_> = after.iter().flatten().cloned().collect();
    let kept_whole = untouched.iter().all(|mesh| now.iter().any(|one| std::sync::Arc::ptr_eq(mesh, one)));
    assert!(kept_whole, "every run that didn't hold the dimension keeps its very meshes");
    let old = |mesh: &std::sync::Arc<egui::Mesh>| before.iter().flatten().any(|one| std::sync::Arc::ptr_eq(one, mesh));
    let shown: Vec<_> = after.iter().filter(|run| !run.is_empty()).collect();
    let made = shown.iter().filter(|run| run.iter().all(|mesh| !old(mesh))).count();
    let kept = shown.iter().filter(|run| run.iter().all(old)).count();
    let (was, is) = (holding.iter().filter(|&&(it, _)| it).count(), runs_holding(&h, id).iter().filter(|&&(it, _)| it).count());
    assert!(is > 0, "the sheet's ink holds the dimension where it went");
    assert_eq!(made + kept, shown.len(), "a run keeps all its meshes or is made again whole");
    assert!((is..=was + is).contains(&made), "made again: {made}, the runs that held it {was} and that hold it now {is}");
    assert!(made < shown.len(), "not every run is made again: {made} of {}", shown.len());
    assert!(kept_ink_is_fresh(&h), "the ink is what a fresh build of the new marks gives");
}

/// The runs of the sheet's kept ink as their marks are, by group and mark index.
fn run_marks(h: &Harness) -> Vec<Vec<(usize, usize)>> {
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    let kept = marks.ink.lock().unwrap();
    kept.as_ref().expect("the sheet's ink is kept").runs.iter().map(|run| run.marks.clone()).collect()
}

/// A note added on the sheet keeps the kept ink of the groups before its place in the sheet's
/// order: the very meshes of every run of only those. The groups after it move up a place, so their
/// runs are made again, and the ink is what a fresh build of the new marks gives. Before, every edit
/// on the sheet made all of its ink again.
#[test]
fn an_edit_that_adds_a_group_keeps_the_runs_before_it() {
    let (mut h, _) = plate_sheet();
    settle(&mut h);
    let (before, runs) = (still_ink(&h).0, run_marks(&h));
    let added = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(added["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    let place = marks.groups.iter().position(|group| group.owner == note).expect("the note is drawn");
    let earlier = before.iter().zip(&runs).filter(|(_, held)| held.iter().all(|&(g, _)| g < place));
    let earlier: Vec<_> = earlier.flat_map(|(meshes, _)| meshes.clone()).collect();
    assert!(!earlier.is_empty(), "the sheet has ink before the note's place {place}");
    let (after, except) = still_ink(&h);
    assert!(except.is_empty(), "nothing is left out: {except:?}");
    let now: Vec<_> = after.into_iter().flatten().collect();
    let kept = earlier.iter().all(|mesh| now.iter().any(|one| std::sync::Arc::ptr_eq(mesh, one)));
    assert!(kept, "the runs before the note's place keep their very meshes");
    assert!(run_marks(&h).iter().flatten().any(|&(g, _)| g == place), "the note's marks are in the ink");
    assert!(kept_ink_is_fresh(&h), "the ink is what a fresh build of the new marks gives, mesh for mesh");
}

/// A zoom with a scene change makes the sheet's ink all again: kept ink is for one size, and the
/// runs a new scene keeps are no exception.
#[test]
fn a_zoom_after_a_scene_change_makes_every_run_again() {
    let (mut h, _) = plate_sheet();
    settle(&mut h);
    let before: Vec<_> = still_ink(&h).0.into_iter().flatten().collect();
    assert!(!before.is_empty(), "the sheet's ink is made");
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    h.app.drawing_workspace.page.scale *= 1.25;
    settle(&mut h);
    let after: Vec<_> = still_ink(&h).0.into_iter().flatten().collect();
    assert!(!after.is_empty(), "the sheet's ink is made at the new zoom");
    assert!(after.iter().all(|mesh| before.iter().all(|one| !std::sync::Arc::ptr_eq(one, mesh))), "every run is made again");
    assert!(kept_ink_is_fresh(&h), "the ink is what a fresh build of the new marks gives");
}

/// Whether two JSON texts hold the same numbers to a micrometre: a way moved in two parts adds the
/// same floating point numbers in another order.
fn same_places(a: &str, b: &str) -> bool {
    fn walk(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 1e-6,
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| walk(x, y)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| walk(v, w))),
            _ => a == b,
        }
    }
    match (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)) {
        (Ok(a), Ok(b)) => walk(&a, &b),
        _ => false,
    }
}

/// A balloon's arrow tip drags as a view does too: nothing until the pointer lets go, then one
/// `drawing.balloon.edit` puts the tip where it went, one undo step.
#[test]
fn a_balloon_tip_drag_edits_once_on_release() {
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    let occ = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let view = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 150]})).unwrap();
    let added =
        h.app.run("drawing.balloon.add", json!({"view": view["view"], "edge": {"point": [20, 0, 20], "path": [occ]}, "at": [45, 35]})).unwrap();
    let balloon = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object: balloon }];
    settle(&mut h);
    let sheet = active_sheet(&h.app).unwrap();
    let tip = drawing_scene::extract(&mut h.app.session, sheet).unwrap().balloons.iter().find(|b| b.balloon == balloon).unwrap().tip_mm.unwrap();
    let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
    let from = at.screen(tip);
    let (original, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let by = egui::vec2(-20.0, 25.0);
    drag_in_frames(&mut h, from, by, 60);
    assert!(matches!(crate::dim_view::dragged(), Some(crate::dim_view::Dragged::BalloonTip(_))), "the tip is what drags");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (original.clone(), undo), "nothing runs before release");
    release(&mut h, from + by);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one command, one undo step");
    let record = h.app.session.drawing("drawing.inspect").unwrap();
    let centre = record.view_centre(record.balloons.by_id(balloon).unwrap().view).unwrap();
    let placed = Vec2::from(record.balloons.by_id(balloon).unwrap().tip.unwrap()) + centre;
    let way = at.paper(from + by) - at.paper(from);
    assert!((placed - (tip + way)).len() < 1e-6, "the tip went where the pointer went: {placed:?}, {:?}", tip + way);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), original, "one undo puts it back");

    // Rested part of the way, then moved on: the tip the drag shows is where the release puts it,
    // its whole way from where it began, though the sheet already holds the rested part. The undo
    // took the selection back too: the balloon is selected again, as its tip drags only then.
    h.app.session.selection = vec![Sel::Drawing { drawing, object: balloon }];
    settle(&mut h);
    let (first, second) = (egui::vec2(-15.0, 10.0), egui::vec2(-10.0, 20.0));
    drag_in_frames(&mut h, from, first, 20);
    assert!(matches!(crate::dim_view::dragged(), Some(crate::dim_view::Dragged::BalloonTip(_))), "the tip drags again");
    h.frames(3);
    assert_ne!(h.app.session.doc.to_json(), original, "the rest moved the tip");
    for k in 1..=20 {
        h.frame_with(vec![egui::Event::PointerMoved(from + first + second * (k as f32 / 20.0))]);
    }
    let (items, way, whole) = crate::dim_view::preview().expect("the drag shows where it goes");
    let shown = centre + items[0].1 + whole;
    let all = at.paper(from + first + second) - at.paper(from);
    assert!((whole - all).len() < 1e-6 && way.len() < whole.len(), "the whole way, of which the rest moved part: {whole:?} {way:?}");
    release(&mut h, from + first + second);
    let record = h.app.session.drawing("drawing.inspect").unwrap();
    let placed = Vec2::from(record.balloons.by_id(balloon).unwrap().tip.unwrap()) + centre;
    assert!((placed - shown).len() < 1e-6, "the tip shown is where it went: {shown:?}, {placed:?}");
    assert!((placed - (tip + all)).len() < 1e-6, "and where the pointer went: {placed:?}, {:?}", tip + all);
    assert_eq!(h.app.session.undo.len(), undo + 1, "the rest and the release are one undo step");
}

/// Esc after a rest undoes only the drag's own step: a command run while the button was still held
/// (a Delete of another object) stays done.
#[test]
fn esc_after_another_command_mid_drag_leaves_that_command_done() {
    let (mut h, _) = plate_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [20, 20], "content": "Other"})).unwrap()["note"].clone();
    let table = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "revision"})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    let from = screen_of(&mut h, table);
    let by = egui::vec2(40.0, 25.0);
    drag_in_frames(&mut h, from, by, 20);
    h.frames(3);
    assert!(crate::dim_view::preview().is_some(), "the drag is still going");
    let rested = h.app.session.doc.to_json();
    h.app.run("drawing.note.delete", json!({"note": note})).unwrap();
    let deleted = h.app.session.doc.to_json();
    assert_ne!(deleted, rested, "the delete ran");
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![esc]);
    release(&mut h, from + by);
    assert_eq!(h.app.session.doc.to_json(), deleted, "Esc undid nothing: the note stays deleted, the table where it rested");
}

/// What the pointer is over, and what is selected, is lit in the accent colour as in a sketch,
/// with no box round it.
#[test]
fn hover_lights_a_drawing_dimension_as_a_sketch_does() {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    let (text, _) = text_of(&mut h, id);
    let at = on_screen(text.x, text.y);
    h.step(&json!({"move": at})).unwrap();
    h.frames(2);
    let hover = &page(&mut h)["hover"];
    assert_eq!(hover["kind"], "dimension", "{hover}");
    assert_eq!(hover["lit"], true, "{hover}");
}

/// The group the sheet draws for object `object` now.
fn drawn_group(h: &mut Harness, object: u64) -> Group {
    settle(h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    view.scene.groups.iter().find(|group| group.object == object).unwrap().clone()
}

/// What a group draws, whatever its object's id: the preview's object is a draft's.
fn drawn_items(group: &Group) -> String {
    serde_json::to_string(&group.items).unwrap()
}

/// Placing a dimension previews it as it will be: the preview is the placed dimension's own group,
/// item for item (its lines, arrowheads and text, their sizes, weights and places), not a smaller
/// stand-in.
#[test]
fn a_dimension_previews_exactly_as_it_is_placed() {
    let (mut h, front) = plate_sheet();
    for (kind, drag) in [
        (json!({"length": {"edge": [50, 0, 0], "direction": "aligned"}}), json!({"line_through_mm": [140, 160]})),
        (json!({"length": {"edge": [0, 0, 10], "direction": "aligned"}}), json!({"line_through_mm": [100, 180]})),
    ] {
        let mut params = json!({"view": front, "kind": kind});
        for (key, value) in drag.as_object().unwrap() {
            params[key] = value.clone();
        }
        let preview = solidcraft_engine::cmd::drawing_dimension_preview(&h.app.session, &params).unwrap();
        let [shown] = &preview.groups[..] else { panic!("one group: {:?}", preview.groups.len()) };
        let added = h.app.run("drawing.dimension.add", params).unwrap();
        let id = solidcraft_engine::doc::ids::decode(added["dimension"].as_str().unwrap()).unwrap();
        assert_eq!(drawn_items(shown), drawn_items(&drawn_group(&mut h, id)), "the preview is what was placed");
    }
}

/// A note previews as it will be placed: in the drawing's lettering at its paper size, item for item.
#[test]
fn a_note_previews_exactly_as_it_is_placed() {
    let (mut h, _) = plate_sheet();
    let params = json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR ALL EDGES"});
    let preview = solidcraft_engine::drawing_scene::note_preview_scene(&h.app.session, &params).unwrap();
    let [shown] = &preview.groups[..] else { panic!("one group: {:?}", preview.groups.len()) };
    let added = h.app.run("drawing.note.add", params).unwrap();
    let id = solidcraft_engine::doc::ids::decode(added["note"].as_str().unwrap()).unwrap();
    assert_eq!(drawn_items(shown), drawn_items(&drawn_group(&mut h, id)), "the preview is what was placed");
}

/// A note on an edge of a view previews as it will be placed (#4896): its leader, its arrowhead on the
/// plate's bottom front edge's middle and its text, item for item the group the window's sheet draws
/// once it is, its place from the view's centre.
#[test]
fn an_edge_note_previews_exactly_as_it_is_placed() {
    let (mut h, front) = plate_sheet();
    let params = json!({"anchor": {"edge": {"view": front, "edge": [50, 0, 0]}}, "at": [40, 30], "content": "DEBURR", "align": "centre"});
    let preview = solidcraft_engine::drawing_scene::note_preview_scene(&h.app.session, &params).unwrap();
    let [shown] = &preview.groups[..] else { panic!("one group: {:?}", preview.groups.len()) };
    assert!(shown.items.iter().any(|item| matches!(item, Item::Fill { .. })), "it has its arrowhead: {}", drawn_items(shown));
    let added = h.app.run("drawing.note.add", params).unwrap();
    let id = solidcraft_engine::doc::ids::decode(added["note"].as_str().unwrap()).unwrap();
    assert_eq!(drawn_items(shown), drawn_items(&drawn_group(&mut h, id)), "the preview is what was placed");
}

/// The plate sheet with two revision rows: the harness and the rows' ids, the oldest first.
fn revised_sheet() -> (Harness, [u64; 2]) {
    let (mut h, _) = plate_sheet();
    let mut row = || {
        let added = h.app.run("drawing.revision.add", json!({})).unwrap();
        solidcraft_engine::doc::ids::decode(added["row"].as_str().unwrap()).unwrap()
    };
    let rows = [row(), row()];
    settle(&mut h);
    (h, rows)
}

fn tags(h: &Harness) -> Vec<solidcraft_engine::geom::revision::Tag> {
    h.app.session.drawing("drawing.inspect").unwrap().revisions.tags().to_vec()
}

/// A tag added by command at paper millimetres `at`, bound to row `row`, with the sheet drawn
/// again: its id.
fn tag_at(h: &mut Harness, row: u64, at: [f64; 2]) -> u64 {
    let encode = solidcraft_engine::doc::ids::encode;
    let sheet = encode(active_sheet(&h.app).unwrap());
    let added = h.app.run("drawing.revision.tag.add", json!({"row": encode(row), "sheet": sheet, "at": at})).unwrap();
    settle(h);
    solidcraft_engine::doc::ids::decode(added["tag"].as_str().unwrap()).unwrap()
}

/// Revision Tag stays in hand: each click places a tag for the drawing's newest revision on the
/// active sheet, where it was clicked, each its own undo step, until Esc puts the tool down. The
/// tag is then hovered as a revision tag, and Ctrl+Z takes the last one back. The panel's Finish puts
/// the tool down too.
#[test]
fn revision_tag_tool_places_the_newest_revision_until_escape() {
    let (mut h, [_, newest]) = revised_sheet();
    h.app.ui.tab = "DRAWING REVIEW".into();
    h.frames(4);
    h.step(&json!({"click": {"handle": "button:drawing.revision.tag.add.planned"}})).unwrap();
    h.frames(4);
    assert!(crate::drawing_workspace::placing_revision_tag(&h.app));
    let sheet = active_sheet(&h.app).unwrap();
    let steps = h.app.session.undo.len();
    for (n, [x, y]) in [[300.0, 200.0], [60.0, 250.0]].into_iter().enumerate() {
        // Apart from the click before, so egui reads no double-click.
        h.frames(30);
        h.step(&json!({"click": on_screen(x, y)})).unwrap();
        let placed = tags(&h);
        assert_eq!(placed.len(), n + 1, "{placed:?}");
        let tag = &placed[n];
        assert_eq!((tag.row, tag.sheet, tag.size_mm, tag.text.as_deref()), (newest, sheet, 8.3, None));
        assert!((tag.at[0] - x).abs() < 1.0 && (tag.at[1] - y).abs() < 1.0, "{:?}", tag.at);
        assert_eq!(h.app.session.undo.len(), steps + n + 1, "one undo step each");
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(!crate::drawing_workspace::placing_revision_tag(&h.app));
    h.frames(30);
    h.step(&json!({"click": on_screen(200.0, 60.0)})).unwrap();
    assert_eq!(tags(&h).len(), 2, "Esc put the tool down");
    settle(&mut h);
    h.step(&json!({"move": on_screen(300.0, 200.0)})).unwrap();
    assert_eq!(page(&mut h)["hover"]["kind"], "revision_tag");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    assert_eq!(tags(&h).len(), 1, "Ctrl+Z takes the last tag back");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.revision.tag.add.planned"));
    h.frames(4);
    finish_leaves(&mut h, crate::drawing_workspace::placing_revision_tag);
}

/// With no revision row, the tool says so and a click places nothing.
#[test]
fn revision_tag_tool_says_when_the_drawing_has_no_revision() {
    let (mut h, _) = plate_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.revision.tag.add.planned"));
    h.frames(4);
    let note = crate::drawing_workspace::revision_tag::no_revision_note();
    assert!(h.widget(&note).is_some(), "{note}");
    // The note sends the user to Add Revision in command search: there it is, in this workspace.
    assert!(note.contains("Add Revision") && note.contains("Search Commands"), "{note}");
    let found = crate::shortcut_box::search(&h.app, "Add Revision");
    assert!(found.iter().any(|row| row.0 == "drawing.revision.add"), "{found:?}");
    let (doc, steps) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    h.step(&json!({"click": on_screen(300.0, 200.0)})).unwrap();
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, steps));
}

/// A double-click on a tag opens its panel. OK runs one edit with what changed: a text, then the
/// text emptied (the tag shows its revision again); a size the record refuses changes nothing.
#[test]
fn double_clicking_a_revision_tag_opens_its_panel_and_ok_edits_it() {
    let (mut h, [_, newest]) = revised_sheet();
    tag_at(&mut h, newest, [300.0, 200.0]);
    let at = on_screen(300.0, 200.0);
    let open = |h: &mut Harness| {
        // Clear of the clicks before, so egui reads two clicks, not three.
        h.frames(60);
        h.step(&json!({"click": at, "double": true})).unwrap();
        h.frames(3);
        assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"));
    };
    let field = |h: &mut Harness, name: &str, keys: usize, text: &str| {
        let centre = crate::scenario::rect_of(&format!("drawing:revision_tag:{name}")).unwrap().center();
        h.step(&json!({"click": [centre.x, centre.y]})).unwrap();
        for _ in 0..keys {
            h.step(&json!({"key": "Backspace"})).unwrap();
        }
        if !text.is_empty() {
            h.step(&json!({"text": text})).unwrap();
        }
        h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
        h.frames(2);
    };
    let steps = h.app.session.undo.len();
    open(&mut h);
    field(&mut h, "text", 0, "A1");
    assert_eq!(tags(&h)[0].text.as_deref(), Some("A1"));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    open(&mut h);
    field(&mut h, "text", 4, "");
    assert_eq!(tags(&h)[0].text, None, "an empty text shows the revision again");
    assert_eq!(h.app.session.undo.len(), steps + 2);
    open(&mut h);
    field(&mut h, "size", 6, "60");
    assert_eq!((tags(&h)[0].size_mm, h.app.session.undo.len()), (8.3, steps + 2), "a side over 50 mm is refused");
}

/// A tag's panel follows an undo while it is open (CodeRabbit on #25431): resized to 10 mm, then
/// opened, then the resize undone, the panel shows the size the tag has again, so an untouched OK
/// changes nothing.
#[test]
fn an_open_revision_tag_panel_follows_an_undo() {
    let (mut h, [_, newest]) = revised_sheet();
    let tag = tag_at(&mut h, newest, [300.0, 200.0]);
    let encode = solidcraft_engine::doc::ids::encode;
    h.app.run("drawing.revision.tag.edit", json!({"tag": encode(tag), "set": {"size_mm": 10.0}})).unwrap();
    settle(&mut h);
    h.frames(60);
    h.step(&json!({"click": on_screen(300.0, 200.0), "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"));
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(3);
    assert_eq!(tags(&h)[0].size_mm, 8.3, "the undo took the resize back");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"), "the panel stays open");
    let steps = h.app.session.undo.len();
    h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
    h.frames(2);
    assert_eq!((tags(&h)[0].size_mm, h.app.session.undo.len()), (8.3, steps), "OK sends nothing back");
}

/// A tag whose revision row was deleted keeps showing that revision, whatever its text says
/// (`RevisionRecord::tag_text`), so its panel's text field is off: text typed there is not taken.
#[test]
fn a_lost_revision_tags_text_field_is_off() {
    let (mut h, [_, newest]) = revised_sheet();
    tag_at(&mut h, newest, [300.0, 200.0]);
    h.app.run("drawing.revision.delete", json!({"row": solidcraft_engine::doc::ids::encode(newest)})).unwrap();
    settle(&mut h);
    assert!(tags(&h)[0].lost.is_some());
    h.frames(60);
    h.step(&json!({"click": on_screen(300.0, 200.0), "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"));
    let steps = h.app.session.undo.len();
    let centre = crate::scenario::rect_of("drawing:revision_tag:text").unwrap().center();
    h.step(&json!({"click": [centre.x, centre.y]})).unwrap();
    h.step(&json!({"text": "A1"})).unwrap();
    h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
    h.frames(2);
    assert_eq!((tags(&h)[0].text.clone(), h.app.session.undo.len()), (None, steps));
}

/// A size that isn't a number of millimetres is refused in the tag's card, in the card's own words,
/// before anything is sent: OK waits, the card stays open and the tag keeps its size. With the tool
/// in hand, a click then places nothing. (The card used to send the text on, and the command's
/// reply, "`set.size_mm` must be f64", was all the user saw.)
#[test]
fn a_revision_tag_size_that_is_no_number_is_refused_in_its_card() {
    let (mut h, [_, newest]) = revised_sheet();
    tag_at(&mut h, newest, [300.0, 200.0]);
    h.frames(60);
    h.step(&json!({"click": on_screen(300.0, 200.0), "double": true})).unwrap();
    h.frames(3);
    let steps = h.app.session.undo.len();
    let why = format!("dialog:status:{}", tr!("ui.drawing_parts_list.number"));
    for bad in ["abc", "NaN", "inf", "1e400", "9".repeat(400).as_str()] {
        retype(&mut h, "drawing:revision_tag:size", bad);
        assert!(crate::scenario::rect_of(&why).is_some(), "{bad}: the card says why");
        h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
        h.frames(2);
        assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"), "{bad}: OK waits");
        assert_eq!((tags(&h)[0].size_mm, h.app.session.undo.len(), status(&h)), (8.3, steps, None), "{bad}");
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.revision.tag.add.planned"));
    h.frames(4);
    retype(&mut h, "drawing:revision_tag:size", "abc");
    assert!(crate::scenario::rect_of(&why).is_some(), "the placing card says why");
    h.frames(30);
    h.step(&json!({"click": on_screen(60.0, 250.0)})).unwrap();
    h.frames(2);
    assert_eq!((tags(&h).len(), h.app.session.undo.len(), status(&h)), (1, steps, None), "a click places nothing");
}

/// One double-click on empty paper with the tool in hand places one tag, not one for each click.
#[test]
fn a_double_click_with_the_tag_tool_on_places_one_tag() {
    let (mut h, _) = revised_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.revision.tag.add.planned"));
    h.frames(4);
    let [x, y] = on_screen(300.0, 200.0);
    let at = egui::pos2(x, y);
    h.app.synthetic.push(egui::Event::PointerMoved(at));
    h.frame();
    for _ in 0..2 {
        for pressed in [true, false] {
            h.app.synthetic.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.frame();
        }
    }
    h.frames(4);
    assert_eq!(tags(&h).len(), 1);
}

/// A tag's Browser row opens the same panel as a double-click on the sheet.
#[test]
fn the_revision_tag_browser_row_opens_its_panel() {
    let (mut h, [_, newest]) = revised_sheet();
    h.app.ui.show_browser = true;
    tag_at(&mut h, newest, [300.0, 200.0]);
    h.frames(6);
    let label = solidcraft_ui_text::format("ui.drawing_browser_revision_tag", &[("number", "1")]);
    let row = format!("row:{label}");
    assert!(crate::scenario::handle_at(&row).is_some(), "the Browser shows {row}");
    h.step(&json!({"click": {"handle": row}, "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"));
}

/// A revision tag takes the sheet's shared controls, as a view or a note does: a click selects it
/// and shows its options, one Esc clears both, Ctrl+A takes it with the rest of the sheet, Delete
/// removes it in one undo step (its revision rows stay), and Ctrl+Z brings it back.
#[test]
fn a_revision_tag_takes_the_shared_selection_delete_and_undo() {
    use solidcraft_engine::Sel;
    let (mut h, [_, newest]) = revised_sheet();
    let tag = tag_at(&mut h, newest, [300.0, 200.0]);
    let picked = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
    };
    h.step(&json!({"click": on_screen(300.0, 200.0)})).unwrap();
    h.frames(4);
    assert_eq!(picked(&h), [tag], "a click selects the tag");
    assert_eq!(crate::drawing_workspace::inspector_title(&h.app), tr!("ui.drawing_panel.revision_tag"), "and shows its options");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(4);
    assert!(!h.app.session.has_selection(), "Esc clears the selection");
    assert!(!crate::drawing_workspace::inspector_visible(&h.app) && crate::scenario::rect_of("dialog:card").is_none(), "and its options with it");

    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.frames(2);
    assert!(picked(&h).contains(&tag) && picked(&h).len() > 1, "Ctrl+A takes the tag with the sheet's views: {:?}", picked(&h));
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);

    let undo = h.app.session.undo.len();
    h.step(&json!({"click": on_screen(300.0, 200.0)})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(4);
    assert!(tags(&h).is_empty(), "Delete removes the selected tag");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(!h.app.session.has_selection());
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().revisions.rows().len(), 2, "its revision rows stay");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    assert_eq!(tags(&h).iter().map(|t| t.id).collect::<Vec<_>>(), [tag], "Ctrl+Z brings it back");
}

/// A revision tag moves by the shared drag, as a note does: alone, and with a note selected beside
/// it, each drag one undo step that one undo takes back.
#[test]
fn a_revision_tag_drags_like_a_note() {
    use solidcraft_engine::Sel;
    let (mut h, [_, newest]) = revised_sheet();
    let tag = tag_at(&mut h, newest, [300.0, 200.0]);
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let tag_now = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().revision_tag(tag).unwrap().at);
    let note_now = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).unwrap().at);
    let by = Vec2::new(20.0, -15.0);

    let (from, undo) = (tag_now(&h), h.app.session.undo.len());
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(from.x + by.x, from.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    assert!((tag_now(&h) - (from + by)).len() < 1.0, "the tag followed the pointer: {from:?} -> {:?}", tag_now(&h));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((tag_now(&h) - from).len() < 1e-9, "undo puts it back");

    // Selected with a note, a drag from the note moves both.
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = [tag, note].map(|object| Sel::Drawing { drawing, object }).to_vec();
    let (tag_from, note_from, undo) = (tag_now(&h), note_now(&h), h.app.session.undo.len());
    let sheet = active_sheet(&h.app).unwrap();
    let bounds = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects.iter().find(|object| object.object == note).unwrap().bounds_mm;
    let grab = (bounds.min + bounds.max) * 0.5;
    h.step(&json!({"drag": [on_screen(grab.x, grab.y), on_screen(grab.x + by.x, grab.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert!((note_now(&h) - (note_from + by)).len() < 1.0, "the note moved by {:?}", note_now(&h) - note_from);
    assert!((tag_now(&h) - (tag_from + by)).len() < 1.0, "the tag moved with it by {:?}", tag_now(&h) - tag_from);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((tag_now(&h) - tag_from).len() < 1e-9 && (note_now(&h) - note_from).len() < 1e-9, "one undo puts both back");
}

/// A revision tag previews as it will be placed: the group the sheet draws for it, item for item,
/// at the drawing's size and at a size and text typed, and the preview adds nothing.
#[test]
fn a_revision_tag_previews_exactly_as_it_is_placed() {
    let (mut h, [_, newest]) = revised_sheet();
    let encode = solidcraft_engine::doc::ids::encode;
    let sheet = encode(active_sheet(&h.app).unwrap());
    for typed in [json!({}), json!({"size_mm": 12.0, "text": "A1"})] {
        let mut params = json!({"row": encode(newest), "sheet": sheet, "at": [300.0, 200.0]});
        for (key, value) in typed.as_object().unwrap() {
            params[key] = value.clone();
        }
        let (doc, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let (preview, waiting) = solidcraft_engine::drawing_scene::revision_tag_preview_scene(&h.app.session, &params).unwrap();
        assert!(!waiting, "the test's fonts are found at once");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc) && h.app.session.undo.len() == steps, "the preview adds nothing");
        let [shown] = &preview.groups[..] else { panic!("one group: {:?}", preview.groups.len()) };
        let added = h.app.run("drawing.revision.tag.add", params).unwrap();
        let id = solidcraft_engine::doc::ids::decode(added["tag"].as_str().unwrap()).unwrap();
        assert_eq!(drawn_items(shown), drawn_items(&drawn_group(&mut h, id)), "the preview is what was placed: {typed}");
    }
}

/// Frames until no view or dimension is waiting to be drawn.
fn settle(h: &mut Harness) {
    for _ in 0..5_000 {
        h.frame();
        if page(h)["working"] == false {
            h.frames(2);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the sheet never finished drawing: {}", page(h));
}

fn page(h: &mut Harness) -> Value {
    h.call("ui.inspect", json!({}))["result"]["sheet_page"].clone()
}

/// What the last frame showed, without running another.
fn inspect_now(h: &Harness) -> Value {
    super::inspect(&h.app)
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

/// 100 % is (96 / 25.4) × calibration points per paper millimetre over the UI zoom, so a
/// millimetre is the same number of physical pixels at every UI scale; a calibration out of range
/// is not used.
#[test]
fn true_size_is_one_millimetre_at_any_ui_scale() {
    for native in [1.0f32, 1.25, 2.0] {
        for calibration in [0.5f32, 1.0, 1.25, 2.0] {
            let pixels: Vec<f64> = [0.75f32, 1.0, 1.5, 2.5].iter().map(|zoom| true_size(calibration, *zoom) * f64::from(native * zoom)).collect();
            let want = 96.0 / 25.4 * f64::from(native * calibration);
            assert!(pixels.iter().all(|p| (p - want).abs() < 1e-9), "{native} {calibration}: {pixels:?}");
        }
    }
    for hostile in [0.0f32, -1.0, 2.5, f32::NAN, f32::INFINITY] {
        assert_eq!(true_size(hostile, 1.0), true_size(1.0, 1.0), "calibration {hostile}");
    }
    for hostile in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(true_size(1.0, hostile), true_size(1.0, 1.0), "UI zoom {hostile}");
    }
    // On the page: at 100 % and UI scale 100 %, a 50 mm edge is 188.98 points (W23-4).
    let (mut h, _) = plate_sheet();
    assert_eq!(h.call("ui.view", json!({"view": "actual_size"}))["ok"], true);
    h.frames(2);
    let p = page(&mut h);
    assert!((number(&p["zoom"]) - 1.0).abs() < 1e-9, "{p}");
    assert!((50.0 * number(&p["points_per_mm"]) - 188.976).abs() < 1e-3, "{p}");
    let visible = p["visible_mm"].as_array().unwrap().iter().map(number).collect::<Vec<_>>();
    let canvas = h.app.viewport.rect.unwrap();
    assert!(((visible[2] - visible[0]) * number(&p["points_per_mm"]) - f64::from(canvas.width())).abs() < 1e-3, "{p}");
    // A calibration of 1.25 makes 100 % a quarter larger.
    h.app.preferences.drawing_calibration = 1.25;
    h.step(&json!({"click": {"handle": "nav:slot:sheet_zoom"}})).unwrap();
    h.step(&json!({"click": {"handle": "sheet:actual_size"}})).unwrap();
    h.frames(2);
    let p = page(&mut h);
    assert!((number(&p["points_per_mm"]) - 1.25 * 96.0 / 25.4).abs() < 1e-9 && (number(&p["zoom"]) - 1.0).abs() < 1e-9, "{p}");
}

/// #19070: Fit Sheet frames the sheet in the part of the window the ribbon, the Browser and the
/// History leave free, so no edge of the paper is under them, in a small window too.
#[test]
fn fit_sheet_keeps_the_paper_clear_of_the_ribbon_browser_and_history() {
    let (mut h, _) = plate_sheet();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(6);
    h.app.run("view.home", json!({})).unwrap();
    h.frames(4);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let canvas = h.app.viewport.rect.unwrap();
    let mut covers: Vec<(&str, Rect)> = h.app.shell.cards.iter().map(|r| ("a ribbon card", *r)).collect();
    covers.extend(h.app.shell.browser.map(|r| ("the Browser", r)));
    covers.extend(h.app.shell.history.map(|r| ("the History bar", r)));
    assert!(!covers.is_empty(), "the shell reports what covers the canvas");
    for (what, rect) in covers.into_iter().filter(|(_, r)| r.intersects(canvas)) {
        assert!(!paper.intersects(rect), "the paper {paper:?} is under {what} {rect:?}");
    }
}

/// A short Browser (folded, or on a small window) is wider than tall, yet lies against the left
/// edge: the paper is framed to its right, not below it.
#[test]
fn fit_sheet_frames_beside_a_short_browser_not_under_it() {
    let (mut h, _) = plate_sheet();
    h.frames(2);
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(6);
    let canvas = h.app.viewport.rect.unwrap();
    let short = Rect::from_min_size(canvas.min + vec2(8.0, 180.0), vec2(260.0, 60.0));
    h.app.shell.browser = Some(short);
    h.app.ui.show_browser = true;
    h.app.run("view.home", json!({})).unwrap();
    h.frames(4);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    assert!(!paper.intersects(short), "the paper {paper:?} is under the short Browser {short:?}");
    assert!(paper.min.x >= short.right() - 1.0, "the paper {paper:?} is framed beside the Browser {short:?}");
}

/// Fit Sheet shows the whole sheet, and comes back after any zoom; typed and wheeled zooms stay
/// within 5 % to 3200 %, and a zoom that isn't a number changes nothing.
#[test]
fn fit_sheet_shows_the_whole_sheet_and_zoom_stays_in_range() {
    let (mut h, _) = plate_sheet();
    let whole = |p: &Value| {
        let v = p["visible_mm"].as_array().unwrap().iter().map(number).collect::<Vec<_>>();
        v[0] <= 0.0 && v[1] <= 0.0 && v[2] >= 420.0 && v[3] >= 297.0
    };
    let p = page(&mut h);
    assert_eq!(p["size_mm"], json!([420.0, 297.0]));
    assert!(whole(&p), "the first frame fits the sheet: {p}");
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let canvas = h.app.viewport.rect.unwrap();
    assert!(canvas.contains_rect(paper), "{paper:?} in {canvas:?}");
    // Fitted above the navigation bar, as the design's layout board has it.
    let bar = h.app.viewport.layout.as_ref().unwrap().navigation;
    assert!(bar.is_positive() && !paper.intersects(bar), "{paper:?} clear of the navigation bar {bar:?}");
    // A fitted sheet is fitted again when the window changes size, until something moves it.
    h.call("ui.resize", json!({"width": 900, "height": 600}));
    h.frames(4);
    assert!(whole(&page(&mut h)), "refitted in a smaller window: {}", page(&mut h));
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.frames(4);
    let ctx = h.ctx.clone();
    set_zoom(&mut h.app, &ctx, 1.5);
    h.frames(2);
    h.call("ui.resize", json!({"width": 1200, "height": 800}));
    h.frames(4);
    assert!((number(&page(&mut h)["zoom"]) - 1.5).abs() < 1e-9, "a chosen zoom stays through a resize");
    for (zoom, want) in [(1000.0, 32.0), (0.001, 0.05), (2.0, 2.0)] {
        let ctx = h.ctx.clone();
        set_zoom(&mut h.app, &ctx, zoom);
        h.frames(2);
        assert!((number(&page(&mut h)["zoom"]) - want).abs() < 1e-9, "{zoom}");
    }
    let ctx = h.ctx.clone();
    set_zoom(&mut h.app, &ctx, f64::NAN);
    set_zoom(&mut h.app, &ctx, f64::INFINITY);
    h.frames(2);
    assert!((number(&page(&mut h)["zoom"]) - 2.0).abs() < 1e-9);
    assert!(!whole(&page(&mut h)), "at 200 % the sheet is larger than the canvas");
    // The wheel zooms in no further than 3200 %.
    let centre = h.app.viewport.rect.unwrap().center();
    for _ in 0..80 {
        h.app.synthetic.push(egui::Event::PointerMoved(centre));
        h.app.synthetic.push(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 400.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.frame();
    }
    // egui's smoothed scrolling runs on for some frames after the last wheel event.
    h.app.synthetic.push(egui::Event::PointerGone);
    h.frames(120);
    let zoom = number(&page(&mut h)["zoom"]);
    assert!(zoom > 2.0 && zoom <= 32.0 + 1e-9, "{zoom}");
    // Fit (F6 runs view.fit), Home and the zoom menu's Fit sheet all frame it again.
    for fit in [json!({"command": "view.fit"}), json!({"command": "view.home"})] {
        set_zoom(&mut h.app, &ctx, 4.0);
        h.frames(2);
        h.app.run(fit["command"].as_str().unwrap(), json!({})).unwrap();
        h.frames(2);
        assert!(whole(&page(&mut h)), "{fit}");
    }
    set_zoom(&mut h.app, &ctx, 4.0);
    h.frames(2);
    h.step(&json!({"click": {"handle": "nav:slot:sheet_zoom"}})).unwrap();
    h.step(&json!({"click": {"handle": "sheet:fit"}})).unwrap();
    h.frames(2);
    assert!(whole(&page(&mut h)));
    assert!(h.call("ui.view", json!({"view": "front"}))["ok"] == false, "a sheet has no 3D views");
}

/// The navigation bar shows whole percent, and tenths below 10 %; typing a shown value back keeps it.
#[test]
fn the_zoom_readout_is_rounded() {
    for (zoom, shown) in [(0.72996, 73.0), (1.0, 100.0), (0.0549, 5.5), (0.05, 5.0), (0.0996, 10.0), (31.99, 3199.0)] {
        assert_eq!(shown_percent(zoom), shown, "{zoom}");
    }
}

/// The pan tool drags the sheet with the pointer on the page's own camera: the Design camera, the
/// design and its undo steps stay as they were.
#[test]
fn pan_moves_the_sheet_and_leaves_the_design_camera() {
    let (mut h, _) = plate_sheet();
    let (cam, doc, undo) = (h.app.cam, h.app.session.doc.to_json(), h.app.session.undo.len());
    h.app.run("view.tool", json!({"tool": "pan"})).unwrap();
    let before = crate::scenario::rect_of("sheet:paper").unwrap();
    // From an empty corner of the paper, not the canvas's middle: where the fitted sheet puts its
    // views depends on the free area around it.
    let from = before.min + vec2(15.0, 15.0);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 120.0, "y1": from.y + 40.0, "steps": 8}));
    h.frames(2);
    let after = crate::scenario::rect_of("sheet:paper").unwrap();
    let moved = after.min - before.min;
    assert!((moved.x - 120.0).abs() < 2.0 && (moved.y - 40.0).abs() < 2.0, "{moved:?}");
    assert!((after.width() - before.width()).abs() < 1e-3, "panning doesn't zoom");
    assert_eq!(h.app.cam, cam);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));
}

#[test]
fn drawing_middle_drag_uses_the_preset_and_custom_mouse_bindings() {
    use crate::prefs::{NavButton, nav_mode};
    use crate::viewport::NavMode;
    let (mut h, front) = plate_sheet();
    let (cam, doc, undo) = (h.app.cam, h.app.session.doc.to_json(), h.app.session.undo.len());
    h.app.preferences.navigation.nav = "solidworks".into();
    h.app.preferences.navigation.nav_button_map.clear();
    assert_eq!(nav_mode(&h.app, NavButton::Middle, egui::Modifiers::NONE), Some(NavMode::Orbit));
    for (button, binding, shift, expect) in [
        ("middle", None, false, "pan"),
        ("middle", Some("pan"), false, "pan"),
        ("middle", Some("none"), false, "none"),
        ("middle", Some("shift+pan"), false, "none"),
        ("middle", Some("shift+pan"), true, "pan"),
        ("left", Some("pan"), false, "pan"),
        ("left", Some("zoom"), false, "zoom"),
        ("middle", Some("zoom"), false, "zoom"),
    ] {
        h.app.preferences.navigation.nav_button_map.clear();
        if let Some(binding) = binding {
            h.app.preferences.navigation.nav_button_map.insert(button.to_owned(), binding.to_owned());
        }
        h.call("ui.view", json!({"view": "fit"}));
        h.frames(4);
        let from = view_edge(&mut h, &front);
        let before = crate::scenario::rect_of("sheet:paper").unwrap();
        let drag = json!({"x0":from.x,"y0":from.y,"x1":from.x+80.0,"y1":from.y+40.0,"button":button,"shift":shift,"steps":8});
        assert_eq!(h.call("ui.drag", drag)["ok"], true);
        h.frames(2);
        let after = crate::scenario::rect_of("sheet:paper").unwrap();
        if expect == "zoom" {
            assert!((after.width() - before.width()).abs() > 1.0, "custom zoom");
        } else {
            let moved = after.min - before.min;
            let target = if expect == "pan" { vec2(80.0, 40.0) } else { egui::Vec2::ZERO };
            assert!((moved - target).length() < 2.0, "{button} {binding:?} shift={shift}: {moved:?}");
            assert!((after.width() - before.width()).abs() < 1e-3);
        }
        assert_eq!(h.app.cam, cam);
        assert_eq!(h.app.session.doc.to_json(), doc);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn fit_sheet_stops_the_last_wheel_gesture_and_accepts_the_next_one() {
    let (mut h, _) = plate_sheet();
    h.app.preferences.navigation.smooth_wheel_zoom = true;
    let paper = || crate::scenario::rect_of("sheet:paper").unwrap();
    let fitted = paper();
    // Zoom away from the centre so residual scroll would shift the origin as well as the scale.
    let at = fitted.center() + vec2(40.0, 30.0);
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    let wheel = |h: &mut Harness, lines: f32| {
        h.frame_with(vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }]);
    };
    for _ in 0..4 {
        wheel(&mut h, 3.0);
    }
    assert!((paper().width() - fitted.width()).abs() > 1.0);
    h.app.run("view.fit", json!({})).unwrap();
    for _ in 0..3 {
        h.frame();
        assert_eq!(paper(), fitted, "the pointer is still over the sheet");
    }
    wheel(&mut h, -2.0);
    assert!((paper().width() - fitted.width()).abs() > 1.0, "fresh input during the tail");
    h.app.run("view.home", json!({})).unwrap();
    h.frames(60);
    assert_eq!(paper(), fitted);
    assert!(h.app.preferences.navigation.smooth_wheel_zoom);
    assert!(!h.app.viewport.wheel_zoom_raw_until_idle);
}

#[test]
fn navigation_tools_do_not_drag_drawing_views() {
    let (mut h, front) = plate_sheet();
    let (cam, doc, undo) = (h.app.cam, h.app.session.doc.to_json(), h.app.session.undo.len());
    for tool in ["pan", "zoom"] {
        for edge in [true, false] {
            h.call("ui.view", json!({"view": "fit"}));
            h.frames(4);
            let view = h.app.run("drawing.view.inspect", json!({"view": front})).unwrap();
            let bounds = &view["boundary_mm"];
            let point = Vec2::new(
                if edge { number(&bounds["min"][0]) } else { (number(&bounds["min"][0]) + number(&bounds["max"][0])) / 2.0 },
                (number(&bounds["min"][1]) + number(&bounds["max"][1])) / 2.0,
            );
            let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
            let from = at.screen(point);
            let before = crate::scenario::rect_of("sheet:paper").unwrap();
            h.app.run("view.tool", json!({"tool": tool})).unwrap();
            h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 120.0, "y1": from.y + 40.0, "steps": 8}));
            h.frames(2);
            let after = crate::scenario::rect_of("sheet:paper").unwrap();
            if tool == "pan" {
                let moved = after.min - before.min;
                assert!((moved.x - 120.0).abs() < 2.0 && (moved.y - 40.0).abs() < 2.0, "{tool}, edge={edge}: {moved:?}");
                assert!((after.width() - before.width()).abs() < 1e-3);
            } else {
                assert!((after.width() - before.width()).abs() > 1.0, "{tool}, edge={edge}: the sheet did not zoom");
            }
            assert_eq!(h.app.run("drawing.view.inspect", json!({"view": front})).unwrap(), view);
            assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc.clone(), undo));
            assert_eq!(h.app.cam, cam);
        }
    }
}

fn view_edge(h: &mut Harness, view: &str) -> egui::Pos2 {
    let view = h.app.run("drawing.view.inspect", json!({"view": view})).unwrap();
    let bounds = &view["boundary_mm"];
    let point = Vec2::new(number(&bounds["min"][0]), (number(&bounds["min"][1]) + number(&bounds["max"][1])) / 2.0);
    OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(point)
}

#[test]
fn navigation_tools_keep_view_click_selection() {
    let (mut h, front) = plate_sheet();
    let right =
        h.app.session.drawing("drawing.inspect").unwrap().views.iter().find(|view| solidcraft_engine::doc::ids::encode(view.id) != front).unwrap().id;
    let right = solidcraft_engine::doc::ids::encode(right);
    let (doc, undo, cam) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    let pick = |view: &str| Sel::Drawing { drawing, object: solidcraft_engine::doc::ids::decode(view).unwrap() };
    assert_ne!(pick(&front), pick(&right));
    let empty = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(Vec2::new(350.0, 80.0));
    for tool in ["pan", "zoom"] {
        h.app.run("view.tool", json!({"tool": tool})).unwrap();
        for view in [&front, &right] {
            let point = view_edge(&mut h, view);
            h.step(&json!({"click": [point.x, point.y]})).unwrap();
            h.frames(4);
            assert_eq!(h.app.session.selection, [pick(view)], "{tool}: select {view}");
        }
        h.step(&json!({"click": [empty.x, empty.y]})).unwrap();
        h.frames(4);
        assert!(h.app.session.selection.is_empty(), "{tool}: clear selection on empty paper");
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam), (doc.clone(), undo, cam));
    }
}

#[test]
fn navigation_cancels_a_view_move_before_release() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    for tool in ["pan", "zoom"] {
        for clear_before_release in [false, true] {
            let (mut h, front) = plate_sheet();
            let (doc, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
            let from = view_edge(&mut h, &front);
            h.step(&json!({"click": [from.x, from.y]})).unwrap();
            h.frames(4);
            let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
            assert_eq!(h.app.session.selection, [Sel::Drawing { drawing, object: solidcraft_engine::doc::ids::decode(&front).unwrap() }]);
            let at = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap());
            h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
            let preview = from + vec2(32.0, 24.0);
            h.frame_with(vec![egui::Event::PointerMoved(preview)]);
            h.frames(2);
            assert!(h.ctx.input(|input| input.pointer.primary_down()));
            let offset = at.paper(preview) - at.paper(from);
            let label = tr!("ui.drawing_view_selection.offset", x = &format!("{:+.1}", offset.x), y = &format!("{:+.1}", offset.y));
            assert!(texts(&h.shapes).contains(&label), "a view-move preview is painted");
            assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc.clone(), undo));
            h.app.run("view.tool", json!({"tool": tool})).unwrap();
            let release = preview + vec2(12.0, 6.0);
            h.frame_with(vec![egui::Event::PointerMoved(release)]);
            h.frames(2);
            if clear_before_release {
                h.app.run("view.tool", json!({"tool": "none"})).unwrap();
                h.frames(2);
            }
            h.frame_with(vec![button(release, false)]);
            h.app.run("view.tool", json!({"tool": "none"})).unwrap();
            h.frames(4);
            assert_eq!(
                (h.app.session.doc.to_json(), h.app.session.undo.len()),
                (doc.clone(), undo),
                "{tool}, clear_before_release={clear_before_release}"
            );
            let from = view_edge(&mut h, &front);
            h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 32.0, "y1": from.y + 24.0, "steps": 8}));
            h.frames(2);
            assert_ne!(h.app.session.doc.to_json(), doc, "a fresh view drag still works");
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(2);
            assert_eq!(h.app.session.doc.to_json(), doc, "one Undo restores the fresh view move");
        }
    }
}

fn navigation_drag_fixture(kind: &str) -> (Harness, egui::Pos2) {
    let (mut h, front) = plate_sheet();
    let point = if kind == "dimension" {
        let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
        text_of(&mut h, id).0
    } else {
        let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})).unwrap();
        let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
        settle(&mut h);
        if kind == "group" {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
            h.app.session.selection =
                [solidcraft_engine::doc::ids::decode(&front).unwrap(), note].map(|object| Sel::Drawing { drawing, object }).to_vec();
            h.frames(2);
            let edge = view_edge(&mut h, &front);
            return (h, edge);
        }
        let sheet = active_sheet(&h.app).unwrap();
        let bounds =
            drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects.iter().find(|object| object.object == note).unwrap().bounds_mm;
        (bounds.min + bounds.max) * 0.5
    };
    let screen = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(point);
    (h, screen)
}

#[test]
fn navigation_tools_do_not_drag_drawing_annotations_or_groups() {
    for tool in ["pan", "zoom"] {
        for kind in ["dimension", "note", "group"] {
            let (mut h, from) = navigation_drag_fixture(kind);
            let (doc, undo, cam) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam);
            let before = crate::scenario::rect_of("sheet:paper").unwrap();
            h.app.run("view.tool", json!({"tool": tool})).unwrap();
            h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 80.0, "y1": from.y + 24.0, "steps": 8}));
            h.frames(2);
            let after = crate::scenario::rect_of("sheet:paper").unwrap();
            if tool == "pan" {
                let moved = after.min - before.min;
                assert!((moved.x - 80.0).abs() < 2.0 && (moved.y - 24.0).abs() < 2.0, "{tool}, {kind}: {moved:?}");
            } else {
                assert!((after.width() - before.width()).abs() > 1.0, "{tool}, {kind}: the sheet did not zoom");
            }
            assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam), (doc, undo, cam), "{tool}, {kind}");
            assert!(crate::dim_view::dragged().is_none());
        }
    }
}

#[test]
fn navigation_stops_a_live_drawing_drag() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    for tool in ["pan", "zoom"] {
        for kind in ["dimension", "note", "group"] {
            let (mut h, from) = navigation_drag_fixture(kind);
            let original = h.app.session.doc.to_json();
            h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
            let moved = from + vec2(32.0, 24.0);
            h.frame_with(vec![egui::Event::PointerMoved(moved)]);
            h.frames(2);
            assert!(h.ctx.input(|input| input.pointer.primary_down()) && crate::dim_view::dragged().is_some());
            // A dimension moves once, on release, as a view does; a note and a group move as they go.
            let live = kind != "dimension";
            if live {
                assert_ne!(h.app.session.doc.to_json(), original, "{kind}: a live drag has applied a move");
            } else {
                assert_eq!(h.app.session.doc.to_json(), original, "{kind}: nothing moves until release");
            }
            let (doc, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
            h.app.run("view.tool", json!({"tool": tool})).unwrap();
            let release = moved + vec2(16.0, 8.0);
            h.frame_with(vec![egui::Event::PointerMoved(release)]);
            h.frames(2);
            assert!(crate::dim_view::dragged().is_none(), "{tool}, {kind}: the drawing drag stopped");
            h.frame_with(vec![button(release, false)]);
            h.app.run("view.tool", json!({"tool": "none"})).unwrap();
            h.frames(2);
            assert_eq!(
                (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision),
                (doc, undo, revision),
                "{tool}, {kind}: navigation adds no move or undo step"
            );
            if live {
                h.app.run("edit.undo", json!({})).unwrap();
                h.frames(2);
                assert_eq!(h.app.session.doc.to_json(), original, "{tool}, {kind}: one Undo restores the earlier live move");
            }
        }
    }
}

/// Orbit can stay latched when Design is left for Drawing. A sheet cannot orbit, so its objects
/// still take ordinary drags, in one undo step, without moving either camera.
#[test]
fn navigation_allows_drawing_drags_with_orbit_latched_in_design() {
    for (kind, binding) in [("view", None), ("dimension", None), ("note", None), ("group", None), ("view", Some("pan")), ("note", Some("zoom"))] {
        let (mut h, from) = if kind == "view" {
            let (mut h, front) = plate_sheet();
            let from = view_edge(&mut h, &front);
            (h, from)
        } else {
            navigation_drag_fixture(kind)
        };
        // The classic switcher, which this test covers: since #19655 the default lets the focused
        // view choose the workspace (`workspace_follows_view`).
        h.app.preferences.workspace_follows_view = false;
        let point = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).paper(from);
        let selected = h.app.session.selection.clone();
        assert_eq!(h.call("ui.workspace", json!({"workspace": "design"}))["ok"], true);
        assert!(!crate::drawing_workspace::active(&h.app));
        h.app.run("view.tool", json!({"tool": "orbit"})).unwrap();
        assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Orbit));
        assert_eq!(h.call("ui.workspace", json!({"workspace": "drawing"}))["ok"], true);
        h.frames(4);
        assert!(crate::drawing_workspace::active(&h.app));
        assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Orbit), "Orbit stayed latched after entering Drawing");
        assert_eq!(h.app.session.selection, selected, "the drawing's selection, including its group, was restored");
        if let Some(binding) = binding {
            h.app.preferences.navigation.nav_button_map.insert("left".into(), binding.into());
        }
        let from = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(point);
        let (doc, undo, cam, sheet_cam) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam, h.app.drawing_workspace.page.cam);
        assert_eq!(h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 32.0, "y1": from.y + 24.0, "steps": 8}))["ok"], true);
        h.frames(2);
        assert_ne!(h.app.session.doc.to_json(), doc, "{kind}: the ordinary drag moved the drawing object");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{kind}: one undo step for the drag");
        assert_eq!((h.app.cam, h.app.drawing_workspace.page.cam), (cam, sheet_cam), "{kind}: unsupported Orbit moved neither camera");
        assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Orbit));
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.to_json(), doc, "{kind}: one Undo restores the ordinary drag");
    }
}

/// A side button the user mapped to Pan drags the sheet through the shared navigation, and a plain
/// click on it moves nothing. Unmapped, the same drag does nothing.
#[test]
fn a_mapped_side_button_pans_the_drawing_sheet() {
    let (mut h, _) = plate_sheet();
    let drag = |h: &mut Harness| {
        let at = h.app.viewport.rect.unwrap().center();
        let ev = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Extra2, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frame_with(vec![ev(true)]);
        for i in 1..=8 {
            h.frame_with(vec![egui::Event::PointerMoved(at + vec2(10.0, 3.0) * i as f32)]);
        }
        h.frame_with(vec![ev(false)]);
        h.frames(2);
    };
    let paper = || crate::scenario::rect_of("sheet:paper").unwrap();
    let (doc, undo, cam, before) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam, paper());
    drag(&mut h);
    assert_eq!(paper(), before, "unmapped, the side button leaves the sheet alone");
    assert_eq!(h.call("ui.prefs", json!({"nav_button_map": {"extra2": "pan"}}))["ok"], true);
    drag(&mut h);
    let moved = paper().min - before.min;
    assert!((moved.x - 80.0).abs() < 4.0 && (moved.y - 24.0).abs() < 4.0, "the sheet panned with the drag: {moved:?}");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.cam), (doc, undo, cam), "the design and its camera are untouched");
}

#[test]
fn panning_a_tiny_fitted_sheet_keeps_its_zoom_on_the_next_frame() {
    use egui::{Event, Modifiers, PointerButton};
    use solidcraft_views::ViewKind;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
    let id = crate::documents::view_open(&mut h.app, ViewKind::Sheet, Some(subject), false);
    crate::documents::view_activate(&mut h.app, id);
    crate::sketch_view::sync(&mut h.app).unwrap();
    activate_view(&mut h.app, id);
    h.app.run("view.tool", json!({"tool":"pan"})).unwrap();
    let ctx = h.ctx.clone();
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(120.0, 80.0));
    let mut time = 0.0;
    let mut frame = |app: &mut crate::SolveApp, events| {
        time += 1.0 / 60.0;
        let _ = frame_on(&ctx, egui::RawInput { screen_rect: Some(canvas), focused: true, time: Some(time), events, ..Default::default() }, |ui| {
            assert!(show_view(app, ui, id));
        });
    };
    frame(&mut h.app, Vec::new());
    let before = h.app.drawing_workspace.page.scale;
    let target = h.app.drawing_workspace.page.cam.target;
    assert!(before < true_size_now(&h.app, &ctx) * ZOOM.start());
    assert!(h.app.drawing_workspace.page.fitted_on.is_some());
    let from = canvas.center();
    let to = from + vec2(16.0, 10.0);
    frame(
        &mut h.app,
        vec![
            Event::PointerMoved(from),
            Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        ],
    );
    frame(&mut h.app, vec![Event::PointerMoved(to)]);
    frame(&mut h.app, vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_ne!(h.app.drawing_workspace.page.cam.target, target, "the pointer drag actually pans");
    assert!(h.app.drawing_workspace.page.fitted_on.is_none());
    frame(&mut h.app, Vec::new());
    frame(&mut h.app, Vec::new());
    assert!((h.app.drawing_workspace.page.scale / before - 1.0).abs() < 1e-8, "panning never raises a tiny fitted sheet to the manual zoom floor");
}

/// Each sheet colour is drawn in its tokens, standing off the backdrop, and is screen only: the
/// design, its undo steps and the exported SVG are the same bytes under every one.
#[test]
fn sheet_colour_is_screen_only() {
    let (mut h, _) = plate_sheet();
    let (doc, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let svg = |h: &mut Harness| h.app.run("drawing.export", json!({"sheet": "Sheet 1"})).unwrap()["svg"].as_str().unwrap().to_owned();
    let first = svg(&mut h);
    let t = Tokens::get();
    let mut seen = Vec::new();
    for colour in SheetColour::ALL {
        h.app.preferences.drawing_sheet_colour = colour.id().into();
        h.frames(2);
        let p = page(&mut h);
        let (paper, ink) = colour.paper(&t, solidcraft_theme::is_dark());
        let (stage, paper) = stage_and_paper(paper, t.viewport_top);
        assert_eq!((&p["stage"], &p["paper"]), (&json!(hex(stage)), &json!(hex(paper))), "{colour:?}");
        assert_eq!(p["ink"], json!(hex(ink)), "{colour:?}");
        seen.push((colour, p["paper"].clone()));
        assert_eq!(svg(&mut h), first, "{colour:?}");
    }
    // By name, not by place in `ALL`: a colour added to the list must not shift what is compared.
    let paper = |c: SheetColour| seen.iter().find(|(s, _)| *s == c).map(|(_, p)| p.clone());
    assert_eq!(paper(SheetColour::White), paper(SheetColour::WhiteOneInk), "White in one ink is on the same white paper");
    assert_ne!(paper(SheetColour::White), paper(SheetColour::Blueprint), "White and Blueprint differ");
    assert_ne!(paper(SheetColour::Blueprint), paper(SheetColour::PrussianBlue), "Blueprint and Prussian Blue differ");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));
    let bad = h.call("ui.prefs", json!({"drawing_sheet_colour": "blue"}));
    assert_eq!(bad["ok"], false, "{bad}");
    let bad = h.call("ui.prefs", json!({"drawing_calibration": 3.0}));
    assert_eq!(bad["ok"], false, "{bad}");
}

/// The backdrop has no effect on the design, undo steps or exported SVG.
#[test]
fn sheet_backdrop_is_a_screen_only_preference() {
    let (mut h, _) = plate_sheet();
    assert_eq!(h.app.preferences.drawing_sheet_backdrop, "none");
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let svg = |h: &mut Harness| h.app.run("drawing.export", json!({"sheet": "Sheet 1"})).unwrap()["svg"].as_str().unwrap().to_owned();
    let first = svg(&mut h);
    for (_, id, _) in SheetBackdrop::ALL {
        assert_eq!(h.call("ui.prefs", json!({"drawing_sheet_backdrop": id}))["ok"], true);
        h.frames(2);
        assert_eq!(h.app.preferences.drawing_sheet_backdrop, id);
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(svg(&mut h), first);
    }
    let bad = h.call("ui.prefs", json!({"drawing_sheet_backdrop": "invalid"}));
    assert_eq!(bad["ok"], false);
    assert_eq!(h.app.preferences.drawing_sheet_backdrop, "none");
}

/// The sheet as SVG and as a 150 dpi PNG, each written to a file by `drawing.export` sent over the
/// control channel (which carries the window's context, as an agent's export does), read back:
/// `tag` names the files.
fn exported(h: &mut Harness, tag: &str) -> [Vec<u8>; 2] {
    ["svg", "png"].map(|format| {
        let path = h.dir.join(format!("{tag}.{format}"));
        let dpi = (format == "png").then_some(150);
        let mut p = json!({"sheet": "Sheet 1", "format": format, "path": path.to_string_lossy()});
        if let Some(dpi) = dpi {
            p["dpi"] = json!(dpi);
        }
        let reply = h.call("engine.execute", json!({"command": "drawing.export", "params": p}));
        assert_eq!(reply["ok"], true, "{reply}");
        std::fs::read(&path).unwrap()
    })
}

/// A drawing's exports don't depend on the window (#4894 W23-3; Cam, 2 Nov): the sheet is built in
/// millimetres at a fixed dpi, so the window's scale and size never reach the file. Cam's two
/// screens: the same session exports on a 4K screen (2 pixels a point, the window filling it), is
/// dragged to a 1080p screen (1 pixel a point, a smaller window) and draws a few frames, then
/// exports again; and at the harness's own scale in the plate sheet's window. The window's context
/// then has 2 and 1 pixels a point. The SVG and the PNG are the same bytes every time.
#[test]
fn a_drawing_exports_the_same_on_a_4k_and_a_1080p_screen() {
    let (mut h, _) = plate_sheet();
    let here = exported(&mut h, "here");
    // The 4K screen at 200 %: 3840 x 2160 pixels are 1920 x 1080 points.
    h.screen_scale = Some(2.0);
    h.call("ui.resize", json!({"width": 1920, "height": 1080}));
    h.frames(3);
    assert_eq!(h.ctx.pixels_per_point(), 2.0);
    let on_4k = exported(&mut h, "4k");
    // Dragged to the 1080p screen at 100 %, in a window smaller than the screen.
    h.screen_scale = Some(1.0);
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(3);
    assert_eq!(h.ctx.pixels_per_point(), 1.0);
    let on_1080p = exported(&mut h, "1080p");
    for (screen, files) in [("4K", &on_4k), ("1080p", &on_1080p)] {
        assert!(files[0] == here[0], "the SVG on the {screen} screen differs");
        assert!(files[1] == here[1], "the PNG on the {screen} screen differs");
    }
    assert!(here[0].starts_with(b"<?xml") && here[1].starts_with(b"\x89PNG"));
}

/// Every choice, in either theme, stands off the stage behind it, and White is never pure white.
/// The sheet is white paper unless another colour is chosen, in a dark theme too: Follows the
/// theme is a choice, not the default. A setting saved while the default followed the theme
/// (`auto`) was never chosen, and reads as White.
#[test]
fn the_sheet_is_white_unless_follows_the_theme_is_chosen() {
    let t = Tokens::dark();
    assert_eq!(crate::prefs::Prefs::default().drawing_sheet_colour, "white");
    let default = SheetColour::parse(&crate::prefs::Prefs::default().drawing_sheet_colour).unwrap();
    assert_eq!(default.paper(&t, true), (t.paper_white, t.paper_ink), "white paper in a dark theme");
    assert_eq!(SheetColour::parse("auto"), Some(SheetColour::White), "the old default's name");
    let follows = SheetColour::parse("theme").unwrap();
    assert_eq!(follows.paper(&t, true), (t.paper_dark, t.paper_dark_ink), "chosen, it follows a dark theme");
    assert_eq!(follows.paper(&t, false), (t.paper_white, t.paper_ink));
    for colour in SheetColour::ALL {
        assert_eq!(SheetColour::parse(colour.id()), Some(colour));
    }

    let (mut h, _) = plate_sheet();
    assert_eq!(h.call("ui.prefs", json!({"drawing_sheet_colour": "theme"}))["ok"], true);
    assert_eq!(h.call("ui.prefs", json!({"drawing_sheet_colour": "auto"}))["ok"], true, "a saved file's old name still loads");
    h.frames(2);
    assert_eq!(page(&mut h)["paper"], json!(hex(stage_and_paper(Tokens::get().paper_white, Tokens::get().viewport_top).1)));
}

#[test]
fn every_sheet_colour_stands_off_the_backdrop() {
    crate::test_support::host_data();
    for t in [Tokens::light(), Tokens::dark()] {
        for dark in [false, true] {
            for colour in SheetColour::ALL {
                let (paper, ink) = colour.paper(&t, dark);
                let (stage, shown) = stage_and_paper(paper, t.viewport_top);
                assert!((lightness(shown) - lightness(stage)).abs() >= STAND_OFF, "{colour:?} {dark}");
                assert!((lightness(shown) - lightness(ink)).abs() > 0.5, "{colour:?} {dark}: ink reads on its paper");
            }
        }
        assert_ne!(t.paper_white, Color32::WHITE);
        // White keeps its colour in the light theme: the stage behind it goes darker instead.
        assert_eq!(stage_and_paper(t.paper_white, Tokens::light().viewport_top).1, t.paper_white);
        assert_eq!(SheetColour::Auto.paper(&t, false), SheetColour::White.paper(&t, false));
        assert_eq!(SheetColour::Auto.paper(&t, true), (t.paper_dark, t.paper_dark_ink));
    }
    // "Follows the theme" in the Blueprint theme is its blueprint blue (D24, D25).
    let blueprint = crate::theme_files::resolve(crate::theme_files::find("blueprint", &[]).unwrap());
    assert_eq!(SheetColour::Auto.paper(&blueprint, true).0, Tokens::dark().paper_blueprint);
    for colour in SheetColour::ALL {
        assert_eq!(SheetColour::parse(colour.id()), Some(colour));
    }
    assert_eq!(SheetColour::parse("Blueprint"), None);
    assert_eq!(SheetColour::parse("warm"), None);
}

/// The white and dark sheets show each kind of line in its own colour (#18989); White, one ink,
/// Blueprint and Prussian Blue show every line in their one ink, as a blueprint is.
#[test]
fn a_sheet_colours_its_lines_unless_it_is_one_ink() {
    for t in [Tokens::light(), Tokens::dark()] {
        assert_eq!(SheetColour::White.lines(&t, true), Some(t.paper_lines));
        assert_eq!(SheetColour::Auto.lines(&t, false), Some(t.paper_lines));
        assert_eq!(SheetColour::Auto.lines(&t, true), Some(t.paper_dark_lines));
        for one in [SheetColour::WhiteOneInk, SheetColour::Blueprint, SheetColour::PrussianBlue] {
            assert_eq!(one.lines(&t, false), None, "{one:?}");
        }
        assert_eq!(SheetColour::WhiteOneInk.paper(&t, true), SheetColour::White.paper(&t, true), "white paper, its ink");
    }
    assert_eq!(SheetColour::parse("white_one_ink"), Some(SheetColour::WhiteOneInk));
}

/// A sheet's line colours (#18991): yours where you chose one, else the theme file's, else
/// SolidCraft's ([`SheetLines`]); a one-ink sheet stays one ink whatever you chose.
#[test]
fn your_line_colour_comes_before_the_themes_and_ours() {
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let mut prefs = crate::prefs::Prefs::default();
    assert_eq!(line_colours(&prefs, &Tokens::light(), SheetColour::White, false), Some(SheetLines::LIGHT.all().map(rgb)), "ours");
    assert_eq!(line_colours(&prefs, &Tokens::dark(), SheetColour::Auto, true), Some(SheetLines::DARK.all().map(rgb)), "ours, dark");
    let theirs = Color32::from_rgb(1, 2, 3);
    let mut themed = Tokens::light();
    themed.paper_lines = [theirs; 5];
    assert_eq!(line_colours(&prefs, &themed, SheetColour::White, false), Some([theirs; 4]), "a theme file's");
    prefs.drawing_hidden_line_colour = Some([0x12, 0x34, 0x56]);
    let mine = rgb([0x12, 0x34, 0x56]);
    assert_eq!(line_colours(&prefs, &themed, SheetColour::White, false), Some([mine, theirs, theirs, theirs]), "yours, then the theme's");
    assert_eq!(line_colours(&prefs, &Tokens::dark(), SheetColour::Auto, true).map(|c| c[0]), Some(mine), "on the dark sheet too");
    assert_eq!(line_colours(&prefs, &themed, SheetColour::Blueprint, false), None, "one ink");
}

/// Every colour a path or mesh in `shapes` is painted in, in paint order.
fn painted_colours(shapes: &[egui::epaint::ClippedShape]) -> Vec<Color32> {
    fn walk(shape: &egui::Shape, out: &mut Vec<Color32>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Path(p) => {
                if let egui::epaint::ColorMode::Solid(c) = p.stroke.color {
                    out.push(c);
                }
            }
            egui::Shape::Mesh(mesh) => out.extend(mesh.vertices.iter().map(|v| v.color)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

/// A view's hidden line, cut into dashes and by its clip, keeps its role in every piece, and a
/// dimension's line and words theirs; each is painted in its colour, and what is lit all in the
/// accent.
#[test]
fn each_kind_of_line_is_painted_in_its_colour() {
    use solidcraft_engine::io::paper::LineRole;
    let line = |y: f64, lengths_mm: Option<Vec<f64>>| Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(10.0, y), b: Vec2::new(90.0, y) }],
        closed: false,
        width_mm: 0.5,
        pattern: lengths_mm.map(|lengths_mm| Dashes { lengths_mm, phase_mm: 0.0 }),
    };
    let head = Loop2::polygon(&[Vec2::new(10.0, 20.0), Vec2::new(12.0, 21.0), Vec2::new(12.0, 19.0)]);
    let groups = vec![
        Group { object: 1, kind: ObjectKind::View, items: vec![line(50.0, None), line(60.0, Some(vec![3.0, 1.0]))] },
        Group {
            object: 2,
            kind: ObjectKind::Dimension,
            items: vec![line(20.0, None), Item::Fill { region: Region2 { outer: head, holes: vec![] } }],
        },
    ];
    // The view cut short by its clip, so its dashes are cut too.
    let clips = vec![(1, Clip::Rect { min: Vec2::new(0.0, 0.0), max: Vec2::new(55.0, 100.0) })];
    let scene = Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips };
    let marks = Marks::of(&scene, 1, 0.01);
    let roles: Vec<(u64, LineRole)> = marks
        .groups
        .iter()
        .flat_map(|group| {
            group.roles.iter().zip(&group.marks).flat_map(|(role, mark)| {
                let count = if let Mark::Dashed { stroke, .. } = mark { stroke.ordinary.len() } else { 1 };
                std::iter::repeat_n((group.owner, *role), count)
            })
        })
        .collect();
    let dashes = roles.iter().filter(|(owner, role)| *owner == 1 && *role == LineRole::Hidden).count();
    assert!(dashes > 5, "the hidden line's dashes, cut at the clip: {roles:?}");
    assert_eq!(roles.iter().filter(|(owner, _)| *owner == 1).count(), dashes + 1, "and the visible line: {roles:?}");
    assert!(roles.iter().filter(|(owner, _)| *owner == 2).all(|(_, role)| *role == LineRole::Line), "{roles:?}");

    let ctx = egui::Context::default();
    // On the screen: the sheet's lines are tessellated within the painter's clip, which drops what
    // lies off it (paper y 20 to 60 mm is screen y 400 to 800 here).
    let at = OnScreen { centre: Pos2::new(0.0, 1000.0), target: Vec2::ZERO, scale: 10.0 };
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let [ink, hidden, centre, annotation, text] = [Color32::BLACK, Color32::RED, Color32::GREEN, Color32::BLUE, Color32::YELLOW];
    let palette = [ink, hidden, centre, annotation, text];
    // Each mark's shape, before the sheet tessellates them: one stroke per dash.
    let shapes: Vec<_> = marks
        .ink_shapes(&at, visible, palette, 1.0, None, false)
        .into_iter()
        .map(|s| egui::epaint::ClippedShape::new(egui::Rect::EVERYTHING, s))
        .collect();
    let colours = painted_colours(&shapes);
    assert_eq!(colours.iter().filter(|c| **c == hidden).count(), dashes, "{colours:?}");
    assert!(colours.contains(&ink) && colours.contains(&annotation) && !colours.contains(&centre) && !colours.contains(&text), "{colours:?}");
    // The sheet paints them as meshes, in the same colours.
    let painted = frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint(ui.painter(), &at, visible, palette, 1.0, &PictureTextures::default()));
    let painted = painted_colours(&painted.shapes);
    assert!([ink, hidden, annotation].iter().all(|c| painted.contains(c)) && !painted.contains(&centre) && !painted.contains(&text), "{painted:?}");
    let accent = Color32::from_rgb(1, 2, 3);
    let lit = frame_on(&ctx, egui::RawInput::default(), |ui| {
        marks.paint_lit(ui.painter(), &at, visible, 1.0, &PictureTextures::default(), &[], &[1, 2], accent)
    });
    assert!(painted_colours(&lit.shapes).iter().all(|c| *c == accent), "what is lit is all accent");
}

fn square(at: Vec2, side: f64) -> Loop2 {
    let p = [at, at + Vec2::new(side, 0.0), at + Vec2::new(side, side), at + Vec2::new(0.0, side)];
    Loop2 { segs: (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect() }
}

/// The same ordinary-width runs as before: a cached pattern stores its original
/// runs together, while a solid mark stores one. Their geometric expectations stay unchanged.
fn ordinary_line_runs(mark: &Mark) -> Box<dyn Iterator<Item = &Vec<Vec2>> + '_> {
    match mark {
        Mark::Line { points, .. } => Box::new(std::iter::once(points)),
        Mark::Dashed { stroke, .. } => Box::new(stroke.ordinary.iter().map(|run| &run.points)),
        _ => Box::new(std::iter::empty()),
    }
}
/// A stroke, a dashed stroke, an arc and a fill with a hole each become what they are: the dashes
/// at their lengths, the arc within the tolerance, the fill's triangles its area.
#[test]
fn marks_draw_each_item_of_the_scene() {
    let line =
        Item::Stroke { path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }], closed: false, width_mm: 0.5, pattern: None };
    let dashed = Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(30.0, 10.0) }],
        closed: false,
        width_mm: 0.35,
        pattern: Some(Dashes { lengths_mm: vec![5.0, 5.0], phase_mm: 0.0 }),
    };
    let arc = Item::Stroke {
        path: vec![Seg2::Arc { center: Vec2::new(50.0, 50.0), radius: 20.0, start: 0.0, sweep: std::f64::consts::PI }],
        closed: false,
        width_mm: 0.5,
        pattern: None,
    };
    let fill =
        Item::Fill { region: Region2 { outer: square(Vec2::new(60.0, 0.0), 10.0), holes: vec![square(Vec2::new(62.0, 2.0), 2.0).reversed()] } };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![line, dashed, arc, fill] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let lines: Vec<&Vec<Vec2>> = marks.iter().flat_map(ordinary_line_runs).collect();
    assert_eq!(lines.len(), 1 + 3 + 1, "the line, three dashes, the arc");
    // Each 5 mm dash is drawn 0.35 mm shorter about its middle, so its round caps end it at 5 mm:
    // from 0.175 + 10k to 4.825 + 10k.
    for (k, dash) in lines[1..4].iter().enumerate() {
        let length: f64 = dash.windows(2).map(|w| w[0].dist(w[1])).sum();
        let start = dash.first().map_or(f64::NAN, |p| p.x);
        assert!((length - 4.65).abs() < 1e-9 && (start - (0.175 + 10.0 * k as f64)).abs() < 1e-9, "{dash:?}");
    }
    assert!(lines[4].iter().all(|p| (p.dist(Vec2::new(50.0, 50.0)) - 20.0).abs() <= 0.01 + 1e-9) && lines[4].len() > 20);
    let Some(Mark::Fill { triangles, .. }) = marks.iter().next_back() else { panic!("{:?}", marks.iter().collect::<Vec<_>>()) };
    let area: f64 = triangles.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).abs() / 2.0).sum();
    assert!((area - 96.0).abs() < 1e-6, "{area}");
    // A scene that isn't valid draws nothing and says why, never panics.
    let mut bad = scene.clone();
    bad.size_mm = Vec2::new(f64::NAN, 1.0);
    let marks = Marks::of(&bad, 8, 0.01);
    assert!(marks.iter().next().is_none() && marks.error.is_some());
}

/// A closed line that turns back on itself is drawn within its miter limit, as the paper draws it
/// (#21787). The bottom edge of an 80 mm disc seen 0.0001 rad off edge-on is a loop 80 mm long and
/// 0.004 mm tall, drawn 0.5 mm wide and filled: egui's closed line joined its two ends by miter with
/// no limit, spikes some 120 half widths long out past each end. Every vertex painted lies within
/// a round join's reach of the loop.
#[test]
fn a_closed_line_that_turns_back_stays_within_its_miter_limit() {
    let sliver: Vec<Vec2> =
        (0..16).map(|i| f64::from(i) * std::f64::consts::TAU / 16.0).map(|t| Vec2::new(40.0 * t.det_cos(), 0.002 * t.det_sin())).collect();
    let ring = Loop2::polygon(&sliver);
    let stroke = Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let fill = Item::Fill { region: Region2 { outer: ring, holes: vec![] } };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![stroke, fill] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let shapes = painted(&egui::Context::default(), &marks, &PictureTextures::default());
    let mut tess = egui::epaint::Tessellator::new(1.0, egui::epaint::TessellationOptions::default(), [1, 1], vec![]);
    let mut mesh = egui::Mesh::default();
    shapes.into_iter().for_each(|clipped| tess.tessellate_shape(clipped.shape, &mut mesh));
    assert!(!mesh.vertices.is_empty());
    // 10 points a millimetre: the loop spans x ±400 and y ±0.02; the line is 5 wide, drawn in runs
    // cut at every turn past 30° with round ends, so it reaches at most a half width past a point
    // (1 / cos 15° of it at a join), a feather's pixel more.
    let reach = 2.5 / 15f32.to_radians().det_cos() + 1.0;
    for v in &mesh.vertices {
        assert!(v.pos.x.abs() <= 400.0 + reach && v.pos.y.abs() <= 0.02 + reach, "{:?} lies off the loop", v.pos);
    }
}

/// The sheet's lines are tessellated once for where the sheet is on screen: the next frame paints
/// the same meshes again, a zoom tessellates them anew, and what is painted is what stroking every
/// mark each frame paints.
#[test]
fn a_sheets_lines_are_tessellated_once_until_it_moves() {
    let ring = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
    let stroke = Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let fill = Item::Fill { region: Region2 { outer: ring, holes: vec![] } };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![stroke, fill] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::ZERO, target: Vec2::ZERO, scale: 10.0 };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let meshes = |shapes: &[egui::epaint::ClippedShape]| -> Vec<std::sync::Arc<egui::Mesh>> {
        shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None }).collect()
    };
    let first = meshes(&run(&|painter| marks.paint(painter, &at, visible, [Color32::BLACK; 5], 1.0, &pictures)));
    assert!(!first.is_empty(), "the marks are painted as meshes");
    let second = meshes(&run(&|painter| marks.paint(painter, &at, visible, [Color32::BLACK; 5], 1.0, &pictures)));
    assert_eq!(first.len(), second.len());
    assert!(first.iter().zip(&second).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)), "the next frame paints the kept meshes");
    let zoomed = OnScreen { scale: 20.0, ..at };
    let after_zoom = meshes(&run(&|painter| marks.paint(painter, &zoomed, visible, [Color32::BLACK; 5], 1.0, &pictures)));
    assert!(after_zoom.iter().all(|a| first.iter().all(|b| !std::sync::Arc::ptr_eq(a, b))), "a zoom tessellates again");
    // The kept meshes sample only the font atlas's white texel, never a disc prepared in it: those
    // texture coordinates are fractions of the atlas's size, which text can grow later.
    let kept_shapes = run(&|painter| marks.paint(painter, &zoomed, visible, [Color32::BLACK; 5], 1.0, &pictures));
    let uvs: Vec<Pos2> = meshes(&kept_shapes).iter().flat_map(|mesh| mesh.vertices.iter().map(|v| v.uv)).collect();
    assert!(!uvs.is_empty() && uvs.iter().all(|uv| *uv == egui::epaint::WHITE_UV), "kept meshes use no atlas discs");
    // Stroked every frame, then tessellated the same way: the same vertices.
    let vertices = |shapes: Vec<egui::epaint::ClippedShape>| -> Vec<[f32; 2]> {
        let options = ctx.tessellation_options(|o| *o);
        let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(shapes);
        let meshes = primitives.iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y])).collect()
    };
    let kept = vertices(kept_shapes);
    let stroked = vertices(run(&|painter| marks.paint_some(painter, &zoomed, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)));
    assert!(!kept.is_empty());
    assert_eq!(kept, stroked, "the kept meshes are what stroking the marks paints");
}

/// Kept meshes move only by whole pixels, so a sheet moved part of a pixel is tessellated again
/// where it now is, and shows what stroking its marks there paints; moved whole pixels after that, the
/// kept meshes move (#30733). Before, the meshes made where the sheet was stayed up to half a pixel
/// from its place until a zoom.
#[test]
fn a_sheet_moved_part_of_a_pixel_is_painted_where_it_now_is() {
    let ring = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
    let stroke = Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![stroke] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    // On the test's screen whole, its lines' half widths too, so no clip cuts the meshes the
    // comparisons below compare and none is made again for a clip: x 100 to 400, y 100 to 300.
    let at = OnScreen { centre: Pos2::new(100.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    // 0.03 mm at 10 points a millimetre: 0.3 points right, 0.3 pixels at 1 pixel a point.
    let nudged = OnScreen { target: Vec2::new(-0.03, 0.0), ..at };
    // Then 5 mm further: 50 whole pixels on from the nudged sheet.
    let further = OnScreen { target: Vec2::new(-5.03, 0.0), ..at };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let kept = |at: &OnScreen| run(&|painter| marks.paint(painter, at, visible, [Color32::BLACK; 5], 1.0, &pictures));
    let meshes = |shapes: &[egui::epaint::ClippedShape]| -> Vec<std::sync::Arc<egui::Mesh>> {
        shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None }).collect()
    };
    let vertices = |meshes: &[std::sync::Arc<egui::Mesh>]| -> Vec<[f32; 2]> {
        meshes.iter().flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y]).collect::<Vec<_>>()).collect()
    };
    let stroked = |at: &OnScreen| -> Vec<[f32; 2]> {
        let shapes = run(&|painter| marks.paint_some(painter, at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false));
        let options = ctx.tessellation_options(|o| *o);
        let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(shapes);
        let meshes = primitives.iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y])).collect()
    };
    let near = |a: &[[f32; 2]], b: &[[f32; 2]], dx: f32| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (b[0] - a[0] - dx).abs() < 1e-3 && (b[1] - a[1]).abs() < 1e-3)
    };
    let first = meshes(&kept(&at));
    assert!(!first.is_empty(), "the marks are painted as meshes");
    let shown = meshes(&kept(&nudged));
    let there = stroked(&nudged);
    assert!(!there.is_empty());
    assert!(
        near(&there, &vertices(&shown), 0.0),
        "moved 0.3 pixels, the sheet shows what stroking it there paints, not the first meshes {} pixels off",
        vertices(&first).first().zip(there.first()).map_or(f32::NAN, |(a, b)| b[0] - a[0]),
    );
    let kept_meshes = || {
        marks.ink.lock().unwrap().as_ref().map(|ink| {
            ink.meshes
                .iter()
                .filter_map(|mesh| if let egui::Shape::Mesh(mesh) = mesh { Some(std::sync::Arc::as_ptr(mesh)) } else { None })
                .collect::<Vec<_>>()
        })
    };
    let made_nudged = kept_meshes();
    let moved = meshes(&kept(&further));
    assert_eq!(made_nudged, kept_meshes(), "50 whole pixels further, the kept meshes move, not new ones");
    assert!(near(&vertices(&shown), &vertices(&moved), 50.0), "moved 50 pixels right");
    assert!(near(&stroked(&further), &vertices(&moved), 0.0), "where stroking it there paints");
}

/// The still sheet drawn once into a texture by the window's GPU and shown as one mesh (#32723).
#[cfg(not(target_arch = "wasm32"))]
mod still_sheet_on_the_gpu {
    use super::*;
    use crate::gpu::mesh_picture::test_window::Window;

    /// A sheet whose ink is wider than the test's 400 × 300 point screen at 4 points a millimetre:
    /// a 300 mm frame, a dashed line, an arc and a filled box in view 1, a small frame in view 2.
    fn wide_sheet() -> Marks {
        let ring =
            |x: f64, width: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + width, 0.0), Vec2::new(x + width, 20.0), Vec2::new(x, 20.0)]);
        let stroke = |ring: Loop2| Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None };
        let dashed = Item::Stroke {
            path: vec![Seg2::Line { a: Vec2::new(0.0, 30.0), b: Vec2::new(300.0, 30.0) }],
            closed: false,
            width_mm: 0.35,
            pattern: Some(Dashes { lengths_mm: vec![5.0, 2.0], phase_mm: 0.0 }),
        };
        let arc = Item::Stroke {
            path: vec![Seg2::Arc { center: Vec2::new(60.0, 10.0), radius: 8.0, start: 0.0, sweep: std::f64::consts::PI }],
            closed: false,
            width_mm: 0.25,
            pattern: None,
        };
        let fill = Item::Fill { region: Region2 { outer: ring(100.0, 15.0), holes: vec![] } };
        let scene = Scene {
            size_mm: Vec2::new(300.0, 40.0),
            groups: vec![
                Group { object: 1, kind: ObjectKind::View, items: vec![stroke(ring(0.0, 300.0)), dashed, arc, fill] },
                Group { object: 2, kind: ObjectKind::View, items: vec![stroke(ring(20.0, 30.0))] },
            ],
            fonts: Vec::new(),
            clips: Vec::new(),
        };
        let marks = Marks::of(&scene, 7, 0.01);
        assert!(marks.error.is_none(), "{:?}", marks.error);
        marks
    }

    const SCREEN: egui::Vec2 = egui::vec2(400.0, 300.0);

    fn visible() -> Aabb2 {
        Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) }
    }

    /// 4 points a millimetre, the paper's origin at (20, 230): its ink reaches x 1220.
    fn at() -> OnScreen {
        OnScreen { centre: egui::Pos2::new(20.0, 230.0), target: Vec2::ZERO, scale: 4.0 }
    }

    /// `at` moved `points` whole points left on screen.
    fn panned(at: &OnScreen, points: f64) -> OnScreen {
        OnScreen { target: Vec2::new(at.target.x + points / at.scale, at.target.y), ..*at }
    }

    /// One frame of `paint` on a `screen` at one pixel a point, painted by `window` as a runner paints
    /// it (callbacks prepared first): its shapes and its pixels.
    fn frame(
        ctx: &egui::Context,
        window: &Window,
        screen: egui::Vec2,
        mut paint: impl FnMut(&egui::Painter),
    ) -> (Vec<egui::epaint::ClippedShape>, Vec<u8>) {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
        // The frame's textures go to the window, as a runner hands them over: a CPU picture is one.
        let mut out = ctx.run_ui(input, |ui| paint(ui.painter()));
        window.textures(&out.textures_delta);
        out.textures_delta.clear();
        let jobs = ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
        let pixels = window.paint(&jobs, [screen.x as u32, screen.y as u32], out.pixels_per_point, true);
        (out.shapes, pixels)
    }

    /// The texture of each mesh in `shapes`.
    fn mesh_textures(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::TextureId> {
        shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.texture_id) } else { None }).collect()
    }

    /// Whether `shapes` show the still ink as one GPU picture and none of its runs' meshes.
    fn one_gpu_picture(shapes: &[egui::epaint::ClippedShape]) -> bool {
        let textures = mesh_textures(shapes);
        textures.len() == 1 && matches!(textures[0], egui::TextureId::User(_))
    }

    fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// The still sheet drawn on the GPU looks as its kept meshes do, within one 8-bit step: all of it
    /// on screen (as at fit), and zoomed in with most of it off screen.
    #[test]
    fn a_still_sheet_drawn_on_the_gpu_looks_as_its_meshes_do() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let pictures = PictureTextures::default();
        for at in [OnScreen { scale: 1.2, ..at() }, OnScreen { scale: 10.0, ..at() }] {
            let marks = wide_sheet();
            let ctx = egui::Context::default();
            let (_, meshes) =
                frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, &at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], None));
            let (shapes, gpu) = frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker))
            });
            assert!(one_gpu_picture(&shapes), "at {} points a millimetre the ink is one picture: {:?}", at.scale, mesh_textures(&shapes));
            assert!(meshes.as_chunks::<4>().0.iter().any(|p| p[..3] != [0, 0, 0]), "the ink shows");
            let difference = largest_difference(&meshes, &gpu);
            assert!(difference <= 1, "at {} points a millimetre: {difference}", at.scale);
        }
    }

    /// Held still or panned within its margin, the sheet asks the GPU for its picture once (on the
    /// first frame): each frame after that sends the picture's one mesh and none of the runs'.
    #[test]
    fn a_pan_within_the_picture_draws_nothing_again() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let mut at = at();
        for n in 0..90 {
            if n < 60 {
                at = panned(&at, 1.0);
            }
            let (shapes, _) = frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at, visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker))
            });
            assert!(one_gpu_picture(&shapes), "frame {n}: {:?}", mesh_textures(&shapes));
        }
        assert_eq!(maker.asks(), 1, "drawn once over 60 panned and 30 held frames");
    }

    /// A pan that shows ink past the picture's margin draws it again, once.
    #[test]
    fn a_pan_past_the_picture_draws_it_again_once() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker))).0
        };
        paint(&at());
        // The margin is a quarter of the screen each way: 100 points across.
        let past = panned(&at(), 150.0);
        let shapes = paint(&past);
        assert!(one_gpu_picture(&shapes));
        assert_eq!(maker.asks(), 2, "drawn again for the pan past it");
        for points in 1..=10 {
            paint(&panned(&past, f64::from(points)));
        }
        assert_eq!(maker.asks(), 2, "and not for the small pans after it");
    }

    /// A pan by parts of a pixel draws the GPU picture again only once the sheet rests, and then once,
    /// at the sheet's place within a pixel (#32725): not at each step, as a phase change alone did.
    #[test]
    fn a_pan_by_parts_of_a_pixel_draws_the_picture_again_once_at_rest() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker))).0
        };
        let mut at = at();
        paint(&at);
        for step in 0..30 {
            at = panned(&at, 0.37);
            assert!(one_gpu_picture(&paint(&at)), "step {step}");
        }
        assert_eq!(maker.asks(), 1, "30 pan steps of 0.37 pixels draw nothing again");
        // Each frame is a sixtieth of a second on the context's clock: 30 frames rest half a second.
        for _ in 0..30 {
            paint(&at);
        }
        assert_eq!(maker.asks(), 2, "the rest draws it once");
        let phase = marks.ink.lock().unwrap().as_ref().map(|ink| ink.key.phase);
        assert_eq!(phase, Some(phase_of(at.screen(Vec2::ZERO), 1.0)), "at the sheet's place within a pixel");
    }

    /// Where the GPU takes no picture, a pan by parts of a pixel makes the sheet's meshes again at each
    /// place within a pixel, as before #32725: a place is kept until a rest only while a picture shows it.
    #[test]
    fn a_pan_by_parts_of_a_pixel_without_a_picture_makes_the_meshes_at_each_phase() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        maker.refuse_pictures();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let mut at = at();
        for step in 0..10 {
            let (shapes, _) = frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at, visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker))
            });
            let textures = mesh_textures(&shapes);
            assert!(!textures.is_empty() && textures.iter().all(|id| *id == egui::TextureId::default()), "step {step}: the meshes: {textures:?}");
            let phase = marks.ink.lock().unwrap().as_ref().map(|ink| ink.key.phase);
            assert_eq!(phase, Some(phase_of(at.screen(Vec2::ZERO), 1.0)), "step {step}: made at the sheet's place within a pixel");
            at = panned(&at, 0.37);
        }
        assert_eq!(maker.asks(), 0);
    }

    /// A draw the device refuses once its texture exists falls back: the next frame paints the sheet's
    /// meshes, not the texture as wgpu left it, and the picture isn't asked for again.
    #[test]
    fn a_refused_draw_paints_the_meshes_from_the_next_frame_and_asks_no_more() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        maker.refuse_draws();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = || {
            frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at(), visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker))
            })
            .0
        };
        assert!(one_gpu_picture(&paint()), "the first frame asks for the picture");
        assert_eq!((maker.textures_made(), maker.asks()), (1, 1), "its texture was made");
        for n in 0..5 {
            let textures = mesh_textures(&paint());
            assert!(!textures.is_empty() && textures.iter().all(|id| *id == egui::TextureId::default()), "frame {n}: the meshes: {textures:?}");
        }
        assert_eq!(maker.asks(), 1, "not asked again");
    }

    /// The sheet's marks but those of `except` painted as meshes, from marks that kept nothing: what the
    /// GPU's picture must look like.
    fn as_meshes(ctx: &egui::Context, window: &Window, at: &OnScreen, except: &[u64]) -> Vec<u8> {
        let (marks, pictures) = (wide_sheet(), PictureTextures::default());
        frame(ctx, window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, except, None)).1
    }

    /// How many pictures the ink set aside holds, and whether the ink shown holds one.
    fn pictures_kept(marks: &Marks) -> (usize, bool) {
        let aside = marks.ink_before.lock().unwrap().iter().filter(|ink| ink.picture.is_some()).count();
        (aside, marks.ink.lock().unwrap().as_ref().is_some_and(|ink| ink.picture.is_some()))
    }

    /// What a drag lays out where it goes is out of the sheet's GPU picture from the first frame that
    /// leaves it out, and back in it on the first frame after the drag: the picture made without it is
    /// not shown again. Each is drawn once however long it shows, and the ink set aside holds none.
    #[test]
    fn a_dragged_object_leaves_the_gpu_picture_and_comes_back_after_the_drag() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let (whole, without) = (as_meshes(&ctx, &window, &at(), &[]), as_meshes(&ctx, &window, &at(), &[2]));
        assert!(largest_difference(&whole, &without) > 100, "the dragged object shows on the sheet");
        let steps: [(&str, &[u64], &[u8]); 4] =
            [("still", &[], &whole), ("dragged", &[2], &without), ("after the drag", &[], &whole), ("dragged again", &[2], &without)];
        for (n, (step, except, want)) in steps.into_iter().enumerate() {
            for held in 0..5 {
                let (shapes, pixels) = frame(&ctx, &window, SCREEN, |painter| {
                    marks.paint_with(painter, &at(), visible(), [Color32::WHITE; 5], 1.0, &pictures, except, Some(&maker))
                });
                assert!(one_gpu_picture(&shapes), "{step}, frame {held}: {:?}", mesh_textures(&shapes));
                let difference = largest_difference(want, &pixels);
                assert!(difference <= 1, "{step}, frame {held}: {difference}");
                assert_eq!(pictures_kept(&marks), (0, true), "{step}, frame {held}: only the ink shown holds a picture");
            }
            assert_eq!(maker.asks(), n as u64 + 1, "{step}: drawn once, on its first frame");
        }
    }

    /// An object picked up before a pan by parts of a pixel has rested leaves the picture at once: the
    /// ink kept through the pan still has it. The pan rule then holds for the sheet without it too.
    #[test]
    fn an_object_dragged_before_a_pan_rests_leaves_the_gpu_picture_at_once() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen, except: &[u64]| {
            frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, except, Some(&maker))
            })
        };
        paint(&at(), &[]);
        let mut at = panned(&at(), 0.37);
        paint(&at, &[]);
        assert_eq!(maker.asks(), 1, "the pan keeps the picture");
        let (shapes, pixels) = paint(&at, &[2]);
        assert!(one_gpu_picture(&shapes), "{:?}", mesh_textures(&shapes));
        let difference = largest_difference(&as_meshes(&ctx, &window, &at, &[2]), &pixels);
        assert!(difference <= 1, "drawn without it, at the sheet's place within a pixel: {difference}");
        for _ in 0..5 {
            at = panned(&at, 0.37);
            paint(&at, &[2]);
        }
        assert_eq!(maker.asks(), 2, "the pan keeps the picture without it as well");
    }

    /// The device refusing the draw a drag's pickup asks for: from the next frame the sheet's meshes
    /// show, without the dragged object, and with it again after the drag. Nothing is asked again.
    #[test]
    fn a_draw_refused_during_a_drag_paints_the_meshes_without_the_dragged_object() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |except: &[u64]| {
            frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at(), visible(), [Color32::WHITE; 5], 1.0, &pictures, except, Some(&maker))
            })
        };
        assert!(one_gpu_picture(&paint(&[]).0), "the still sheet's picture");
        maker.refuse_draws();
        assert!(one_gpu_picture(&paint(&[2]).0), "the pickup's frame asks for the picture without it");
        let steps: [(&str, &[u64]); 2] = [("dragged", &[2]), ("after the drag", &[])];
        for (step, except) in steps {
            let want = as_meshes(&ctx, &window, &at(), except);
            for held in 0..3 {
                let (shapes, pixels) = paint(except);
                let textures = mesh_textures(&shapes);
                assert!(
                    !textures.is_empty() && textures.iter().all(|id| *id == egui::TextureId::default()),
                    "{step}, frame {held}: the meshes: {textures:?}"
                );
                let difference = largest_difference(&want, &pixels);
                assert!(difference <= 1, "{step}, frame {held}: {difference}");
            }
        }
        assert_eq!(maker.asks(), 2, "the refused picture is not asked for again");
    }

    /// In the app, a dimension dragged on a sheet the GPU draws is out of the sheet's picture for the
    /// whole drag, and in the picture made after the release.
    #[test]
    fn a_dimension_drag_leaves_it_out_of_the_apps_gpu_picture() {
        let Some(window) = Window::new() else { return };
        let (mut h, id, from) = plate_dimension_selected();
        h.app.mesh_pictures = window.pictures();
        settle(&mut h);
        let shown = |h: &Harness| {
            let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
            let kept = marks.ink.lock().unwrap();
            let ink = kept.as_ref().expect("the sheet's ink is kept");
            let gpu = ink.picture.as_ref().is_some_and(|picture| matches!(picture.texture, PictureTexture::Gpu(_)));
            (gpu, ink.key.except.clone())
        };
        assert_eq!(shown(&h), (true, vec![]), "the still sheet is the GPU's picture");
        let by = egui::vec2(60.0, -40.0);
        drag_in_frames(&mut h, from, by, 20);
        assert_eq!(shown(&h), (true, vec![id]), "dragged, it is out of the picture");
        release(&mut h, from + by);
        settle(&mut h);
        assert_eq!(shown(&h), (true, vec![]), "let go, it is in the picture again");
    }

    /// A zoom, another colour, a larger canvas or another pixel density draws the picture again, once each: a
    /// zoom when it rests ([`ZOOM_REST`]), the others on their first frame.
    #[test]
    fn a_zoom_a_colour_a_scale_or_a_resize_draws_the_picture_again() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let zoomed = OnScreen { scale: 5.0, ..at() };
        let red = [Color32::RED; 5];
        let steps: [(&str, OnScreen, [Color32; 5], f32, egui::Vec2); 5] = [
            ("first", at(), [Color32::BLACK; 5], 1.0, SCREEN),
            ("zoom", zoomed, [Color32::BLACK; 5], 1.0, SCREEN),
            ("colour", zoomed, red, 1.0, SCREEN),
            ("resize", zoomed, red, 1.0, egui::vec2(800.0, 300.0)),
            ("pixels a point", zoomed, red, 2.0, egui::vec2(800.0, 300.0)),
        ];
        for (n, (step, at, colours, ppp, screen)) in steps.into_iter().enumerate() {
            // A zoom's sharp picture comes once it has rested: a frame is a sixtieth of a second.
            for _ in 0..if step == "zoom" { 8 } else { 2 } {
                frame(&ctx, &window, screen, |painter| marks.paint_with(painter, &at, visible(), colours, ppp, &pictures, &[], Some(&maker)));
            }
            assert_eq!(maker.asks(), n as u64 + 1, "{step}: drawn once more only");
        }
    }

    /// Two hundred steps of the wheel, in and out, draw the sheet's picture not once: each frame stretches the
    /// last one (#37713). At rest it is drawn once, sharp, and looks as its meshes do. #32725 counted this for
    /// a pan alone, and a zoom made a picture at every step.
    #[test]
    fn two_hundred_zoom_steps_draw_one_picture_and_that_at_rest() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker)))
        };
        let mut at = OnScreen { scale: 1.2, ..at() };
        paint(&at);
        assert_eq!(maker.asks(), 1, "the still sheet's picture");
        for step in 0..200 {
            at.scale *= if step % 2 == 0 { 1.1 } else { 1.0 / 1.09 };
            let (shapes, _) = paint(&at);
            assert!(one_gpu_picture(&shapes), "step {step}: one stretched picture: {:?}", mesh_textures(&shapes));
        }
        assert_eq!((maker.asks(), maker.textures_made()), (1, 1), "nothing drawn again in 200 steps");
        let still = (0..10).fold(None, |_, _| Some(paint(&at))).unwrap();
        assert_eq!(maker.asks(), 2, "drawn once at rest");
        assert!(one_gpu_picture(&still.0));
        let difference = largest_difference(&as_meshes(&ctx, &window, &at, &[]), &still.1);
        assert!(difference <= 1, "sharp at rest: {difference}");
        assert_eq!(marks.ink.lock().unwrap().as_ref().map(|ink| ink.key.scale), Some(at.scale.to_bits()), "made at the scale it rests at");
    }

    /// While it zooms the sheet's ink is where its lines are: every pixel a line fully covers has the stretched
    /// picture's ink within a pixel of it, zoomed in and out, and with the picture of the whole sheet round a
    /// sharper one.
    #[test]
    fn a_stretched_picture_lies_where_the_lines_do() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker)))
        };
        let rest = |at: &OnScreen| (0..10).fold(None, |_, _| Some(paint(at))).unwrap();
        // At rest whole on screen, then at rest zoomed in, so both pictures are there.
        rest(&OnScreen { scale: 1.2, ..at() });
        rest(&OnScreen { scale: 6.0, ..at() });
        let asked = maker.asks();
        for scale in [7.5, 5.0, 4.0, 3.0, 2.0, 1.5] {
            let at = OnScreen { scale, ..at() };
            let (shapes, shown) = paint(&at);
            assert!(mesh_textures(&shapes).iter().all(|id| matches!(id, egui::TextureId::User(_))), "at {scale}: pictures alone");
            let lines = as_meshes(&ctx, &window, &at, &[]);
            let (w, h) = (SCREEN.x as i32, SCREEN.y as i32);
            let lit = |pixels: &[u8], x: i32, y: i32| if (0..w).contains(&x) && (0..h).contains(&y) { pixels[((y * w + x) * 4) as usize] } else { 0 };
            let mut full = 0;
            for (y, x) in (0..h).flat_map(|y| (0..w).map(move |x| (y, x))) {
                if lit(&lines, x, y) == 255 {
                    full += 1;
                    let near = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))).map(|(dx, dy)| lit(&shown, x + dx, y + dy)).max().unwrap();
                    assert!(near > 60, "at {scale}: no ink by the line at {x}, {y}: {near}");
                }
            }
            assert!(full > 200, "at {scale}: {full} pixels of line");
        }
        assert_eq!(maker.asks(), asked, "and none of it drawn again");
    }

    /// Zoomed out past a sharp picture with no picture of the whole sheet to show, the ink is drawn again in
    /// that frame rather than left out: as after an edit made zoomed in.
    #[test]
    fn a_zoom_out_with_no_whole_picture_draws_the_ink_again() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker)))
        };
        for _ in 0..3 {
            paint(&OnScreen { scale: 6.0, ..at() });
        }
        assert_eq!(maker.asks(), 1);
        let out = OnScreen { scale: 3.0, ..at() };
        let (_, shown) = paint(&out);
        assert_eq!(maker.asks(), 2, "drawn for the ink the picture doesn't hold");
        assert!(largest_difference(&as_meshes(&ctx, &window, &out, &[]), &shown) <= 1, "and sharp");
    }

    /// A zoom that asks for finer curves makes the sheet's marks again, and still stretches the picture they
    /// were shown in; an edit's marks don't: the old picture isn't what they draw.
    #[test]
    fn finer_curves_keep_the_picture_and_an_edit_does_not() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (ctx, pictures) = (egui::Context::default(), PictureTextures::default());
        let scene = |width: f64| {
            let ring = Loop2::polygon(&[Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, 20.0), Vec2::new(0.0, 20.0)]);
            let items = vec![Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None }];
            let groups = vec![Group { object: 1, kind: ObjectKind::View, items }];
            std::sync::Arc::new(Scene { size_mm: Vec2::new(300.0, 40.0), groups, fonts: Vec::new(), clips: Vec::new() })
        };
        let paint = |marks: &Marks, at: &OnScreen| {
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker))).0
        };
        let first = Marks::for_sheet(&scene(60.0), 1, 0.01, true, None);
        paint(&first, &at());
        let finer = Marks::for_sheet(&scene(60.0), 1, 0.005, true, Some(first));
        assert!(one_gpu_picture(&paint(&finer, &OnScreen { scale: 4.4, ..at() })));
        assert_eq!(maker.asks(), 1, "the zoom that asked for finer curves shows the last picture");
        let edited = Marks::for_sheet(&scene(50.0), 2, 0.0025, true, Some(finer));
        paint(&edited, &OnScreen { scale: 4.8, ..at() });
        assert_eq!(maker.asks(), 2, "an edit's sheet is drawn");
    }

    /// The picture of the whole sheet from before another line width or another level of detail isn't shown in a
    /// zoom out after it, and a canvas of another size, which gives a fitted sheet another scale, draws the
    /// sheet at once: no stretched picture in either (#37713). A zoom on the new canvas is stretched as ever.
    #[test]
    fn no_picture_from_before_a_new_line_width_detail_or_canvas_is_stretched() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (ctx, pictures) = (egui::Context::default(), PictureTextures::default());
        let paint = |marks: &Marks, scale: f64, screen: egui::Vec2| {
            let at = OnScreen { scale, ..at() };
            frame(&ctx, &window, screen, |painter| marks.paint_with(painter, &at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], Some(&maker)));
            maker.asks()
        };
        let rest = |marks: &Marks, scale: f64| (0..10).fold(0, |_, _| paint(marks, scale, SCREEN));

        // Whole on screen, then zoomed in: the whole sheet's picture is kept, and a zoom out shows it.
        let marks = wide_sheet();
        rest(&marks, 1.2);
        let kept = rest(&marks, 6.0);
        assert_eq!(paint(&marks, 3.0, SCREEN), kept, "the picture of the whole sheet");
        rest(&marks, 6.0);
        set_ideal_pen(Some(2.0));
        let thin = rest(&marks, 6.0);
        assert_eq!(paint(&marks, 3.0, SCREEN), thin + 1, "its lines have the old width");
        set_ideal_pen(None);

        let ring = Loop2::polygon(&[Vec2::ZERO, Vec2::new(300.0, 0.0), Vec2::new(300.0, 20.0), Vec2::new(0.0, 20.0)]);
        let items = vec![Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None }];
        let groups = vec![Group { object: 1, kind: ObjectKind::View, items }];
        let scene = std::sync::Arc::new(Scene { size_mm: Vec2::new(300.0, 40.0), groups, fonts: Vec::new(), clips: Vec::new() });
        for (detail, more) in [(true, 0), (false, 1)] {
            let marks = Marks::for_sheet(&scene, 1, 0.01, true, None);
            rest(&marks, 1.2);
            rest(&marks, 6.0);
            let marks = Marks::for_sheet(&scene, 1, 0.01, detail, Some(marks));
            let there = rest(&marks, 6.0);
            assert_eq!(paint(&marks, 3.0, SCREEN), there + more, "detail {detail}, after a sheet with all of it");
        }

        let marks = wide_sheet();
        let first = rest(&marks, 1.2);
        let wider = SCREEN + egui::vec2(20.0, 0.0);
        assert_eq!(paint(&marks, 1.3, wider), first + 1, "a wider canvas draws the sheet that fits it");
        assert_eq!(paint(&marks, 1.4, wider), first + 1, "a zoom there stretches that picture");
    }

    /// A sheet with a shaded view's picture is painted from its kept meshes: no GPU picture.
    #[test]
    fn a_sheet_with_pictures_keeps_its_meshes_path() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let rect = Aabb2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(30.0, 30.0) };
        let marks = Marks::of(&picture_scene(7, rect, 1.0, None), 1, 0.01);
        let (ctx, pictures) = (egui::Context::default(), PictureTextures::default());
        frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, &at(), visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker)));
        assert_eq!(maker.asks(), 0);
    }

    /// A zoom over a sheet with a shaded view's picture shows, at each step, every line under and over it as
    /// drawn for that step's scale, with the picture in its place: no picture of the ink is made or stretched
    /// (#38674). Nor is one of the whole sheet from before the view had its picture, which would leave the
    /// view's out. The first step after a rest makes the lines to keep; the steps that follow it frame after
    /// frame stroke the marks ([`Marks::hurried`]): the same shapes at the same places and widths, vertex for
    /// vertex, as the lines made to keep. Their pixels are not compared: the window draws a stroked line's
    /// round ends from its prepared discs and a kept line's as polygons, which differ by more than one step
    /// of grey in the few pixels round a line's end or corner. Once the zoom has rested the sheet looks, at
    /// every scale, as one drawn for that scale.
    #[test]
    fn a_zoom_over_a_shaded_view_stretches_no_picture_of_the_ink() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (ctx, mut pictures) = (egui::Context::default(), PictureTextures::default());
        pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
        let paint = |marks: &Marks, scale: f64, gpu: Option<&crate::gpu::mesh_picture::MeshPictures>| {
            let at = OnScreen { scale, ..at() };
            frame(&ctx, &window, SCREEN, |painter| marks.paint_with(painter, &at, visible(), [Color32::WHITE; 5], 1.0, &pictures, &[], gpu))
        };
        // No picture of the ink among what is painted, and the view's own picture once.
        let pictured = |shapes: &[egui::epaint::ClippedShape], scale: f64, what: &str| {
            let textures = mesh_textures(shapes);
            assert!(!textures.iter().any(|id| matches!(id, egui::TextureId::User(_))), "{what}, at {scale}: {textures:?}");
            let views = textures.iter().filter(|id| **id != egui::TextureId::default()).count();
            assert_eq!(views, 1, "{what}, at {scale}: the view's own picture, among {textures:?}");
        };
        // A sheet that has kept nothing, drawn for `scale`: its shapes and its pixels.
        let fresh = |scale: f64| paint(&Marks::of(&views_around_a_picture(6.0, true), 1, 0.01), scale, None);
        // One frame at `scale`, two frames after the one before it: a step of a zoom under way.
        let step = |marks: &Marks, scale: f64, what: &str| {
            let (shapes, _) = paint(marks, scale, Some(&maker));
            pictured(&shapes, scale, what);
            let (drawn, _) = fresh(scale);
            assert!(drawn_vertices(&ctx, shapes) == drawn_vertices(&ctx, drawn), "{what}, at {scale}: every mark as drawn for that scale");
        };
        // The last of `frames` frames at `scale`: ten of them are twice the zoom's rest.
        let still = |marks: &Marks, scale: f64, frames: usize, what: &str| {
            (1..frames).for_each(|_| drop(paint(marks, scale, Some(&maker))));
            let (shapes, shown) = paint(marks, scale, Some(&maker));
            pictured(&shapes, scale, what);
            assert!(largest_difference(&fresh(scale).1, &shown) <= 1, "{what}, at {scale}: as drawn for that scale");
        };
        let keeps_lines = |marks: &Marks| marks.ink.lock().unwrap().as_ref().is_some_and(|ink| !ink.meshes.is_empty());

        let marks = Marks::of(&views_around_a_picture(6.0, true), 1, 0.01);
        let scales = [4.0, 4.4, 6.0, 3.0, 1.2];
        for (n, scale) in scales.into_iter().enumerate() {
            step(&marks, scale, "zooming");
            assert_eq!(keeps_lines(&marks), n == 0, "at {scale}: the first step makes lines to keep, those that follow it stroke");
        }
        for scale in scales {
            still(&marks, scale, 10, "rested");
            assert!(keeps_lines(&marks), "at {scale}: the rested sheet keeps its lines");
        }
        assert_eq!(maker.asks(), 0, "no picture of the ink");

        let plain = Marks::for_sheet(&views_around_a_picture(6.0, false), 1, 0.01, true, None);
        for scale in [1.2, 6.0] {
            (0..10).for_each(|_| drop(paint(&plain, scale, Some(&maker))));
        }
        assert!(plain.whole.lock().unwrap().is_some(), "the picture of the whole sheet is kept");
        let shaded = Marks::for_sheet(&views_around_a_picture(6.0, true), 1, 0.01, true, Some(plain));
        still(&shaded, 6.0, 1, "after a sheet without the picture");
        step(&shaded, 3.0, "zooming after a sheet without the picture");
        still(&shaded, 3.0, 10, "rested after a sheet without the picture");
    }

    /// When the device is lost the sheet paints its kept meshes; the maker for the new device draws the
    /// picture again on it, never showing the old device's texture.
    #[test]
    fn a_lost_device_falls_back_then_draws_on_the_new_one() {
        let (Some(old), Some(new)) = (Window::new(), Window::new()) else { return };
        let (old_maker, new_maker) = (old.pictures().unwrap(), new.pictures().unwrap());
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        let paint = |window: &Window, gpu: Option<&crate::gpu::mesh_picture::MeshPictures>| {
            frame(&ctx, window, SCREEN, |painter| marks.paint_with(painter, &at(), visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], gpu)).0
        };
        assert!(one_gpu_picture(&paint(&old, Some(&old_maker))));
        let between = mesh_textures(&paint(&new, None));
        assert!(!between.is_empty() && between.iter().all(|id| *id == egui::TextureId::default()), "the kept meshes: {between:?}");
        let shapes = paint(&new, Some(&new_maker));
        assert!(one_gpu_picture(&shapes));
        assert_eq!((old_maker.asks(), new_maker.asks()), (1, 1), "drawn again on the new device");
        let id = mesh_textures(&shapes)[0];
        assert!(new.renderer.read().texture(&id).is_some(), "the picture's texture is the new device's");
    }

    /// While a view is dragged, each frame sends the dragged view's picture and the still sheet's one
    /// mesh, and nothing of the still runs: the still sheet adds no tessellation to a moving frame.
    #[test]
    fn a_dragged_section_view_tessellates_only_its_own_shapes() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        for step in 0..20 {
            let dragged = panned(&at(), -f64::from(step));
            let (shapes, _) = frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_with(painter, &at(), visible(), [Color32::BLACK; 5], 1.0, &pictures, &[], Some(&maker));
                marks.paint_dragged(painter, &dragged, visible(), 1.0, &pictures, &[], &[2], &[], Color32::RED);
            });
            let textures = mesh_textures(&shapes);
            let still = textures.iter().filter(|id| matches!(id, egui::TextureId::User(_))).count();
            let drag = textures.iter().filter(|id| matches!(id, egui::TextureId::Managed(id) if *id != 0)).count();
            assert_eq!((still, drag, textures.len()), (1, 1, 2), "step {step}: {textures:?}");
        }
        assert_eq!(maker.asks(), 1, "the still sheet is drawn once");
    }

    /// A dragged object's picture drawn on the GPU looks as the CPU's picture of it does, within one
    /// 8-bit step, held and moved: one maker draws the still sheet and the drag (#32723).
    #[test]
    fn a_drag_picture_from_the_gpu_equals_the_cpu_picture() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let pictures = PictureTextures::default();
        for step in [0.0, 7.0] {
            let dragged = panned(&at(), -step);
            let paint = |gpu: Option<&crate::gpu::mesh_picture::MeshPictures>| {
                let marks = wide_sheet();
                let ctx = egui::Context::default();
                frame(&ctx, &window, SCREEN, |painter| {
                    marks.paint_dragged_group(painter, &dragged, visible(), 1.0, &pictures, &[], &[1, 2], &[], Color32::RED, 0, gpu);
                })
            };
            let (_, cpu) = paint(None);
            let (shapes, gpu) = paint(Some(&maker));
            assert!(one_gpu_picture(&shapes), "moved {step}: the drag is one GPU picture: {:?}", mesh_textures(&shapes));
            assert!(cpu.as_chunks::<4>().0.iter().any(|p| p[..3] != [0, 0, 0]), "the drag shows");
            let difference = largest_difference(&cpu, &gpu);
            assert!(difference <= 1, "moved {step}: {difference}");
        }
    }

    /// With no GPU maker a drag's picture is still one picture, drawn on the CPU and uploaded as
    /// egui's own texture, and the maker is never asked.
    #[test]
    fn a_drag_picture_without_a_gpu_is_drawn_by_the_cpu() {
        let Some(window) = Window::new() else { return };
        let maker = window.pictures().unwrap();
        let (marks, ctx, pictures) = (wide_sheet(), egui::Context::default(), PictureTextures::default());
        for step in 0..5 {
            let dragged = panned(&at(), -f64::from(step));
            let (shapes, _) = frame(&ctx, &window, SCREEN, |painter| {
                marks.paint_dragged_group(painter, &dragged, visible(), 1.0, &pictures, &[], &[2], &[], Color32::RED, 0, None);
            });
            let textures = mesh_textures(&shapes);
            assert!(matches!(textures.as_slice(), [egui::TextureId::Managed(id)] if *id != 0), "step {step}: one CPU picture: {textures:?}");
        }
        assert_eq!(maker.asks(), 0);
    }
}

/// What a sheet drag moves is tessellated once, on the drag's first frame: the frames after it
/// paint the same meshes moved as far as the drag has gone, as one picture of them (#30733), which
/// shows what stroking its marks there paints, and nothing of what stays put (#30731).
#[test]
fn a_dragged_objects_lines_are_tessellated_once_and_moved() {
    let ring = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 30.0, 0.0), Vec2::new(x + 30.0, 20.0), Vec2::new(x, 20.0)]);
    let stroke = |x: f64| Item::Stroke { path: ring(x).segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![
            Group { object: 1, kind: ObjectKind::View, items: vec![stroke(0.0)] },
            Group {
                object: 2,
                kind: ObjectKind::PartsList,
                items: vec![stroke(40.0), Item::Fill { region: Region2 { outer: ring(40.0), holes: vec![] } }],
            },
        ],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    // On the test's screen whole, as the comparison below needs: a mark off it is clipped there.
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    // The drag has gone 5 mm right: the sheet is shown from 5 mm further left, 50 points on screen.
    let moved = OnScreen { target: Vec2::new(-5.0, 0.0), ..at };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let drag = |at: &OnScreen| run(&|painter| marks.paint_dragged(painter, at, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED));
    let vertices = |shapes: &[egui::epaint::ClippedShape]| -> Vec<[f32; 2]> {
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y]).collect::<Vec<_>>()).collect()
    };
    let first = vertices(&drag(&at));
    assert!(!first.is_empty(), "the dragged marks are painted as meshes");
    assert!(first.iter().all(|[x, _]| *x > 390.0), "only the parts list's marks, from x 40 mm: {first:?}");
    let kept = marks.dragged.lock().unwrap().as_ref().map(|ink| {
        ink.meshes
            .iter()
            .filter_map(|mesh| if let egui::Shape::Mesh(mesh) = mesh { Some(std::sync::Arc::as_ptr(mesh)) } else { None })
            .collect::<Vec<_>>()
    });
    let second = vertices(&drag(&moved));
    let still_kept = marks.dragged.lock().unwrap().as_ref().map(|ink| {
        ink.meshes
            .iter()
            .filter_map(|mesh| if let egui::Shape::Mesh(mesh) = mesh { Some(std::sync::Arc::as_ptr(mesh)) } else { None })
            .collect::<Vec<_>>()
    });
    assert_eq!(kept, still_kept, "the second frame moves the kept meshes, not new ones");
    assert_eq!(first.len(), second.len());
    assert!(first.iter().zip(&second).all(|(a, b)| (b[0] - a[0] - 50.0).abs() < 1e-3 && (b[1] - a[1]).abs() < 1e-3), "moved 50 points right");
    // Stroked where the drag has gone and tessellated: the same vertices as the moved meshes.
    let options = ctx.tessellation_options(|o| *o);
    let stroked = run(&|painter| {
        let only = Only { owners: &[2], labels: &[] };
        marks.paint_some(painter, &moved, visible, [Color32::RED; 5], 1.0, &pictures, &[], Some(only), true)
    });
    let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(stroked);
    let fresh: Vec<egui::Mesh> =
        primitives.into_iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = p.primitive { Some(mesh) } else { None }).collect();
    // The drag paints its marks as a picture (#30733): the moved frame shows what stroking them there
    // paints when the picture, set at its whole-pixel offset, holds the pixels of those meshes. The
    // picture as the drag draws it is read back from its upload, drawn again from the kept meshes.
    if let Some(ink) = marks.dragged.lock().unwrap().as_mut() {
        ink.picture = None;
    }
    let mut out =
        ctx.run_ui(egui::RawInput::default(), |ui| marks.paint_dragged(ui.painter(), &moved, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED));
    let (origin, size) = marks.dragged.lock().unwrap().as_ref().and_then(|ink| ink.picture.as_ref().map(|p| (p.origin, p.size))).unwrap();
    let uploaded = out.textures_delta.set.values().flatten().find_map(|delta| {
        let egui::ImageData::Color(image) = &delta.image;
        (image.resolution() == size).then(|| image.pixels().to_vec())
    });
    // Read, then let go, as `frame_on` does: an upload left in the output trips egui's debug check when it drops.
    out.textures_delta.clear();
    let picture = uploaded.expect("the drag's picture is uploaded");
    // Moved 5 mm, 50 whole pixels.
    let there = picture_of(&fresh, [origin[0] + 50, origin[1]], size, 1.0);
    let differ = there.iter().zip(&picture).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "what stroking it there paints: {differ} of {} pixels differ", picture.len());
}

/// A drag paints what it moves as one picture when the GPU takes a texture that size: every frame
/// sends four corners, moved as far as the drag has gone, and the picture is drawn once (#30733).
#[test]
fn a_dragged_object_is_painted_as_one_picture_when_it_fits() {
    let ring = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 30.0, 0.0), Vec2::new(x + 30.0, 20.0), Vec2::new(x, 20.0)]);
    let stroke = |x: f64| Item::Stroke { path: ring(x).segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![
            Group { object: 1, kind: ObjectKind::View, items: vec![stroke(0.0)] },
            Group { object: 2, kind: ObjectKind::PartsList, items: vec![stroke(40.0)] },
        ],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let drag = |at: &OnScreen| {
        let shapes = frame_on(&ctx, egui::RawInput::default(), |ui| {
            marks.paint_dragged(ui.painter(), at, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED)
        })
        .shapes;
        textured(&shapes)
    };
    let first = drag(&at);
    let [(picture, area)] = first.as_slice() else { panic!("one picture: {first:?}") };
    assert_eq!(picture.vertices.len(), 4, "one rectangle");
    // The parts list's ring, 40 to 70 mm, half a millimetre wide and feathered a pixel.
    assert!(area.min.x <= 397.0 && area.max.x >= 703.0, "the picture holds the whole ring: {area:?}");
    assert!(area.min.x >= 380.0, "and not the view's ring: {area:?}");
    let moved = drag(&OnScreen { target: Vec2::new(-5.0, 0.0), ..at });
    let [(same, there)] = moved.as_slice() else { panic!("one picture: {moved:?}") };
    assert_eq!((same.texture_id, same.vertices.len()), (picture.texture_id, 4), "the same picture, not drawn again");
    assert!((there.min.x - area.min.x - 50.0).abs() < 1e-3, "moved 5 mm, 50 points: {area:?} to {there:?}");
}

/// A drag whose picture would be larger than the GPU takes paints its meshes, moved as far as the
/// drag has gone, as before pictures (#30733).
#[test]
fn a_drag_too_large_for_the_gpus_textures_paints_its_meshes() {
    let ring = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 120.0, 0.0), Vec2::new(x + 120.0, 20.0), Vec2::new(x, 20.0)]);
    let stroke = |x: f64| Item::Stroke { path: ring(x).segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(200.0, 100.0),
        groups: vec![Group { object: 2, kind: ObjectKind::PartsList, items: vec![stroke(40.0)] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    // A GPU whose textures are at most 1024 pixels a side (egui's own least: its font atlas needs that much): the
    // ring's picture would be about 1205 wide.
    let drag = |at: &OnScreen| {
        let input = egui::RawInput { max_texture_side: Some(1024), ..Default::default() };
        let shapes = frame_on(&ctx, input, |ui| marks.paint_dragged(ui.painter(), at, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED)).shapes;
        assert!(textured(&shapes).is_empty(), "no picture");
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None });
        meshes.map(|mesh| (mesh.vertices.len(), mesh.calc_bounds())).collect::<Vec<_>>()
    };
    let first = drag(&at);
    assert!(first.iter().map(|(n, _)| n).sum::<usize>() > 4, "the ring's meshes, not a rectangle: {first:?}");
    let moved = drag(&OnScreen { target: Vec2::new(-5.0, 0.0), ..at });
    assert_eq!(moved.len(), first.len());
    for ((n, a), (m, b)) in first.iter().zip(&moved) {
        assert_eq!(n, m, "the same meshes");
        assert!((b.min.x - a.min.x - 50.0).abs() < 1e-3, "moved 5 mm, 50 points: {a:?} to {b:?}");
    }
}

/// A drag's picture holds what its meshes paint: a pixel is covered when its centre lies inside a
/// triangle, a centre on an edge counts for one triangle only (top and left edges), the corners'
/// colours are interpolated at the centre, and each triangle is blended over the ones before (#30733).
#[test]
fn a_drag_picture_holds_the_pixels_its_meshes_paint() {
    use egui::epaint::Vertex;
    let mesh = |corners: &[([f32; 2], Color32)], indices: &[u32]| egui::Mesh {
        vertices: corners.iter().map(|&([x, y], color)| Vertex { pos: Pos2::new(x, y), uv: egui::epaint::WHITE_UV, color }).collect(),
        indices: indices.to_vec(),
        ..Default::default()
    };
    // A half-transparent square from 0.5 to 2.5 pixels, two triangles on one diagonal through the
    // centre of pixel (1, 1): pixels 0 and 1 each way, the diagonal's pixels painted once.
    let half = Color32::from_rgba_premultiplied(100, 0, 0, 128);
    let square = mesh(&[([0.5, 0.5], half), ([2.5, 0.5], half), ([2.5, 2.5], half), ([0.5, 2.5], half)], &[0, 1, 2, 0, 2, 3]);
    let pixels = picture_of([&square], [0, 0], [4, 4], 1.0);
    for y in 0..4 {
        for x in 0..4 {
            let want = if x < 2 && y < 2 { half } else { Color32::TRANSPARENT };
            assert_eq!(pixels[y * 4 + x], want, "pixel ({x}, {y})");
        }
    }
    // A ramp from clear to white across four pixels: the colour at each centre.
    let ramp = mesh(
        &[([0.0, 0.0], Color32::TRANSPARENT), ([4.0, 0.0], Color32::WHITE), ([4.0, 1.0], Color32::WHITE), ([0.0, 1.0], Color32::TRANSPARENT)],
        &[0, 1, 2, 0, 2, 3],
    );
    let pixels = picture_of([&ramp], [0, 0], [4, 1], 1.0);
    assert_eq!(pixels.iter().map(|p| p.a()).collect::<Vec<_>>(), [32, 96, 159, 223], "the ramp at the pixel centres");
    // Red, then half-transparent blue over it; points at two pixels a point, the picture's corner
    // at pixel (2, 2).
    let red = mesh(&[([1.0, 1.0], Color32::RED), ([3.0, 1.0], Color32::RED), ([1.0, 3.0], Color32::RED)], &[0, 1, 2]);
    let blue = Color32::from_rgba_premultiplied(0, 0, 128, 128);
    let over = mesh(&[([1.0, 1.0], blue), ([3.0, 1.0], blue), ([1.0, 3.0], blue)], &[0, 1, 2]);
    let pixels = picture_of([&red, &over], [2, 2], [2, 2], 2.0);
    assert_eq!(pixels[0], Color32::from_rgba_premultiplied(127, 0, 128, 255), "blue over red");
}

/// A view of many long diagonal lines costs its drag picture about the lines' length, not their
/// boxes: 200 lines a pixel wide across a 1,000 x 1,000 picture test at most 5 pixel centres a row
/// each (their boxes hold 200 million), and paint the same pixels as a test of every centre in
/// each box (#30733).
#[test]
fn a_drag_picture_of_long_diagonal_lines_tests_only_the_pixels_along_them() {
    use egui::epaint::Vertex;
    let ink = Color32::from_rgba_premultiplied(0, 0, 90, 90);
    let mut lines = egui::Mesh::default();
    for k in 0..200u32 {
        let x = k as f32 * 5.0;
        let at = lines.vertices.len() as u32;
        for [px, py] in [[x, 0.0], [x + 1.0, 0.0], [x + 1001.0, 1000.0], [x + 1000.0, 1000.0]] {
            lines.vertices.push(Vertex { pos: Pos2::new(px - 500.0, py), uv: egui::epaint::WHITE_UV, color: ink });
        }
        lines.indices.extend([at, at + 1, at + 2, at, at + 2, at + 3]);
    }
    let size = [1000, 1000];
    let (pixels, tested) = picture_counted([&lines], [0, 0], size, 1.0);
    assert!(tested <= 200 * 2 * 1000 * 5, "tested {tested} pixel centres");
    // Every centre of each triangle's box, as the picture was first made.
    let mut every = vec![Color32::TRANSPARENT; size[0] * size[1]];
    let place = |v: &Vertex| [v.pos.x, v.pos.y];
    let edge = |p0: [f32; 2], p1: [f32; 2], p: [f32; 2]| (p1[0] - p0[0]) * (p[1] - p0[1]) - (p1[1] - p0[1]) * (p[0] - p0[0]);
    let counts = |w: f32, p0: [f32; 2], p1: [f32; 2]| w > 0.0 || (w == 0.0 && (p1[1] < p0[1] || (p1[1] == p0[1] && p1[0] > p0[0])));
    for t in lines.indices.chunks(3) {
        let (a, mut b, mut c) = (place(&lines.vertices[t[0] as usize]), place(&lines.vertices[t[1] as usize]), place(&lines.vertices[t[2] as usize]));
        if edge(a, b, c) < 0.0 {
            std::mem::swap(&mut b, &mut c);
        }
        let (x0, x1) = (a[0].min(b[0]).min(c[0]).max(0.0) as usize, (a[0].max(b[0]).max(c[0]).ceil() as usize).min(size[0]));
        let (y0, y1) = (a[1].min(b[1]).min(c[1]).max(0.0) as usize, (a[1].max(b[1]).max(c[1]).ceil() as usize).min(size[1]));
        for y in y0..y1 {
            for x in x0..x1 {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                if counts(edge(b, c, p), b, c) && counts(edge(c, a, p), c, a) && counts(edge(a, b, p), a, b) {
                    every[y * size[0] + x] = ink;
                }
            }
        }
    }
    let covered = every.iter().filter(|p| **p == ink).count();
    assert!(covered > 100_000, "the lines cover {covered} pixels");
    assert!(pixels == every, "the same pixels as testing every centre of each box");
}

/// A drag picture's work follows its ink, not the boxes round its triangles: long diagonal lines,
/// two thin triangles each, test a few pixels a row, where testing each triangle's box costs its
/// width times its height (a view's lines in a group drag, #30733). And it paints exactly the
/// pixels testing the whole box does, near-horizontal and near-vertical edges too.
#[test]
fn a_drag_picture_at_every_slope_paints_what_testing_each_whole_box_paints() {
    use egui::epaint::Vertex;
    let colour = Color32::from_rgba_premultiplied(40, 60, 90, 160);
    let line = |a: [f32; 2], b: [f32; 2], width: f32| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let n = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / n * width / 2.0, dx / n * width / 2.0);
        let corners = [[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]];
        egui::Mesh {
            vertices: corners.iter().map(|&[x, y]| Vertex { pos: Pos2::new(x, y), uv: egui::epaint::WHITE_UV, color: colour }).collect(),
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        }
    };
    let (size, rows) = ([800usize, 600], 600u64);
    let lines: Vec<egui::Mesh> = (0..200).map(|k| line([1.0 + k as f32 * 2.0, 0.5], [399.0 + k as f32 * 2.0, 599.5], 1.5)).collect();
    let (pixels, tests) = picture_counted(&lines, [0, 0], size, 1.0);
    assert!(pixels.iter().any(|p| *p != Color32::TRANSPARENT), "the lines paint");
    // Each triangle spans every row, and each row about 2.5 pixels of it: a pixel more each side, and
    // a pixel for rounding, is under 8. Its box is about 400 by 600 pixels.
    let triangles = 2 * lines.len() as u64;
    assert!(tests as u64 <= triangles * rows * 8, "{tests} tests for {triangles} triangles over {rows} rows");

    // The same pixels as testing every pixel in each triangle's box, over lines at all slopes.
    let mut mixed: Vec<egui::Mesh> = (0..24)
        .map(|k| {
            // A half-turn of directions, as the rational points of the unit circle.
            let t = k as f32 * 0.1 - 1.2;
            let (cos, sin) = ((1.0 - t * t) / (1.0 + t * t), 2.0 * t / (1.0 + t * t));
            let c = [40.0 + 7.3 * k as f32 % 30.0, 35.0 + 3.1 * k as f32 % 25.0];
            line([c[0] - 30.0 * cos, c[1] - 30.0 * sin], [c[0] + 30.0 * cos, c[1] + 30.0 * sin], 0.7 + 0.13 * k as f32)
        })
        .collect();
    mixed.push(line([2.0, 20.25], [78.0, 20.25 + 2e-6], 3.0));
    mixed.push(line([20.5, 1.0], [20.5 + 2e-6, 70.0], 1.0));
    mixed.push(line([3.0, 3.0], [77.0, 4.0], 0.9));
    let boxed = picture_by_boxes(&mixed, [0, 0], [80, 72], 1.0);
    assert_eq!(picture_of(&mixed, [0, 0], [80, 72], 1.0), boxed, "the same pixels as testing each whole box");
}

/// [`picture_of`] as it tested every pixel centre in each triangle's box, to compare against.
fn picture_by_boxes(meshes: &[egui::Mesh], origin: [i32; 2], size: [usize; 2], ppp: f32) -> Vec<Color32> {
    let [width, height] = size;
    let mut pixels = vec![Color32::TRANSPARENT; width * height];
    let place = |v: &egui::epaint::Vertex| [v.pos.x * ppp - origin[0] as f32, v.pos.y * ppp - origin[1] as f32];
    let rgba = |c: Color32| [c.r(), c.g(), c.b(), c.a()].map(f32::from);
    let edge = |p0: [f32; 2], p1: [f32; 2], p: [f32; 2]| (p1[0] - p0[0]) * (p[1] - p0[1]) - (p1[1] - p0[1]) * (p[0] - p0[0]);
    let counts = |w: f32, p0: [f32; 2], p1: [f32; 2]| w > 0.0 || (w == 0.0 && (p1[1] < p0[1] || (p1[1] == p0[1] && p1[0] > p0[0])));
    for mesh in meshes {
        for &[i, j, k] in mesh.indices.as_chunks::<3>().0 {
            let v = |n: u32| &mesh.vertices[n as usize];
            let (a, mut b, mut c) = ((place(v(i)), rgba(v(i).color)), (place(v(j)), rgba(v(j).color)), (place(v(k)), rgba(v(k).color)));
            let mut area = edge(a.0, b.0, c.0);
            if area == 0.0 {
                continue;
            }
            if area < 0.0 {
                std::mem::swap(&mut b, &mut c);
                area = -area;
            }
            let range = |lo: f32, hi: f32, n: usize| ((lo - 0.5).ceil().max(0.0) as usize, ((hi - 0.5).floor() + 1.0).clamp(0.0, n as f32) as usize);
            let (x0, x1) = range(a.0[0].min(b.0[0]).min(c.0[0]), a.0[0].max(b.0[0]).max(c.0[0]), width);
            let (y0, y1) = range(a.0[1].min(b.0[1]).min(c.0[1]), a.0[1].max(b.0[1]).max(c.0[1]), height);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let (wa, wb, wc) = (edge(b.0, c.0, p), edge(c.0, a.0, p), edge(a.0, b.0, p));
                    if !(counts(wa, b.0, c.0) && counts(wb, c.0, a.0) && counts(wc, a.0, b.0)) {
                        continue;
                    }
                    let src: [f32; 4] = std::array::from_fn(|i| (wa * a.1[i] + wb * b.1[i] + wc * c.1[i]) / area / 255.0);
                    let dst = rgba(pixels[y * width + x]);
                    let out: [u8; 4] = std::array::from_fn(|i| ((src[i] + dst[i] / 255.0 * (1.0 - src[3])) * 255.0).round().clamp(0.0, 255.0) as u8);
                    pixels[y * width + x] = Color32::from_rgba_premultiplied(out[0], out[1], out[2], out[3]);
                }
            }
        }
    }
    pixels
}

/// A drag that brings ink outside the picture on screen draws the picture again where the drag
/// is now, so what it moves isn't cut off (#30733).
#[test]
fn a_drag_past_its_picture_draws_it_again() {
    let square = |x: f64| {
        let ring = Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 5.0, 0.0), Vec2::new(x + 5.0, 5.0), Vec2::new(x, 5.0)]);
        Item::Stroke { path: ring.segs, closed: true, width_mm: 0.5, pattern: None }
    };
    // A parts list 1 m long, a square every 10 mm; the canvas shows 100 mm of it.
    let scene = Scene {
        size_mm: Vec2::new(1000.0, 100.0),
        groups: vec![Group { object: 2, kind: ObjectKind::PartsList, items: (0..100).map(|i| square(f64::from(i) * 10.0)).collect() }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let clip = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1000.0, 1000.0));
    let visible = Aabb2 { min: Vec2::new(-1e4, -1e4), max: Vec2::new(1e4, 1e4) };
    let drag = |at: &OnScreen| {
        let shapes = frame_on(&ctx, egui::RawInput::default(), |ui| {
            marks.paint_dragged(&ui.painter().with_clip_rect(clip), at, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED)
        })
        .shapes;
        textured(&shapes)
    };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let first = drag(&at);
    let [(picture, area)] = first.as_slice() else { panic!("one picture: {first:?}") };
    assert!(area.max.x < 5000.0, "the picture holds what the canvas shows and a little more, not the whole list: {area:?}");
    // Dragged 500 mm left: the list's 500 to 600 mm show on the canvas now.
    let far = drag(&OnScreen { target: Vec2::new(500.0, 0.0), ..at });
    let [(again, there)] = far.as_slice() else { panic!("one picture: {far:?}") };
    assert_ne!(again.texture_id, picture.texture_id, "a new picture");
    assert!(there.min.x <= 0.0 && there.max.x >= 1000.0, "it covers the canvas: {there:?}");
}

/// A view at 0 to 30 mm and a parts list at 40 to 70 mm, each a ring half a millimetre wide, for
/// the drag picture tests below.
fn view_and_parts_list() -> Marks {
    let ring = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 30.0, 0.0), Vec2::new(x + 30.0, 20.0), Vec2::new(x, 20.0)]);
    let stroke = |x: f64| Item::Stroke { path: ring(x).segs.clone(), closed: true, width_mm: 0.5, pattern: None };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![
            Group { object: 1, kind: ObjectKind::View, items: vec![stroke(0.0)] },
            Group { object: 2, kind: ObjectKind::PartsList, items: vec![stroke(40.0)] },
        ],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    marks
}

/// A drag's picture is drawn once for what it moves at one zoom: a frame held still or moved
/// uploads nothing, while a zoom, or a drag of another object, draws a new picture and lets the old
/// one go (#30733).
#[test]
fn a_drag_picture_is_drawn_again_for_a_zoom_or_another_object_and_not_otherwise() {
    let marks = view_and_parts_list();
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    // One frame of a drag of `owners`: its picture, and the textures the frame uploaded and let go.
    let drag = |at: &OnScreen, owners: &[u64]| {
        let mut out = ctx
            .run_ui(egui::RawInput::default(), |ui| marks.paint_dragged(ui.painter(), at, visible, 1.0, &pictures, &[], owners, &[], Color32::RED));
        let painted = textured(&out.shapes);
        let [(picture, _)] = painted.as_slice() else { panic!("one picture: {painted:?}") };
        let uploaded: Vec<egui::TextureId> = out.textures_delta.set.keys().copied().collect();
        let freed: Vec<egui::TextureId> = out.textures_delta.free.iter().copied().collect();
        out.textures_delta.clear();
        (picture.texture_id, uploaded, freed)
    };
    // Only the font atlas, which egui may upload on any frame, is not a picture.
    let pictures_in = |ids: &[egui::TextureId]| ids.iter().filter(|id| **id != egui::TextureId::default()).count();
    let (first, uploaded, _) = drag(&at, &[2]);
    assert!(uploaded.contains(&first), "the first frame draws the picture: {uploaded:?}");
    for target in [Vec2::ZERO, Vec2::new(-5.0, 0.0), Vec2::new(-5.0, 2.0)] {
        let (same, uploaded, freed) = drag(&OnScreen { target, ..at }, &[2]);
        assert_eq!(same, first, "held or moved {target:?}: the same picture");
        assert_eq!((pictures_in(&uploaded), freed.len()), (0, 0), "nothing drawn again: {uploaded:?}, nothing let go: {freed:?}");
    }
    // Zoomed in: a new picture at the new scale, and the old one let go.
    let zoomed = OnScreen { scale: 20.0, ..at };
    let (again, uploaded, freed) = drag(&zoomed, &[2]);
    assert_ne!(again, first, "a zoom draws a new picture");
    assert!(uploaded.contains(&again) && freed.contains(&first), "uploaded {uploaded:?}, let go {freed:?}");
    let (same, uploaded, _) = drag(&zoomed, &[2]);
    assert_eq!((same, pictures_in(&uploaded)), (again, 0), "then kept at that zoom");
    // The view dragged instead: a picture of it, and the parts list's let go.
    let (other, uploaded, freed) = drag(&zoomed, &[1]);
    assert!(other != first && other != again, "another object's picture");
    assert!(uploaded.contains(&other) && freed.contains(&again), "uploaded {uploaded:?}, let go {freed:?}");
}

/// A hidden line's dashes, widened to the pixel floor, land where stroking the sheet afresh puts
/// them: at a fit's scale and at true size, and after a pan by part of a pixel (#30733 over #26752).
#[test]
fn kept_dashes_at_the_pixel_floor_land_where_a_fresh_paint_puts_them() {
    let ring = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
    let hidden =
        Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.13, pattern: Some(Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 }) };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![hidden] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let vertices = |shapes: &[egui::epaint::ClippedShape]| -> Vec<[f32; 2]> {
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y]).collect::<Vec<_>>()).collect()
    };
    // 1 and 3.78 points a millimetre: a fit's scale and true size. 0.13 mm is 0.13 and 0.49
    // pixels, so both paint at the one-pixel floor, which shortens the dashes for their caps.
    for scale in [1.0, 3.78] {
        let marks = Marks::of(&scene, 7, 0.01);
        assert!(marks.error.is_none(), "{:?}", marks.error);
        assert!(marks.iter().any(|mark| matches!(mark, Mark::Dashed { .. })), "the ring is a patterned mark");
        let fresh = |at: &OnScreen| -> Vec<[f32; 2]> {
            let shapes = run(&|painter| marks.paint_some(painter, at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false));
            let options = ctx.tessellation_options(|o| *o);
            let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(shapes);
            let meshes = primitives.iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
            meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y])).collect()
        };
        let at = OnScreen { centre: Pos2::new(100.0, 300.0), target: Vec2::ZERO, scale };
        // A pan of 0.3 pixels right and 0.2 down.
        let panned = OnScreen { target: Vec2::new(-0.3 / scale, -0.2 / scale), ..at };
        for (name, at) in [("still", at), ("panned part of a pixel", panned)] {
            let kept = vertices(&run(&|painter| marks.paint(painter, &at, visible, [Color32::BLACK; 5], 1.0, &pictures)));
            let there = fresh(&at);
            assert!(!there.is_empty(), "the dashes are painted");
            assert_eq!(kept.len(), there.len(), "{name} at {scale}: as many dash vertices kept as stroked afresh");
            let worst = kept.iter().zip(&there).map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs())).fold(0.0, f32::max);
            assert!(worst < 1e-3, "{name} at {scale}: the kept dashes are {worst} pixels from a fresh paint's");
        }
    }
}

/// A drag moves by part of a pixel at almost every step: its picture is drawn once for the whole
/// drag all the same, not again at each step (#30733). 120 steps of 0.37 pixels make it once.
#[test]
fn a_drag_by_parts_of_a_pixel_draws_its_picture_once() {
    let marks = view_and_parts_list();
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    // Uploads other than the font atlas's, which egui may upload on any frame, are pictures made.
    let mut made = 0;
    let mut shown = Vec::new();
    for step in 0..120 {
        // 0.037 mm a step at 10 points a millimetre: 0.37 pixels right and 0.37 down.
        let way = 0.037 * f64::from(step);
        let dragged = OnScreen { target: Vec2::new(-way, way), ..at };
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            marks.paint_dragged(ui.painter(), &dragged, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED)
        });
        made += out.textures_delta.set.keys().filter(|id| **id != egui::TextureId::default()).count();
        shown.extend(textured(&out.shapes).into_iter().map(|(picture, _)| picture.texture_id));
        out.textures_delta.clear();
    }
    assert_eq!(made, 1, "120 steps of 0.37 pixels draw the picture once, not at each step");
    assert_eq!(shown.len(), 120, "each step shows the picture");
    assert!(shown.iter().all(|id| *id == shown[0]), "the same picture at every step");
}

/// A drag's picture changes nothing for what stays put (#30733): in the frames that paint the
/// still sheet and the drag, the sheet sends the same kept meshes as before the drag, untextured,
/// and the only picture is the dragged object's.
#[test]
fn a_drag_picture_leaves_the_still_sheets_meshes_as_they_were() {
    let marks = view_and_parts_list();
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let sheet = |painter: &egui::Painter| marks.paint(painter, &at, visible, [Color32::BLACK; 5], 1.0, &pictures);
    // The meshes painted with the font atlas's texture, as every mark of the sheet is.
    let still = |shapes: &[egui::epaint::ClippedShape]| -> Vec<*const egui::Mesh> {
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh) } else { None });
        meshes.filter(|mesh| mesh.texture_id == egui::TextureId::default()).map(std::sync::Arc::as_ptr).collect()
    };
    let before = frame_on(&ctx, egui::RawInput::default(), |ui| sheet(ui.painter())).shapes;
    assert!(textured(&before).is_empty() && !still(&before).is_empty(), "the still sheet is painted as meshes");
    for target in [Vec2::ZERO, Vec2::new(-5.0, 0.0)] {
        let both = frame_on(&ctx, egui::RawInput::default(), |ui| {
            sheet(ui.painter());
            marks.paint_dragged(ui.painter(), &OnScreen { target, ..at }, visible, 1.0, &pictures, &[], &[2], &[], Color32::RED);
        })
        .shapes;
        assert_eq!(still(&both), still(&before), "dragged {target:?}: the still sheet's own kept meshes, and no others");
        let pictured = textured(&both);
        let [(_, area)] = pictured.as_slice() else { panic!("one picture, the drag's: {pictured:?}") };
        assert!(area.min.x >= 380.0, "it holds nothing of the view that stays put: {area:?}");
    }
    let after = frame_on(&ctx, egui::RawInput::default(), |ui| sheet(ui.painter())).shapes;
    assert!(textured(&after).is_empty(), "no picture on the still sheet");
    assert_eq!(still(&after), still(&before), "the same kept meshes after the drag");
}

/// A view at 0 to 30 mm and a parts list at 40 to 70 mm, each a ring half a millimetre wide and
/// filled, for the lit highlight tests below: a fill's mesh is shared, so its address tells the
/// kept ink from ink stroked again.
fn filled_view_and_parts_list() -> Marks {
    let ring = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 30.0, 0.0), Vec2::new(x + 30.0, 20.0), Vec2::new(x, 20.0)]);
    let items = |x: f64| {
        vec![
            Item::Stroke { path: ring(x).segs.clone(), closed: true, width_mm: 0.5, pattern: None },
            Item::Fill { region: Region2 { outer: ring(x), holes: vec![] } },
        ]
    };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![
            Group { object: 1, kind: ObjectKind::View, items: items(0.0) },
            Group { object: 2, kind: ObjectKind::PartsList, items: items(40.0) },
        ],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    marks
}

/// The fill meshes of the lit highlight's kept ink, held, so a mesh made later can't take one's
/// address.
fn kept_lit(marks: &Marks) -> Vec<std::sync::Arc<egui::Mesh>> {
    let kept = marks.lit.lock().unwrap();
    let shapes = kept.as_ref().map_or(&[][..], |ink| ink.meshes.as_slice());
    shapes.iter().filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None }).collect()
}

/// The meshes painted in `shapes`.
fn painted_meshes(shapes: &[egui::epaint::ClippedShape]) -> Vec<std::sync::Arc<egui::Mesh>> {
    shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None }).collect()
}

/// Whether `a` and `b` are the very same meshes, in order (not equal copies).
fn same_meshes(a: &[std::sync::Arc<egui::Mesh>], b: &[std::sync::Arc<egui::Mesh>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
}

#[test]
fn highlighting_and_dragging_match_membership_in_sheet_order() {
    let mut groups = Vec::new();
    for owner in [8, 0, 3, 9, u64::MAX, 3, 1] {
        for kind in [ObjectKind::Note, ObjectKind::ViewLabel] {
            groups.push(GroupMarks { owner, kind, callout: false, marks: Vec::new(), roles: Vec::new(), points: 0 });
        }
    }
    let lists: &[&[u64]] = &[&[], &[3], &[0, 3, 3, 9, u64::MAX], &[9, 0, 3, 8, 3], &[7, 42]];
    for &owners in lists {
        for &labels in lists {
            let select = Only { owners, labels }.group_filter();
            for &except in lists {
                let excluded = owner_lookup(except);
                let kept = |g: &GroupMarks| !excluded(g.owner) && select(g);
                let expected = |g: &GroupMarks| {
                    !except.contains(&g.owner) && (owners.contains(&g.owner) || (g.kind == ObjectKind::ViewLabel && labels.contains(&g.owner)))
                };
                let indices = |f: &dyn Fn(&GroupMarks) -> bool| groups.iter().enumerate().filter_map(|(i, g)| f(g).then_some(i)).collect::<Vec<_>>();
                assert_eq!(indices(&kept), indices(&expected));
            }
        }
    }
}

/// What a selected or hovered object's highlight paints is stroked once and kept (#30733): the
/// frames after paint the same kept ink, moved as far as the sheet has moved, and it is what
/// stroking its marks each frame painted. The same object named twice (selected and hovered) is
/// the same highlight.
#[test]
fn a_lit_objects_marks_are_stroked_once_and_shown_again_each_frame() {
    let marks = filled_view_and_parts_list();
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let lit = |at: &OnScreen, objects: &[u64]| run(&|painter| marks.paint_lit(painter, at, visible, 1.0, &pictures, &[], objects, Color32::RED));
    // Stroked each frame, as the highlight was painted before it was kept.
    let stroked = |at: &OnScreen| {
        run(&|painter| {
            marks.paint_some(painter, at, visible, [Color32::RED; 5], 1.0, &pictures, &[], Some(Only { owners: &[2], labels: &[] }), false)
        })
    };
    // Each shape tessellated the same way: every vertex's place and colour.
    let vertices = |shapes: Vec<egui::epaint::ClippedShape>| -> Vec<([f32; 2], Color32)> {
        let options = ctx.tessellation_options(|o| *o);
        let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(shapes);
        let meshes = primitives.iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| ([v.pos.x, v.pos.y], v.color))).collect()
    };
    let first = lit(&at, &[2]);
    let kept = kept_lit(&marks);
    assert!(!kept.is_empty(), "the parts list's highlight is kept");
    assert!(same_meshes(&painted_meshes(&first), &kept), "and painted from what is kept");
    assert!(!paths(&first).is_empty() && paths(&first).iter().flatten().all(|p| p.x > 390.0), "only the parts list's marks, from x 40 mm");
    for objects in [&[2][..], &[2, 2]] {
        let again = lit(&at, objects);
        assert!(same_meshes(&kept_lit(&marks), &kept), "{objects:?}: the same kept ink, not stroked again");
        assert!(same_meshes(&painted_meshes(&again), &kept), "{objects:?}: painted from it");
        assert_eq!(paths(&again), paths(&first), "{objects:?}: the same lines");
    }
    let painted = vertices(first);
    assert!(!painted.is_empty());
    assert_eq!(painted, vertices(stroked(&at)), "what stroking the marks each frame paints");
    // Panned 5 mm, 50 whole points: the kept ink moved there, as stroking it there paints it.
    let panned = OnScreen { target: Vec2::new(-5.0, 0.0), ..at };
    let moved = vertices(lit(&panned, &[2]));
    assert!(same_meshes(&kept_lit(&marks), &kept), "a pan moves the kept ink, it doesn't stroke it again");
    let there = vertices(stroked(&panned));
    assert_eq!(moved.len(), there.len());
    for ((a, a_colour), (b, b_colour)) in moved.iter().zip(&there) {
        assert!((a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3 && a_colour == b_colour, "{a:?} {a_colour:?} against {b:?} {b_colour:?}");
    }
}

/// A highlight is stroked again only when what it shows changes (#30733): a zoom, other objects
/// lit, or another accent colour (a theme's), each stroke it anew, and it is kept again after.
/// The same objects in another order are the same highlight.
#[test]
fn a_lit_highlight_is_stroked_again_for_a_zoom_another_selection_or_another_colour() {
    let marks = filled_view_and_parts_list();
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 600.0), target: Vec2::ZERO, scale: 10.0 };
    let lit = |at: &OnScreen, objects: &[u64], accent: Color32| {
        frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint_lit(ui.painter(), at, visible, 1.0, &pictures, &[], objects, accent)).shapes
    };
    let shares =
        |a: &[std::sync::Arc<egui::Mesh>], b: &[std::sync::Arc<egui::Mesh>]| a.iter().any(|a| b.iter().any(|b| std::sync::Arc::ptr_eq(a, b)));
    lit(&at, &[2], Color32::RED);
    let first = kept_lit(&marks);
    assert!(!first.is_empty());
    // Zoomed in.
    let zoomed = OnScreen { scale: 20.0, ..at };
    lit(&zoomed, &[2], Color32::RED);
    let after_zoom = kept_lit(&marks);
    assert!(!after_zoom.is_empty() && !shares(&after_zoom, &first), "a zoom strokes it again");
    lit(&zoomed, &[2], Color32::RED);
    assert!(same_meshes(&kept_lit(&marks), &after_zoom), "then kept at that zoom");
    // The view selected too.
    let both = lit(&zoomed, &[1, 2], Color32::RED);
    let with_view = kept_lit(&marks);
    assert!(!shares(&with_view, &after_zoom), "other objects lit stroke it again");
    assert!(paths(&both).iter().flatten().any(|p| p.x < 700.0), "with the view's marks, 0 to 600 points: {:?}", paths(&both));
    lit(&zoomed, &[2, 1], Color32::RED);
    assert!(same_meshes(&kept_lit(&marks), &with_view), "the same objects in another order: the same highlight");
    // Another accent, as another theme gives.
    let blue = lit(&zoomed, &[1, 2], Color32::BLUE);
    assert!(!shares(&kept_lit(&marks), &with_view), "another colour strokes it again");
    let colours = painted_colours(&blue);
    assert!(!colours.is_empty() && colours.iter().all(|c| *c == Color32::BLUE), "all in the new accent: {colours:?}");
}

/// `count` filled rings 20 mm apart, objects 1 to `count`, for the tests of the highlights kept
/// before: each highlight holds object 1's fill mesh, whose address tells a kept ink from one
/// stroked again.
fn filled_rings(count: u64) -> Marks {
    let groups = (1..=count)
        .map(|object| {
            let x = (object - 1) as f64 * 20.0;
            let ring = Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 15.0, 0.0), Vec2::new(x + 15.0, 10.0), Vec2::new(x, 10.0)]);
            let items = vec![
                Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None },
                Item::Fill { region: Region2 { outer: ring, holes: vec![] } },
            ];
            Group { object, kind: ObjectKind::Note, items }
        })
        .collect();
    let scene = Scene { size_mm: Vec2::new(200.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() };
    let marks = Marks::of(&scene, 9, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    marks
}

/// During a drag the pointer crossing another object lights it beside the selection, and leaving
/// it lights the selection alone again (#30733). The highlights lit before are kept, so crossing
/// back shows the kept ink and strokes nothing. A zoom lets them all go: their lines are another
/// size.
#[test]
fn a_highlight_lit_again_after_a_hover_is_the_one_kept_before() {
    let marks = filled_rings(2);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let lit = |at: &OnScreen, objects: &[u64]| {
        frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint_lit(ui.painter(), at, visible, 1.0, &pictures, &[], objects, Color32::RED)).shapes
    };
    let shares =
        |a: &[std::sync::Arc<egui::Mesh>], b: &[std::sync::Arc<egui::Mesh>]| a.iter().any(|a| b.iter().any(|b| std::sync::Arc::ptr_eq(a, b)));
    lit(&at, &[1]);
    let selection = kept_lit(&marks);
    assert!(!selection.is_empty());
    lit(&at, &[1, 2]);
    let hovered = kept_lit(&marks);
    assert!(!hovered.is_empty() && !shares(&hovered, &selection), "a hover strokes the two together");
    let back = lit(&at, &[1]);
    assert!(same_meshes(&kept_lit(&marks), &selection), "back to the selection alone: the ink kept before, not stroked again");
    assert!(same_meshes(&painted_meshes(&back), &selection), "and painted from it");
    lit(&at, &[2, 1]);
    assert!(same_meshes(&kept_lit(&marks), &hovered), "and the hover again, in any order");
    // Panned: still the kept inks, moved.
    let panned = OnScreen { target: Vec2::new(-5.0, 0.0), ..at };
    lit(&panned, &[1]);
    assert!(same_meshes(&kept_lit(&marks), &selection), "a pan keeps them");
    // Zoomed in: stroked again, and nothing of the old zoom is held.
    let zoomed = OnScreen { scale: 20.0, ..at };
    lit(&zoomed, &[1]);
    let at_zoom = kept_lit(&marks);
    assert!(!at_zoom.is_empty() && !shares(&at_zoom, &selection) && !shares(&at_zoom, &hovered), "a zoom strokes it again");
    assert!(marks.lit_before.lock().unwrap().is_empty(), "and lets the old zoom's highlights go");
    lit(&at, &[1, 2]);
    assert!(!shares(&kept_lit(&marks), &hovered), "back at the first zoom, the hover is stroked again");
}

/// At most [`LIT_INKS`] highlights are kept, the one shown and the ones before it, and the one
/// shown longest ago goes first (#30733).
#[test]
fn the_highlights_kept_before_are_bounded_and_the_oldest_goes_first() {
    let marks = filled_rings(6);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let lit = |objects: &[u64]| {
        frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint_lit(ui.painter(), &at, visible, 1.0, &pictures, &[], objects, Color32::RED));
        kept_lit(&marks)
    };
    let shares =
        |a: &[std::sync::Arc<egui::Mesh>], b: &[std::sync::Arc<egui::Mesh>]| a.iter().any(|a| b.iter().any(|b| std::sync::Arc::ptr_eq(a, b)));
    // The selection, then the pointer over four other objects in turn.
    let sets: [&[u64]; 5] = [&[1], &[1, 2], &[1, 3], &[1, 4], &[1, 5]];
    let inks: Vec<_> = sets.into_iter().map(&lit).collect();
    assert!(inks.iter().all(|ink| !ink.is_empty()));
    assert_eq!(marks.lit_before.lock().unwrap().len(), LIT_INKS - 1, "the one shown and {} before it", LIT_INKS - 1);
    // [1, 2], [1, 3] and [1, 4] are kept; [1] was shown longest ago and went.
    assert!(same_meshes(&lit(&[1, 3]), &inks[2]), "a kept one is shown again");
    assert!(same_meshes(&lit(&[1, 5]), &inks[4]), "and the one shown before it");
    let selection = lit(&[1]);
    assert!(!shares(&selection, &inks[0]), "the oldest was let go: stroked again");
    assert_eq!(marks.lit_before.lock().unwrap().len(), LIT_INKS - 1, "still bounded");
    // Showing [1, 3] and [1, 5] again left [1, 2] the oldest, so lighting [1] let it go; [1, 4] stays.
    assert!(same_meshes(&lit(&[1, 4]), &inks[3]), "[1, 4] is still kept");
    assert!(!shares(&lit(&[1, 2]), &inks[1]), "[1, 2] went");
}
/// A sheet frame paints only the runs of marks that show, a run across the canvas's edge with
/// them, and tessellates a run off the canvas only once a pan brings it on (#30733): a long table
/// half off the canvas isn't sent every frame.
#[test]
fn a_sheet_paints_only_the_runs_of_marks_on_screen() {
    let square = |x: f64| {
        let ring = Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 10.0, 0.0), Vec2::new(x + 10.0, 10.0), Vec2::new(x, 10.0)]);
        Item::Stroke { path: ring.segs, closed: true, width_mm: 0.5, pattern: None }
    };
    // One square inside the canvas, one across its right edge at 100 mm, one far off it.
    let scene = Scene {
        size_mm: Vec2::new(1000.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![square(0.0), square(95.0), square(600.0)] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let xs = |shapes: &[egui::epaint::ClippedShape]| -> Vec<f32> {
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| v.pos.x).collect::<Vec<_>>()).collect()
    };
    let kept_xs = || -> Vec<f32> {
        let kept = marks.ink.lock().unwrap();
        let meshes = kept.as_ref().map_or(&[][..], |ink| ink.meshes.as_slice());
        meshes
            .iter()
            .filter_map(|m| if let egui::Shape::Mesh(mesh) = m { Some(mesh.clone()) } else { None })
            .flat_map(|mesh| mesh.vertices.iter().map(|v| v.pos.x).collect::<Vec<_>>())
            .collect()
    };
    // 10 points a millimetre from the paper's origin: the canvas shows 0 to 100 mm.
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let visible = Aabb2 { min: Vec2::new(0.0, -50.0), max: Vec2::new(100.0, 50.0) };
    let painted = xs(&run(&|painter| marks.paint(painter, &at, visible, [Color32::BLACK; 5], 1.0, &pictures)));
    assert!(painted.iter().any(|x| (-5.0..=105.0).contains(x)), "the square inside is painted: {painted:?}");
    assert!(painted.iter().any(|x| (945.0..=1055.0).contains(x)), "the square across the edge is painted: {painted:?}");
    assert!(painted.iter().all(|x| *x < 2000.0), "the square far off the canvas is not painted: {painted:?}");
    assert!(kept_xs().iter().all(|x| *x < 2000.0), "nor tessellated");
    // Panned to the far square: it is tessellated now, and painted where it shows.
    let panned = OnScreen { target: Vec2::new(600.0, 0.0), ..at };
    let there = Aabb2 { min: Vec2::new(550.0, -50.0), max: Vec2::new(650.0, 50.0) };
    let painted = xs(&run(&|painter| marks.paint(painter, &panned, there, [Color32::BLACK; 5], 1.0, &pictures)));
    assert!(painted.iter().any(|x| (-5.0..=105.0).contains(x)), "the far square shows at the canvas's centre: {painted:?}");
    assert!(painted.iter().all(|x| *x > -1000.0), "the first square, now far off, is not painted: {painted:?}");
    assert!(kept_xs().iter().any(|x| *x > 5000.0), "the far square is kept, where it was tessellated");
}

/// A run is tessellated within the painter's clip, which leaves out what lies wholly outside it: a
/// pan that brings that part inside the clip tessellates the run again, so its ink isn't cut off
/// (#30733).
#[test]
fn a_run_cut_by_the_clip_is_tessellated_again_when_a_pan_shows_more_of_it() {
    let square = |x: f64| {
        let ring = Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 5.0, 0.0), Vec2::new(x + 5.0, 5.0), Vec2::new(x, 5.0)]);
        Item::Stroke { path: ring.segs, closed: true, width_mm: 0.5, pattern: None }
    };
    // One run of two squares: one inside the clip, one just past its right edge at 100 mm.
    let scene = Scene {
        size_mm: Vec2::new(200.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![square(90.0), square(101.0)] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let clip = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1000.0, 1000.0));
    let xs = |at: &OnScreen, visible: Aabb2| -> Vec<f32> {
        let shapes = frame_on(&ctx, egui::RawInput::default(), |ui| {
            marks.paint(&ui.painter().with_clip_rect(clip), at, visible, [Color32::BLACK; 5], 1.0, &pictures)
        })
        .shapes;
        let meshes = shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None });
        meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| v.pos.x).collect::<Vec<_>>()).collect()
    };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let painted = xs(&at, Aabb2 { min: Vec2::new(0.0, -50.0), max: Vec2::new(100.0, 50.0) });
    assert!(painted.iter().any(|x| (895.0..=955.0).contains(x)), "the square inside the clip: {painted:?}");
    assert!(painted.iter().all(|x| *x < 1000.0), "the square past the clip is left out: {painted:?}");
    // Panned 10 mm: the second square is inside the clip now, at 910 to 960 points.
    let panned = OnScreen { target: Vec2::new(10.0, 0.0), ..at };
    let painted = xs(&panned, Aabb2 { min: Vec2::new(10.0, -50.0), max: Vec2::new(110.0, 50.0) });
    assert!(painted.iter().any(|x| (795.0..=855.0).contains(x)), "the first square, moved with the pan: {painted:?}");
    assert!(painted.iter().any(|x| (905.0..=965.0).contains(x)), "the second square shows, not cut off: {painted:?}");
}
/// A fill's triangles share their corners in its mesh: the same triangles as its triangulation,
/// each corner once, not three new corners a triangle (#30733).
#[test]
fn a_fills_triangles_share_their_corners() {
    let outer = Loop2::polygon(&[
        Vec2::new(0.0, 0.0),
        Vec2::new(30.0, 0.0),
        Vec2::new(30.0, 10.0),
        Vec2::new(10.0, 10.0),
        Vec2::new(10.0, 25.0),
        Vec2::new(0.0, 25.0),
    ]);
    let region = Region2 { outer, holes: vec![] };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![Item::Fill { region: region.clone() }] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let shapes = frame_on(&ctx, egui::RawInput::default(), |ui| {
        marks.paint_some(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)
    })
    .shapes;
    let meshes: Vec<std::sync::Arc<egui::Mesh>> =
        shapes.iter().filter_map(|clipped| if let egui::Shape::Mesh(mesh) = &clipped.shape { Some(mesh.clone()) } else { None }).collect();
    let [mesh] = meshes.as_slice() else { panic!("the fill is one mesh: {meshes:?}") };
    let key = |p: Pos2| [p.x.to_bits(), p.y.to_bits()];
    let mut painted: Vec<[[u32; 2]; 3]> = mesh
        .indices
        .chunks(3)
        .map(|t| {
            let mut tri = [0, 1, 2].map(|k| key(mesh.vertices[t[k] as usize].pos));
            tri.sort();
            tri
        })
        .collect();
    let mut expected: Vec<[[u32; 2]; 3]> = region
        .triangulate(0.01)
        .iter()
        .map(|tri| {
            let mut tri = tri.map(|p| key(at.screen(p)));
            tri.sort();
            tri
        })
        .collect();
    painted.sort();
    expected.sort();
    assert_eq!(painted, expected, "the same triangles");
    let mut corners: Vec<[u32; 2]> = mesh.vertices.iter().map(|v| key(v.pos)).collect();
    let all = corners.len();
    corners.sort();
    corners.dedup();
    assert_eq!(corners.len(), all, "each corner once");
    assert!(all < 3 * expected.len(), "{all} corners for {} triangles", expected.len());
}
/// A chain line whose dot is one line width long keeps its dots: under round caps the dot is a
/// dash 0 long, drawn as a disc. 0.5 mm wide, 12, 1.5, 0.5, 1.5 is stroked 11.5, 2, 0, 2 from
/// 15.25: along 31 mm, dashes from 0.25 and 15.75 and dots at 13.75 and 29.25.
#[test]
fn a_chain_line_keeps_its_dots_under_round_caps() {
    let chain = Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(31.0, 0.0) }],
        closed: false,
        width_mm: 0.5,
        pattern: Some(Dashes { lengths_mm: vec![12.0, 1.5, 0.5, 1.5], phase_mm: 0.0 }),
    };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![chain] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ends: Vec<(f64, f64)> = marks.iter().flat_map(ordinary_line_runs).filter_map(|points| Some((points.first()?.x, points.last()?.x))).collect();
    let expected = [(0.25, 11.75), (13.75, 13.75), (15.75, 27.25), (29.25, 29.25)];
    assert!(ends.len() == expected.len() && ends.iter().zip(expected).all(|(a, b)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9), "{ends:?}");
}

/// A line that starts exactly on a dot draws it, and none exactly at its end, as the writers do:
/// 0.5 mm wide, 0.5, 1.5 from 0.25 is stroked 0, 2 from 0, so along 4 mm the dots are at 0 and 2.
#[test]
fn a_dotted_line_starts_on_its_dot() {
    let dotted = Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(4.0, 0.0) }],
        closed: false,
        width_mm: 0.5,
        pattern: Some(Dashes { lengths_mm: vec![0.5, 1.5], phase_mm: 0.25 }),
    };
    let scene = Scene {
        size_mm: Vec2::new(100.0, 100.0),
        groups: vec![Group { object: 1, kind: ObjectKind::View, items: vec![dotted] }],
        fonts: Vec::new(),
        clips: Vec::new(),
    };
    let marks = Marks::of(&scene, 7, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ends: Vec<(f64, f64)> = marks.iter().flat_map(ordinary_line_runs).filter_map(|points| Some((points.first()?.x, points.last()?.x))).collect();
    assert_eq!(ends, [(0.0, 0.0), (2.0, 2.0)]);
}

/// The plate's sheet draws its border, views, dimension and title block text: every text run's
/// glyphs are filled, and all of it lies on the paper.
#[test]
fn the_plate_sheet_draws_its_lines_and_text() {
    let (mut h, _) = plate_sheet();
    let sheet = active_sheet(&h.app).unwrap();
    let view = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    let glyphs: usize = view.scene.groups.iter().flat_map(|g| &g.items).map(|i| if let Item::Text(run) = i { run.glyphs.len() } else { 0 }).sum();
    assert!(glyphs > 20, "the title block has text: {glyphs}");
    assert!(view.scene.groups.iter().any(|g| g.kind == ObjectKind::Dimension), "the dimension is drawn");
    let marks = Marks::of(&view.scene, view.generation, 0.01);
    assert!(marks.error.is_none());
    let fills = marks.iter().filter(|m| matches!(m, Mark::Fill { .. })).count();
    assert!(fills >= glyphs / 2, "{fills} fills for {glyphs} glyphs (a space has none)");
    let paper = Aabb2 { min: Vec2::ZERO, max: Vec2::new(420.0, 297.0) }.inflated(1.0);
    for m in marks.iter() {
        let b = match m {
            Mark::Line { bounds, .. } | Mark::Dashed { bounds, .. } | Mark::Fill { bounds, .. } => bounds,
            Mark::Picture { rect, .. } => rect,
        };
        assert!(paper.contains(b.min) && paper.contains(b.max), "{b:?}");
    }
    assert_eq!(page(&mut h)["views"].as_array().unwrap().len(), 2);
    assert!(page(&mut h)["views"].as_array().unwrap().iter().all(|v| v["status"] == "drawn" && v["words"] == json!([])));
}

/// Every textured mesh in `shapes` (a picture's pixels; text and fills use the font texture), with the
/// screen box of its vertices.
fn textured(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::Mesh, Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(egui::Mesh, Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && !mesh.vertices.is_empty() => {
                let bounds = Rect::from_points(&mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>());
                out.push(((**mesh).clone(), bounds));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

#[test]
fn a_shaded_view_names_a_missing_part_and_fails_if_it_was_the_only_part() {
    for mixed in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1400, "height": 900}));
        h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let params = json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180], "visual_style": "shaded"});
        let front = h.app.run("drawing.view.base", params).unwrap()["view"].as_str().unwrap().to_owned();
        let before = h.app.session.model.state();
        let good = before.bodies[0].clone();
        let bad = crate::test_support::untessellatable_body("Broken", &good);
        let bodies = if mixed { vec![bad, good] } else { vec![bad] };
        h.app.session.model.results.last_mut().unwrap().state = std::sync::Arc::new(before.with_bodies(bodies));
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        settle(&mut h);
        let page = inspect_now(&h);
        let state = &page["views"][0];
        assert_eq!(state["view"], front);
        assert_eq!(state["status"], if mixed { "drawn" } else { "failed" }, "{state}");
        let words = state["words"][0].as_str().unwrap();
        assert!(words.starts_with(if mixed { "Left out" } else { "Can't draw this view" }), "{words}");
        assert!(words.contains("Broken") && words.contains("missing boss boundary"), "{words}");
        assert!(crate::scenario::rect_of(&format!("sheet:view:{front}:state")).is_some());
        let sheet = active_sheet(&h.app).unwrap();
        let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        if mixed {
            assert!(view.pictures.iter().any(|p| !p.stale && p.why.is_none() && p.rows.is_some()));
        } else {
            assert!(matches!(&view.views[0].status, Status::Failed(why) if why.contains("Tessellation failed")));
        }
    }
}

/// A shaded view's picture is painted on the sheet page, over the picture's place on the sheet, once
/// it is drawn: not only its dashed frame (#18413).
#[test]
fn a_shaded_views_picture_is_painted_on_the_page() {
    let (mut h, front) = plate_sheet();
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"visual_style": "shaded"}})).unwrap();
    settle(&mut h);
    let sheet = active_sheet(&h.app).unwrap();
    let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    let picture = view
        .scene
        .groups
        .iter()
        .filter(|g| solidcraft_engine::doc::ids::encode(g.object) == front)
        .flat_map(|g| &g.items)
        .find_map(|i| if let Item::Picture(p) = i { Some(*p) } else { None })
        .expect("a shaded view draws a picture");
    let pixels = view.pictures.iter().find(|p| p.source == picture.source).expect("the engine hands the page its pixels");
    assert!(pixels.rows.is_some() && !pixels.stale, "the picture is drawn: {:?}", pixels.why);
    // The paper's screen rectangle maps millimetres to points: the picture's rectangle on screen.
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let size = view.scene.size_mm;
    let screen = |p: Vec2| pos2(paper.left() + (p.x / size.x) as f32 * paper.width(), paper.bottom() - (p.y / size.y) as f32 * paper.height());
    let expected = Rect::from_two_pos(screen(picture.rect.min), screen(picture.rect.max));
    let meshes = textured(&h.shapes);
    assert!(
        meshes.iter().any(|(_, b)| (b.min - expected.min).length() < 1.5 && (b.max - expected.max).length() < 1.5),
        "a textured mesh covers the picture's place {expected:?}: {:?}",
        meshes.iter().map(|(_, b)| *b).collect::<Vec<_>>()
    );
}

/// A placed image is painted on the sheet page as its pixels, over its rectangle, once drawn: not only
/// its dashed frame (#18413).
#[test]
fn a_placed_image_shows_its_pixels_not_its_frame() {
    let (mut h, _) = plate_sheet();
    // A whole PNG of two pixels, red then blue.
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";
    let folder = std::env::temp_dir().join(format!("solidcraft-page-image-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("image.png");
    std::fs::write(&file, solidcraft_engine::doc::canvas::base64_decode(png).unwrap()).unwrap();
    let sheet = solidcraft_engine::doc::ids::encode(active_sheet(&h.app).unwrap());
    let rect = [300.0, 40.0, 380.0, 80.0];
    let placed = h.app.run("drawing.image.add", json!({"sheet": sheet, "file": file, "rect_mm": rect})).unwrap();
    let source = solidcraft_engine::doc::ids::decode(placed["image"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let _ = std::fs::remove_dir_all(&folder);
    let shown = page(&mut h)["pictures"].as_array().unwrap().iter().find(|p| p["source"] == source).cloned();
    assert_eq!(shown.as_ref().map(|p| p["shown"].clone()), Some(json!("pixels")), "{}", page(&mut h)["pictures"]);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let screen = |x: f64, y: f64| pos2(paper.left() + (x / 420.0) as f32 * paper.width(), paper.bottom() - (y / 297.0) as f32 * paper.height());
    let expected = Rect::from_two_pos(screen(rect[0], rect[1]), screen(rect[2], rect[3]));
    let meshes = textured(&h.shapes);
    assert!(
        meshes.iter().any(|(_, b)| (b.min - expected.min).length() < 1.5 && (b.max - expected.max).length() < 1.5),
        "a textured mesh covers the image's place {expected:?}: {:?}",
        meshes.iter().map(|(_, b)| *b).collect::<Vec<_>>()
    );
}

/// A picture of a `width` × `height` grid, one millimetre a pixel, with its lower-left corner at the
/// sheet's origin: red pixels, or none (`rows: None`) and `why`.
fn hand_picture(source: u64, width: u32, height: u32, rows: bool, why: Option<&str>) -> SheetPicture {
    let grid = PixelGrid { x0: 0.0, y0: 0.0, pitch: 1.0, width, height };
    let rows = rows.then(|| Arc::from([255u8, 0, 0, 255].repeat((width * height) as usize)));
    SheetPicture { source, view: 1, grid, rows, stale: false, why: why.map(str::to_owned) }
}

/// One view's group holding a picture over `rect`, on a 100 mm square sheet, cut to `clip`.
fn picture_scene(source: u64, rect: Aabb2, opacity: f64, clip: Option<Clip>) -> Scene {
    let item = Item::Picture(solidcraft_engine::geom::paper::Picture { source, rect, opacity, clip: None });
    let groups = vec![Group { object: 1, kind: ObjectKind::View, items: vec![item] }];
    Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: clip.map(|c| vec![(1, c)]).unwrap_or_default() }
}

/// A picture's own clip, a detail view's window (#25425), reaches its mark as its object's clip
/// would, in its place: the sheet cuts its pixels to it and draws only within its box, even when its
/// object's clip, which holds all of it, is there too.
#[test]
fn a_pictures_own_clip_reaches_its_mark() {
    let rect = Aabb2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(30.0, 30.0) };
    let own = Clip::Circle { center: Vec2::new(20.0, 20.0), radius: 5.0 };
    let around = Clip::Rect { min: Vec2::new(0.0, 0.0), max: Vec2::new(50.0, 50.0) };
    for object in [None, Some(around)] {
        let mut scene = picture_scene(7, rect, 1.0, object);
        scene.groups[0].items = vec![Item::Picture(solidcraft_engine::geom::paper::Picture { source: 7, rect, opacity: 1.0, clip: Some(own) })];
        let marks = Marks::of(&scene, 1, 0.01);
        let all: Vec<&Mark> = marks.iter().collect();
        let [Mark::Picture { clip, within, .. }] = all.as_slice() else { panic!("one picture: {all:?}") };
        assert_eq!((*clip, *within), (Some(own), Some(own.bounds())), "{object:?}");
    }
}

/// What `marks` paints with `pictures`, at 10 points a millimetre with the paper's origin at (0, 0).
fn painted(ctx: &egui::Context, marks: &Marks, pictures: &PictureTextures) -> Vec<egui::epaint::ClippedShape> {
    let at = OnScreen { centre: Pos2::ZERO, target: Vec2::ZERO, scale: 10.0 };
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    frame_on(ctx, egui::RawInput::default(), |ui| marks.paint(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, pictures)).shapes
}

/// Each text shape's words in `shapes`.
fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

/// A picture is uploaded once for its rows: the same rows again upload nothing, new rows (another
/// allocation, even of the same bytes) upload once more, and a picture that leaves the sheet is let go.
#[test]
fn a_picture_uploads_once_and_again_only_for_new_rows() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    let first = hand_picture(7, 4, 2, true, None);
    for _ in 0..3 {
        pictures.sync(&ctx, std::slice::from_ref(&first), 2048);
    }
    assert_eq!(pictures.uploads, 1, "the same rows upload once");
    let again = hand_picture(7, 4, 2, true, None);
    pictures.sync(&ctx, &[again], 2048);
    assert_eq!(pictures.uploads, 2, "new rows upload again");
    pictures.sync(&ctx, &[], 2048);
    assert!(pictures.get(7).is_none(), "a picture that left the sheet is let go");
    // Rows that aren't the grid's size upload nothing, and the picture keeps its frame.
    let mut short = hand_picture(8, 4, 2, true, None);
    short.rows = Some(Arc::from(vec![0u8; 5]));
    pictures.sync(&ctx, &[short], 2048);
    assert!(pictures.get(8).is_some_and(|u| u.tiles.is_empty()));
}

/// A picture not drawn yet shows its dashed frame and no pixels; one that can't be drawn says why,
/// in words beside its frame (D26).
#[test]
fn a_picture_not_drawn_shows_its_frame_and_one_that_failed_says_why() {
    // The catalogs, as the app installs them at start: the words are a message.
    crate::i18n::install();
    let ctx = egui::Context::default();
    let rect = Aabb2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(40.0, 30.0) };
    let marks = Marks::of(&picture_scene(7, rect, 1.0, None), 1, 0.01);
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 30, 20, false, None)], 2048);
    let shapes = painted(&ctx, &marks, &pictures);
    assert!(textured(&shapes).is_empty() && texts(&shapes).is_empty() && !shapes.is_empty(), "only the frame");
    pictures.sync(&ctx, &[hand_picture(7, 30, 20, false, Some("too large to draw"))], 2048);
    let shapes = painted(&ctx, &marks, &pictures);
    assert!(textured(&shapes).is_empty());
    assert!(texts(&shapes).iter().any(|t| t.contains("too large to draw")), "{:?}", texts(&shapes));
    assert_eq!(pictures.inspect()[0]["shown"], "failed");
}

/// A picture wider than the GPU's largest texture is split into tiles that meet edge to edge: each
/// tile's texture runs over its own columns, row 0 at the top, at the item's opacity.
#[test]
fn a_picture_past_the_gpus_side_is_split_into_tiles() {
    let ctx = egui::Context::default();
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(3.0, 1.0) };
    let marks = Marks::of(&picture_scene(7, rect, 0.5, None), 1, 0.01);
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 3, 1, true, None)], 2);
    assert_eq!(pictures.get(7).unwrap().tiles.len(), 2);
    let meshes = textured(&painted(&ctx, &marks, &pictures));
    assert_eq!(meshes.len(), 2, "one mesh a tile");
    let (a, b) = (&meshes[0], &meshes[1]);
    assert_ne!(a.0.texture_id, b.0.texture_id);
    // 10 points a millimetre: the first tile is columns 0-1 (0 to 20 points), the second column 2.
    assert!((a.1.min.x - 0.0).abs() < 1e-3 && (a.1.max.x - 20.0).abs() < 1e-3 && (b.1.min.x - 20.0).abs() < 1e-3 && (b.1.max.x - 30.0).abs() < 1e-3);
    for (mesh, _) in &meshes {
        for v in &mesh.vertices {
            // Paper y up is screen y down: the picture's top (y = 1 mm, -10 points) is the texture's row 0.
            let v_expected = if (v.pos.y + 10.0).abs() < 1e-3 { 0.0 } else { 1.0 };
            assert!((v.uv.y - v_expected).abs() < 1e-6 && (0.0..=1.0).contains(&v.uv.x), "{v:?}");
            assert_eq!(v.color, Color32::WHITE.gamma_multiply(0.5), "the item's opacity");
        }
    }
}

/// A picture in a view cut to a circle (a detail view) shows only inside the circle, as the writers
/// cut it: every corner of its mesh lies on or inside the circle and inside the picture.
#[test]
fn a_circle_clip_cuts_the_picture() {
    let ctx = egui::Context::default();
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(10.0, 10.0) };
    let clip = Clip::Circle { center: Vec2::new(5.0, 5.0), radius: 3.0 };
    let marks = Marks::of(&picture_scene(7, rect, 1.0, Some(clip)), 1, 0.01);
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let meshes = textured(&painted(&ctx, &marks, &pictures));
    assert_eq!(meshes.len(), 1);
    let vertices = &meshes[0].0.vertices;
    assert!(vertices.len() > 16, "a circle, not the rectangle: {}", vertices.len());
    for v in vertices {
        let paper = Vec2::new(f64::from(v.pos.x) / 10.0, -f64::from(v.pos.y) / 10.0);
        assert!(paper.dist(Vec2::new(5.0, 5.0)) <= 3.0 + 1e-6, "{paper:?}");
        // The texture coordinates follow the paper: u from the left edge, v down from the top.
        assert!((f64::from(v.uv.x) - paper.x / 10.0).abs() < 1e-5 && (f64::from(v.uv.y) - (10.0 - paper.y) / 10.0).abs() < 1e-5, "{v:?}");
    }
}

/// A stale picture (its view changed, the new picture not drawn yet) keeps its last pixels where they
/// were drawn, over its own grid; a fresh one is cut to its item's place, as the export cuts it.
#[test]
fn a_stale_picture_shows_over_its_own_grid_until_the_new_one_comes() {
    let ctx = egui::Context::default();
    // The view is now 10 mm square; its last picture was drawn 20 mm square.
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(10.0, 10.0) };
    let marks = Marks::of(&picture_scene(7, rect, 1.0, None), 1, 0.01);
    let mut pictures = PictureTextures::default();
    let mut last = hand_picture(7, 20, 20, true, None);
    let width = |pictures: &PictureTextures| {
        let meshes = textured(&painted(&ctx, &marks, pictures));
        assert_eq!(meshes.len(), 1);
        meshes[0].1.width()
    };
    pictures.sync(&ctx, std::slice::from_ref(&last), 2048);
    assert!((width(&pictures) - 100.0).abs() < 1e-3, "a fresh picture is cut to its place");
    last.stale = true;
    pictures.sync(&ctx, std::slice::from_ref(&last), 2048);
    assert!((width(&pictures) - 200.0).abs() < 1e-3, "a stale one shows whole, over its own grid");
}

/// A view moved on its sheet keeps its picture's pixels (the same rows) and the engine moves their
/// grid: the page paints them at the new place, past the old one, with no new upload.
#[test]
fn a_moved_views_picture_follows_it_without_a_new_upload() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    let first = hand_picture(7, 10, 10, true, None);
    pictures.sync(&ctx, std::slice::from_ref(&first), 2048);
    let moved = SheetPicture { grid: PixelGrid { x0: 50.0, ..first.grid }, ..first.clone() };
    pictures.sync(&ctx, std::slice::from_ref(&moved), 2048);
    assert_eq!(pictures.uploads, 1, "the same pixels upload once");
    let rect = Aabb2 { min: Vec2::new(50.0, 0.0), max: Vec2::new(60.0, 10.0) };
    let meshes = textured(&painted(&ctx, &Marks::of(&picture_scene(7, rect, 1.0, None), 1, 0.01), &pictures));
    assert_eq!(meshes.len(), 1, "drawn at its new place");
    // 10 points a millimetre: 500 to 600 points.
    assert!((meshes[0].1.min.x - 500.0).abs() < 1e-3 && (meshes[0].1.max.x - 600.0).abs() < 1e-3, "{:?}", meshes[0].1);
}

#[test]
fn model_shading_crosses_the_paper_edge_but_respects_detail_windows() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    let first = hand_picture(7, 10, 10, true, None);
    let clip = Clip::Rect { min: Vec2::new(-18.0, 1.0), max: Vec2::new(-13.0, 8.0) };
    for (kind, x0, window, left, right) in [
        (ObjectKind::View, -20.0, None, -20.0, -10.0),
        (ObjectKind::View, -5.0, None, -5.0, 5.0),
        (ObjectKind::View, 95.0, None, 95.0, 105.0),
        (ObjectKind::View, -20.0, Some(clip), -18.0, -13.0),
        (ObjectKind::SheetImage, -5.0, None, 0.0, 5.0),
    ] {
        let moved = SheetPicture { grid: PixelGrid { x0, ..first.grid }, ..first.clone() };
        pictures.sync(&ctx, &[moved], 2048);
        let rect = Aabb2 { min: Vec2::new(x0, 0.0), max: Vec2::new(x0 + 10.0, 10.0) };
        let mut scene = picture_scene(7, rect, 1.0, window);
        scene.groups[0].kind = kind;
        let marks = Marks::of(&scene, 1, 0.01);
        let meshes = textured(&painted(&ctx, &marks, &pictures));
        assert_eq!(meshes.len(), 1, "{kind:?} at {x0}: {:?}", marks.error);
        let b = meshes[0].1;
        assert!((b.min.x - 10.0 * left).abs() < 1e-3 && (b.max.x - 10.0 * right).abs() < 1e-3, "{kind:?} at {x0}: {b:?}");
    }
    assert_eq!(pictures.uploads, 1);
}

/// The page paints in the scene's order: a fill before a picture lies under it, one after it on it.
#[test]
fn fills_and_pictures_paint_in_the_scenes_order() {
    // Whether the meshes in `shapes` are textured (a picture's) or not (a fill's and its outline's), in
    // paint order, neighbours of the same kind once.
    fn meshes(shapes: &[egui::epaint::ClippedShape]) -> Vec<bool> {
        fn walk(shape: &egui::Shape, out: &mut Vec<bool>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty() => out.push(mesh.texture_id != egui::TextureId::default()),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out.dedup();
        out
    }
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(10.0, 10.0) };
    let fill = Item::Fill { region: Region2 { outer: square(Vec2::new(2.0, 2.0), 5.0), holes: Vec::new() } };
    let picture = Item::Picture(solidcraft_engine::geom::paper::Picture { source: 7, rect, opacity: 1.0, clip: None });
    for (items, expected) in [(vec![fill.clone(), picture.clone()], [false, true]), (vec![picture, fill], [true, false])] {
        let groups = vec![Group { object: 1, kind: ObjectKind::View, items }];
        let scene = Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() };
        assert_eq!(meshes(&painted(&ctx, &Marks::of(&scene, 1, 0.01), &pictures)), expected);
    }
}

/// Three views on a 100 mm square sheet: the first and the last each a square, stroked and filled,
/// and between them in the sheet's order one that draws nothing, or with `shaded` a picture (source 7)
/// over 0 to 10 mm each way. The last square is `last` mm a side, and both reach under or over the picture.
fn views_around_a_picture(last: f64, shaded: bool) -> Arc<Scene> {
    let filled = |at: Vec2, side: f64| {
        let ring = square(at, side);
        let stroke = Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 0.5, pattern: None };
        vec![stroke, Item::Fill { region: Region2 { outer: ring, holes: Vec::new() } }]
    };
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(10.0, 10.0) };
    let picture = Item::Picture(solidcraft_engine::geom::paper::Picture { source: 7, rect, opacity: 1.0, clip: None });
    let groups = vec![
        Group { object: 1, kind: ObjectKind::View, items: filled(Vec2::new(1.0, 1.0), 6.0) },
        Group { object: 2, kind: ObjectKind::View, items: if shaded { vec![picture] } else { Vec::new() } },
        Group { object: 3, kind: ObjectKind::View, items: filled(Vec2::new(5.0, 5.0), last) },
    ];
    Arc::new(Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() })
}

/// The meshes painted in `shapes` that lie under the picture, and those over it: all under, when no
/// picture is painted. Panics when more than one picture is.
fn around_the_picture(shapes: &[egui::epaint::ClippedShape]) -> [Vec<Arc<egui::Mesh>>; 2] {
    let mut meshes = painted_meshes(shapes);
    let textured = |mesh: &Arc<egui::Mesh>| mesh.texture_id != egui::TextureId::default();
    let Some(at) = meshes.iter().position(textured) else { return [meshes, Vec::new()] };
    let over = meshes.split_off(at + 1);
    assert!(!over.iter().any(textured), "one picture");
    meshes.pop();
    [meshes, over]
}

/// Every vertex of `shapes`, tessellated, in paint order: its place and its colour.
fn drawn_vertices(ctx: &egui::Context, shapes: Vec<egui::epaint::ClippedShape>) -> Vec<([f32; 2], Color32)> {
    let options = ctx.tessellation_options(|o| *o);
    let primitives = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new()).tessellate_shapes(shapes);
    let meshes = primitives.iter().filter_map(|p| if let egui::epaint::Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
    meshes.flat_map(|mesh| mesh.vertices.iter().map(|v| ([v.pos.x, v.pos.y], v.color))).collect()
}

/// A sheet with a picture on it (a shaded view's) keeps its lines between frames, those under the
/// picture and those over it (#38674): a frame at rest, a pan by whole pixels and new pixels for the
/// picture make none of them again, and another colour or a zoom makes them all. What is painted, and in
/// which order, is what stroking every mark each frame paints. Before, one picture on the sheet had
/// every line of every view stroked again each frame.
#[test]
fn a_sheet_with_a_picture_keeps_its_lines_between_frames() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let marks = Marks::of(&views_around_a_picture(6.0, true), 1, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let paint = |at: &OnScreen, colour: Color32, pictures: &PictureTextures| {
        frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint(ui.painter(), at, visible, [colour; 5], 1.0, pictures)).shapes
    };
    let kept = || {
        let ink = marks.ink.lock().unwrap();
        let shapes = ink.as_ref().map_or(&[][..], |ink| ink.meshes.as_slice());
        shapes.iter().filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None }).collect::<Vec<_>>()
    };
    let shares = |a: &[Arc<egui::Mesh>], b: &[Arc<egui::Mesh>]| a.iter().any(|a| b.iter().any(|b| Arc::ptr_eq(a, b)));

    let first = paint(&at, Color32::BLACK, &pictures);
    let made = kept();
    let [under, over] = around_the_picture(&first);
    assert!(!under.is_empty() && !over.is_empty(), "lines under the picture and over it: {}, {}", under.len(), over.len());
    let stroked = frame_on(&ctx, egui::RawInput::default(), |ui| {
        marks.paint_some(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)
    });
    assert_eq!(drawn_vertices(&ctx, first.clone()), drawn_vertices(&ctx, stroked.shapes), "what stroking every mark paints, in its order");

    let [still_under, still_over] = around_the_picture(&paint(&at, Color32::BLACK, &pictures));
    assert!(same_meshes(&under, &still_under) && same_meshes(&over, &still_over), "the next frame paints the very same meshes");

    // 5 mm, 50 whole pixels: the picture goes with the lines, and none is made again.
    let panned = paint(&OnScreen { target: Vec2::new(-5.0, 0.0), ..at }, Color32::BLACK, &pictures);
    assert!(same_meshes(&kept(), &made), "a pan makes no line again");
    let (was, is) = (textured(&first), textured(&panned));
    assert_eq!((was.len(), is.len()), (1, 1));
    assert!((is[0].1.min.x - was[0].1.min.x - 50.0).abs() < 1e-3, "the picture moved: {:?} to {:?}", was[0].1, is[0].1);

    // The same picture drawn anew shows its new pixels, over and under the same lines.
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let redrawn = paint(&at, Color32::BLACK, &pictures);
    assert_ne!(textured(&redrawn)[0].0.texture_id, was[0].0.texture_id, "the new pixels show");
    assert!(same_meshes(&kept(), &made), "and no line is made again");

    // Another theme's colour, then another zoom: every line is drawn again (the zoom, a frame after the
    // colour, strokes them: `a_zoom_over_a_shaded_view_makes_its_lines_once_it_rests`).
    let red = around_the_picture(&paint(&at, Color32::RED, &pictures)).concat();
    assert!(!red.is_empty() && !shares(&red, &made), "another colour makes the lines again");
    assert!(red.iter().flat_map(|mesh| &mesh.vertices).any(|v| v.color == Color32::RED), "in that colour");
    let zoomed = around_the_picture(&paint(&OnScreen { scale: 20.0, ..at }, Color32::RED, &pictures)).concat();
    assert!(!zoomed.is_empty() && !shares(&zoomed, &red), "a zoom makes the lines again");
}

/// A zoom over a sheet with a shaded view makes the sheet's lines to keep at most once a step, and not
/// at all while one step follows another frame after frame: those frames stroke the marks once, as a
/// sheet did before it kept them, and the lines are made to keep once the zoom has rested (#38674). At
/// rest nothing is made. Before, each step of a wheel made ink to keep that the next step threw away,
/// about twice the work of stroking the marks.
#[test]
fn a_zoom_over_a_shaded_view_makes_its_lines_once_it_rests() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let marks = Marks::of(&views_around_a_picture(6.0, true), 1, 0.01);
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = |scale: f64| OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale };
    let input = |time: f64| egui::RawInput { time: Some(time), ..Default::default() };
    let paint = |time: f64, scale: f64| {
        frame_on(&ctx, input(time), |ui| marks.paint(ui.painter(), &at(scale), visible, [Color32::BLACK; 5], 1.0, &pictures)).shapes
    };
    let stroked = |time: f64, scale: f64| {
        let out = frame_on(&ctx, input(time), |ui| {
            marks.paint_some(ui.painter(), &at(scale), visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)
        });
        drawn_vertices(&ctx, out.shapes)
    };
    let kept = || {
        let ink = marks.ink.lock().unwrap();
        let shapes = ink.as_ref().map_or(&[][..], |ink| ink.meshes.as_slice());
        shapes.iter().filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None }).collect::<Vec<_>>()
    };
    let shares = |a: &[Arc<egui::Mesh>], b: &[Arc<egui::Mesh>]| a.iter().any(|a| b.iter().any(|b| Arc::ptr_eq(a, b)));

    paint(0.0, 10.0);
    let made = kept();
    assert!(!made.is_empty(), "the first frame keeps the lines");
    paint(1.0, 10.0);
    assert!(same_meshes(&kept(), &made), "a frame at rest makes none");

    // One step after a rest: its lines are made once, and kept.
    paint(2.0, 10.5);
    let stepped = kept();
    assert!(!stepped.is_empty() && !shares(&stepped, &made), "one step makes the lines once");
    paint(2.01, 10.5);
    assert!(same_meshes(&kept(), &stepped), "and the frame after it makes none");

    // Steps a frame apart: each strokes the marks, and none makes lines to keep.
    for (time, scale) in [(2.02, 11.0), (2.036, 11.5), (2.052, 12.0)] {
        let shown = paint(time, scale);
        assert!(kept().is_empty(), "at {scale}: no lines are made to keep while the zoom goes on");
        assert_eq!(drawn_vertices(&ctx, shown), stroked(time, scale), "at {scale}: what stroking every mark paints");
    }
    // The pointer moves before the zoom has rested: still stroked.
    let shown = paint(2.1, 12.0);
    assert!(kept().is_empty(), "the zoom has not rested yet");
    assert_eq!(drawn_vertices(&ctx, shown), stroked(2.1, 12.0));

    // Rested: the lines are made once, and are what stroking paints.
    let shown = paint(2.2, 12.0);
    let rested = kept();
    assert!(!rested.is_empty(), "the rested sheet keeps its lines");
    assert_eq!(drawn_vertices(&ctx, shown), stroked(2.2, 12.0), "what stroking every mark paints");
    paint(2.3, 12.0);
    assert!(same_meshes(&kept(), &rested), "and makes none again at rest");
}

/// Kept and stroked, a sheet with a shaded view paints the same shapes in the same order, whatever its
/// marks are (#38674): lines with open ends and a sharp corner, a dashed line, a line longer than one run
/// reaches and a fill, in the views under the picture and over it. No mark is left out of the kept ink.
#[test]
fn a_sheet_with_a_picture_keeps_every_kind_of_mark() {
    let line = |a: Vec2, b: Vec2, pattern: Option<Dashes>| Item::Stroke { path: vec![Seg2::Line { a, b }], closed: false, width_mm: 0.35, pattern };
    let drawn = |at: Vec2| {
        let corner = at + Vec2::new(6.0, 4.0);
        let bent = vec![Seg2::Line { a: at + Vec2::new(0.0, 4.0), b: corner }, Seg2::Line { a: corner, b: at + Vec2::new(6.0, 9.0) }];
        vec![
            line(at, at + Vec2::new(80.0, 0.0), None),
            line(at + Vec2::new(0.0, 2.0), at + Vec2::new(40.0, 2.0), Some(Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 })),
            Item::Stroke { path: bent, closed: false, width_mm: 0.5, pattern: None },
            Item::Fill { region: Region2 { outer: square(at + Vec2::new(8.0, 4.0), 3.0), holes: Vec::new() } },
        ]
    };
    let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(10.0, 10.0) };
    let picture = Item::Picture(solidcraft_engine::geom::paper::Picture { source: 7, rect, opacity: 1.0, clip: None });
    let groups = vec![
        Group { object: 1, kind: ObjectKind::View, items: drawn(Vec2::new(1.0, 1.0)) },
        Group { object: 2, kind: ObjectKind::View, items: vec![picture] },
        Group { object: 3, kind: ObjectKind::View, items: drawn(Vec2::new(2.0, 12.0)) },
    ];
    let scene = Arc::new(Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() });
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let marks = Marks::of(&scene, 1, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let stroked = frame_on(&ctx, egui::RawInput::default(), |ui| {
        marks.paint_some(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)
    });
    let stroked = drawn_vertices(&ctx, stroked.shapes);
    assert!(!stroked.is_empty());
    // The frame that makes the kept ink, and the one after it that only shows it.
    for frame in ["made", "kept"] {
        let shown =
            frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures)).shapes;
        let [under, over] = around_the_picture(&shown);
        assert!(!under.is_empty() && !over.is_empty(), "{frame}: lines under the picture and over it");
        let shown = drawn_vertices(&ctx, shown);
        assert_eq!(shown.len(), stroked.len(), "{frame}: as many vertices as stroking every mark paints");
        assert!(shown == stroked, "{frame}: the same shapes, in the same order");
    }
    let runs = marks.ink.lock().unwrap().as_ref().map_or(0, |ink| ink.runs.len());
    assert!(runs >= 4, "the long lines are runs of their own, on each side of the picture: {runs}");
}

/// Ink kept over a change of the sheet follows a picture that comes, stays or goes (#38674): a view that
/// turns shaded has the lines before it under its picture and those after it over it, though they were
/// kept together before; an edit after that makes only the lines on its side of the picture again.
#[test]
fn ink_kept_over_an_edit_is_cut_where_a_picture_comes() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let paint = |marks: &Marks| {
        let shapes =
            frame_on(&ctx, egui::RawInput::default(), |ui| marks.paint(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures)).shapes;
        let stroked = frame_on(&ctx, egui::RawInput::default(), |ui| {
            marks.paint_some(ui.painter(), &at, visible, [Color32::BLACK; 5], 1.0, &pictures, &[], None, false)
        });
        (around_the_picture(&shapes), drawn_vertices(&ctx, shapes), drawn_vertices(&ctx, stroked.shapes))
    };
    let runs = |marks: &Marks| marks.ink.lock().unwrap().as_ref().map(|ink| ink.runs.len());

    let plain = Marks::for_sheet(&views_around_a_picture(6.0, false), 1, 0.01, true, None);
    let ([all, none], ..) = paint(&plain);
    assert!(!all.is_empty() && none.is_empty(), "no picture yet");
    assert_eq!(runs(&plain), Some(1), "both squares are kept as one run");

    let shaded = Marks::for_sheet(&views_around_a_picture(6.0, true), 2, 0.01, true, Some(plain));
    let ([under, over], shown, stroked) = paint(&shaded);
    assert!(!under.is_empty() && !over.is_empty(), "the picture lies between them: {}, {}", under.len(), over.len());
    assert_eq!(shown, stroked, "what stroking every mark paints, in its order");
    assert_eq!(runs(&shaded), Some(2));

    let edited = Marks::for_sheet(&views_around_a_picture(7.0, true), 3, 0.01, true, Some(shaded));
    let ([same, new], shown, stroked) = paint(&edited);
    assert!(same_meshes(&under, &same), "the lines under the picture didn't change, and are the very same meshes");
    assert!(!new.is_empty() && !new.iter().any(|a| over.iter().any(|b| Arc::ptr_eq(a, b))), "the changed ones are made again");
    assert_eq!(shown, stroked, "and show the edit");

    let plain = Marks::for_sheet(&views_around_a_picture(7.0, false), 4, 0.01, true, Some(edited));
    let ([_, none], shown, stroked) = paint(&plain);
    assert!(none.is_empty(), "the picture is gone");
    assert_eq!(shown, stroked, "and every line is there");
}

/// A shaded view that is selected or dragged keeps its accent lines between frames too (#38674), its
/// picture in its place among them. Before, they were stroked again each frame.
#[test]
fn a_lit_or_dragged_shaded_view_keeps_its_lines_between_frames() {
    let ctx = egui::Context::default();
    let mut pictures = PictureTextures::default();
    pictures.sync(&ctx, &[hand_picture(7, 10, 10, true, None)], 2048);
    let marks = Marks::of(&views_around_a_picture(6.0, true), 1, 0.01);
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::new(0.0, 300.0), target: Vec2::ZERO, scale: 10.0 };
    let moved = OnScreen { target: Vec2::new(-5.0, 0.0), ..at };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let all = Only { owners: &[1, 2, 3], labels: &[] };
    let stroked = run(&|painter| marks.paint_some(painter, &at, visible, [Color32::RED; 5], 1.0, &pictures, &[], Some(all), false));
    let stroked = drawn_vertices(&ctx, stroked);

    let lit = |at: &OnScreen| run(&|painter| marks.paint_lit(painter, at, visible, 1.0, &pictures, &[], &[1, 2, 3], Color32::RED));
    let first = lit(&at);
    let [under, over] = around_the_picture(&first);
    assert!(!under.is_empty() && !over.is_empty(), "lit under the picture and over it");
    assert_eq!(drawn_vertices(&ctx, first), stroked, "the highlight is what stroking it paints");
    let kept = kept_lit(&marks);
    lit(&at);
    lit(&moved);
    assert!(!kept.is_empty() && same_meshes(&kept_lit(&marks), &kept), "the highlight is stroked once");

    let drag = |at: &OnScreen| run(&|painter| marks.paint_dragged(painter, at, visible, 1.0, &pictures, &[], &[1, 2, 3], &[], Color32::RED));
    let dragged = || {
        let ink = marks.dragged.lock().unwrap();
        let shapes = ink.as_ref().map_or(&[][..], |ink| ink.meshes.as_slice());
        shapes.iter().filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.clone()) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(drawn_vertices(&ctx, drag(&at)), stroked, "the drag is what stroking it paints");
    let kept = dragged();
    drag(&moved);
    assert!(!kept.is_empty() && same_meshes(&dragged(), &kept), "a drag by whole pixels moves the same meshes");
}

/// On the sheet page, a pointer moving over a sheet with a shaded view makes none of the sheet's lines
/// again (#38674).
#[test]
fn a_pointer_over_a_sheet_with_a_shaded_view_makes_no_line_again() {
    let (mut h, front) = plate_sheet();
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"visual_style": "shaded"}})).unwrap();
    settle(&mut h);
    assert!(!textured(&h.shapes).is_empty(), "the shaded view's picture shows");
    let (before, _) = still_ink(&h);
    let before = before.concat();
    assert!(!before.is_empty(), "the sheet's lines are kept");
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    for step in 1..6 {
        h.frame_with(vec![egui::Event::PointerMoved(paper.min + paper.size() * (step as f32 / 6.0))]);
        assert!(same_meshes(&still_ink(&h).0.concat(), &before), "step {step}: the very same meshes");
    }
    assert!(kept_ink_is_fresh(&h), "and they are what the sheet's marks give now");
}

/// How long making a sheet picture's textures takes on the window thread: 16 Mpx (the provider's
/// largest) and a view at 300 dpi on A3. Ignored: a measure, not a check (`cargo test -- --ignored`).
#[test]
#[ignore]
fn picture_upload_timing() {
    let ctx = egui::Context::default();
    // A desktop GPU's largest side, so the 16 Mpx picture is one texture, as `sync` is told.
    let _ = frame_on(&ctx, egui::RawInput { max_texture_side: Some(16_384), ..Default::default() }, |_| {});
    for (w, h) in [(4096u32, 4096u32), (1181, 945)] {
        let p = hand_picture(1, w, h, true, None);
        let start = std::time::Instant::now();
        let mut pictures = PictureTextures::default();
        pictures.sync(&ctx, std::slice::from_ref(&p), 16_384);
        println!("picture {w} x {h}: upload {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
        // Each frame after: the same answer again, and its meshes (one tile, then a circle clip).
        let start = std::time::Instant::now();
        for _ in 0..100 {
            pictures.sync(&ctx, std::slice::from_ref(&p), 16_384);
        }
        println!("  sync of the same answer: {:.2} us a frame", start.elapsed().as_secs_f64() * 1e4);
        let rect = Aabb2 { min: Vec2::ZERO, max: Vec2::new(f64::from(w), f64::from(h)) };
        let at = OnScreen { centre: Pos2::ZERO, target: Vec2::ZERO, scale: 0.1 };
        let u = pictures.get(1).unwrap();
        for clip in [None, Some(Clip::Circle { center: rect.center(), radius: f64::from(h) / 3.0 })] {
            let start = std::time::Instant::now();
            for _ in 0..100 {
                for tile in &u.tiles {
                    std::hint::black_box(tile_mesh(&at, &u.grid, tile, rect, clip.as_ref(), 1.0, 0.02));
                }
            }
            println!("  meshes, clip {clip:?}: {:.2} us a frame", start.elapsed().as_secs_f64() * 1e4);
        }
        let _ = frame_on(&ctx, egui::RawInput::default(), |_| {});
    }
}

/// A final synchronous sketch solve is painted in the frame that completes it, without another
/// pointer event or an extra layout pass to make the finished marks visible.
#[test]
fn a_single_sheet_sketch_is_painted_when_its_last_step_finishes() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let drawing = h.app.run("drawing.create", json!({})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.frames(2);
    let made = h.app.run("drawing.sketch.create", json!({"owner": drawing["sheets"][0]["id"]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[15, 25], [65, 25]], "infer": false})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let (doc, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    h.frame();
    let sheet = active_sheet(&h.app).unwrap();
    let current = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    assert!(current.stale_sketches.is_empty(), "the single sketch has finished");
    assert!(
        current
            .scene
            .groups
            .iter()
            .any(|group| { group.kind == ObjectKind::Sketch && json!(solidcraft_engine::doc::ids::encode(group.object)) == made["sketch"] })
    );
    let marks = h.app.drawing_workspace.page.marks.as_ref().unwrap();
    assert_eq!(marks.generation, current.generation, "the page painted the completed scene in this frame");
    assert!(marks.iter().any(|mark| matches!(mark, Mark::Line { points, .. }
        if points.as_slice() == [Vec2::new(15.0, 25.0), Vec2::new(65.0, 25.0)])));
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));
}

/// A view's state is in words beside it: one whose settings changed says it needs an update until it
/// is drawn again, and one with nothing to show says why.
#[test]
fn a_views_state_is_in_words() {
    let (mut h, front) = plate_sheet();
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"scale": "1:5"}})).unwrap();
    // The first frame after the edit: the view is drawn beside the window from now on.
    h.frame();
    assert!(crate::scenario::rect_of(&format!("sheet:view:{front}:state")).is_some(), "its words are beside it");
    let p = inspect_now(&h);
    let state = p["views"].as_array().unwrap().iter().find(|v| v["view"] == json!(front)).unwrap().clone();
    assert_eq!(state["out_of_date"], true, "{p}");
    assert_eq!(state["words"], json!(["Needs update"]), "{p}");
    assert_eq!(p["working"], true);
    settle(&mut h);
    let p = page(&mut h);
    assert!(p["views"].as_array().unwrap().iter().all(|v| v["out_of_date"] == false), "{p}");

    // A view with nothing to draw, or one that can't be drawn, says why, out of date or not.
    use solidcraft_engine::drawing_view::Unmeasured;
    let nothing = words(&Status::Placeholder(Unmeasured::NothingChosen), None, false);
    assert_eq!(nothing, [format!("Nothing to draw: {}", Unmeasured::NothingChosen)]);
    let failed = words(&Status::Failed("too many lines".into()), None, true);
    assert_eq!(failed, ["Can't draw this view: too many lines", "Needs update"]);
    assert!(words(&Status::Drawn, None, false).is_empty());
}

#[test]
fn perforation_omissions_are_localised_on_the_sheet() {
    use drawing_scene::ViewOmission;

    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("de");
    let limit = ViewOmission::PerforationLimit(10000);
    let warning = words(&Status::Drawn, Some(&limit), false);
    assert!(warning[0].contains("10000") && warning[0].contains("Blatt") && warning[0].contains("DXF"), "{warning:?}");
    let invalid = ViewOmission::Perforations("its perforation holes are left out: invalid path".into());
    assert!(words(&Status::Drawn, Some(&invalid), false)[0].contains("ungültig"));
}

/// The section is current even though two pins stayed whole. Its warning is painted
/// on screen, stays beside Needs update, and never replaces a drawing failure.
#[test]
fn uncut_section_warning_is_painted_beside_the_view_without_hiding_failures() {
    use solidcraft_engine::drawing_view::UncutBodies;
    // This test can be the first UI call in a fresh process.
    crate::i18n::install();
    let ctx = egui::Context::default();
    let bounds_mm = Aabb2 { min: Vec2::new(200.0, -150.0), max: Vec2::new(400.0, 50.0) };
    let objects = [SheetObject { object: 7, kind: ObjectKind::View, bounds_mm, boundary_mm: None }];
    let mut view = drawing_scene::ViewState {
        view: 7,
        status: Status::Drawn,
        stats: None,
        why: None,
        uncut_bodies: Some(Arc::new(UncutBodies { count: 2, names: "Pin ×2".into() })),
        cuts_nothing: false,
        label: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        records: None,
        left_out: None,
    };
    let paint = |state: &drawing_scene::ViewState, stale: &[u64]| {
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 180.0));
        let input = egui::RawInput { screen_rect: Some(canvas), ..Default::default() };
        let out = frame_on(&ctx, input, |ui| {
            let (_, labels) = view_states(ui.painter(), &OnScreen::for_test(), std::slice::from_ref(state), stale, &objects);
            for (rect, text, colour, id) in labels {
                say(ui.painter(), rect, text, colour, id);
            }
        });
        for shape in &out.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                let bounds = text.visual_bounding_rect();
                assert!(canvas.contains_rect(bounds), "the whole label must be visible: {bounds:?} in {canvas:?}");
            }
        }
        texts(&out.shapes).join(" ")
    };
    let current = paint(&view, &[]);
    let stale = paint(&view, &[7]);
    for label in [&current, &stale] {
        assert!(label.contains("Warning — parts shown uncut"), "{label}");
        assert!(label.contains("(2)"), "{label}");
        assert!(label.contains("Pin ×2"), "{label}");
    }
    assert!(!current.contains("Needs update"), "{current}");
    assert!(stale.contains("Needs update"), "{stale}");
    view.status = Status::Failed("too many lines".into());
    let failed = paint(&view, &[]);
    assert!(failed.contains("too many lines") && !failed.contains("Pin"), "{failed}");
    view.status = Status::Drawn;
    let long = "W".repeat(32);
    view.uncut_bodies = Some(Arc::new(UncutBodies { count: 1, names: long.clone() }));
    let wrapped = paint(&view, &[]);
    assert!(wrapped.contains("(1)") && wrapped.contains(&long), "{wrapped}");
    view.uncut_bodies = None;
    assert!(paint(&view, &[]).is_empty());
}

/// Without a drawing open the page shows the first-sheet start (#18159), and the control channel's
/// sheet page is empty; outside Drawing there is none either.
#[test]
fn no_drawing_open_shows_the_note() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.frames(2);
    assert_eq!(page(&mut h), Value::Null);
    assert!(h.widget("Set up your drawing").is_some());
    let (mut h, _) = plate_sheet();
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    h.frames(2);
    assert_eq!(page(&mut h), Value::Null);
}

/// A plate and a bolt as components, the bolt placed twice, on a drawing in the Drawing workspace,
/// drawn.
fn assembly_sheet() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    for (name, part) in [("Plate", "P-100"), ("Bolt", "B-200")] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.metadata.set", json!({"component": name, "part_number": part})).unwrap();
    }
    h.app.run("occurrence.copy", json!({"component": "Bolt", "translate": [0, 50, 0]})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    h
}

/// The open sheet's size in millimetres, as the page shows it.
fn sheet_size(h: &mut Harness) -> Vec2 {
    let shown = page(h);
    Vec2::new(number(&shown["size_mm"][0]), number(&shown["size_mm"][1]))
}

/// Where the open sheet's paper point `mm` is on screen, and one screen point in millimetres.
fn paper_point(h: &mut Harness, mm: Vec2) -> ([f32; 2], f64) {
    let size = sheet_size(h);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    (on_sheet(size, mm.x, mm.y), size.x / f64::from(paper.width()))
}

/// The open drawing's table `id`.
fn table_of(h: &Harness, id: u64) -> solidcraft_engine::doc::drawing::table::SheetTable {
    h.app.session.drawing("drawing.inspect").unwrap().tables.by_id(id).unwrap().clone()
}

/// A parts list added by command on the active sheet, its panel open: its id.
fn list_with_panel(h: &mut Harness) -> u64 {
    let sheet = solidcraft_engine::doc::ids::encode(active_sheet(&h.app).unwrap());
    let added = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"})).unwrap();
    let id = solidcraft_engine::doc::ids::decode(added["table"].as_str().unwrap()).unwrap();
    settle(h);
    crate::drawing_workspace::edit_object(&mut h.app, "parts_list", id);
    h.frames(4);
    id
}

/// Replaces the text of the panel field published as `handle` with `text`.
fn retype(h: &mut Harness, handle: &str, text: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
    h.frames(2);
}

/// Parts List places a list for the sheet's design where the sheet is clicked: its outline's top
/// left at the point, one undo step, and the panel then edits it.
#[test]
fn parts_list_tool_places_a_list_where_the_sheet_is_clicked() {
    use solidcraft_engine::doc::drawing::table::{Kind, Place};

    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    let size = Vec2::new(number(&page(&mut h)["size_mm"][0]), number(&page(&mut h)["size_mm"][1]));
    let (point, per_point) = paper_point(&mut h, Vec2::new(size.x * 0.3, size.y * 0.6));
    assert!(!crate::shell::covered(&h.app, pos2(point[0], point[1])), "the point is on the free sheet");
    let steps = h.app.session.undo.len();
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point})).unwrap();
    h.frames(4);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    assert_eq!(drawing.tables.len(), 1, "one list placed");
    let table = &drawing.tables[0];
    assert!(matches!(table.kind, Kind::PartsList(_)), "{table:?}");
    let Place::At([x, y]) = table.place else { panic!("a free place: {:?}", table.place) };
    assert!((x - size.x * 0.3).abs() <= per_point && (y - size.y * 0.6).abs() <= per_point, "at {x}, {y}");
    assert_eq!(h.app.session.undo.len(), steps + 1);
    assert!(crate::scenario::handle_at("drawing:parts_list:row_height").is_some(), "its panel edits it");
}

/// A right-click with the Parts List tool in hand puts the tool down and opens no menu, as it does
/// with the Note tool: the tool takes the sheet's clicks while it is in hand.
#[test]
fn parts_list_tool_is_put_down_by_a_right_click() {
    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    let size = Vec2::new(number(&page(&mut h)["size_mm"][0]), number(&page(&mut h)["size_mm"][1]));
    let (point, _) = paper_point(&mut h, Vec2::new(size.x * 0.3, size.y * 0.6));
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point, "button": "right"})).unwrap();
    h.frames(3);
    assert!(!crate::drawing_workspace::placing_parts_list(&h.app), "the tool is put down");
    assert_eq!(crate::context_menu::describe(&h.app)["open"], false, "and opens no menu");
    assert!(h.app.session.drawing("drawing.inspect").unwrap().tables.is_empty(), "and places no list");
}

/// A click near a corner of the drawing border anchors the list to that corner, so a change of
/// paper takes it along; its outline's corner is the border's.
#[test]
fn parts_list_tool_snaps_to_the_border_corner() {
    use solidcraft_engine::doc::drawing::table::{Corner, Place};

    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let sheet = drawing.sheets.iter().find(|sheet| Some(sheet.id) == active_sheet(&h.app)).unwrap().clone();
    let border = sheet.border.as_ref().unwrap().layout(&sheet.sheet).unwrap().drawing_border;
    let corners = [
        (Corner::TopLeft, Vec2::new(border.min.x, border.max.y), Vec2::new(1.0, -1.0)),
        (Corner::TopRight, border.max, Vec2::new(-1.0, -1.0)),
        (Corner::BottomLeft, border.min, Vec2::new(1.0, 1.0)),
        (Corner::BottomRight, Vec2::new(border.max.x, border.min.y), Vec2::new(-1.0, 1.0)),
    ];
    // A point two screen points inside a corner the panels and cards leave free.
    let (corner, at, point) = corners
        .into_iter()
        .find_map(|(corner, at, inward)| {
            let (_, per_point) = paper_point(&mut h, at);
            let (point, _) = paper_point(&mut h, at + inward * (2.0 * per_point));
            (!crate::shell::covered(&h.app, pos2(point[0], point[1]))).then_some((corner, at, point))
        })
        .unwrap();
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point})).unwrap();
    h.frames(4);
    let table = h.app.session.drawing("drawing.inspect").unwrap().tables[0].clone();
    assert_eq!(table.place, Place::Anchor { corner, offset_mm: [0.0, 0.0] });
    let inspected = h.app.run("drawing.table.inspect", json!({"table": solidcraft_engine::doc::ids::encode(table.id)})).unwrap();
    let outline: Vec<f64> = inspected["outline_mm"].as_array().unwrap().iter().map(number).collect();
    let (x, y) = match corner {
        Corner::TopLeft => (outline[0], outline[3]),
        Corner::TopRight => (outline[2], outline[3]),
        Corner::BottomLeft => (outline[0], outline[1]),
        Corner::BottomRight => (outline[2], outline[1]),
    };
    assert!((x - at.x).abs() < 1e-9 && (y - at.y).abs() < 1e-9, "{corner:?}: {outline:?} against {at:?}");
}

/// A sheet of the assembly with a table of `kind` (`drawing.table.add`'s word) placed free in the
/// middle of its drawing border: the harness, the table's id and the border.
fn table_in_the_middle(kind: &str) -> (Harness, String, solidcraft_engine::geom::Aabb2) {
    let mut h = assembly_sheet();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let sheet = drawing.sheets.iter().find(|sheet| Some(sheet.id) == active_sheet(&h.app)).unwrap().clone();
    let border = sheet.border.as_ref().unwrap().layout(&sheet.sheet).unwrap().drawing_border;
    let middle = [(border.min.x + border.max.x) * 0.5, (border.min.y + border.max.y) * 0.5];
    let set = json!({"place": {"at": middle}});
    let added = h.app.run("drawing.table.add", json!({"sheet": solidcraft_engine::doc::ids::encode(sheet.id), "kind": kind, "set": set})).unwrap();
    let table = added["table"].as_str().unwrap().to_string();
    settle(&mut h);
    (h, table, border)
}

/// The active sheet's title block on paper, as drawing it lays it out (none without one).
fn title_block_of(h: &Harness) -> Option<solidcraft_engine::geom::Aabb2> {
    let sheet = active_sheet(&h.app)?;
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let record = drawing.sheets.iter().find(|record| record.id == sheet).unwrap();
    drawing.sheet_title_block_layout(record).unwrap().map(|layout| layout.outline)
}

/// A table's outline on paper, `[left, bottom, right, top]` (`drawing.table.inspect`).
fn outline_of(h: &mut Harness, table: &str) -> Vec<f64> {
    let inspected = h.app.run("drawing.table.inspect", json!({"table": table})).unwrap();
    inspected["outline_mm"].as_array().unwrap().iter().map(number).collect()
}

/// Snapping adds no sheet rebuild: while a dragged table is held on the drawing border's line, the
/// pointer moving on inside the snap band moves nothing, so no command runs and the sheet's marks
/// keep their generation. The table moves there once, when the pointer first rests (a preview drag).
/// Let go there, it stays on the line, one undo step.
#[test]
fn a_table_held_on_a_border_line_rebuilds_nothing_while_the_pointer_moves() {
    let (mut h, table, border) = table_in_the_middle("parts_list");
    let before = outline_of(&mut h, &table);
    let grab = Vec2::new((before[0] + before[2]) * 0.5, (before[1] + before[3]) * 0.5);
    let (_, per_point) = paper_point(&mut h, grab);
    // The assembly sheet is not A3, so points go on screen by its own size.
    let size = sheet_size(&mut h);
    // Toward the border's left or right side, whichever the panels leave free, to 4 points short.
    let short = 4.0 * per_point;
    let (by, side, line) = [(border.min.x + short - before[0], 0, border.min.x), (border.max.x - short - before[2], 2, border.max.x)]
        .into_iter()
        .find(|(by, ..)| {
            let release = on_sheet(size, grab.x + by, grab.y);
            !crate::shell::covered(&h.app, pos2(release[0], release[1]))
        })
        .unwrap();
    let screen = |x: f64| {
        let [x, y] = on_sheet(size, x, grab.y);
        pos2(x, y)
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let undo = h.app.session.undo.len();
    h.frame_with(vec![egui::Event::PointerMoved(screen(grab.x))]);
    h.frame_with(vec![button(screen(grab.x), true)]);
    for i in 1..=8 {
        h.frame_with(vec![egui::Event::PointerMoved(screen(grab.x + by * f64::from(i) / 8.0))]);
    }
    // Moving on inside the band before it rests, the snap holds the way still, but the pointer moves:
    // a preview, so nothing moves yet.
    for nudge in [1.0, -1.0, 2.0] {
        h.frame_with(vec![egui::Event::PointerMoved(screen(grab.x + by + nudge * per_point))]);
    }
    assert_eq!(outline_of(&mut h, &table), before, "nothing moves while the pointer moves");
    assert_eq!(h.app.session.undo.len(), undo, "no command while the pointer moves");
    h.frame_with(vec![egui::Event::PointerMoved(screen(grab.x + by))]);
    // The pointer rests: the drag moves the table there, and the sheet is made again with it there.
    settle(&mut h);
    let held = outline_of(&mut h, &table);
    assert!((held[side] - line).abs() < 1e-9, "on the line: {held:?} against {line}");
    let generation = |h: &Harness| h.app.drawing_workspace.page.marks.as_ref().map(|marks| marks.generation);
    let kept = generation(&h);
    assert!(kept.is_some(), "the page has drawn its marks");
    // Up to 3 points either way: the side stays within the 12-point band of the line.
    for nudge in [1.0, 3.0, -2.0, -3.0, 2.0] {
        h.frame_with(vec![egui::Event::PointerMoved(screen(grab.x + by + nudge * per_point))]);
        assert_eq!(outline_of(&mut h, &table), held, "held on the line at {nudge} points");
        assert_eq!(generation(&h), kept, "no rebuild at {nudge} points");
    }
    h.frame_with(vec![button(screen(grab.x + by), false)]);
    h.frames(2);
    assert_eq!(outline_of(&mut h, &table), held, "let go on the line");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
}

/// A step of a table's snap does a fixed, small amount of work: the lines of a crowded sheet (its
/// drawing border, its title block and 48 tables) are gathered once, and every step of a sweep across
/// the sheet measures two distances per distinct target line (one per moved side), at most eight per box, wherever the table is, snapped or not; a line boxes share (the first row and column of tables on the border) is measured once. Work is
/// what the test holds, not wall time; the mean time a step is printed for the record (budget 0.05 ms).
#[test]
fn a_table_snap_step_measures_two_distances_per_target_line() {
    use solidcraft_engine::geom::Aabb2;

    let (mut h, table, border) = table_in_the_middle("parts_list");
    let title = title_block_of(&h);
    let o = outline_of(&mut h, &table);
    let moving = Aabb2 { min: Vec2::new(o[0], o[1]), max: Vec2::new(o[2], o[3]) };
    let tables = (0..48).map(|i| {
        let at = Vec2::new(border.min.x + f64::from(i % 8) * 45.0, border.min.y + f64::from(i / 8) * 40.0);
        Aabb2 { min: at, max: Vec2::new(at.x + 40.0, at.y + 20.0) }
    });
    assert!(title.is_some(), "the sheet has a title block");
    let targets: Vec<Aabb2> = [border].into_iter().chain(title).chain(tables).collect();
    let boxes = targets.len();
    let distinct = |side: fn(&Aabb2) -> [f64; 2]| {
        let mut lines: Vec<f64> = targets.iter().flat_map(side).collect();
        lines.sort_by(f64::total_cmp);
        lines.dedup();
        lines.len()
    };
    let work = 2 * (distinct(|b| [b.min.x, b.max.x]) + distinct(|b| [b.min.y, b.max.y]));
    assert!(work < 8 * boxes, "the tables on the border share its lines: {work} of {}", 8 * boxes);
    let lines = cad_geom::EdgeSnap::new(targets.iter().copied());
    let steps = 20_000;
    let (mut snapped, mut most) = (0, 0);
    let start = std::time::Instant::now();
    for i in 0..steps {
        let by = Vec2::new(f64::from(i % 400) - 200.0, f64::from(i % 300) - 150.0);
        let step = std::hint::black_box(lines.snap(std::hint::black_box(moving), by, 3.0));
        snapped += usize::from(step.lines.iter().any(Option::is_some));
        most = most.max(step.compared);
        assert_eq!(step.compared, work, "step {i}: the same work wherever the table is");
    }
    let per_step = start.elapsed().as_secs_f64() * 1000.0 / f64::from(steps);
    eprintln!("TABLE-SNAP per step {per_step:.6} ms, {most} distances, over {steps} steps ({snapped} snapped), {boxes} boxes");
    assert!(snapped > 0 && snapped < steps as usize, "the sweep snaps some steps and not others: {snapped}");
}

/// A dragged table snaps by the placing tool's rule: a parts list or a revision table dragged in the
/// middle of the sheet follows the pointer, and one let go a little short of a corner of the drawing
/// border lies in that corner, its two sides on the border's. One undo step for each drag.
#[test]
fn a_dragged_table_snaps_into_the_drawing_borders_corner() {
    for kind in ["parts_list", "revision"] {
        let (mut h, table, border) = table_in_the_middle(kind);
        // The assembly sheet is not A3, so points go on screen by its own size.
        let size = sheet_size(&mut h);
        let outline = |h: &mut Harness| outline_of(h, &table);
        let drag = |h: &mut Harness, grab: Vec2, by: Vec2| {
            let undo = h.app.session.undo.len();
            h.step(&json!({"drag": [on_sheet(size, grab.x, grab.y), on_sheet(size, grab.x + by.x, grab.y + by.y)], "steps": 6})).unwrap();
            h.frames(2);
            assert_eq!(h.app.session.undo.len(), undo + 1, "{kind}: one undo step for the drag");
        };
        let before = outline(&mut h);
        let grab = Vec2::new((before[0] + before[2]) * 0.5, (before[1] + before[3]) * 0.5);
        let (_, per_point) = paper_point(&mut h, grab);

        let by = Vec2::new(7.25, -5.5);
        drag(&mut h, grab, by);
        let followed = outline(&mut h);
        assert!((followed[0] - (before[0] + by.x)).abs() < per_point && (followed[3] - (before[3] + by.y)).abs() < per_point, "{kind}: {followed:?}");

        // Let go a third of the snap band short of a corner the panels leave free.
        let short = 4.0 * per_point;
        let grab = grab + by;
        let corners = [
            ([border.min.x + short - followed[0], border.max.y - short - followed[3]], [0, 3], [border.min.x, border.max.y]),
            ([border.max.x - short - followed[2], border.max.y - short - followed[3]], [2, 3], [border.max.x, border.max.y]),
            ([border.min.x + short - followed[0], border.min.y + short - followed[1]], [0, 1], [border.min.x, border.min.y]),
            ([border.max.x - short - followed[2], border.min.y + short - followed[1]], [2, 1], [border.max.x, border.min.y]),
        ];
        let (by, sides, at) = corners
            .into_iter()
            .map(|(by, sides, at)| (Vec2::new(by[0], by[1]), sides, at))
            .find(|(by, ..)| {
                let release = on_sheet(size, grab.x + by.x, grab.y + by.y);
                !crate::shell::covered(&h.app, pos2(release[0], release[1]))
            })
            .unwrap();
        drag(&mut h, grab, by);
        let snapped = outline(&mut h);
        let [x, y] = sides;
        assert!((snapped[x] - at[0]).abs() < 1e-9 && (snapped[y] - at[1]).abs() < 1e-9, "{kind}: {snapped:?} into {at:?}");
    }
}

/// The revision table the ribbon's Revision Table puts on the sheet in one click, anchored in a corner
/// of the drawing border, still drags with the sheet's drag: halfway to the border's middle it follows
/// the pointer in one undo step, still anchored to that corner by the way it moved (so it goes along
/// when the paper changes), and one undo puts it back in its corner.
#[test]
fn the_ribbons_revision_table_drags_off_its_corner() {
    use solidcraft_engine::doc::drawing::table::Place;

    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.revision_table"));
    settle(&mut h);
    let place = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().tables[0].place;
    let anchored = place(&h);
    let Place::Anchor { corner, offset_mm: at_first } = anchored else { panic!("one click anchors it: {anchored:?}") };
    let table = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().tables[0].id);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let sheet = drawing.sheets.iter().find(|sheet| Some(sheet.id) == active_sheet(&h.app)).unwrap().clone();
    let border = sheet.border.as_ref().unwrap().layout(&sheet.sheet).unwrap().drawing_border;
    let before = outline_of(&mut h, &table);
    let grab = Vec2::new((before[0] + before[2]) * 0.5, (before[1] + before[3]) * 0.5);
    let by = ((border.min + border.max) * 0.5 - grab) * 0.5;
    let (_, per_point) = paper_point(&mut h, grab);
    let size = sheet_size(&mut h);
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_sheet(size, grab.x, grab.y), on_sheet(size, grab.x + by.x, grab.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    let moved = outline_of(&mut h, &table);
    assert!((moved[0] - (before[0] + by.x)).abs() < per_point && (moved[3] - (before[3] + by.y)).abs() < per_point, "{moved:?}");
    let Place::Anchor { corner: still, offset_mm } = place(&h) else { panic!("it keeps its anchor: {:?}", place(&h)) };
    assert_eq!(still, corner, "the same corner");
    let way = [offset_mm[0] - at_first[0], offset_mm[1] - at_first[1]];
    assert!((way[0] - by.x).abs() < per_point && (way[1] - by.y).abs() < per_point, "moved off its corner by {way:?}, dragged {by:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(place(&h), anchored, "one undo puts it back in its corner");
}
/// A table dragged to a little above the title block lies on the block's top edge, as one let go
/// near the border does: the block is a snap target although the sheet draws it with its border.
#[test]
fn a_dragged_table_snaps_onto_the_title_blocks_top() {
    let (mut h, table, _) = table_in_the_middle("parts_list");
    let size = sheet_size(&mut h);
    let block = title_block_of(&h).expect("the sheet has a title block");
    let before = outline_of(&mut h, &table);
    let grab = Vec2::new((before[0] + before[2]) * 0.5, (before[1] + before[3]) * 0.5);
    let (_, per_point) = paper_point(&mut h, grab);
    // The table's left 20 mm in from the block's, well off its sides, and its bottom 4 points above
    // the block's top: a third of the snap band.
    let by = Vec2::new(block.min.x + 20.0 - before[0], block.max.y + 4.0 * per_point - before[1]);
    let release = on_sheet(size, grab.x + by.x, grab.y + by.y);
    assert!(!crate::shell::covered(&h.app, pos2(release[0], release[1])), "the drop point is on the open sheet");
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_sheet(size, grab.x, grab.y), release], "steps": 6})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    let dropped = outline_of(&mut h, &table);
    assert!((dropped[1] - block.max.y).abs() < 1e-9, "on the block's top: {dropped:?} against {block:?}");
    assert!((dropped[0] - (before[0] + by.x)).abs() < per_point, "its left follows the pointer: {dropped:?}");
}

/// A parts list placed a little above the title block lies on the block's top edge, as a dragged one
/// does: placing snaps the outline of the list to come by the drag's own lines (#32740).
#[test]
fn placing_a_parts_list_snaps_onto_the_title_blocks_top() {
    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    let size = sheet_size(&mut h);
    let block = title_block_of(&h).expect("the sheet has a title block");
    let middle = (block.min.x + block.max.x) * 0.5;
    let (_, per_point) = paper_point(&mut h, Vec2::new(middle, block.max.y));
    // In the sheet's lower right the list hangs from the pointer by its lower right; its bottom 4 points
    // above the block's top is a third of the snap band.
    let point = on_sheet(size, middle, block.max.y + 4.0 * per_point);
    assert!(!crate::shell::covered(&h.app, pos2(point[0], point[1])), "the point is on the open sheet");
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point})).unwrap();
    h.frames(4);
    let id = h.app.session.drawing("drawing.inspect").unwrap().tables[0].id;
    let placed = outline_of(&mut h, &solidcraft_engine::doc::ids::encode(id));
    assert!((placed[1] - block.max.y).abs() < 1e-9, "on the block's top: {placed:?} against {block:?}");
    assert!((placed[2] - middle).abs() < per_point, "its right at the pointer: {placed:?}");
}

/// On a sheet whose zones move the drawing border in (an explicit ASME standard, #26830), a table
/// snaps to the border and the title block as drawn, not as saved: by the lines placing and dragging
/// share, and placed by the tool (#32740).
#[test]
fn tables_snap_to_an_asme_sheets_border_and_title_block_as_drawn() {
    let mut h = assembly_sheet();
    h.app.run("drawing.gdt.standard", json!({"standard": "asme"})).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    let sheet = drawing.sheets.iter().find(|sheet| Some(sheet.id) == active_sheet(&h.app)).unwrap().clone();
    let border = drawing.sheet_drawing_space(&sheet).unwrap();
    let block = title_block_of(&h).expect("the sheet has a title block");
    assert_ne!(border, sheet.drawing_space().unwrap(), "the ASME zones move the drawing border in");
    assert_ne!(Some(block), sheet.title_block_outline().unwrap(), "and the title block with it");

    // A small table 1 mm inside the drawn border's top left corner.
    let corner = Vec2::new(border.min.x, border.max.y);
    let table = solidcraft_engine::geom::Aabb2 { min: corner + Vec2::new(1.0, -11.0), max: corner + Vec2::new(21.0, -1.0) };
    let snap = table_snap_lines(&drawing, sheet.id, &[], None).snap(table, Vec2::ZERO, 2.0);
    assert_eq!(snap.lines, [Some(corner.x), Some(corner.y)], "the border's lines as drawn");

    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    let size = sheet_size(&mut h);
    let middle = (block.min.x + block.max.x) * 0.5;
    let (_, per_point) = paper_point(&mut h, Vec2::new(middle, block.max.y));
    let point = on_sheet(size, middle, block.max.y + 4.0 * per_point);
    assert!(!crate::shell::covered(&h.app, pos2(point[0], point[1])), "the point is on the open sheet");
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point})).unwrap();
    h.frames(4);
    let id = h.app.session.drawing("drawing.inspect").unwrap().tables[0].id;
    let placed = outline_of(&mut h, &solidcraft_engine::doc::ids::encode(id));
    assert!((placed[1] - block.max.y).abs() < 1e-9, "on the drawn block's top: {placed:?} against {block:?}");
}

/// Placing a table works out its size and the lines it snaps to once, when the tool starts on the
/// sheet, never on a pointer move; starting the tool again works them out again (#32740).
#[test]
fn placing_a_table_works_out_its_snap_lines_once() {
    use crate::drawing_workspace::table_place::MADE;

    let mut h = assembly_sheet();
    MADE.with(|made| made.set(0));
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    let size = sheet_size(&mut h);
    for step in 0..12 {
        h.step(&json!({"move": on_sheet(size, size.x * (0.3 + 0.01 * f64::from(step)), size.y * 0.6)})).unwrap();
    }
    assert_eq!(MADE.with(std::cell::Cell::get), 1, "once for the sheet, whatever the pointer does");
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.step(&json!({"move": on_sheet(size, size.x * 0.3, size.y * 0.6)})).unwrap();
    assert_eq!(MADE.with(std::cell::Cell::get), 2, "and again when the tool starts again");
    // A change to the design under the tool: the lines are the sheet's as it is now.
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "N"})).unwrap();
    for _ in 0..3 {
        h.step(&json!({"move": on_sheet(size, size.x * 0.32, size.y * 0.6)})).unwrap();
    }
    assert_eq!(MADE.with(std::cell::Cell::get), 3, "and once more for the changed design");

    // A table the drawing refuses is asked about once, not on every frame.
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    for _ in 0..3 {
        crate::drawing_workspace::table_place::prepare(&mut h.app, &drawing, &[], u64::MAX);
    }
    assert_eq!(MADE.with(std::cell::Cell::get), 4, "a refusal is kept");
}

/// A table near a line can still be placed off it: dragged a little and back it stays where it was,
/// with no undo step, and with the suppress-snap keys held (Alt) it goes where the pointer puts it (#32740).
#[test]
fn a_table_near_a_line_stays_off_it_when_dragged_back_or_with_the_snap_keys_held() {
    let (mut h, table, border) = table_in_the_middle("parts_list");
    let size = sheet_size(&mut h);
    let first = outline_of(&mut h, &table);
    let (_, per_point) = paper_point(&mut h, Vec2::new(first[0], first[3]));
    // The table's left side 4 points inside the border's: a third of the snap band.
    let near = border.min.x + 4.0 * per_point;
    let set = json!({"place": {"at": [near, first[3]]}});
    h.app.run("drawing.table.edit", json!({"table": table, "set": set})).unwrap();
    settle(&mut h);
    let before = outline_of(&mut h, &table);
    assert!((before[0] - near).abs() < 1e-9, "placed off the line: {before:?}");
    let [x, y] = on_sheet(size, (before[0] + before[2]) * 0.5, (before[1] + before[3]) * 0.5);
    assert!(!crate::shell::covered(&h.app, pos2(x, y)), "the table is on the open sheet");

    let undo = h.app.session.undo.len();
    drag_in_frames(&mut h, pos2(x, y), vec2(30.0, 0.0), 6);
    h.frame_with(vec![egui::Event::PointerMoved(pos2(x, y))]);
    release(&mut h, pos2(x, y));
    settle(&mut h);
    assert_eq!(outline_of(&mut h, &table), before, "dragged back, it is where it was");
    assert_eq!(h.app.session.undo.len(), undo, "and nothing was sent");

    h.step(&json!({"drag": [[x, y], [x, y - 20.0]], "steps": 6, "alt": true})).unwrap();
    settle(&mut h);
    let moved = outline_of(&mut h, &table);
    assert!((moved[0] - near).abs() < 1e-6, "Alt: its left stays off the line: {moved:?}");
    assert!((moved[3] - (before[3] + 20.0 * per_point)).abs() < per_point, "and it follows the pointer: {moved:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// The panel's heading, row height, shown columns and widths go in with one Apply, as one undo step;
/// the column only its editor reads stays. OK with nothing changed and Cancel add no step. An undo
/// while the panel is open is what the panel then shows.
#[test]
fn parts_list_panel_applies_its_fields_in_one_step() {
    use solidcraft_engine::geom::table::{BALLOONED, Heading};

    let mut h = assembly_sheet();
    // Tall enough to show the whole card: the cell padding is its last section.
    h.call("ui.resize", json!({"width": 1400, "height": 1200}));
    let id = list_with_panel(&mut h);
    let before = table_of(&h, id);
    h.step(&json!({"click": {"handle": "drawing:parts_list:heading:bottom"}})).unwrap();
    retype(&mut h, "drawing:parts_list:row_height", "9");
    retype(&mut h, "drawing:parts_list:padding_horizontal", "2.5");
    retype(&mut h, "drawing:parts_list:padding_vertical", "0");
    h.step(&json!({"click": {"handle": "drawing:parts_list:column:mass:shown"}})).unwrap();
    retype(&mut h, "drawing:parts_list:column:name:width", "40");
    let steps = h.app.session.undo.len();
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), steps + 1, "one step");
    let after = table_of(&h, id);
    assert_eq!((after.table.heading, after.table.row_height_mm), (Heading::Bottom, 9.0));
    assert_eq!((after.table.padding_horizontal_mm, after.table.padding_vertical_mm), (2.5, 0.0));
    let column = |name: &str| after.table.columns.iter().find(|c| c.name == name).unwrap().clone();
    assert!(!column("mass").printed && column("name").width_mm == Some(40.0));
    assert_eq!(after.table.columns.len(), before.table.columns.len());
    assert!(!column(BALLOONED).printed, "the editor's column stays, unprinted");
    assert_eq!((&after.place, &after.kind), (&before.place, &before.kind), "the rest stays");

    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), steps + 1, "nothing new, no step");
    assert!(crate::scenario::handle_at("drawing:parts_list:row_height").is_none(), "OK closes the panel");

    crate::drawing_workspace::edit_object(&mut h.app, "parts_list", id);
    h.frames(4);
    retype(&mut h, "drawing:parts_list:row_height", "12");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(3);
    assert_eq!(table_of(&h, id).table.row_height_mm, 9.0, "Cancel keeps the list as it was");

    crate::drawing_workspace::edit_object(&mut h.app, "parts_list", id);
    h.frames(4);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(table_of(&h, id), before, "the undo puts the list back");
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames(3);
    assert_eq!(table_of(&h, id), before, "the panel shows the list as the undo left it");
}

/// An undo that takes the list away forgets the fields typed for it: a redo brings the list back
/// as saved, and Apply then changes nothing.
#[test]
fn parts_list_panel_forgets_its_fields_when_an_undo_takes_the_list_away() {
    let mut h = assembly_sheet();
    let id = list_with_panel(&mut h);
    let before = table_of(&h, id);
    retype(&mut h, "drawing:parts_list:row_height", "12");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert!(h.app.session.drawing("drawing.inspect").unwrap().tables.by_id(id).is_none(), "the undo takes the list away");
    h.app.run("edit.redo", json!({})).unwrap();
    h.frames(3);
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames(3);
    assert_eq!(table_of(&h, id), before, "the redone list keeps its saved row height");
}

/// The panel's Press-in hardware box changes the list at once, as its own undo step, as it did
/// before the panel had fields: a new list has the hardware rows, and unticking the box takes
/// them out. Cancel doesn't bring them back, and a typed field waiting for Apply is kept.
#[test]
fn parts_list_panel_press_in_hardware_box_changes_the_list_at_once() {
    use solidcraft_engine::doc::drawing::table::Kind;

    let hardware = |h: &Harness, id| matches!(table_of(h, id).kind, Kind::PartsList(list) if list.hardware);
    let mut h = assembly_sheet();
    let id = list_with_panel(&mut h);
    assert!(hardware(&h, id), "a new list has the hardware rows");
    retype(&mut h, "drawing:parts_list:row_height", "9");
    let steps = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": "drawing:parts_list:press_in_hardware"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), steps + 1, "one step");
    assert!(!hardware(&h, id), "the tick takes the rows out");
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames(3);
    assert_eq!(table_of(&h, id).table.row_height_mm, 9.0, "the typed row height waited for Apply");
    h.step(&json!({"click": {"handle": "drawing:parts_list:press_in_hardware"}})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(3);
    assert!(hardware(&h, id), "Cancel keeps the tick");
}

/// The card's Renumber numbers its list again, as the list's own menu does: the gaps close, in one
/// undo step, and the card stays open (#3874).
#[test]
fn parts_list_panel_renumber_closes_the_gaps_in_one_step() {
    let mut h = assembly_sheet();
    let id = list_with_panel(&mut h);
    h.app.session.model_focus = true;
    h.app.run("assembly.bom.item.set", json!({"levels": "flat", "row": "2", "item": 7})).unwrap();
    h.app.session.model_focus = false;
    h.frames(3);
    let items = |h: &mut Harness| -> Vec<Value> {
        let bom = h.app.run("assembly.bom", json!({"levels": "flat"})).unwrap();
        bom["rows"].as_array().unwrap().iter().map(|row| row["item"].clone()).collect()
    };
    assert_eq!(items(&mut h), [json!(1), json!(7)], "a gap to close");
    let steps = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": "drawing:parts_list:renumber"}})).unwrap();
    h.frames(3);
    assert_eq!(items(&mut h), [json!(1), json!(2)], "numbered again with no gap");
    assert_eq!(h.app.session.undo.len(), steps + 1, "in one undo step");
    assert!(table_of(&h, id).id == id && crate::scenario::handle_at("drawing:parts_list:row_height").is_some(), "the card stays open");
}

/// A row height or width that isn't a size the list can have, or no column shown, is refused
/// before anything is sent: the list and the undo steps stay as they were.
#[test]
fn parts_list_panel_refuses_hostile_values_without_a_step() {
    let mut h = assembly_sheet();
    // Tall enough to show the whole card: the cell padding is its last section.
    h.call("ui.resize", json!({"width": 1400, "height": 1200}));
    let id = list_with_panel(&mut h);
    let before = table_of(&h, id);
    let steps = h.app.session.undo.len();
    let unchanged = |h: &mut Harness, what: &str| {
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(2);
        assert_eq!((table_of(h, id), h.app.session.undo.len()), (before.clone(), steps), "{what}");
    };
    for bad in ["0", "-7", "NaN", "inf", "1e400", "abc", "1001", "9".repeat(400).as_str()] {
        retype(&mut h, "drawing:parts_list:row_height", bad);
        unchanged(&mut h, bad);
    }
    retype(&mut h, "drawing:parts_list:row_height", "7");
    for field in ["drawing:parts_list:padding_horizontal", "drawing:parts_list:padding_vertical"] {
        for bad in ["-1", "101", "NaN", "", "abc"] {
            retype(&mut h, field, bad);
            unchanged(&mut h, bad);
        }
        retype(&mut h, field, "1");
    }
    for bad in ["1", "-40", "NaN", "6000"] {
        retype(&mut h, "drawing:parts_list:column:name:width", bad);
        unchanged(&mut h, bad);
    }
    retype(&mut h, "drawing:parts_list:column:name:width", "");
    for column in before.table.columns.iter().filter(|c| c.printed) {
        h.step(&json!({"click": {"handle": format!("drawing:parts_list:column:{}:shown", column.name)}})).unwrap();
    }
    h.frames(2);
    unchanged(&mut h, "no column shown");
}

/// A double-click on a placed list opens its tool card again, with live fields, and not the docked
/// drawing panel; Esc closes the card and changes nothing.
#[test]
fn a_double_click_opens_the_parts_list_tool_card() {
    let mut h = assembly_sheet();
    let sheet = solidcraft_engine::doc::ids::encode(active_sheet(&h.app).unwrap());
    // In the middle of the sheet, where no panel or card can cover it.
    let size = Vec2::new(number(&page(&mut h)["size_mm"][0]), number(&page(&mut h)["size_mm"][1]));
    let set = json!({"place": {"at": [size.x / 2.0, size.y / 2.0]}});
    let added = h.app.run("drawing.table.add", json!({"sheet": sheet, "kind": "parts_list", "set": set})).unwrap();
    settle(&mut h);
    let inspected = h.app.run("drawing.table.inspect", json!({"table": added["table"]})).unwrap();
    let outline: Vec<f64> = inspected["outline_mm"].as_array().unwrap().iter().map(number).collect();
    let (point, _) = paper_point(&mut h, Vec2::new((outline[0] + outline[2]) / 2.0, (outline[1] + outline[3]) / 2.0));
    assert!(!crate::shell::covered(&h.app, pos2(point[0], point[1])), "the list is on the free sheet: {outline:?}");
    h.step(&json!({"move": point})).unwrap();
    h.step(&json!({"click": point, "double": true})).unwrap();
    h.frames(4);
    assert!(crate::scenario::handle_at("drawing:parts_list:row_height").is_some(), "the card's fields are live");
    assert!(crate::scenario::rect_of("dialog:card").is_some(), "a tool card");
    assert!(!crate::drawing_workspace::inspector_visible(&h.app), "not the docked panel");
    let (steps, before) = (h.app.session.undo.len(), h.app.session.drawing("drawing.inspect").unwrap().clone());
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("drawing:parts_list:row_height").is_none(), "Esc closes the card");
    assert_eq!((h.app.session.undo.len(), h.app.session.drawing("drawing.inspect").unwrap()), (steps, &before), "and changes nothing");
}

/// Parts List is a tool: while it waits for a click on the sheet, it shows a tool card (its name
/// and icon at the top, Finish at the bottom), not the docked drawing panel. Finish puts it down.
#[test]
fn parts_list_tool_shows_a_tool_card_while_placing() {
    let mut h = assembly_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.parts_list"));
    h.frames(4);
    assert!(crate::scenario::rect_of("dialog:card").is_some(), "a tool card");
    assert!(!crate::drawing_workspace::inspector_visible(&h.app), "not the docked panel");
    h.step(&json!({"widget": "Finish"})).unwrap();
    h.frames(3);
    assert!(!crate::drawing_workspace::placing_parts_list(&h.app), "Finish puts the tool down");
    assert!(crate::scenario::rect_of("dialog:card").is_none(), "and the card goes");
}

#[test]
fn offscreen_arrow_tracks_the_edge_and_hides_when_paper_is_visible() {
    let area = Rect::from_min_max(pos2(50.0, 20.0), pos2(250.0, 220.0));
    let sheet_at = |x, y| Rect::from_center_size(pos2(x, y), vec2(30.0, 40.0));
    let (centre, direction) = offscreen_arrow(area, sheet_at(350.0, 120.0), 20.0).unwrap();
    assert_eq!(centre, pos2(230.0, 120.0));
    assert_eq!(direction, vec2(1.0, 0.0));

    let (lower, lower_direction) = offscreen_arrow(area, sheet_at(350.0, 200.0), 20.0).unwrap();
    assert_eq!(lower.x, centre.x);
    assert!(lower.y > centre.y);
    assert!(lower_direction.x > 0.0 && lower_direction.y > 0.0);

    let (above, up) = offscreen_arrow(area, sheet_at(150.0, -60.0), 20.0).unwrap();
    assert_eq!(above, pos2(150.0, 40.0));
    assert_eq!(up, vec2(0.0, -1.0));

    assert!(offscreen_arrow(area, sheet_at(260.0, 120.0), 20.0).is_none());
    assert!(offscreen_arrow(area, sheet_at(350.0, 120.0), 110.0).is_none());
}

/// Every path's points in `shapes`, in paint order: a stroked line or outline.
fn paths(shapes: &[egui::epaint::ClippedShape]) -> Vec<Vec<Pos2>> {
    fn walk(shape: &egui::Shape, out: &mut Vec<Vec<Pos2>>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Path(path) => out.push(path.points.clone()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

/// A drag shows a view where it goes with its own lines, but a detail view's callout on the parent (its
/// outline and letter) stays: the preview of the moving view leaves it out, while lighting the same
/// view for a hover still draws it (#20981).
#[test]
fn a_drags_preview_leaves_a_details_callout_where_it_is() {
    let line =
        Item::Stroke { path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }], closed: false, width_mm: 0.35, pattern: None };
    let ring = Item::Stroke {
        path: vec![Seg2::Arc { center: Vec2::new(50.0, 50.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }],
        closed: true,
        width_mm: 0.18,
        pattern: None,
    };
    let groups =
        vec![Group { object: 2, kind: ObjectKind::View, items: vec![line] }, Group { object: 2, kind: ObjectKind::ViewLabel, items: vec![ring] }];
    let scene = Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() };
    let marks = Marks::of(&scene, 1, 0.01);
    assert!(marks.error.is_none(), "{:?}", marks.error);
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    // The preview's camera: the view 30 mm to the right, as the drag's offset shifts the paper.
    let shifted = OnScreen { centre: Pos2::ZERO, target: Vec2::new(-30.0, 0.0), scale: 10.0 };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let moving = run(&|painter| marks.paint_moving(painter, &shifted, visible, 1.0, &pictures, &[], &[2], Color32::RED));
    let drawn = paths(&moving);
    assert_eq!(drawn.len(), 1, "only the view's own line moves, not the callout: {drawn:?}");
    assert!(drawn[0].iter().all(|p| p.y.abs() < 1e-3), "it is the view's line: {drawn:?}");
    let lit = run(&|painter| marks.paint_lit(painter, &shifted, visible, 1.0, &pictures, &[], &[2], Color32::RED));
    assert_eq!(paths(&lit).len(), 2, "a lit detail still shows its callout");
}

/// Every rectangle's corners in `shapes`, in paint order.
fn rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
    fn walk(shape: &egui::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Rect(r) => out.push(r.rect),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

/// A selected, hovered or dragged object with no marks of its own, such as a view that can't be
/// drawn, shows its box in the accent colour instead, where it is or where the drag takes it
/// (#25425). An object with marks shows only them. An object whose group is there but empty, as a
/// view that drew nothing has, counts as having no marks: its group alone doesn't hide its box.
#[test]
fn a_lit_object_with_no_marks_shows_its_box() {
    let line =
        Item::Stroke { path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }], closed: false, width_mm: 0.35, pattern: None };
    let groups = vec![Group { object: 2, kind: ObjectKind::View, items: vec![line] }, Group { object: 5, kind: ObjectKind::View, items: Vec::new() }];
    let scene = Scene { size_mm: Vec2::new(100.0, 100.0), groups, fonts: Vec::new(), clips: Vec::new() };
    let marks = Marks::of(&scene, 1, 0.01);
    let boxed = |object: u64, min: Vec2, max: Vec2| drawing_scene::SheetObject {
        object,
        kind: ObjectKind::View,
        bounds_mm: Aabb2 { min, max },
        boundary_mm: Some(Aabb2 { min, max }),
    };
    let objects = [boxed(2, Vec2::new(0.0, -1.0), Vec2::new(10.0, 1.0)), boxed(5, Vec2::new(20.0, 20.0), Vec2::new(40.0, 30.0))];
    let ctx = egui::Context::default();
    let pictures = PictureTextures::default();
    let visible = Aabb2 { min: Vec2::new(-1e3, -1e3), max: Vec2::new(1e3, 1e3) };
    let at = OnScreen { centre: Pos2::ZERO, target: Vec2::ZERO, scale: 10.0 };
    let shifted = OnScreen { target: Vec2::new(-30.0, 0.0), ..at };
    let run = |paint: &dyn Fn(&egui::Painter)| frame_on(&ctx, egui::RawInput::default(), |ui| paint(ui.painter())).shapes;
    let near = |a: &[Rect], b: &[Rect]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.min - b.min).length() < 1e-3 && (a.max - b.max).length() < 1e-3)
    };
    let box5 = |at: &OnScreen| at.rect(&objects[1].bounds_mm);
    let lit = run(&|painter| marks.paint_lit(painter, &at, visible, 1.0, &pictures, &objects, &[2, 5], Color32::RED));
    assert!(near(&rects(&lit), &[box5(&at)]), "only the unmarked view's box: {:?}", rects(&lit));
    assert_eq!(paths(&lit).len(), 1, "and the marked view's line");
    let moving = run(&|painter| marks.paint_moving(painter, &shifted, visible, 1.0, &pictures, &objects, &[5], Color32::RED));
    assert!(near(&rects(&moving), &[box5(&shifted)]), "where the drag takes it: {:?}", rects(&moving));
    let marked = run(&|painter| marks.paint_lit(painter, &at, visible, 1.0, &pictures, &objects, &[2], Color32::RED));
    assert!(rects(&marked).is_empty(), "no box round a view with lines");
}

/// A selected view that can't be drawn shows its accent box on top of its red crossed box
/// (#25425): the lit pass paints after the views' state boxes, so the last box painted where it is
/// is in the accent colour, not hidden under the red one. Its words are written after both, so a
/// lit label doesn't cover them.
#[test]
fn a_selected_view_that_cant_be_drawn_shows_its_accent_box_over_its_state() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap();
    let front = front["view"].as_str().unwrap().to_owned();
    let line = json!({"kind": "full", "points": [[50, -10], [50, 30]], "arrows": "left"});
    let section = h.app.run("drawing.view.section", json!({"parent": front, "line": line})).unwrap();
    // A file can hold an aligned section, which cannot yet be drawn. A full section
    // now follows its parent's shading without failing.
    use solidcraft_engine::doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
    use solidcraft_engine::doc::drawing::view::ViewKind;
    let object = solidcraft_engine::doc::ids::decode(section["view"].as_str().unwrap()).unwrap();
    h.app
        .session
        .edit_drawing("drawing.view.edit", |d| {
            let points = vec![Vec2::new(50.0, -10.0), Vec2::new(50.0, 10.0), Vec2::new(70.0, 30.0)];
            let v = d.views.iter_mut().find(|v| v.id == object).unwrap();
            let ViewKind::Section { line, .. } = &mut std::sync::Arc::make_mut(v).kind else { panic!("expected a section") };
            *line = CuttingLine::new(SectionKind::Aligned, points, ArrowSide::Left).unwrap();
            Ok(())
        })
        .unwrap();
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"visual_style": "shaded"}})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.run("select.set", json!({"items": [Sel::Drawing { drawing, object }]})).unwrap();
    h.frames(2);
    let t = Tokens::get();
    // Every rectangle in paint order: its corners, its stroke's colour, and its fill.
    let mut boxes = Vec::new();
    fn walk(shape: &egui::Shape, out: &mut Vec<(Rect, Color32, Color32)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Rect(r) => out.push((r.rect, if r.stroke.width > 0.0 { r.stroke.color } else { Color32::TRANSPARENT }, r.fill)),
            _ => {}
        }
    }
    h.shapes.iter().for_each(|s| walk(&s.shape, &mut boxes));
    let red = boxes.iter().find(|(_, stroke, _)| *stroke == t.error).map(|(rect, ..)| *rect).expect("the red crossed box");
    let at_red = |rect: &Rect| (rect.min - red.min).length() < 1.0 && (rect.max - red.max).length() < 1.0;
    let last = boxes.iter().rposition(|(rect, stroke, _)| at_red(rect) && *stroke != Color32::TRANSPARENT);
    assert_eq!(last.map(|i| boxes[i].1), Some(t.accent), "the accent box is painted last: {boxes:?}");
    // The words' chip sits above the box's top-left corner.
    let chip = boxes
        .iter()
        .rposition(|(rect, _, fill)| *fill == t.panel && rect.bottom() <= red.top() && (rect.left() - red.left()).abs() < 2.0 * t.space_8);
    assert!(chip > last, "the words are written after the accent box: chip {chip:?}, box {last:?}");
}

/// Dragging a detail view moves the detail and leaves its callout on the parent where it was, in the
/// scene the sheet draws after the release (#20981).
#[test]
fn dragging_a_detail_view_leaves_its_callout_in_place() {
    use solidcraft_engine::Sel;
    let (mut h, front) = plate_sheet();
    let made = h
        .app
        .run(
            "drawing.view.detail",
            json!({"parent": front, "boundary_mm": {"circle": {"centre": [140, 180], "radius": 10}}, "place": {"at": [300, 100]}}),
        )
        .unwrap();
    let detail = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let callout = |h: &mut Harness| {
        let scene = drawing_scene::extract(&mut h.app.session, sheet).unwrap().scene;
        let found = scene
            .groups
            .iter()
            .find(|g| g.object == detail && g.kind == ObjectKind::ViewLabel && g.items.iter().any(|i| matches!(i, Item::Stroke { .. })));
        format!("{:?}", found.map(|g| &g.items))
    };
    let before = callout(&mut h);
    assert!(before.contains("Stroke"), "the callout is drawn: {before}");
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
    h.app.session.selection = vec![Sel::Drawing { drawing: drawing.id, object: detail }];
    let from = drawing.view_centre(detail).unwrap();
    let by = Vec2::new(-40.0, 30.0);
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(from.x + by.x, from.y + by.y)], "steps": 6})).unwrap();
    h.frames(2);
    let after = h.app.session.drawing("drawing.inspect").unwrap().view_centre(detail).unwrap();
    let moved = after - from;
    assert!((moved.x - by.x).abs() < 1.0 && (moved.y - by.y).abs() < 1.0, "the detail moved by {moved:?}, not {by:?}");
    assert_eq!(callout(&mut h), before, "the callout stays where it was");
}

/// Detail `detail`'s outline box on its parent, as the sheet's object for it gives it.
fn outline_box(h: &mut Harness, detail: u64) -> Aabb2 {
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let outline = objects.iter().find(|o| o.object == detail && o.kind == ObjectKind::ViewLabel && o.boundary_mm.is_some());
    outline.and_then(|o| o.boundary_mm).expect("the outline's object")
}

/// Detail view of the plate's front made with `boundary_mm`, selected and settled.
fn selected_detail(h: &mut Harness, front: &str, boundary_mm: Value) -> u64 {
    use solidcraft_engine::Sel;
    let made = h.app.run("drawing.view.detail", json!({"parent": front, "boundary_mm": boundary_mm, "place": {"at": [300, 100]}})).unwrap();
    let detail = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object: detail }];
    h.frames(2);
    detail
}

fn near_box(a: Aabb2, min: (f64, f64), max: (f64, f64)) -> bool {
    (a.min - Vec2::new(min.0, min.1)).len() < 0.2 && (a.max - Vec2::new(max.0, max.1)).len() < 0.2
}

/// A selected detail's region reshapes on its parent (#25423): the handle on its circle's edge sets
/// the radius, and a drag inside the outline moves the region, not the parent round it. Each drag is
/// one undo step.
#[test]
fn a_detail_regions_handle_and_inside_reshape_it_in_one_undo_step_each() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"circle": {"centre": [140, 180], "radius": 10}}));
    assert!(near_box(outline_box(&mut h, detail), (130.0, 170.0), (150.0, 190.0)));
    let parent = solidcraft_engine::doc::ids::decode(&front).unwrap();
    let parent_at = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view_centre(parent).unwrap();
    let before = parent_at(&h);
    h.step(&json!({"drag": [on_screen(150.0, 180.0), on_screen(155.0, 180.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let grown = outline_box(&mut h, detail);
    assert!(near_box(grown, (125.0, 165.0), (155.0, 195.0)), "the radius handle: {grown:?}");
    h.step(&json!({"drag": [on_screen(140.0, 180.0), on_screen(150.0, 170.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let moved = outline_box(&mut h, detail);
    assert!(near_box(moved, (135.0, 155.0), (165.0, 185.0)), "a drag inside: {moved:?}");
    assert_eq!(parent_at(&h), before, "the parent stays");
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert!(near_box(outline_box(&mut h, detail), (125.0, 165.0), (155.0, 195.0)), "one step back: the move");
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert!(near_box(outline_box(&mut h, detail), (130.0, 170.0), (150.0, 190.0)), "and the radius");
}

/// A grip's drag ends where the button came up, as a view's does (#39113), though the pointer went on
/// in that same frame.
#[test]
fn a_grips_drag_ends_where_the_button_came_up() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"circle": {"centre": [140, 180], "radius": 10}}));
    let by = egui::vec2(20.0, 0.0);
    let mut kept = Vec::new();
    for moves_on in [false, true] {
        // The undo below clears the selection, and only a selected region shows its grips.
        select_only(&mut h, detail);
        let from = crate::scenario::handle_at("detail_region_radius").expect("the region's radius grip");
        drag_in_frames(&mut h, from, by, 6);
        let button = egui::PointerButton::Primary;
        let mut events = vec![egui::Event::PointerButton { pos: from + by, button, pressed: false, modifiers: egui::Modifiers::NONE }];
        if moves_on {
            events.push(egui::Event::PointerMoved(from + by + egui::vec2(60.0, 0.0)));
        }
        h.frame_with(events);
        settle(&mut h);
        kept.push(outline_box(&mut h, detail));
        h.app.run("edit.undo", json!({})).unwrap();
        settle(&mut h);
    }
    assert!(kept[0].max.x > 150.5, "the drag made the region larger: {kept:?}");
    assert!((kept[0].max - kept[1].max).len() < 1e-6, "let go alone and with the pointer moving on: {kept:?}");
}

/// A drag on a detail's outline when the detail isn't selected takes the detail and moves its region
/// (#25423), never the detail's own label beside it. A note placed inside a selected detail's region
/// still drags as itself: only a press on nothing else moves the region.
#[test]
fn a_details_outline_drags_its_region_and_a_note_inside_drags_the_note() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"circle": {"centre": [140, 180], "radius": 10}}));
    h.app.session.selection.clear();
    h.frames(2);
    h.step(&json!({"drag": [on_screen(140.0, 180.0), on_screen(150.0, 170.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let moved = outline_box(&mut h, detail);
    assert!(near_box(moved, (140.0, 160.0), (160.0, 180.0)), "the region moved: {moved:?}");
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: detail }], "and the detail is selected");
    // A note inside the selected region: a drag from it moves the note, and the region stays.
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [146, 166], "content": "N"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    h.app.session.selection = vec![Sel::Drawing { drawing, object: detail }];
    h.frames(2);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let at_note = |h: &mut Harness| {
        let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
        objects.iter().find(|o| o.object == note).map(|o| o.bounds_mm.center()).expect("the note on the sheet")
    };
    let from = at_note(&mut h);
    assert!(near_box(outline_box(&mut h, detail), (140.0, 160.0), (160.0, 180.0)) && (from - Vec2::new(150.0, 170.0)).len() < 10.0, "{from:?}");
    h.step(&json!({"drag": [on_screen(from.x, from.y), on_screen(from.x + 20.0, from.y)], "steps": 6})).unwrap();
    settle(&mut h);
    assert!((at_note(&mut h) - from - Vec2::new(20.0, 0.0)).len() < 0.5, "the note followed the pointer");
    assert!(near_box(outline_box(&mut h, detail), (140.0, 160.0), (160.0, 180.0)), "the region stayed");
}

/// A region dragged while its parent is drawn at an old scale keeps its size on the parent's plane:
/// the outline on the sheet is the old drawing's, so the drag waits for the new one (#25423).
#[test]
fn a_detail_region_keeps_its_size_when_its_parent_is_rescaled() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"circle": {"centre": [140, 180], "radius": 10}}));
    let radius = |h: &Harness| match h.app.session.drawing("drawing.inspect").unwrap().view(detail).unwrap().kind {
        solidcraft_engine::doc::drawing::view::ViewKind::Detail {
            boundary: solidcraft_engine::doc::drawing::view::DetailBoundary::Circle { radius, .. },
            ..
        } => radius,
        _ => panic!("a circular detail"),
    };
    let before = radius(&h);
    h.app.run("drawing.view.edit", json!({"view": front, "set": {"scale": "1:1"}})).unwrap();
    h.step(&json!({"drag": [on_screen(140.0, 180.0), on_screen(150.0, 170.0)], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!(radius(&h), before, "the region's radius on the parent's plane");
}

/// A rectangular detail's corner handle moves that corner, and an edge's middle only that edge
/// (#25423); the opposite sides stay.
#[test]
fn a_rectangular_detail_regions_corner_and_edge_handles_resize_it() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"rectangle": {"min": [130, 170], "max": [150, 190]}}));
    h.step(&json!({"drag": [on_screen(150.0, 190.0), on_screen(160.0, 200.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let corner = outline_box(&mut h, detail);
    assert!(near_box(corner, (130.0, 170.0), (160.0, 200.0)), "the corner: {corner:?}");
    h.step(&json!({"drag": [on_screen(130.0, 185.0), on_screen(125.0, 185.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let edge = outline_box(&mut h, detail);
    assert!(near_box(edge, (125.0, 170.0), (160.0, 200.0)), "the left edge's middle: {edge:?}");
}

/// One part with two bodies (#22107), as woodwork makes a cabinet's boards: Carcass, 100 x 50 x 20 mm
/// from the origin, and Door, a 20 mm cube from (200, 0, 0). The front view at 1:1 is centred at
/// (200, 150) on the A3 sheet: on paper the carcass spans x 90 to 190 and the door x 290 to 310, both
/// y 140 to 160. Returns the view.
fn carcass_and_door_sheet() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Carcass"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [200, 0, 0], "body_name": "Door", "operation": "new"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    (h, view)
}

/// The bodies view `view` leaves out one by one, as it draws.
fn hidden_bodies(h: &Harness, view: u64) -> Option<Vec<solidcraft_engine::doc::drawing_view::HiddenBody>> {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    drawing.resolve_view(view).unwrap().hide_bodies.value.map(|bodies| bodies.to_vec())
}

fn menu_labels(h: &Harness) -> Vec<String> {
    crate::context_menu::describe(&h.app)["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect()
}

/// A right-click on a parts list opens the list's menu, with Renumber first (#22861): it numbers
/// that list's view again, closing a gap in the order shown, in one undo step of the drawing. A
/// table is not one of the selection's objects, so the row goes by the list under the pointer, and
/// a second list on the sheet leaves the ribbon's Renumber no single list to take.
#[test]
fn right_click_on_a_parts_list_renumbers_it() {
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    for (name, x) in [("Alpha", 0), ("Beta", 20), ("Gamma", 40)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    crate::workspace::enter(&mut h.app, "drawing").unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    // The list right-clicked sits in the middle of the sheet, clear of the panels over its edges.
    let table = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": {"place": {"at": [200.0, 150.0]}}})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
    h.app.session.model_focus = true;
    h.app.run("assembly.bom.item.set", json!({"levels": "flat", "row": "2", "item": 7})).unwrap();
    h.app.session.model_focus = false;
    let items = |h: &mut Harness| -> Vec<Value> {
        let bom = h.app.run("assembly.bom", json!({"levels": "flat"})).unwrap();
        bom["rows"].as_array().unwrap().iter().map(|row| row["item"].clone()).collect()
    };
    assert_eq!(items(&mut h), [json!(1), json!(3), json!(7)], "a gap to close");
    settle(&mut h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let list = objects.iter().find(|one| one.object == table && one.kind == ObjectKind::PartsList).expect("the list is drawn");
    // An assembly's drawing starts on A2, so the list's centre goes to the screen through the page's
    // own camera, not `on_screen`'s A3 sheet.
    let at = (list.bounds_mm.min + list.bounds_mm.max) * 0.5;
    let point = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(at);
    assert!(!crate::shell::covered(&h.app, point), "the list is in view at {point:?}");
    h.step(&json!({"click": [point.x, point.y], "button": "right"})).unwrap();
    h.frames(3);
    assert_eq!(crate::context_menu::describe(&h.app)["open"], true, "a menu opens on the list");
    let rows = menu_labels(&h);
    assert_eq!(rows.first().map(String::as_str), Some("Renumber"), "the list's menu: {rows:?}");
    assert!(!rows.iter().any(|row| row == "Delete"), "a table is not selected, so nothing to delete: {rows:?}");
    let steps = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Renumber").unwrap();
    assert_eq!(items(&mut h), [json!(1), json!(2), json!(3)], "closed in the order shown");
    assert_eq!(h.app.session.undo.len(), steps + 1, "in one undo step");
}

/// Renumber from a parts list's own menu says in the status line why it was refused: the menu runs
/// it as it runs any command, and a command that fails puts its reason there (#3874).
/// Here a file makes the list name a linked design while its menu is open.
#[test]
fn right_click_renumber_on_a_refused_list_says_why() {
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    for (name, x) in [("Alpha", 0), ("Beta", 20)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    crate::workspace::enter(&mut h.app, "drawing").unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let table = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": {"place": {"at": [200.0, 150.0]}}})).unwrap();
    let table = solidcraft_engine::doc::ids::decode(table["table"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let list = objects.iter().find(|one| one.object == table && one.kind == ObjectKind::PartsList).expect("the list is drawn");
    let at = (list.bounds_mm.min + list.bounds_mm.max) * 0.5;
    let point = OnScreen::of(&h.app.drawing_workspace.page.cam, h.app.viewport.rect.unwrap()).screen(at);
    assert!(!crate::shell::covered(&h.app, point), "the list is in view at {point:?}");
    h.step(&json!({"click": [point.x, point.y], "button": "right"})).unwrap();
    h.frames(3);
    assert_eq!(menu_labels(&h).first().map(String::as_str), Some("Renumber"), "the list's menu");

    let mut d = (**h.app.session.drawing("drawing.inspect").unwrap()).clone();
    let linked = d.sources.iter().map(|source| source.id).max().unwrap() + 1;
    d.sources.push(solidcraft_engine::doc::drawing::Source { id: linked, path: Some("plate.solidcraft".into()) });
    let index = d.tables.index_of(table).unwrap();
    if let solidcraft_engine::doc::drawing::table::Kind::PartsList(list) = &mut Arc::make_mut(&mut d.tables[index]).kind {
        list.of.source = linked;
    }
    h.app.session.doc_mut().put_drawing(Arc::new(d));
    let steps = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Renumber").unwrap();
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
    assert!(status.as_ref().is_some_and(|(text, error)| *error && text.contains("linked design")), "the refusal is shown: {status:?}");
    assert_eq!(h.app.session.undo.len(), steps, "and nothing changed");
}

/// A right-click on a model line of a view offers Hide in This View (#22107): it leaves the line's
/// body out of that view in one undo step, and Undo draws it again. Inside a face, or off the view,
/// there is no line, and no such row.
#[test]
fn right_click_on_a_line_hides_its_body_in_that_view() {
    let (mut h, view) = carcass_and_door_sheet();
    let door = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Door".into() };

    // Inside the carcass's face: the view's menu, without the row.
    h.step(&json!({"click": on_screen(140.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert_eq!(
        &rows[..7],
        ["Edit View", "Rename", "Projected View", "Section View", "Move View to Sheet", "Copy View to Sheet", "Delete"],
        "{rows:?}"
    );
    h.call("ui.menu", json!({"close": true}));

    // On the door's left edge.
    h.step(&json!({"click": on_screen(290.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert_eq!(
        &rows[..8],
        ["Edit View", "Rename", "Projected View", "Section View", "Hide in This View", "Move View to Sheet", "Copy View to Sheet", "Delete"],
        "{rows:?}"
    );
    let undo = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Hide in This View").unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, view), Some(vec![door.clone()]));
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");

    // The door has gone and the view centres on what is left: the carcass now spans x 150 to 250, so
    // the door's old place is off the view, and the carcass's left edge is a line of the redrawn view.
    h.step(&json!({"click": on_screen(290.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(!menu_labels(&h).iter().any(|label| label == "Hide in This View"));
    h.call("ui.menu", json!({"close": true}));
    h.step(&json!({"click": on_screen(150.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(menu_labels(&h).iter().any(|label| label == "Hide in This View"), "the carcass's edge, where the sheet draws it now");
    crate::context_menu::pick(&mut h.app, "Undo").unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, view), None, "Undo draws the door again");
    h.step(&json!({"click": on_screen(290.0, 150.0), "button": "right"})).unwrap();
    h.frames(3);
    assert!(menu_labels(&h).iter().any(|label| label == "Hide in This View"), "the door's line is back");
    h.call("ui.menu", json!({"close": true}));

    // `ui.menu` at a point opens the same menu on what is there.
    let [x, y] = on_screen(290.0, 150.0);
    h.call("ui.menu", json!({"x": x, "y": y}));
    h.frames(4);
    assert!(menu_labels(&h).iter().any(|label| label == "Hide in This View"), "{:?}", menu_labels(&h));
    h.call("ui.menu", json!({"close": true}));
}

/// The automatic centre marks and lines sheet `Sheet 1` draws now, as `drawing.scene` lists them.
fn auto_marks_drawn(h: &mut Harness) -> Vec<Value> {
    let scene = h.app.run("drawing.scene", json!({"sheet": "Sheet 1"})).unwrap();
    scene["auto_marks"].as_array().cloned().unwrap_or_default()
}

/// An automatic centre line can be picked on the sheet and hidden (#34859): a click picks it
/// alone, not its view; Delete hides it in one undo step, and so does the right-click menu's Hide
/// Center Line; the view's menu brings it back with Show Hidden Center Marks, in one more.
#[test]
fn an_automatic_centre_line_is_picked_hidden_and_shown_again() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 80, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    let view = made["view"].as_str().unwrap().to_owned();
    h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let drawn = auto_marks_drawn(&mut h);
    assert_eq!(drawn.len(), 1, "the shaft's one centre line: {drawn:?}");
    assert_eq!(drawn[0]["line"], true);
    let (min, max) = (&drawn[0]["bounds_mm"]["min"], &drawn[0]["bounds_mm"]["max"]);
    let middle = |i: usize| (min[i].as_f64().unwrap() + max[i].as_f64().unwrap()) / 2.0;
    let on_line = on_screen(middle(0), middle(1));

    // A click on the line picks it, and the view is not selected.
    h.step(&json!({"click": on_line})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_some_and(|mark| mark.line), "the line is picked");
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
    let undo = h.app.session.undo.len();
    h.step(&json!({"key": "Delete"})).unwrap();
    settle(&mut h);
    assert!(auto_marks_drawn(&mut h).is_empty(), "Delete hides the line");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(auto_marks::picked(&h.app).is_none());

    // The view's menu brings it back.
    h.step(&json!({"click": on_screen(middle(0), middle(1) + 6.0), "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert!(rows.iter().any(|row| row == "Show Hidden Center Marks"), "{rows:?}");
    crate::context_menu::pick(&mut h.app, "Show Hidden Center Marks").unwrap();
    settle(&mut h);
    assert_eq!(auto_marks_drawn(&mut h).len(), 1, "the line is back");
    assert_eq!(h.app.session.undo.len(), undo + 2);

    // Select Other lists the line and the view it lies on. The view chosen there keeps the menu until
    // the line is chosen, whose row comes first (#37120).
    h.step(&json!({"click": on_line, "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::pick(&mut h.app, "Select Other…").unwrap();
    h.frames(3);
    choose_row(&mut h, 1, false);
    assert!(auto_marks::picked(&h.app).is_none());
    assert_eq!(h.app.session.selection.len(), 1);
    h.step(&json!({"click": on_line, "button": "right"})).unwrap();
    h.frames(3);
    assert_eq!(menu_labels(&h).first().map(String::as_str), Some("Edit View"));
    crate::context_menu::pick(&mut h.app, "Select Other…").unwrap();
    h.frames(3);
    choose_row(&mut h, 0, false);
    assert!(auto_marks::picked(&h.app).is_some_and(|mark| mark.line), "the line is picked again");
    assert!(h.app.session.selection.is_empty());

    // A right-click on the line is its own menu, whose Hide Center Line hides it; Undo shows it again.
    h.step(&json!({"click": on_line, "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert_eq!(rows.first().map(String::as_str), Some("Hide Center Line"), "{rows:?}");
    assert!(!rows.iter().any(|row| row == "Edit View"), "the view is not picked: {rows:?}");
    crate::context_menu::pick(&mut h.app, "Hide Center Line").unwrap();
    settle(&mut h);
    assert!(auto_marks_drawn(&mut h).is_empty());
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert_eq!(auto_marks_drawn(&mut h).len(), 1, "Undo draws the line again");

    // Escape lets go of a picked line; a click on the view picks the view, not the line.
    h.step(&json!({"click": on_line})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_none(), "Escape lets go");
    h.step(&json!({"click": on_screen(middle(0), middle(1) + 6.0)})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_none());
    assert_eq!(h.app.session.selection.len(), 1, "the view: {:?}", h.app.session.selection);
}

/// A sheet with one side view of a shaft along X, its automatic centre line on, the view drawn to
/// the shaft's own extents: the view and the line's ends on the paper, left then right.
fn shaft_with_centre_line() -> (Harness, String, [Vec2; 2]) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 80, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    let view = made["view"].as_str().unwrap().to_owned();
    h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let ends = line_ends(&mut h);
    (h, view, ends)
}

/// The ends of the one automatic centre line drawn, which runs across the sheet.
fn line_ends(h: &mut Harness) -> [Vec2; 2] {
    let drawn = auto_marks_drawn(h);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    ["min", "max"].map(|end| {
        let at: [f64; 2] = serde_json::from_value(drawn[0]["bounds_mm"][end].clone()).unwrap();
        Vec2::new(at[0], at[1])
    })
}

/// Two views in one place draw their automatic centre lines over each other: Select Other lists both
/// lines and both views, each to be chosen, and the choice holds on those same things only. With Shift
/// a view joins what was selected before the right-click, though that picked the line (#37120).
#[test]
fn select_other_tells_marks_apart_and_adds_to_what_was_selected() {
    let (mut h, view, ends) = shaft_with_centre_line();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    h.app.run("drawing.auto_center_mark.set", json!({"view": made["view"], "enabled": true})).unwrap();
    h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [60, 250], "content": "Aside"})).unwrap();
    settle(&mut h);
    let id = |view: &str| solidcraft_engine::doc::ids::decode(view).unwrap();
    let views = [id(&view), id(made["view"].as_str().unwrap())];
    let note = h.app.session.drawing("drawing.inspect").unwrap().notes[0].id;
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    let middle = ends[0].lerp(ends[1], 0.5);
    let on_lines = on_screen(middle.x, middle.y);
    let right_click = |h: &mut Harness, at: [f32; 2], shift: bool| {
        h.step(&json!({"click": at, "button": "right", "shift": shift})).unwrap();
        h.frames(3);
    };
    let others = |h: &mut Harness| -> Vec<String> {
        crate::context_menu::pick(&mut h.app, "Select Other…").unwrap();
        h.frames(3);
        listed_rows(h)
    };
    let picked = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
    };
    let line_of = |h: &Harness| auto_marks::picked(&h.app).map(|mark| mark.view);

    right_click(&mut h, on_lines, false);
    let first = line_of(&h).expect("the right-click picks the line on top");
    let other = views[usize::from(views[0] == first)];
    let rows = others(&mut h);
    assert_eq!(&rows[..2], ["Center Line"; 2], "{rows:?}");
    assert_eq!(rows.len(), 4);
    assert_eq!(line_of(&h), None, "the list picks instead of the right-click");
    choose_row(&mut h, 1, false);
    assert_eq!(line_of(&h), Some(other), "the line beneath it is picked");
    right_click(&mut h, on_lines, false);
    assert_eq!(line_of(&h), Some(other), "and the next right-click is about it");
    assert_eq!(others(&mut h).len(), 4);

    // The view beneath, chosen on the lines, is no choice where only the two views lie.
    choose_row(&mut h, 3, false);
    let beneath = picked(&h);
    assert_eq!(beneath.len(), 1);
    right_click(&mut h, on_screen(middle.x, middle.y + 6.0), false);
    assert_ne!(picked(&h), beneath, "the view on top is taken there");
    assert_eq!(others(&mut h).len(), 2);
    crate::select_other::close(&mut h.app);

    // With Shift, the view joins the note, and stays what the next right-click is about.
    crate::viewport::select(&mut h.app, Some(Sel::Drawing { drawing, object: note }), false, false);
    h.frames(2);
    right_click(&mut h, on_lines, true);
    assert!(picked(&h).is_empty() && line_of(&h).is_some(), "the line is picked in the note's place");
    others(&mut h);
    choose_row(&mut h, 3, false);
    assert_eq!(picked(&h), [note, beneath[0]]);
    right_click(&mut h, on_lines, false);
    assert_eq!(picked(&h), [note, beneath[0]]);
    assert_eq!(line_of(&h), None);
}

/// A right-click on the end of an automatic centre line that reaches past its view opens the
/// line's menu, as a click there picks the line.
#[test]
fn the_end_of_an_automatic_centre_line_past_its_view_has_the_lines_menu() {
    let (mut h, _, [_, end]) = shaft_with_centre_line();
    // Close enough in that the line's 2 mm past the view is wider than the pointer's reach.
    let page = &mut h.app.drawing_workspace.page;
    (page.cam.target.x, page.cam.target.y) = (end.x, end.y);
    page.scale = 12.0;
    page.fitted_on = None;
    h.frames(2);
    let past = on_screen(end.x - 0.2, end.y);
    h.step(&json!({"move": past})).unwrap();
    h.frames(2);
    assert!(super::hovered(&h.app).is_none(), "the end is off the view: {:?}", super::hovered(&h.app));
    h.step(&json!({"click": past, "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert_eq!(rows.first().map(String::as_str), Some("Hide Center Line"), "{rows:?}");
}

/// A picked automatic centre line stays lit where it is drawn when its view moves.
#[test]
fn a_picked_automatic_centre_line_follows_its_view() {
    let (mut h, view, [start, end]) = shaft_with_centre_line();
    h.step(&json!({"click": on_screen((start.x + end.x) / 2.0, start.y)})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_some(), "the line is picked");
    h.app.run("drawing.object.move", json!({"objects": [view], "by_mm": [15, 25]})).unwrap();
    settle(&mut h);
    let now = line_ends(&mut h);
    let off = now[0] - start - Vec2::new(15.0, 25.0);
    assert!(off.dot(off) < 1e-9, "the view moved: {now:?}");
    let picked = auto_marks::picked(&h.app).expect("the line is still picked").bounds_mm;
    assert!((picked.min - now[0]).dot(picked.min - now[0]) < 1e-9, "and is where the line is drawn: {picked:?} {now:?}");
}

/// Delete with an automatic centre line picked goes to what is selected since: a body in the model
/// after leaving Drawing, or an object added to the selection before the next frame.
#[test]
fn a_picked_automatic_centre_line_does_not_take_delete_from_a_selection() {
    let (mut h, view, [start, end]) = shaft_with_centre_line();
    let on_line = on_screen((start.x + end.x) / 2.0, start.y);
    h.step(&json!({"click": on_line})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_some());

    // Selected and deleted with no frame between: the view goes, and its line was not hidden first.
    let object = solidcraft_engine::doc::ids::decode(&view).unwrap();
    let drawing = h.app.session.open_drawing.unwrap();
    crate::viewport::select(&mut h.app, Some(solidcraft_engine::Sel::Drawing { drawing, object }), true, false);
    assert!(!auto_marks::hide_picked(&mut h.app), "the selection comes first");
    crate::viewport::select(&mut h.app, None, false, false);
    h.frames(2);
    h.step(&json!({"click": on_line})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_some(), "picked again");

    // In the model the sheet's pick answers nothing, and Delete is the body's.
    crate::drawing_workspace::enter(&mut h.app, false).unwrap();
    h.frames(2);
    assert!(crate::delete::nothing_to_delete(&h.app), "nothing is selected in the model");
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Shaft".into() }]})).unwrap();
    let undo = h.app.session.undo.len();
    assert!(!auto_marks::hide_picked(&mut h.app));
    assert_eq!(h.app.session.undo.len(), undo, "no mark was hidden");
    assert_eq!(auto_marks_drawn(&mut h).len(), 1, "the line is still drawn");
}

/// Edit View keeps a body that a view leaves out on its own when it is the only body of its
/// component: unticking another body and Apply leaves both out, each on its own, and `hide` stays
/// as it was.
#[test]
fn edit_view_apply_keeps_a_body_left_out_on_its_own_when_it_is_its_components_only_body() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Carcass"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [200, 0, 0], "body_name": "Door", "operation": "new"})).unwrap();
    let part = h.app.run("component.create", json!({"name": "Handle"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [300, 0, 0], "body_name": "Knob", "operation": "new"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);

    // The knob is the only body of the handle, and the view leaves it out on its own.
    let knob = solidcraft_engine::doc::drawing_view::HiddenBody { path: vec![part], body: "Knob".into() };
    let door = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Door".into() };
    crate::drawing_workspace::hide_body_in_view(&mut h.app, view, knob.clone()).unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, view), Some(vec![knob.clone()]));

    // Unticking the door and applying leaves the door out and keeps the knob out on its own.
    crate::drawing_workspace::edit_object(&mut h.app, "view", view);
    h.frames(4);
    let tick = h.widget("Door").expect("the door has a row");
    h.step(&json!({"click": tick})).unwrap();
    h.frames(2);
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    settle(&mut h);

    let inspected = h.app.session.execute("drawing.view.inspect", &json!({"view": solidcraft_engine::doc::ids::encode(view)})).unwrap();
    let mut drawn: Vec<(String, bool)> = inspected["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| (body["body"].as_str().unwrap().to_owned(), body["drawn"].as_bool().unwrap()))
        .collect();
    drawn.sort();
    assert_eq!(drawn, vec![("Carcass".to_owned(), true), ("Door".to_owned(), false), ("Knob".to_owned(), false)], "the knob stays out with the door");

    let mut left_out = hidden_bodies(&h, view).unwrap_or_default();
    left_out.sort_by(|a, b| a.body.cmp(&b.body));
    assert_eq!(left_out, vec![door, knob], "each on its own");
    let hide = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(view).unwrap().hide.value.map(|p| p.to_vec()).unwrap_or_default();
    assert!(hide.is_empty(), "the view leaves out no component whole: {hide:?}");
}

/// Edit View lists the bodies of a view's source with a tick each (#22107). A projected view shows
/// its parent's choice as the parent's; ticking a body there and Apply draws it again in that view
/// only, in one undo step, and the view's own list hides none. Unticking a body leaves it out on
/// its own; with every body unticked Apply is off and the panel says why.
#[test]
fn edit_view_lists_the_bodies_and_a_tick_chooses_what_it_draws() {
    let (mut h, view) = carcass_and_door_sheet();
    let encode = solidcraft_engine::doc::ids::encode;
    let door = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Door".into() };
    h.app.run("drawing.view.edit", json!({"view": encode(view), "set": {"hide_bodies": [{"body": "Door"}]}})).unwrap();
    let made = h.app.run("drawing.view.projected", json!({"parent": encode(view), "side": "above"})).unwrap();
    let top = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, top), Some(vec![door.clone()]), "the projected view takes its parent's list");

    crate::drawing_workspace::edit_object(&mut h.app, "view", top);
    h.frames(4);
    assert!(h.widget("Untick a body or a component to leave it out of this view.").is_some(), "the list shows");
    assert!(h.widget("Carcass").is_some(), "with every body of the source, the drawn ones too");
    assert!(h.widget("From the parent view").is_some(), "and says the list is the parent's");
    let tick = h.widget("Door").expect("the door has a row");
    h.step(&json!({"click": tick})).unwrap();
    h.frames(2);
    let undo = h.app.session.undo.len();
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, top), Some(Vec::new()), "the projected view's own list hides none");
    assert_eq!(hidden_bodies(&h, view), Some(vec![door]), "its parent still leaves the door out");
    assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    assert!(h.widget("From the parent view").is_none(), "the list is the view's own now");

    // Unticking the carcass in the base view leaves it out on its own, the door already being out.
    crate::drawing_workspace::edit_object(&mut h.app, "view", view);
    h.frames(4);
    let tick = h.widget("Carcass").expect("the carcass has a row");
    h.step(&json!({"click": tick})).unwrap();
    h.frames(2);
    assert!(h.widget("Tick at least one body.").is_some(), "with nothing ticked the panel says why");
    let undo = h.app.session.undo.len();
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), undo, "and Apply is off");
    let tick = h.widget("Door").unwrap();
    h.step(&json!({"click": tick})).unwrap();
    h.frames(2);
    let apply = h.widget("Apply").unwrap();
    h.step(&json!({"click": apply})).unwrap();
    settle(&mut h);
    let carcass = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Carcass".into() };
    assert_eq!(hidden_bodies(&h, view), Some(vec![carcass]), "the carcass is left out, the door drawn again");

    // Shows: As shown in the design follows the Browser, its list still on top; All bodies leaves
    // nothing out.
    let shows = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().resolve_view(view).unwrap().shows.value;
    let choose = |h: &mut Harness, option: &str| {
        let row = crate::scenario::rect_of("dialog:widget:Shows").expect("Shows is drawn").center();
        h.step(&json!({"click": [row.x, row.y]})).unwrap();
        h.frames(3);
        let at = solidcraft_ui_registry::handle_at(&format!("dialog:Shows:{option}")).expect(option);
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(3);
    };
    let apply = |h: &mut Harness| {
        let at = h.widget("Apply").unwrap();
        h.step(&json!({"click": at})).unwrap();
        settle(h);
    };
    assert_eq!(shows(&h), solidcraft_engine::doc::drawing_view::Shows::All);
    choose(&mut h, "As shown in the design");
    assert!(h.widget("Carcass").is_some(), "the list stays, on top of the Browser");
    apply(&mut h);
    assert_eq!(shows(&h), solidcraft_engine::doc::drawing_view::Shows::Design);
    assert_eq!(hidden_bodies(&h, view).map(|bodies| bodies.len()), Some(1), "its own list is kept");
    choose(&mut h, "All bodies");
    assert!(h.widget("Carcass").is_none(), "All bodies has no list");
    apply(&mut h);
    assert_eq!(shows(&h), solidcraft_engine::doc::drawing_view::Shows::All);
    assert_eq!(hidden_bodies(&h, view), Some(Vec::new()), "and leaves nothing out");
}

/// The key of the Browser's first sheet. Every handle of a view row starts with it (#30220).
fn browser_sheet_key(h: &Harness) -> String {
    let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id);
    format!("drawing:browser:sheet:{sheet}")
}

/// The key of view `view`'s row in the Browser (#30220).
fn view_key(h: &Harness, view: u64) -> String {
    format!("{}:view:{}", browser_sheet_key(h), solidcraft_engine::doc::ids::encode(view))
}

fn has_handle(name: &str) -> bool {
    solidcraft_ui_registry::handle_at(name).is_some()
}

/// Clicks a Browser handle, then waits until the sheet has drawn.
fn click_handle(h: &mut Harness, name: &str) {
    h.step(&json!({"click": {"handle": name}})).unwrap();
    settle(h);
}

/// Opens a view's Bodies row (#30220). `view_row_folded` says that the view row starts folded, as a
/// view without nested views does, so its own arrow is clicked first.
fn open_bodies(h: &mut Harness, view: u64, view_row_folded: bool) {
    let key = view_key(h, view);
    if view_row_folded {
        click_handle(h, &format!("fold:{key}"));
    }
    click_handle(h, &format!("fold:{key}:bodies"));
}

/// Each body the view's design places, with whether the view draws it now (#30220).
fn drawn(h: &mut Harness, view: u64) -> Vec<(String, bool)> {
    let params = json!({"view": solidcraft_engine::doc::ids::encode(view)});
    let inspected = h.app.session.execute("drawing.view.inspect", &params).unwrap();
    inspected["bodies"].as_array().unwrap().iter().map(|body| (body["body"].as_str().unwrap().to_owned(), body["drawn"].as_bool().unwrap())).collect()
}

/// The fixture of `carcass_and_door_sheet`, plus a component "Handle" with one body "Knob" placed
/// as an occurrence of its own. A view of the design is on the A3 sheet (#30220). Returns the
/// harness, the view and the component's occurrence id.
fn cabinet_sheet() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Carcass"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [200, 0, 0], "body_name": "Door", "operation": "new"})).unwrap();
    let part = h.app.run("component.create", json!({"name": "Handle"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [300, 0, 0], "body_name": "Knob", "operation": "new"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap();
    let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    (h, view, part)
}

/// An eye under a view hides its body in that view only, in one undo step each (#30220). The
/// Bodies row starts folded. The design's own visibility does not change. An eye click that would
/// leave the view with nothing to draw is refused, with the reason in the status bar.
#[test]
fn browser_eye_under_a_view_hides_a_body_in_that_view_only() {
    let (mut h, view) = carcass_and_door_sheet();
    let door = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Door".into() };
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 240], "view": "top"})).unwrap();
    let second = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    h.app.ui.show_browser = true;
    settle(&mut h);

    let key = view_key(&h, view);
    let door_eye = format!("eye:{key}:bodies:b::Door");
    let carcass_eye = format!("eye:{key}:bodies:b::Carcass");
    assert!(!has_handle(&door_eye), "the Bodies row starts folded");
    assert!(has_handle(&format!("fold:{key}")), "the view row has a fold arrow");
    open_bodies(&mut h, view, true);
    assert!(has_handle(&door_eye) && has_handle(&carcass_eye), "the open Bodies row has an eye for each body");

    let undo = h.app.session.undo.len();
    click_handle(&mut h, &door_eye);
    assert_eq!(hidden_bodies(&h, view), Some(vec![door.clone()]));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(hidden_bodies(&h, second), None, "the other view is unchanged");
    assert!(!h.app.session.visibility.hidden_bodies.iter().any(|b| b == "Door"), "the design still shows the door");

    click_handle(&mut h, &door_eye);
    assert_eq!(hidden_bodies(&h, view), Some(Vec::new()), "a second click draws the door again");

    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, view), Some(vec![door.clone()]), "undo leaves the door out again");

    // With the door out, the carcass is the last body the view draws: the engine refuses to leave it out.
    h.app.status = None;
    let undo = h.app.session.undo.len();
    click_handle(&mut h, &carcass_eye);
    assert_eq!(hidden_bodies(&h, view), Some(vec![door]), "the refused click changes nothing");
    assert_eq!(h.app.session.undo.len(), undo, "and adds no undo step");
    // The status names the tool and says why in plain words, not the command's own (#40129).
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(status, "Edit Drawing View: a view must show at least one body");
}

/// A body left out of a view on its own stays out, and stays left out on its own, when an eye on
/// another body is clicked, also when it is the only body of its component (#30849). The
/// component's eye shows it, and a second click leaves the component out whole (#30220).
#[test]
fn browser_eye_keeps_a_body_left_out_on_its_own_and_hides_a_component_whole() {
    let (mut h, view, part) = cabinet_sheet();
    let knob = solidcraft_engine::doc::drawing_view::HiddenBody { path: vec![part], body: "Knob".into() };
    crate::drawing_workspace::hide_body_in_view(&mut h.app, view, knob).unwrap();
    settle(&mut h);
    h.app.ui.show_browser = true;
    settle(&mut h);
    open_bodies(&mut h, view, true);

    let key = view_key(&h, view);
    click_handle(&mut h, &format!("eye:{key}:bodies:b::Door"));
    let mut shown = drawn(&mut h, view);
    shown.sort();
    assert_eq!(
        shown,
        vec![("Carcass".to_owned(), true), ("Door".to_owned(), false), ("Knob".to_owned(), false)],
        "the Knob stays out when the door's eye is clicked"
    );
    let saved = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(view).unwrap();
    assert!(saved.hide.value.as_deref().unwrap_or_default().is_empty(), "no component is left out whole");
    let mut own: Vec<String> = saved.hide_bodies.value.as_deref().unwrap_or_default().iter().map(|b| b.body.clone()).collect();
    own.sort();
    assert_eq!(own, ["Door", "Knob"], "the door and the knob, each on its own");

    let component_eye = format!("eye:{key}:bodies:c:{part}");
    click_handle(&mut h, &component_eye);
    assert!(drawn(&mut h, view).contains(&("Knob".to_owned(), true)), "a click on the closed component eye shows its Knob");

    click_handle(&mut h, &component_eye);
    assert!(drawn(&mut h, view).contains(&("Knob".to_owned(), false)), "a second click leaves the component out");
    let hide = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(view).unwrap().hide.value.map(|p| p.to_vec());
    assert_eq!(hide, Some(vec![vec![part]]), "the view leaves out the component as a whole");
}

/// A projected view takes its parent's eyes until one of its own eyes is clicked. Then the list
/// that the eye changes is its own, and the parent keeps its lists, in one undo step (#30220).
#[test]
fn browser_eye_in_a_projected_view_makes_the_list_it_changes_its_own() {
    let (mut h, view) = carcass_and_door_sheet();
    let encode = solidcraft_engine::doc::ids::encode;
    let door = solidcraft_engine::doc::drawing_view::HiddenBody { path: Vec::new(), body: "Door".into() };
    h.app.run("drawing.view.edit", json!({"view": encode(view), "set": {"hide_bodies": [{"body": "Door"}]}})).unwrap();
    let made = h.app.run("drawing.view.projected", json!({"parent": encode(view), "side": "above"})).unwrap();
    let top = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    h.app.ui.show_browser = true;
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, top), Some(vec![door.clone()]), "the projected view takes its parent's list");
    assert!(has_handle(&format!("fold:{}:bodies", view_key(&h, view))), "the base view has a nested view, so its row starts open");

    open_bodies(&mut h, top, true);
    let undo = h.app.session.undo.len();
    let door_eye = format!("eye:{}:bodies:b::Door", view_key(&h, top));
    click_handle(&mut h, &door_eye);
    assert_eq!(hidden_bodies(&h, top), Some(Vec::new()), "the projected view's own list hides nothing");
    assert_eq!(hidden_bodies(&h, view), Some(vec![door]), "the parent view keeps its list");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let own = h.app.session.drawing("drawing.inspect").unwrap().view(top).unwrap().settings.hide_bodies.is_some();
    assert!(own, "the projected view saves its own list");
}

/// A drag over several body eyes under a view is one undo step, as a drag over the design's eyes
/// is (#30220). The component's eye is not in the drag, so the Knob stays drawn.
#[test]
fn a_drag_over_the_eyes_under_a_view_is_one_undo_step() {
    let (mut h, view, _) = cabinet_sheet();
    h.app.ui.show_browser = true;
    settle(&mut h);
    open_bodies(&mut h, view, true);

    let key = view_key(&h, view);
    let undo = h.app.session.undo.len();
    let carcass_eye = format!("eye:{key}:bodies:b::Carcass");
    let door_eye = format!("eye:{key}:bodies:b::Door");
    h.step(&json!({"drag": [{"handle": carcass_eye}, {"handle": door_eye}], "steps": 40})).unwrap();
    settle(&mut h);
    let mut left_out: Vec<String> = hidden_bodies(&h, view).unwrap_or_default().into_iter().map(|b| b.body).collect();
    left_out.sort();
    assert_eq!(left_out, ["Carcass", "Door"], "the drag leaves out both eyes it passed");
    assert!(drawn(&mut h, view).contains(&("Knob".to_owned(), true)), "the Knob is still drawn");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the drag is one undo step");

    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    assert_eq!(hidden_bodies(&h, view), None, "one undo takes the whole drag back");
}

/// A flat pattern view has no Bodies row and no fold arrow, unless it has nested views (#30220). A
/// base view on the same sheet still has its fold arrow.
#[test]
fn a_flat_pattern_view_has_no_bodies_row() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    h.app.run("sheet.manage_rules", rule).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base", "body_name": "Plate"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [100, 150], "view": "front"})).unwrap();
    let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    let made = h.app.run("drawing.view.flat", json!({"sheet": "Sheet 1", "body": "Plate", "scale": "1:1", "position_mm": [300, 150]})).unwrap();
    let flat = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    h.app.ui.show_browser = true;
    settle(&mut h);

    let base_key = view_key(&h, base);
    let flat_key = view_key(&h, flat);
    assert!(crate::scenario::rect_of(&flat_key).is_some(), "the flat pattern view has a row");
    assert!(has_handle(&format!("fold:{base_key}")), "the base view row has a fold arrow");
    assert!(!has_handle(&format!("fold:{flat_key}")), "the flat pattern view row has no fold arrow");
    assert!(!has_handle(&format!("fold:{flat_key}:bodies")), "and no Bodies row");
}

/// The plate sheet with a grid of synthetic inspection notes.
fn annotated_plate_sheet() -> (Harness, u64) {
    let (mut h, _) = plate_sheet();
    let id = h.app.session.drawing("drawing.inspect").unwrap().dimensions[0].id;
    for i in 0..15 {
        h.app
            .run(
                "drawing.note.add",
                json!({
                    "anchor": {"sheet": "Sheet 1"}, "at": [40 + 110 * (i % 3), 80 + 30 * (i / 3)],
                    "content": format!("INSPECT SURFACE {i:02}")
                }),
            )
            .unwrap();
    }
    settle(&mut h);
    (h, id)
}

fn drag_dimension_in_frames(h: &mut Harness, from: Vec2, mut move_pointer: impl FnMut(&mut Harness, Pos2)) {
    let [x, y] = on_screen(from.x, from.y);
    let from_screen = pos2(x, y);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(from_screen)]);
    h.frame_with(vec![button(from_screen, true)]);
    for i in 1..=30 {
        move_pointer(h, from_screen + vec2(i as f32, -(i as f32)));
    }
    let pos = from_screen + vec2(30.0, -30.0);
    h.frame_with(vec![button(pos, false)]);
    h.frames(2);
}

#[test]
fn dragging_a_dimension_does_not_retessellate_unchanged_sheet_fills() {
    let (mut h, id) = annotated_plate_sheet();
    let (from, _) = text_of(&mut h, id);
    let group = drawn_group(&mut h, id);
    let changed_fills = group
        .items
        .iter()
        .map(|item| match item {
            Item::Text(run) => run.glyphs.len(),
            Item::Fill { .. } => 1,
            _ => 0,
        })
        .sum::<usize>();
    let mut work = Vec::new();
    drag_dimension_in_frames(&mut h, from, |h, pos| {
        FILL_TESSELLATIONS.set(0);
        h.frame_with(vec![egui::Event::PointerMoved(pos)]);
        work.push(FILL_TESSELLATIONS.get());
    });
    let (to, _) = text_of(&mut h, id);
    assert!((to - from).len() > 5.0, "{from:?} -> {to:?}");
    assert!(work.iter().any(|&n| n > 0), "the moving dimension's fills are tessellated");
    assert!(work.iter().all(|&n| n <= changed_fills), "fill tessellations per frame: {work:?}, at most {changed_fills} in the moving dimension");
}

/// Profile wall time for CPU frame construction and egui tessellation separately.
#[test]
#[ignore = "manual drawing drag measurement"]
fn profile_sheet_dimension_drag() {
    let (mut h, id) = annotated_plate_sheet();
    let (from, _) = text_of(&mut h, id);
    for run in 0..6 {
        drag_dimension_in_frames(&mut h, from, |h, pos| {
            FILL_TESSELLATIONS.set(0);
            let start = std::time::Instant::now();
            h.frame_with(vec![egui::Event::PointerMoved(pos)]);
            let frame = start.elapsed().as_secs_f64() * 1000.0;
            let fills = FILL_TESSELLATIONS.get();
            let start = std::time::Instant::now();
            let _ = h.ctx.tessellate(std::mem::take(&mut h.shapes), h.ctx.pixels_per_point());
            let tessellation = start.elapsed().as_secs_f64() * 1000.0;
            eprintln!("G7 frame {run} {frame:.4} {tessellation:.4} {fills}");
        });
        let (to, _) = text_of(&mut h, id);
        assert!((to - from).len() > 5.0, "{from:?} -> {to:?}");
        settle(&mut h);
        let sheet = active_sheet(&h.app).unwrap();
        let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        let cached = h.app.drawing_workspace.page.marks.as_ref().unwrap();
        let fresh = Marks::build(&view.scene, view.generation, cached.tolerance, cached.detail, None);
        assert_eq!(cached.generation, view.generation);
        assert!(cached.iter().eq(fresh.iter()), "the page paints the same marks as a fresh rebuild");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(4);
    }
}

#[test]
fn balloon_circle_and_arrow_tip_drag_independently_and_undo_in_one_step() {
    let mut h = Harness::new();
    let occ = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let view_str =
        h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 150]})).unwrap()["view"]
            .as_str()
            .unwrap()
            .to_string();
    let view_id = solidcraft_engine::doc::ids::decode(&view_str).unwrap();
    let added = h.app.run("drawing.balloon.add", json!({"view": view_str, "edge": {"point": [20, 0, 20], "path": [occ]}, "at": [45, 35]})).unwrap();
    let balloon_id = solidcraft_engine::doc::ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);

    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let view_centre = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view_centre(view_id).unwrap();
    let balloon_at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon_id).unwrap().at);
    let balloon_tip = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon_id).unwrap().tip.map(Vec2::from);

    let on_screen = |h: &Harness, x: f64, y: f64| {
        let (_, at) = h.app.drawing_workspace.page.drawn_at.expect("sheet drawn");
        let p = at.screen(Vec2::new(x, y));
        [p.x, p.y]
    };

    // 0. While the balloon is NOT sole-selected, clicking or dragging at its automatic edge tip
    // keeps existing view selection and view-drag behaviour unchanged.
    let extracted = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    let auto_tip_paper =
        extracted.balloons.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).expect("balloon exposes sheet-space arrow tip");
    h.step(&json!({"click": on_screen(&h, auto_tip_paper.x, auto_tip_paper.y)})).unwrap();
    h.frames(2);
    let drawing_id = h.app.session.drawing("drawing.inspect").unwrap().id;
    assert_eq!(view_tools::selected(&h.app, drawing_id), vec![view_id], "clicking an unselected balloon's automatic tip selects the view under it");
    let initial_view_centre = view_centre(&h);
    h.step(&json!({
        "drag": [
            on_screen(&h, auto_tip_paper.x, auto_tip_paper.y),
            on_screen(&h, auto_tip_paper.x + 15.0, auto_tip_paper.y)
        ],
        "steps": 6
    }))
    .unwrap();
    h.frames(3);
    assert!((view_centre(&h) - initial_view_centre).len() > 5.0, "dragging an unselected balloon's automatic tip still moves the view");
    assert_eq!(balloon_tip(&h), None, "view drag must not write a manual balloon tip");
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    let view_centre = view_centre(&h);

    // 1. Drag the balloon circle itself: `balloon.at` follows the pointer in one undo step.
    let from_at = balloon_at(&h);
    let circle_paper = view_centre + from_at;
    let undo_before_circle = h.app.session.undo.len();
    h.step(&json!({
        "drag": [
            on_screen(&h, circle_paper.x, circle_paper.y),
            on_screen(&h, circle_paper.x + 18.0, circle_paper.y + 12.0)
        ],
        "steps": 6
    }))
    .unwrap();
    h.frames(3);
    assert!(crate::dim_view::dragged().is_none(), "balloon circle drag ended");
    let after_at = balloon_at(&h);
    assert!((after_at - (from_at + Vec2::new(18.0, 12.0))).len() < 1.5, "balloon circle should follow drag: {from_at:?} -> {after_at:?}");
    assert_eq!(balloon_tip(&h), None, "dragging circle must leave arrow tip attached to edge");
    assert_eq!(h.app.session.undo.len(), undo_before_circle + 1, "one undo step for balloon circle drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((balloon_at(&h) - from_at).len() < 1e-6, "undo restores balloon circle position");
    settle(&mut h);

    // 2. Before moving the arrow tip, the balloon's right-click menu does not offer Reset Arrow Tip.
    h.step(&json!({"click": on_screen(&h, circle_paper.x, circle_paper.y), "button": "right"})).unwrap();
    h.frames(3);
    assert!(
        !menu_labels(&h).iter().any(|label| label == "Reset Arrow Tip"),
        "menu must not offer Reset Arrow Tip before a manual tip is set: {:?}",
        menu_labels(&h)
    );
    h.call("ui.menu", json!({"close": true}));
    h.frames(2);

    // Select the balloon alone, then drag its arrow tip:
    // `balloon.tip` follows the pointer while `balloon.at` stays put, in one undo step.
    h.step(&json!({"click": on_screen(&h, circle_paper.x, circle_paper.y)})).unwrap();
    h.frames(2);
    assert_eq!(view_tools::selected(&h.app, drawing_id), vec![balloon_id]);
    let extracted = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    let tip_paper =
        extracted.balloons.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).expect("balloon exposes sheet-space arrow tip");
    let undo_before_tip = h.app.session.undo.len();
    h.step(&json!({
        "drag": [
            on_screen(&h, tip_paper.x, tip_paper.y),
            on_screen(&h, tip_paper.x + 12.0, tip_paper.y - 9.0)
        ],
        "steps": 6
    }))
    .unwrap();
    h.frames(3);
    assert!(crate::dim_view::dragged().is_none(), "balloon tip drag ended");
    let moved_tip_view = balloon_tip(&h).expect("dragging arrow tip sets manual balloon.tip");
    let expected_tip_view = (tip_paper - view_centre) + Vec2::new(12.0, -9.0);
    assert!((moved_tip_view - expected_tip_view).len() < 1.5, "arrow tip should follow drag: got {moved_tip_view:?}, want {expected_tip_view:?}");
    assert!((balloon_at(&h) - from_at).len() < 1e-6, "dragging arrow tip must not move balloon circle");
    assert_eq!(h.app.session.undo.len(), undo_before_tip + 1, "one undo step for arrow tip drag");

    // 3. Double-clicking a manually moved arrow tip does NOT reset it (double-click is for editing).
    settle(&mut h);
    let moved_tip_paper = drawing_scene::extract(&mut h.app.session, sheet)
        .unwrap()
        .balloons
        .iter()
        .find(|b| b.balloon == balloon_id)
        .and_then(|b| b.tip_mm)
        .expect("moved balloon exposes updated tip");
    h.step(&json!({"click": on_screen(&h, moved_tip_paper.x, moved_tip_paper.y), "double": true})).unwrap();
    h.frames(3);
    assert_eq!(balloon_tip(&h), Some(moved_tip_view), "double-clicking manual arrow tip must not reset it");

    // 4. Right-clicking the balloon (or its moved tip) offers "Reset Arrow Tip", which resets
    // `balloon.tip` back to `None` in one undo step; once reset, the menu item disappears.
    h.step(&json!({"click": on_screen(&h, moved_tip_paper.x, moved_tip_paper.y), "button": "right"})).unwrap();
    h.frames(3);
    let rows = menu_labels(&h);
    assert_eq!(&rows[..3], ["Edit Balloon", "Reset Arrow Tip", "Delete"], "{rows:?}");
    let undo_before_reset = h.app.session.undo.len();
    crate::context_menu::pick(&mut h.app, "Reset Arrow Tip").unwrap();
    settle(&mut h);
    assert_eq!(balloon_tip(&h), None, "Reset Arrow Tip clears manual balloon.tip");
    assert_eq!(h.app.session.undo.len(), undo_before_reset + 1, "Reset Arrow Tip is one undo step");
    h.step(&json!({"click": on_screen(&h, circle_paper.x, circle_paper.y), "button": "right"})).unwrap();
    h.frames(3);
    assert!(!menu_labels(&h).iter().any(|label| label == "Reset Arrow Tip"), "menu hides Reset Arrow Tip after reset: {:?}", menu_labels(&h));
    h.call("ui.menu", json!({"close": true}));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(balloon_tip(&h), Some(moved_tip_view), "Undo restores manual balloon.tip");
}

#[test]
fn balloon_tip_respects_drawn_flag_and_group_drag() {
    crate::dim_view::cancel();
    let mut h = Harness::new();
    let occ = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "built-in"})).unwrap();
    let view_str =
        h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 150]})).unwrap()["view"]
            .as_str()
            .unwrap()
            .to_string();
    let view_id = solidcraft_engine::doc::ids::decode(&view_str).unwrap();
    let added = h.app.run("drawing.balloon.add", json!({"view": view_str, "edge": {"point": [20, 0, 20], "path": [occ]}, "at": [45, 35]})).unwrap();
    let balloon_str = added["balloon"].as_str().unwrap().to_string();
    let balloon_id = solidcraft_engine::doc::ids::decode(&balloon_str).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);

    let (_, at) = h.app.drawing_workspace.page.drawn_at.expect("sheet drawn");
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let drawing_id = h.app.session.drawing("drawing.inspect").unwrap().id;
    let view_centre = h.app.session.drawing("drawing.inspect").unwrap().view_centre(view_id).unwrap();

    // 1. Undrawn (budget-excluded) balloons never expose a tip hit target, whereas drawn ones do.
    let mut states = drawing_scene::extract(&mut h.app.session, sheet).unwrap().balloons;
    let tip_mm = states.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).unwrap();
    let tip_screen = at.screen(tip_mm);
    assert!(view_tools::balloon_tip_at(&states, Some(balloon_id), tip_screen, at).is_some(), "drawn sole-selected balloon hits tip");
    for b in &mut states {
        b.drawn = false;
    }
    assert!(view_tools::balloon_tip_at(&states, Some(balloon_id), tip_screen, at).is_none(), "undrawn balloon must not expose tip hit target");

    // 2. When multiple objects are selected (balloon + view), dragging from the tip does not detach it.
    let sel_balloon = solidcraft_engine::Sel::Drawing { drawing: drawing_id, object: balloon_id };
    let sel_view = solidcraft_engine::Sel::Drawing { drawing: drawing_id, object: view_id };
    h.app.run("select.set", json!({"items": [sel_balloon.clone(), sel_view.clone()], "add": false})).unwrap();
    h.frames(2);
    let end_screen = at.screen(tip_mm + Vec2::new(12.0, 0.0));
    h.step(&json!({"drag": [[tip_screen.x, tip_screen.y], [end_screen.x, end_screen.y]], "steps": 6})).unwrap();
    h.frames(3);
    assert_eq!(
        h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon_id).unwrap().tip,
        None,
        "group drag must not detach a balloon's automatic tip"
    );
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);

    // 3. Even with a manual tip set, multi-selection omits Reset Arrow Tip, while right-clicking
    // the balloon alone offers and applies it.
    h.app.run("drawing.balloon.edit", json!({"balloon": balloon_str, "set": {"tip": [15.0, -10.0]}})).unwrap();
    h.app.run("select.set", json!({"items": [sel_balloon, sel_view], "add": false})).unwrap();
    settle(&mut h);
    let (_, at) = h.app.drawing_workspace.page.drawn_at.expect("sheet drawn");
    let circle_screen = at.screen(view_centre + Vec2::new(45.0, 35.0));
    h.step(&json!({"click": [circle_screen.x, circle_screen.y], "button": "right"})).unwrap();
    h.frames(3);
    assert!(
        !menu_labels(&h).iter().any(|label| label == "Reset Arrow Tip"),
        "multi-selection menu must not offer Reset Arrow Tip: {:?}",
        menu_labels(&h)
    );
    h.call("ui.menu", json!({"close": true}));
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(2);
    h.step(&json!({"click": [circle_screen.x, circle_screen.y], "button": "right"})).unwrap();
    h.frames(3);
    assert!(
        menu_labels(&h).iter().any(|label| label == "Reset Arrow Tip"),
        "right-clicking an unselected balloon with a manual tip selects it and offers Reset Arrow Tip: {:?}",
        menu_labels(&h)
    );
    crate::context_menu::pick(&mut h.app, "Reset Arrow Tip").unwrap();
    settle(&mut h);
    assert_eq!(
        h.app.session.drawing("drawing.inspect").unwrap().balloons.by_id(balloon_id).unwrap().tip,
        None,
        "Reset Arrow Tip clears manual tip from balloon circle right-click"
    );
}

/// Cam (#32422): "drag the ends of the centerline marks to extend the lines to where we want". A
/// selected centre mark has a grip on each arm's end. A real drag of the +x grip 8 mm out lengthens
/// that arm alone, in one undo step, and a drag back past the centre stops the arm at the rim. A
/// Shift-drag sets every arm to the dragged length, saving no ends of their own. A centre line's end
/// drags the same way.
#[test]
fn a_centre_mark_arm_drags_longer_in_one_undo_step() {
    let (mut h, front) = holed_plate_dimensioning();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::drawing_workspace::placing_dimension(&h.app), "the Dimension tool is put away");
    // The 12 mm hole at the plate's middle: on paper (1:2) a circle of radius 3 about (140, 180).
    let mark = h.app.run("drawing.center_mark.add", json!({"view": front, "edge": [56, 0, 10], "overshoot_mm": 2.0})).unwrap()["mark"].clone();
    // The plate's bottom edge, on paper from (115, 175) to (165, 175).
    let line =
        h.app.run("drawing.center_line.add", json!({"view": front, "a": [0, 0, 0], "b": [100, 0, 0], "overshoot_mm": 2.0})).unwrap()["line"].clone();
    let decode = |id: &Value| solidcraft_engine::doc::ids::decode(id.as_str().unwrap()).unwrap();
    let (mark_id, line_id) = (decode(&mark), decode(&line));
    settle(&mut h);
    let on_screen = |h: &Harness, p: Vec2| {
        let (_, at) = h.app.drawing_workspace.page.drawn_at.expect("sheet drawn");
        let p = at.screen(p);
        [p.x, p.y]
    };
    let mark_ends = |h: &Harness| {
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let mark = drawing.centre_mark(mark_id).unwrap();
        (mark.overshoot_mm, mark.end_overshoot_mm)
    };
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let end_at = |h: &mut Harness, id: u64, key: &str| {
        let view = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        let state = view.centres.iter().find(|state| state.object == id).unwrap_or_else(|| panic!("{id} drawn with its ends: {:?}", view.centres));
        state.ends.iter().find(|end| end.key == key).unwrap().end_mm
    };
    let drawing_id = h.app.session.drawing("drawing.inspect").unwrap().id;

    let plus_x = end_at(&mut h, mark_id, "+x");
    assert!((plus_x - Vec2::new(145.0, 180.0)).len() < 1e-6, "{plus_x:?}");

    // A real click on the mark selects it, and its grips show.
    h.step(&json!({"click": on_screen(&h, Vec2::new(140.0, 180.0))})).unwrap();
    h.frames(2);
    assert_eq!(view_tools::selected(&h.app, drawing_id), vec![mark_id], "a click selects the mark");
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [{"handle": "centre_end_+x"}, on_screen(&h, plus_x + Vec2::new(8.0, 0.0))], "steps": 6})).unwrap();
    h.frames(3);
    let (shared, own) = mark_ends(&h);
    let own = own.expect("the +x arm has its own length");
    assert!(shared == 2.0 && (own[0] - 10.0).abs() < 0.5 && own[1..] == [2.0; 3], "{shared} {own:?}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(mark_ends(&h), (2.0, None), "undo puts the arm back");
    settle(&mut h);
    // An undo clears the selection, as it does everywhere (edit.undo), so a click selects the mark
    // again before each drag that follows one.
    let select_mark = |h: &mut Harness| {
        let at = on_screen(h, Vec2::new(140.0, 180.0));
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
        assert_eq!(view_tools::selected(&h.app, drawing_id), vec![mark_id], "a click selects the mark again");
    };
    select_mark(&mut h);

    // Back past the centre: the arm stops at the rim.
    h.step(&json!({"drag": [{"handle": "centre_end_+x"}, on_screen(&h, Vec2::new(130.0, 180.0))], "steps": 6})).unwrap();
    h.frames(3);
    assert_eq!(mark_ends(&h), (2.0, Some([0.0, 2.0, 2.0, 2.0])), "past the centre the +x arm ends on the rim");
    h.app.run("edit.undo", json!({})).unwrap();
    settle(&mut h);
    select_mark(&mut h);

    // Shift: every arm runs as far as the dragged one, and the record keeps one shared length.
    let plus_y = end_at(&mut h, mark_id, "+y");
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [{"handle": "centre_end_+y"}, on_screen(&h, plus_y + Vec2::new(0.0, 4.0))], "shift": true, "steps": 6})).unwrap();
    h.frames(3);
    let (shared, own) = mark_ends(&h);
    assert!(own.is_none() && (shared - 6.0).abs() < 0.5, "{shared} {own:?}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    settle(&mut h);

    // A centre line's end: selected by a click on the line, its b end dragged 5 mm on.
    h.step(&json!({"click": on_screen(&h, Vec2::new(140.0, 175.0))})).unwrap();
    h.frames(2);
    assert_eq!(view_tools::selected(&h.app, drawing_id), vec![line_id], "a click selects the line");
    let b = end_at(&mut h, line_id, "b");
    assert!((b - Vec2::new(167.0, 175.0)).len() < 1e-6, "{b:?}");
    h.step(&json!({"drag": [{"handle": "centre_end_b"}, on_screen(&h, b + Vec2::new(5.0, 0.0))], "steps": 6})).unwrap();
    h.frames(3);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let line = drawing.centre_line(line_id).unwrap();
    let own = line.end_overshoot_mm.expect("b has its own length");
    assert!(line.overshoot_mm == 2.0 && own[0] == 2.0 && (own[1] - 7.0).abs() < 0.5, "{line:?}");
}

/// A plain click on an automatic centre mark's arm picks that mark alone, with nothing selected
/// (#32487). Escape lets it go; Delete hides it in one undo step and the view stays. A click on the
/// view away from its marks selects the view, as before.
#[test]
fn a_click_picks_an_automatic_centre_mark_and_delete_hides_it() {
    let (mut h, top, c) = flat_plate_with_through_holes();
    let view = solidcraft_engine::doc::ids::encode(top);
    h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
    settle(&mut h);
    let hidden = |h: &mut Harness| {
        let rule = h.app.run("drawing.auto_center_mark.inspect", json!({"view": view})).unwrap();
        rule["exclusions"].as_array().map_or(0, Vec::len)
    };
    // The middle hole's arm: its circle is 1.5 mm round on paper and the arm runs 2 mm past it.
    let arm = ((c.x + 2.5) as f32, c.y as f32);
    click_paper(&mut h, arm.0, arm.1);
    assert!(auto_marks::picked(&h.app).is_some_and(|mark| !mark.line), "the mark is picked");
    assert!(crate::drawing_workspace::selected_objects(&h.app).is_empty(), "nothing else is selected");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(auto_marks::picked(&h.app).is_none(), "Escape lets it go");
    click_paper(&mut h, arm.0, arm.1);
    let undo = h.app.session.undo.len();
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(2);
    assert_eq!((hidden(&mut h), h.app.session.undo.len()), (1, undo + 1), "hidden in one undo step");
    assert!(h.app.session.drawing("drawing.inspect").unwrap().view(top).is_some(), "the view stays");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    assert_eq!(hidden(&mut h), 0, "undo shows it again");
    settle(&mut h);
    click_paper(&mut h, (c.x + 5.0) as f32, (c.y + 5.0) as f32);
    assert!(auto_marks::picked(&h.app).is_none());
    assert_eq!(crate::drawing_workspace::selected_objects(&h.app), vec![top], "away from its marks, the view");
}

/// Ideal width is the paper width at 100 % true size, at least one pixel. Above 100 % it stays
/// there; below 100 % it thins with the zoom, down to one pixel. Real width follows the zoom.
/// 1 mm stays twice 0.5 mm once both are above the pixel floor.
#[test]
fn ideal_line_width_stays_at_true_size_across_zoom() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            set_ideal_pen(None);
        }
    }
    let _reset = Reset;
    let hair = 1.0_f32;
    let true_mm = true_size(1.0, 1.0);
    set_ideal_pen(Some(true_mm));
    for zoom in [1.0_f64, 32.0] {
        let scale = true_mm * zoom;
        let thin = stroke_width_points(0.25, scale, hair);
        let wide = stroke_width_points(0.5, scale, hair);
        let thicker = stroke_width_points(1.0, scale, hair);
        assert!((f64::from(thin) - 1.0).abs() < 1e-4, "0.25 mm is one pixel at zoom {zoom}: {thin}");
        assert!((f64::from(wide) - 0.5 * true_mm).abs() < 1e-3, "0.5 mm at zoom {zoom}: {wide}");
        assert!((thicker - wide * 2.0).abs() < 1e-3, "1 mm is twice 0.5 mm at zoom {zoom}: {thicker} vs {wide}");
    }
    // At 75 % the drawing is smaller, so the ideal pen thins with it instead of staying at 100 %.
    let at_75 = stroke_width_points(0.5, true_mm * 0.75, hair);
    assert!((f64::from(at_75) - 0.5 * true_mm * 0.75).abs() < 1e-3, "0.5 mm at 75 %: {at_75}");
    // At 5 % every line is down to the one-pixel floor.
    for width_mm in [0.25_f64, 0.5, 1.0] {
        let thin = stroke_width_points(width_mm, true_mm * 0.05, hair);
        assert!((f64::from(thin) - 1.0).abs() < 1e-4, "{width_mm} mm at 5 %: {thin}");
    }
    set_ideal_pen(Some(true_mm * 2.0));
    let doubled = stroke_width_points(0.5, true_mm * 32.0, hair);
    assert!((f64::from(doubled) - true_mm).abs() < 1e-3, "200 % of paper width stays put while zoomed: {doubled}");
    set_ideal_pen(None);
    for zoom in [0.05_f64, 1.0, 32.0] {
        let scale = true_mm * zoom;
        let wide = stroke_width_points(0.5, scale, hair);
        let expected = ((0.5 * scale) as f32).max(hair);
        assert!((wide - expected).abs() < 1e-3, "paper width follows zoom {zoom}: {wide} vs {expected}");
    }
}
/// The ideal pen also reaches patterned strokes: a centre line's width follows the sheet's mode
/// while its dash lengths stay in paper millimetres.
#[test]
fn ideal_width_scales_dashed_centre_lines() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            set_ideal_pen(None);
        }
    }
    let _reset = Reset;
    fn caps(shape: &egui::Shape, out: &mut Vec<f32>) {
        match shape {
            egui::Shape::Circle(circle) => out.push(circle.radius * 2.0),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| caps(shape, out)),
            _ => {}
        }
    }
    let true_mm = true_size(1.0, 1.0);
    let scene = Scene::new(
        Vec2::new(100.0, 100.0),
        vec![Group {
            object: 1,
            kind: ObjectKind::CentreLine,
            items: vec![Item::Stroke {
                path: vec![Seg2::Line { a: Vec2::new(10.0, 50.0), b: Vec2::new(90.0, 50.0) }],
                closed: false,
                width_mm: 0.5,
                pattern: Some(Dashes { lengths_mm: vec![3.0, 0.75], phase_mm: 0.0 }),
            }],
        }],
    );
    let marks = Marks::of(&scene, 1, 0.0001);
    let visible = Aabb2 { min: Vec2::ZERO, max: scene.size_mm };
    let width_at = |scale: f64| {
        let at = OnScreen { centre: pos2(20.0, 900.0), target: Vec2::ZERO, scale };
        let mut widths = Vec::new();
        for shape in marks.ink_shapes(&at, visible, [Color32::BLACK; 5], 1.0, None, false) {
            caps(&shape, &mut widths);
        }
        widths.into_iter().fold(0.0_f32, f32::max)
    };
    set_ideal_pen(Some(true_mm));
    let expected = (0.5 * true_mm) as f32;
    for scale in [true_mm, true_mm * 32.0] {
        let width = width_at(scale);
        assert!((width - expected).abs() < 1e-3, "0.5 mm at scale {scale}: {width}");
    }
    let at_75 = width_at(true_mm * 0.75);
    assert!((at_75 - expected * 0.75).abs() < 1e-3, "0.5 mm at 75 %: {at_75}");
    set_ideal_pen(None);
    let real = width_at(true_mm);
    assert!((real - expected).abs() < 1e-3, "real width at 100 %: {real}");
}

/// The ordinary [3,0.75] hidden pattern has a 4.5 px period at 1.2 physical px/mm.
/// Its 0.9 px gap must remain 0.9 px after the 0.25 mm stroke is widened from 0.3 to
/// one pixel. Compensating for only 0.25 mm leaves 0.2 px instead.
#[test]
fn pixel_floor_preserves_native_dash_gaps_within_an_octave_and_at_hidpi() {
    fn caps(shape: &egui::Shape, out: &mut Vec<(Pos2, f32)>) {
        match shape {
            egui::Shape::Circle(circle) => out.push((circle.center, circle.radius)),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| caps(shape, out)),
            _ => {}
        }
    }
    let center = Vec2::new(40.0, 40.0);
    let arc = Seg2::Arc { center, radius: 20.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 };
    let points: Vec<_> = (0..=2912).map(|i| arc.point_at(f64::from(i) / 2912.0)).collect();
    let chords: Vec<_> = points.windows(2).map(|pair| Seg2::Line { a: pair[0], b: pair[1] }).collect();
    let paths = [vec![Seg2::Line { a: Vec2::new(10.0, 40.0), b: Vec2::new(50.0, 40.0) }], vec![arc], chords];
    for path in paths {
        let scene = Scene::new(
            Vec2::new(100.0, 100.0),
            vec![Group {
                object: 1,
                kind: ObjectKind::View,
                items: vec![Item::Stroke {
                    path,
                    closed: false,
                    width_mm: 0.25,
                    pattern: Some(Dashes { lengths_mm: vec![3.0, 0.75], phase_mm: 0.0 }),
                }],
            }],
        );
        let marks = Marks::of(&scene, 1, 0.0001);
        assert!(marks.error.is_none());
        let Mark::Dashed { stroke, .. } = marks.iter().next().unwrap() else { panic!("expected a patterned mark") };
        let original = stroke.points.as_ptr();
        // 1.1 and 1.2 physical px/mm have the same flattening octave; switching
        // only device scale must still update the exact cap-width cache.
        assert_eq!((0.2_f64 / 1.1).det_log2().floor(), (0.2_f64 / 1.2).det_log2().floor());
        for (scale, ppp) in [(1.2, 1.0_f32), (1.1, 1.0), (0.6, 2.0), (1.2, 2.0), (10.0, 1.0)] {
            let at = OnScreen { centre: pos2(20.0, 900.0), target: Vec2::ZERO, scale };
            let visible = Aabb2 { min: Vec2::ZERO, max: scene.size_mm };
            let ctx = egui::Context::default();
            let mut ends = Vec::new();
            for shape in marks.ink_shapes(&at, visible, [Color32::BLACK; 5], ppp, None, false) {
                caps(&shape, &mut ends);
            }
            assert!(ends.len() >= 4);
            let gap = (ends[1].0.distance(ends[2].0) - ends[1].1 - ends[2].1) * ppp;
            let expected = 0.75 * scale * f64::from(ppp);
            assert!((f64::from(gap) - expected).abs() < 0.02, "scale={scale}, ppp={ppp}, gap={gap}, expected={expected}");
            let width = ends[0].1 * 2.0 * ppp;
            assert!((f64::from(width) - (0.25 * scale * f64::from(ppp)).max(1.0)).abs() < 1e-5);
            assert_eq!(stroke.points.as_ptr(), original, "zoom reuses the octave-flattened source");
            if 0.25 * scale * f64::from(ppp) < 1.0 {
                let cached = stroke.scaled.borrow().as_ref().unwrap().runs.as_ptr();
                // Selected/hovered paint must reuse the same runs, too.
                let _ = frame_on(&ctx, egui::RawInput::default(), |ui| {
                    marks.paint_lit(ui.painter(), &at, visible, ppp, &PictureTextures::default(), &[], &[1], Color32::RED);
                });
                assert_eq!(stroke.scaled.borrow().as_ref().unwrap().runs.as_ptr(), cached);
            }
        }
    }
}

#[test]
fn pixel_floor_dash_cache_keeps_short_dots_phase_and_point_limits() {
    let pattern = Dashes { lengths_mm: vec![0.5, 1.5], phase_mm: 0.25 };
    let points = vec![Vec2::ZERO, Vec2::new(4.0, 0.0)];
    let mut budget = MAX_POINTS;
    let ordinary = dashed(&points, false, &pattern.under_round_caps(0.5), &mut budget).unwrap();
    let stroke =
        DashedStroke { points, closed: false, pattern, ordinary: ordinary.into_iter().map(DashRun::new).collect(), scaled: RefCell::new(None) };
    for width in [1.0, 2.0, 0.5] {
        let mut budget = MAX_POINTS;
        let mut dots = Vec::new();
        stroke.with_runs(0.5, width, &mut budget, |run| dots.push(run.points.clone())).unwrap();
        assert_eq!(dots, [vec![Vec2::ZERO, Vec2::ZERO], vec![Vec2::new(2.0, 0.0), Vec2::new(2.0, 0.0)]]);
    }
    let mut emitted = false;
    assert!(matches!(stroke.with_runs(0.5, 1.0, &mut 0, |_| emitted = true), Err(Fault::TooMany)));
    assert!(!emitted, "the point limit is checked before painting any cached runs");
    assert_eq!(stroke.scaled.borrow().as_ref().unwrap().width_mm, 2.0, "an over-budget replacement is never cached");
}

#[test]
fn pixel_floor_dash_cache_culls_each_run_and_keeps_ordinary_paint_on_failure() {
    fn circle_count(shape: &egui::Shape) -> usize {
        match shape {
            egui::Shape::Circle(_) => 1,
            egui::Shape::Vec(shapes) => shapes.iter().map(circle_count).sum(),
            _ => 0,
        }
    }
    let scene = Scene::new(
        Vec2::new(1200.0, 100.0),
        vec![Group {
            object: 1,
            kind: ObjectKind::View,
            items: vec![Item::Stroke {
                path: vec![Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(1000.0, 10.0) }],
                closed: false,
                width_mm: 0.25,
                pattern: Some(Dashes { lengths_mm: vec![3.0, 0.75], phase_mm: 0.0 }),
            }],
        }],
    );
    let marks = Marks::of(&scene, 1, 0.01);
    let Mark::Dashed { stroke, .. } = marks.iter().next().unwrap() else { panic!("expected a patterned mark") };
    let at = OnScreen { centre: pos2(20.0, 100.0), target: Vec2::ZERO, scale: 1.2 };
    let visible = Aabb2 { min: Vec2::new(0.0, 9.0), max: Vec2::new(3.0, 11.0) };
    let paint = || marks.ink_shapes(&at, visible, [Color32::BLACK; 5], 1.0, None, false).into_iter().map(|shape| circle_count(&shape)).sum::<usize>();
    assert_eq!(paint(), 2, "only the first dash's two caps are submitted, not every offscreen dash");
    let busy = stroke.scaled.borrow_mut();
    assert_eq!(paint(), 2, "a cache failure falls back to the checked ordinary run instead of omitting it");
    drop(busy);
}

#[test]
fn a_view_wholly_in_a_dash_gap_keeps_its_empty_view_selection_fallback() {
    let scene = Scene::new(
        Vec2::new(100.0, 100.0),
        vec![Group {
            object: 1,
            kind: ObjectKind::View,
            items: vec![Item::Stroke {
                path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(0.25, 0.0) }],
                closed: false,
                width_mm: 0.25,
                pattern: Some(Dashes { lengths_mm: vec![3.0, 0.75], phase_mm: 3.25 }),
            }],
        }],
    );
    let marks = Marks::of(&scene, 1, 0.01);
    assert!(marks.error.is_none());
    assert!(!marks.draws(1, ObjectKind::View), "no visible dash: selection still uses the view box");
}

/// A section of the plate's front view (`plate_sheet`) through `line` on the front's plane (two plane
/// millimetres to one on the sheet, (50, 10) at (140, 180)), placed at (330, 80) with its letter,
/// settled, nothing selected: the harness, the front view and the section.
fn plate_section(line: Value) -> (Harness, u64, u64) {
    let (mut h, front) = plate_sheet();
    let made = h.app.run("drawing.view.section", json!({"parent": front, "line": line, "place": {"at": [330, 80]}})).unwrap();
    let section = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    h.app.session.selection.clear();
    h.frames(2);
    (h, solidcraft_engine::doc::ids::decode(&front).unwrap(), section)
}

/// Up across the middle of the front view: (140, 170) to (140, 190) on the sheet, its arrows right.
fn full_line() -> Value {
    json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 30.0]], "arrows": "right"})
}

/// Across to the middle of the front view and up: (125, 180), (140, 180), (140, 190) on the sheet,
/// its arrows down (away from its turn).
fn half_line() -> Value {
    json!({"kind": "half", "points": [[20.0, 10.0], [50.0, 10.0], [50.0, 30.0]], "arrows": "right"})
}

/// Section `section`'s cutting line as the page's sheet draws it now.
fn cut_now(h: &mut Harness, section: u64) -> drawing_scene::CutState {
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let cuts = drawing_scene::extract(&mut h.app.session, sheet).unwrap().cuts;
    cuts.iter().find(|cut| cut.view == section).cloned().expect("the section's cutting line on the sheet")
}

/// Section `section`'s line, letter and place on the sheet, as the drawing keeps them.
fn section_kept(h: &Harness, section: u64) -> (solidcraft_engine::doc::drawing::cutting_line::CuttingLine, String, Vec2) {
    use solidcraft_engine::doc::drawing::view::ViewKind;
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let record = drawing.view(section).unwrap();
    let ViewKind::Section { line, .. } = &record.kind else { panic!("a section view") };
    (line.clone(), record.label.as_ref().unwrap().letter.clone(), drawing.view_centre(section).unwrap())
}

fn near_points(got: &[Vec2], want: &[(f64, f64)], within: f64) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(p, (x, y))| (*p - Vec2::new(*x, *y)).len() < within)
}

fn select_only(h: &mut Harness, object: u64) {
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object }];
    h.frames(2);
}

/// A click on a section's cutting line selects the section view (#32740, Q3), not the parent it is
/// drawn on; a click on the parent beside the line selects the parent, and hovering the line lights
/// the section.
#[test]
fn a_click_on_a_cutting_line_selects_its_section_view() {
    let (mut h, front, section) = plate_section(full_line());
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.step(&json!({"move": on_screen(140.0, 182.0)})).unwrap();
    h.frames(2);
    assert_eq!(page(&mut h)["hover"]["object"], json!(solidcraft_engine::doc::ids::encode(section)), "the line lights its section");
    h.step(&json!({"click": on_screen(140.0, 182.0)})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: section }], "on the line");
    h.step(&json!({"click": on_screen(150.0, 182.0)})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: front }], "beside it, on the parent");
}

/// Where a cutting line runs along an automatic centre mark's arm, a click takes the section, as
/// anywhere else on the line (#32740), and not the mark; the next hole's mark is picked as before.
#[test]
fn a_cutting_line_over_an_automatic_centre_mark_takes_the_click() {
    let (mut h, top, c) = flat_plate_with_through_holes();
    let view = solidcraft_engine::doc::ids::encode(top);
    h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
    let line = json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 90.0]], "arrows": "right"});
    let made = h.app.run("drawing.view.section", json!({"parent": view, "line": line, "place": {"at": [330, 80]}})).unwrap();
    let section = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let points = cut_now(&mut h, section).points_mm();
    assert!(points.iter().all(|p| (p.x - c.x).abs() < 0.05), "the line runs up through the middle hole: {points:?}");
    click_paper(&mut h, c.x as f32, (c.y + 2.5) as f32);
    assert!(auto_marks::picked(&h.app).is_none(), "the mark under the line isn't picked");
    assert_eq!(crate::drawing_workspace::selected_objects(&h.app), vec![section], "its section is");
    click_paper(&mut h, (c.x + 12.5) as f32, c.y as f32);
    assert!(auto_marks::picked(&h.app).is_some(), "the next hole's mark, clear of the line");
}

/// A right-click there is about the section too, and Select Other lists what a click selects first: the
/// section, then the mark and the view under its line (#32740, #37120).
#[test]
fn a_right_click_on_a_cutting_line_lists_its_section_first() {
    let (mut h, top, c) = flat_plate_with_through_holes();
    let view = solidcraft_engine::doc::ids::encode(top);
    h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
    let line = json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 90.0]], "arrows": "right"});
    let made = h.app.run("drawing.view.section", json!({"parent": view, "line": line, "place": {"at": [330, 80]}})).unwrap();
    let section = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    h.step(&json!({"click": on_screen(c.x, c.y + 2.5), "button": "right"})).unwrap();
    h.frames(3);
    assert!(auto_marks::picked(&h.app).is_none(), "the menu isn't the mark's");
    assert_eq!(crate::drawing_workspace::selected_objects(&h.app), vec![section], "but the section's");
    crate::context_menu::pick(&mut h.app, "Select Other…").unwrap();
    h.frames(3);
    let name = |view: u64| crate::drawing_workspace::browser::name_of(&h.app, view).unwrap();
    assert_eq!(listed_rows(&h), vec![name(section), "Center Mark".to_string(), name(top)]);
}

/// A drag on the cutting line of a section not selected takes the section and moves its whole line
/// (#32740), never the parent under it: one undo step, the section keeping its letter and place.
#[test]
fn a_drag_on_the_line_of_an_unselected_section_takes_it_and_moves_the_whole_cut() {
    let (mut h, front, section) = plate_section(full_line());
    let parent_at = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view_centre(front).unwrap();
    let (before, (_, letter, place)) = (parent_at(&h), section_kept(&h, section));
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(140.0, 182.0), on_screen(150.0, 182.0)], "steps": 6})).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: section }], "the section is taken");
    assert!(near_points(&cut_now(&mut h, section).points_mm(), &[(150.0, 170.0), (150.0, 190.0)], 0.05), "{:?}", cut_now(&mut h, section));
    assert_eq!(parent_at(&h), before, "the parent stays");
    let (_, letter_now, place_now) = section_kept(&h, section);
    assert_eq!((letter_now, place_now), (letter, place), "letter and place kept");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// A removed section's cutting line is gripped as any section's (#37702): dragged whole, by an end and by
/// an arrow, the line changes in one undo step each, and the section stays where it was put, keeps its
/// letter and goes on showing its cut face alone.
#[test]
fn a_removed_sections_line_is_dragged_and_the_section_stays_where_it_was_put() {
    use solidcraft_engine::doc::{drawing::view::CutOnly, ids};
    let (mut h, front) = plate_sheet();
    let removed = json!({"parent": front, "line": full_line(), "cut_only": "removed", "place": {"at": [330, 80]}});
    let made = h.app.run("drawing.view.section", removed).unwrap();
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    settle(&mut h);
    select_only(&mut h, section);
    let (_, letter, place) = section_kept(&h, section);
    assert_eq!(place, Vec2::new(330.0, 80.0));
    let mut undo = h.app.session.undo.len();
    let mut check = |h: &mut Harness, what: &str, points: &[(f64, f64)]| {
        settle(h);
        assert!(near_points(&cut_now(h, section).points_mm(), points, 0.05), "{what}: {:?}, {:?}", cut_now(h, section), h.app.status);
        let (line, letter_now, place_now) = section_kept(h, section);
        assert_eq!((letter_now, place_now), (letter.clone(), place), "{what}: letter and place kept");
        assert_eq!(h.app.session.drawing("test").unwrap().cut_only(section), Some(CutOnly::Removed), "{what}");
        undo += 1;
        assert_eq!(h.app.session.undo.len(), undo, "{what}: one undo step");
        line.arrows()
    };
    h.step(&json!({"drag": [on_screen(140.0, 182.0), on_screen(150.0, 182.0)], "steps": 6})).unwrap();
    let before = check(&mut h, "the whole line", &[(150.0, 170.0), (150.0, 190.0)]);
    h.step(&json!({"drag": [{"handle": "cut_end_0"}, on_screen(146.0, 170.0)], "steps": 6})).unwrap();
    assert_eq!(check(&mut h, "an end", &[(146.0, 170.0), (150.0, 190.0)]), before);
    h.step(&json!({"drag": [{"handle": "cut_arrow_0"}, on_screen(140.0, 170.0)], "steps": 6})).unwrap();
    assert_eq!(check(&mut h, "an arrow", &[(146.0, 170.0), (150.0, 190.0)]), before.other(), "flipped");
}

/// A drag on the cutting line of a section the sheet draws out of date (a deferred drawing whose model
/// moved on) moves nothing and says why (#32740): the line is lit, so its parent view must not go.
#[test]
fn a_drag_on_the_line_of_a_section_out_of_date_moves_nothing_and_says_why() {
    let (mut h, front, section) = plate_section(full_line());
    h.app.run("drawing.set", json!({"updates": "deferred"})).unwrap();
    h.app.run("drawing.update", json!({})).unwrap();
    let tower = json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"});
    h.app.run("solid.box", tower).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let stale = drawing_scene::extract(&mut h.app.session, sheet).unwrap().stale;
    assert!(stale.contains(&section), "the section is out of date: {stale:?}");
    let place = |h: &Harness, view: u64| h.app.session.drawing("drawing.inspect").unwrap().view_centre(view).unwrap();
    for selected in [false, true] {
        h.app.session.selection.clear();
        if selected {
            select_only(&mut h, section);
        }
        h.app.set_status("", false);
        let (parent, cut, undo) = (place(&h, front), section_kept(&h, section), h.app.session.undo.len());
        h.step(&json!({"drag": [on_screen(140.0, 182.0), on_screen(150.0, 182.0)], "steps": 6})).unwrap();
        settle(&mut h);
        assert_eq!(place(&h, front), parent, "selected {selected}: the parent stays");
        assert_eq!(section_kept(&h, section), cut, "selected {selected}: and so does the cut");
        assert_eq!(h.app.session.undo.len(), undo, "selected {selected}: nothing to undo");
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(status, tr!("ui.drawing_section.out_of_date"), "selected {selected}: it says why");
    }
}

/// A drag that starts on the cutting line of a section selected with other things moves them all
/// together (#32740), as from anything selected: the parent under the line stays, unselected.
#[test]
fn a_drag_on_the_line_of_one_of_several_selected_things_moves_them_together() {
    let (mut h, front, section) = plate_section(full_line());
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "N"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    let both = vec![Sel::Drawing { drawing, object: section }, Sel::Drawing { drawing, object: note }];
    h.app.session.selection = both.clone();
    h.frames(2);
    let place = |h: &Harness, view: u64| h.app.session.drawing("drawing.inspect").unwrap().view_centre(view).unwrap();
    let note_at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).unwrap().at);
    let (parent, cut, from, text) = (place(&h, front), section_kept(&h, section).0, place(&h, section), note_at(&h));
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(140.0, 182.0), on_screen(150.0, 182.0)], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!(h.app.session.selection, both, "still the two selected");
    assert_eq!(place(&h, front), parent, "the parent stays");
    assert_eq!(section_kept(&h, section).0, cut, "the cut is where it was: the view moved");
    assert!((note_at(&h) - text - Vec2::new(10.0, 0.0)).len() < 0.5, "the note went along: {:?}", note_at(&h));
    assert!(place(&h, section) != from, "and so did the section view");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// A selected note that a cutting line crosses keeps its own drag (#32740): the section is not taken
/// and its cut stays.
#[test]
fn a_selected_note_under_a_cutting_line_keeps_its_drag() {
    let (mut h, _, section) = plate_section(full_line());
    let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [136, 178], "content": "NOTE"})).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(&mut h);
    select_only(&mut h, note);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let drawn = objects.iter().find(|one| one.object == note).unwrap().bounds_mm;
    let press = Vec2::new(140.0, drawn.center().y);
    assert!(drawn.contains(press), "the line crosses the note: {drawn:?}");
    let from = h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).unwrap().at;
    let cut = section_kept(&h, section).0;
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [on_screen(press.x, press.y), on_screen(press.x + 20.0, press.y)], "steps": 6})).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing: drawing.id, object: note }], "the note is still what is selected");
    assert!((drawing.notes.by_id(note).unwrap().at[0] - from[0] - 20.0).abs() < 0.5, "it moved: {:?}", drawing.notes.by_id(note).unwrap().at);
    assert_eq!(section_kept(&h, section).0, cut, "the cut stays");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// Adds a sheet note with the middle of its text over `p`, where [`drag_placed`] takes hold of it, and
/// checks that it is there: its id.
fn note_over(h: &mut Harness, p: Vec2) -> u64 {
    let note = json!({"anchor": {"sheet": "Sheet 1"}, "at": [p.x, p.y], "content": "NOTE", "align": "centre"});
    let note = h.app.run("drawing.note.add", note).unwrap();
    let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    settle(h);
    let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
    let objects = drawing_scene::extract(&mut h.app.session, sheet).unwrap().objects;
    let drawn = objects.iter().find(|one| one.object == note).unwrap().bounds_mm;
    assert!(drawn.contains(p), "the note lies over {p:?}: {drawn:?}");
    assert!(((drawn.min.x + drawn.max.x) * 0.5 - p.x).abs() < 0.5, "its middle is over {p:?}: {drawn:?}");
    note
}

/// A note that lies over a cutting line is on top of it (#32741): a click on it selects the note, and a
/// drag moves the note, with nothing selected first and with the section selected. The cut stays, and
/// beside the note the line is still the section's.
#[test]
fn a_note_over_a_cutting_line_is_clicked_and_dragged_itself() {
    let (mut h, front, section) = plate_section(json!({"kind": "full", "points": [[50.0, -60.0], [50.0, 80.0]], "arrows": "right"}));
    // The line runs up x 140 from 145 to 215 on the sheet, its grips at both ends and at 180.
    let cut = section_kept(&h, section).0;
    let note = note_over(&mut h, Vec2::new(140.0, 160.0));
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.step(&json!({"click": on_screen(140.0, 160.0)})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: note }], "a click on the note");
    h.step(&json!({"click": on_screen(140.0, 168.0)})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: section }], "a click on the line beside it");

    let at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).unwrap().at);
    for selected in [None, Some(section)] {
        h.app.session.selection = selected.map(|object| Sel::Drawing { drawing, object }).into_iter().collect();
        h.frames(2);
        let from = at(&h);
        drag_placed(&mut h, note, ObjectKind::Note, Vec2::new(20.0, 0.0));
        assert!((at(&h) - from - Vec2::new(20.0, 0.0)).len() < 0.5, "with {selected:?} selected, the note moved: {:?}", at(&h));
        assert_eq!(section_kept(&h, section).0, cut, "with {selected:?} selected, the cut stays");
        h.app.run("edit.undo", json!({})).unwrap();
        settle(&mut h);
    }

    // So does a weld symbol, by its text over the line.
    let known = cut_now(&mut h, section).over;
    let text = |h: &mut Harness| {
        let over = cut_now(h, section).over;
        let corners = over.iter().find(|one| !known.contains(one)).expect("the weld symbol's text on the sheet");
        (corners[0] + corners[2]) * 0.5
    };
    let weld = add_weld_symbol(&mut h, &solidcraft_engine::doc::ids::encode(front), [0.0, 25.0]);
    settle(&mut h);
    let over_line = json!([140.0 - text(&mut h).x, 25.0]);
    h.app.run("drawing.manual_weld.edit", json!({"weld": solidcraft_engine::doc::ids::encode(weld), "set": {"at": over_line}})).unwrap();
    settle(&mut h);
    let grab = text(&mut h);
    assert!((grab.x - 140.0).abs() < 0.5 && grab.y < 214.0, "its text is over the line: {grab:?}");
    let at = |h: &Harness| Vec2::from(h.app.session.drawing("drawing.inspect").unwrap().weld_annotation(weld).unwrap().at);
    let (from, undo) = (at(&h), h.app.session.undo.len());
    h.app.session.selection.clear();
    h.step(&json!({"drag": [on_screen(grab.x, grab.y), on_screen(grab.x + 20.0, grab.y)], "steps": 6})).unwrap();
    h.frames(2);
    assert!((at(&h) - from - Vec2::new(20.0, 0.0)).len() < 0.5, "the weld symbol moved: {from:?} -> {:?}", at(&h));
    assert_eq!((section_kept(&h, section).0, h.app.session.undo.len()), (cut, undo + 1), "the cut stays, in one undo step");
}

/// A double-click on a note that lies over a section's arrow edits the note's text (#32741): the section
/// isn't flipped.
#[test]
fn double_clicking_a_note_over_an_arrow_edits_the_note_not_the_section() {
    let (mut h, _, section) = plate_section(full_line());
    let (base, tip) = cut_now(&mut h, section).arrows_mm()[0];
    let middle = base.lerp(tip, 0.5);
    note_over(&mut h, middle);
    let (before, undo) = (section_kept(&h, section), h.app.session.undo.len());
    h.step(&json!({"click": on_screen(middle.x, middle.y), "double": true})).unwrap();
    h.frames(4);
    assert!(crate::dim_view::editing(), "the note's text box opens");
    assert_eq!((section_kept(&h, section), h.app.session.undo.len()), (before, undo), "nothing flipped");
}

/// The real-use case (#32740): a plate's top view at 1:1 with holes along a level cut, a right view,
/// and a detail of the section. A drag on the cut line where it crosses the plate, clear of every
/// hole, takes the section and moves its whole line, as on the plain plate above.
#[test]
fn a_drag_on_a_level_cut_across_a_holed_plate_moves_the_whole_cut() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 900}));
    h.app.run("solid.box", json!({"length": 160, "width": 100, "height": 12, "body_name": "Plate"})).unwrap();
    h.app
        .run("solid.cylinder", json!({"diameter": 50, "height": 30, "base": [80, 50, 12], "axis": "Z", "operation": "join", "targets": ["Plate"]}))
        .unwrap();
    h.app
        .run("solid.cylinder", json!({"diameter": 30, "height": 60, "base": [80, 50, -5], "axis": "Z", "operation": "cut", "targets": ["Plate"]}))
        .unwrap();
    for [x, y] in [[12, 12], [148, 12], [12, 88], [148, 88], [40, 50], [120, 50]] {
        let hole = json!({"radius": 3, "height": 20, "base": [x, y, -4], "axis": "Z", "operation": "cut", "targets": ["Plate"]});
        h.app.run("solid.cylinder", hole).unwrap();
    }
    h.app.run("drawing.create", json!({})).unwrap();
    let top = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [120, 205]})).unwrap();
    let top = top["view"].as_str().unwrap().to_owned();
    h.app.run("drawing.view.projected", json!({"parent": top, "side": "right"})).unwrap();
    let line = json!({"kind": "full", "points": [[-10.0, 50.0], [170.0, 50.0]], "arrows": "left"});
    let made = h.app.run("drawing.view.section", json!({"parent": top, "line": line})).unwrap();
    let section_id = made["view"].as_str().unwrap().to_owned();
    let section = solidcraft_engine::doc::ids::decode(&section_id).unwrap();
    let detail = json!({"parent": section_id, "boundary": {"circle": {"centre": [55, 12], "radius": 8}}, "scale": "3:1", "place": {"at": [330, 80]}});
    h.app.run("drawing.view.detail", detail).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    h.app.session.selection.clear();
    h.frames(2);
    let (_, letter, place) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    // On the line 20 mm in from the plate's left edge (x 40 on the sheet), dragged 10 mm down.
    h.step(&json!({"drag": [on_screen(60.0, 205.0), on_screen(60.0, 195.0)], "steps": 30})).unwrap();
    settle(&mut h);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    assert_eq!(h.app.session.selection, vec![Sel::Drawing { drawing, object: section }], "the section is taken");
    let now = cut_now(&mut h, section).points_mm();
    assert!(now.iter().all(|p| (p.y - 195.0).abs() < 0.05), "the whole cut moved down 10 mm: {now:?}");
    let (_, letter_now, place_now) = section_kept(&h, section);
    assert_eq!((letter_now, place_now), (letter, place), "letter and place kept");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// A selected section's cutting line's end goes where it is dragged (#32740, Q4): one
/// `drawing.view.edit`, one undo step, the section keeping its letter and its place; Undo puts the
/// line back.
#[test]
fn dragging_a_cutting_lines_end_moves_the_cut_in_one_undo_step_and_keeps_letter_and_place() {
    let (mut h, _, section) = plate_section(full_line());
    select_only(&mut h, section);
    let (before, letter, place) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [{"handle": "cut_end_1"}, on_screen(146.0, 192.0)], "steps": 6})).unwrap();
    settle(&mut h);
    assert!(near_points(&cut_now(&mut h, section).points_mm(), &[(140.0, 170.0), (146.0, 192.0)], 0.05), "{:?}", cut_now(&mut h, section));
    let (line, letter_now, place_now) = section_kept(&h, section);
    assert_ne!(line, before);
    assert_eq!((letter_now, place_now), (letter, place), "letter and place kept");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(section_kept(&h, section).0, before, "undone in one step");
}

/// A half line's leg slides square to itself and its corner slides both legs (#32740): each drag one
/// undo step, the turn square on the parent's plane every time.
#[test]
fn sliding_a_half_lines_leg_and_corner_keeps_it_square() {
    let (mut h, _, section) = plate_section(half_line());
    select_only(&mut h, section);
    let undo = h.app.session.undo.len();
    let leg = crate::scenario::handle_at("cut_leg_0").expect("the first leg's slide grip");
    let to = egui::pos2(leg.x + 5.0, leg.y - 6.0);
    h.step(&json!({"drag": [[leg.x, leg.y], [to.x, to.y]], "steps": 6})).unwrap();
    settle(&mut h);
    let slid = cut_now(&mut h, section).points_mm();
    assert!((slid[0].x - 125.0).abs() < 0.05 && (slid[1].x - 140.0).abs() < 0.05 && slid[0].y > 181.0, "only up, square to the leg: {slid:?}");
    assert!((slid[0].y - slid[1].y).abs() < 1e-6 && (slid[2] - Vec2::new(140.0, 190.0)).len() < 0.05, "{slid:?}");
    select_only(&mut h, section);
    h.step(&json!({"drag": [{"handle": "cut_corner_1"}, on_screen(143.0, slid[1].y)], "steps": 6})).unwrap();
    settle(&mut h);
    let cornered = cut_now(&mut h, section).points_mm();
    assert!((cornered[1].x - 143.0).abs() < 0.05 && (cornered[2].x - 143.0).abs() < 0.05 && (cornered[0].x - 125.0).abs() < 0.05, "{cornered:?}");
    let (line, ..) = section_kept(&h, section);
    let &[a, b, c] = line.points() else { panic!("three points: {line:?}") };
    assert!((b - a).dot(c - b).abs() < 1e-6, "square at the corner: {line:?}");
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step each");
}

/// A double-click on a section's arrow flips it (#32740, Q1): its arrows go to the line's other side,
/// in one undo step, and the section keeps its letter and its place (Q9).
#[test]
fn double_clicking_an_arrow_flips_the_section_in_one_undo_step() {
    let (mut h, _, section) = plate_section(full_line());
    let (before, letter, place) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    let (base, tip) = cut_now(&mut h, section).arrows_mm()[0];
    let middle = base.lerp(tip, 0.5);
    h.step(&json!({"click": on_screen(middle.x, middle.y), "double": true})).unwrap();
    settle(&mut h);
    let (line, letter_now, place_now) = section_kept(&h, section);
    let flipped = before.flipped().unwrap();
    assert_eq!(line.arrows(), flipped.arrows(), "the arrows flip");
    assert!(line.points().iter().zip(flipped.points()).all(|(a, b)| (*a - *b).len() < 1e-9), "{line:?}");
    assert_eq!((letter_now, place_now), (letter, place), "letter and place kept");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// An arrow dragged across its line flips the section too (#32740, Q1); dragged and let go on its own
/// side, it changes nothing.
#[test]
fn dragging_an_arrow_across_the_line_flips_the_section() {
    let (mut h, _, section) = plate_section(full_line());
    select_only(&mut h, section);
    let (before, ..) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    let arrow = crate::scenario::handle_at("cut_arrow_0").expect("the arrow's grip");
    h.step(&json!({"drag": [[arrow.x, arrow.y], [arrow.x + 4.0, arrow.y]], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo, "on its own side: nothing sent");
    select_only(&mut h, section);
    // The arrows point right (+x on the sheet): across is to the left of the line at x 140.
    let across = on_screen(136.0, 170.0);
    h.step(&json!({"drag": [{"handle": "cut_arrow_0"}, across], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!(section_kept(&h, section).0.arrows(), before.flipped().unwrap().arrows(), "flipped");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// A cutting line the drawing would refuse is never sent (#32740): a half line's end dragged past its
/// turn turns the line towards its arrows. Letting go sends nothing; the status line gives the rule's
/// words, and the line stays as it was.
#[test]
fn a_refused_cutting_line_drag_sends_nothing_and_says_why() {
    let (mut h, _, section) = plate_section(half_line());
    select_only(&mut h, section);
    let (before, ..) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [{"handle": "cut_end_0"}, on_screen(146.0, 180.0)], "steps": 6})).unwrap();
    settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo, "nothing sent");
    assert_eq!(section_kept(&h, section).0, before, "the line as it was");
    let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(said, crate::friendly_error("drawing.view.edit", "a half section's cutting line must turn away from its arrows"));
}

/// While a drag would be refused, all of the reason shows on a plate within the part of the sheet no
/// panel covers, with the pointer as far right as it goes: windows 1280 and 900 pixels wide, at 100%
/// and 150%, in a long language and a right-to-left one (#32741).
#[test]
fn a_refused_drags_reason_stays_in_the_free_area_at_any_window_size_and_scale() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut wrong = Vec::new();
    for language in ["de", "ar"] {
        for (width, height) in [(1280.0, 720.0), (900.0, 600.0)] {
            for scale in [1.0_f32, 1.5] {
                let case = format!("{language}, {width} px at {scale}");
                let (mut h, _, section) = plate_section(half_line());
                h.app.preferences.language = language.into();
                h.screen_scale = Some(scale);
                h.call("ui.resize", json!({"width": width / f64::from(scale), "height": height / f64::from(scale)}));
                h.frames(6);
                select_only(&mut h, section);
                h.app.run("view.home", json!({})).unwrap();
                settle(&mut h);
                h.frames(4);
                let canvas = h.app.viewport.rect.unwrap();
                let free = free_area(&h.app, canvas);
                let grip = || crate::scenario::handle_at("cut_end_0").unwrap_or_else(|| panic!("{case}: the end's grip"));
                // In a small window a panel can lie over the line: the sheet is panned until the line shows.
                if crate::shell::covered(&h.app, grip()) {
                    let usable = crate::shell::host_usable_in(&h.app, Some(free)).unwrap();
                    let pieces = usable.free.iter().map(|piece| crate::panel_runtime::egui_rect(*piece));
                    let room = pieces.max_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
                    let page = &mut h.app.drawing_workspace.page;
                    let there = OnScreen::of(&page.cam, canvas).paper(room.center());
                    page.cam.target.x += 140.0 - there.x;
                    page.cam.target.y += 180.0 - there.y;
                    page.fitted_on = None;
                    h.frames(4);
                }
                let from = grip();
                assert!(!crate::shell::covered(&h.app, from), "{case}: the end's grip at {from:?} is under a panel");
                // Past the line's first end, as far right on the sheet as shows and no panel covers.
                let shows = |p: &Pos2| free.contains(*p) && !crate::shell::covered(&h.app, *p);
                let to = (147..=415).rev().map(|x| Pos2::from(on_screen(f64::from(x), 180.0))).find(shows);
                let to = to.unwrap_or_else(|| panic!("{case}: room on the sheet past the line's end"));
                h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
                h.frame_with(vec![egui::Event::PointerMoved(from + egui::vec2(20.0, 0.0))]);
                h.frame_with(vec![egui::Event::PointerMoved(to)]);
                h.frames(2);
                let plate = crate::scenario::rect_of("sheet:refused").unwrap_or_else(|| panic!("{case}: the reason shows, {from:?} to {to:?}"));
                // Flush against a panel is clear of it.
                let inner = plate.shrink(0.5);
                let corners = [inner.left_top(), inner.right_top(), inner.left_bottom(), inner.right_bottom()];
                if !free.expand(0.5).contains_rect(plate) || corners.iter().any(|corner| crate::shell::covered(&h.app, *corner)) {
                    wrong.push(format!("{case}: {plate:?} in {free:?}, panels {:?}", crate::shell::covered_rects(&h.app)));
                }
                h.frame_with(vec![button(to, false)]);
                settle(&mut h);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The reason a drag would be refused is painted over the lines of the selected section, not under
/// them (#32741): where its plate lies across them, they are all painted before it.
#[test]
fn a_refused_drags_reason_is_painted_over_the_selected_lines() {
    // Whether a triangle of `shapes` in `colour` reaches into `area`.
    fn reaches(shapes: &[egui::epaint::ClippedShape], colour: Color32, area: Rect) -> bool {
        shapes.iter().any(|clipped| {
            let egui::Shape::Mesh(mesh) = &clipped.shape else { return false };
            mesh.indices.as_chunks::<3>().0.iter().any(|corners| {
                let corners = corners.iter().map(|i| &mesh.vertices[*i as usize]);
                corners.clone().all(|v| v.color == colour) && Rect::from_points(&corners.map(|v| v.pos).collect::<Vec<_>>()).intersects(area)
            })
        })
    }
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let accent = Tokens::get().accent;
    let (mut h, _, section) = plate_section(half_line());
    select_only(&mut h, section);
    let from = crate::scenario::handle_at("cut_end_0").expect("the end's grip");
    h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(from + egui::vec2(20.0, 0.0))]);
    let mut crossed = 0;
    // Past the line's turn, beside the line itself and over the section view, which is lit with it.
    for (x, y) in [180.0, 120.0, 100.0, 90.0].into_iter().flat_map(|y| (0..22).map(move |n| (146.0 + 12.0 * f64::from(n), y))) {
        let to = Pos2::from(on_screen(x, y));
        if crate::shell::covered(&h.app, to) {
            continue;
        }
        h.frame_with(vec![egui::Event::PointerMoved(to)]);
        let Some(plate) = crate::scenario::rect_of("sheet:refused") else { continue };
        // Not painted in this frame: nothing is refused there.
        let painted = h.shapes.iter().position(|clipped| matches!(&clipped.shape, egui::Shape::Rect(shape) if shape.rect == plate));
        let Some((under, over)) = painted.map(|at| h.shapes.split_at(at)) else { continue };
        crossed += usize::from(reaches(under, accent, plate));
        assert!(!reaches(over, accent, plate), "({x}, {y}): a selected line over the words");
    }
    assert!(crossed > 0, "the plate lay across a selected line somewhere");
}

/// An end dropped on the other end, or a hair beside it, is refused at 100% and at 150% display scale
/// (#32741): the line stays as it was, and its end can still be taken hold of and moved.
#[test]
fn a_cutting_lines_end_dropped_on_the_other_is_refused_at_any_display_scale() {
    for scale in [1.0, 1.5] {
        let (mut h, _, section) = plate_section(full_line());
        h.screen_scale = Some(scale);
        h.frames(3);
        assert_eq!(h.ctx.pixels_per_point(), scale);
        settle(&mut h);
        select_only(&mut h, section);
        let (before, ..) = section_kept(&h, section);
        let undo = h.app.session.undo.len();
        // The other end is at (140, 170) on the sheet.
        for beside in [0.0, 0.00002, 0.2] {
            h.app.status = None;
            h.frames(30);
            h.step(&json!({"drag": [{"handle": "cut_end_1"}, on_screen(140.0 + beside, 170.0)], "steps": 6})).unwrap();
            settle(&mut h);
            assert_eq!(h.app.session.undo.len(), undo, "{scale}, {beside} mm beside: nothing sent");
            assert_eq!(section_kept(&h, section).0, before, "{scale}, {beside} mm beside: the line as it was");
            let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            assert!(said.contains("0.5 mm"), "{scale}, {beside} mm beside: {said:?}");
        }
        h.step(&json!({"drag": [{"handle": "cut_end_1"}, on_screen(145.0, 188.0)], "steps": 6})).unwrap();
        settle(&mut h);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{scale}: the end still moves");
    }
}

/// Esc during a grip's drag drops it, and so does an undo: letting go then sends nothing (#32740).
#[test]
fn esc_or_undo_during_a_cutting_line_drag_changes_nothing() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let (mut h, _, section) = plate_section(full_line());
    for undo_mid_drag in [false, true] {
        let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "N"})).unwrap();
        settle(&mut h);
        select_only(&mut h, section);
        let (before, ..) = section_kept(&h, section);
        let undo = h.app.session.undo.len();
        let from = crate::scenario::handle_at("cut_end_1").expect("the end's grip");
        h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
        let to = from + egui::vec2(30.0, -20.0);
        h.frame_with(vec![egui::Event::PointerMoved(to)]);
        h.frames(2);
        if undo_mid_drag {
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(2);
        } else {
            h.step(&json!({"key": "Escape"})).unwrap();
        }
        h.frame_with(vec![button(to, false)]);
        settle(&mut h);
        assert_eq!(section_kept(&h, section).0, before, "undo {undo_mid_drag}: the line as it was");
        let expected = if undo_mid_drag { undo - 1 } else { undo };
        assert_eq!(h.app.session.undo.len(), expected, "undo {undo_mid_drag}: nothing sent: {note}");
    }
}

/// A grip's drag runs no command until it is let go (#32740): mid-drag the drawing is as it was and
/// the line is only previewed; the release runs one.
#[test]
fn a_cutting_line_drag_runs_no_command_until_release() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let (mut h, _, section) = plate_section(full_line());
    select_only(&mut h, section);
    let (doc, undo, revision) = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
    let from = crate::scenario::handle_at("cut_end_1").expect("the end's grip");
    h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
    for step in 1..=5 {
        h.frame_with(vec![egui::Event::PointerMoved(from + egui::vec2(4.0 * step as f32, 0.0))]);
    }
    h.frames(2);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision), (doc, undo, revision), "nothing runs mid-drag");
    h.frame_with(vec![button(from + egui::vec2(20.0, 0.0), false)]);
    settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "the release runs one");
}

/// A section selected alone shows its line's grips: its ends, a slide grip on its leg and a grip on
/// each arrow. With another view selected too, or nothing, there are none (#32740).
#[test]
fn a_selected_section_views_line_shows_grips_and_two_selected_show_none() {
    let (mut h, front, section) = plate_section(full_line());
    let grips = || crate::scenario::handles("cut_").into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert!(grips().is_empty(), "nothing selected: {:?}", grips());
    select_only(&mut h, section);
    assert_eq!(grips(), ["cut_end_0", "cut_end_1", "cut_leg_0", "cut_arrow_0", "cut_arrow_1"]);
    let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
    h.app.session.selection = vec![Sel::Drawing { drawing, object: section }, Sel::Drawing { drawing, object: front }];
    h.frames(2);
    assert!(grips().is_empty(), "two selected: {:?}", grips());
}

/// The section's right-click menu, opened on its cutting line, flips it (#32740): one undo step. The
/// line's four rows stand in the submenu Cutting line, none of them in the first list.
#[test]
fn the_section_menu_flips_it() {
    let (mut h, _, section) = plate_section(full_line());
    let (before, letter, place) = section_kept(&h, section);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": on_screen(140.0, 182.0), "button": "right"})).unwrap();
    h.frames(3);
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let submenu = menu.iter().find(|row| row.label == "Cutting line").expect("the submenu");
    let rows: Vec<&str> = submenu.children.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(rows, ["Flip direction", "Make Horizontal", "Make Vertical", "Through View Center"]);
    assert!(menu.iter().all(|row| !rows.contains(&row.label.as_str())), "{:?}", menu_labels(&h));
    crate::context_menu::pick(&mut h.app, "Flip direction").unwrap();
    settle(&mut h);
    let (line, letter_now, place_now) = section_kept(&h, section);
    assert_eq!(line.arrows(), before.flipped().unwrap().arrows());
    assert_eq!((letter_now, place_now), (letter, place));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// Presses `handle` of `object` selected alone, moves it, drops the drag each way (Esc, an undo,
/// another selection, the pan tool) and lets go: `kept` reads the same and nothing was sent, the
/// whole document included. Then the same drag let go as usual moves it in one undo step.
fn drop_each_way(h: &mut Harness, object: u64, handle: &str, kept: &dyn Fn(&Harness) -> String) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    for way in ["escape", "undo", "selection", "pan"] {
        let note = h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "N"})).unwrap();
        settle(h);
        select_only(h, object);
        let (before, undo, document) = (kept(h), h.app.session.undo.len(), h.app.session.doc.to_json());
        let from = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle} is shown"));
        h.frame_with(vec![egui::Event::PointerMoved(from), button(from, true)]);
        let to = from + egui::vec2(30.0, -20.0);
        h.frame_with(vec![egui::Event::PointerMoved(to)]);
        h.frames(2);
        match way {
            "escape" => {
                h.step(&json!({"key": "Escape"})).unwrap();
            }
            "undo" => {
                h.app.run("edit.undo", json!({})).unwrap();
            }
            "selection" => h.app.session.selection.clear(),
            _ => h.app.viewport.nav = Some(crate::viewport::NavMode::Pan),
        }
        h.frames(2);
        h.frame_with(vec![button(to, false)]);
        h.app.viewport.nav = None;
        settle(h);
        assert_eq!(kept(h), before, "{handle}, {way}: as it was");
        let expected = if way == "undo" { undo - 1 } else { undo };
        assert_eq!(h.app.session.undo.len(), expected, "{handle}, {way}: nothing sent: {note}");
        // The undo took the note back; nothing else changed anything.
        assert!(way == "undo" || h.app.session.doc.to_json() == document, "{handle}, {way}: the document as it was");
    }
    select_only(h, object);
    let (before, undo) = (kept(h), h.app.session.undo.len());
    let from = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle} is shown again"));
    let by = egui::vec2(30.0, -20.0);
    drag_in_frames(h, from, by, 6);
    release(h, from + by);
    settle(h);
    assert_ne!(kept(h), before, "{handle}: the next drag moves it");
    assert_eq!(h.app.session.undo.len(), undo + 1, "{handle}: in one undo step");
}

/// Other input in the middle of a grip's drag (#32740). The wheel and the middle button neither zoom
/// nor pan the sheet under it. A middle click drops the drag; after the wheel, a lost focus, or a
/// pointer that leaves the window, letting go still moves the line once, and the grip stays there.
#[test]
fn a_cutting_line_drag_meets_the_wheel_the_middle_button_a_lost_focus_and_the_windows_edge() {
    use egui::PointerButton::{Middle, Primary};
    let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
    let (mut h, _, section) = plate_section(full_line());
    for (way, sent) in [("wheel", 1), ("middle", 0), ("focus", 1), ("gone", 1), ("outside", 1)] {
        select_only(&mut h, section);
        let (before, ..) = section_kept(&h, section);
        let (undo, sheet) = (h.app.session.undo.len(), [on_screen(0.0, 0.0), on_screen(420.0, 297.0)]);
        let from = crate::scenario::handle_at("cut_end_1").expect("the end's grip");
        let mut to = from + egui::vec2(12.0, -20.0);
        drag_in_frames(&mut h, from, to - from, 6);
        match way {
            "wheel" => {
                for _ in 0..2 {
                    h.frame_with(vec![egui::Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, 120.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    }]);
                }
            }
            "middle" => {
                h.frame_with(vec![button(to, Middle, true)]);
                to += egui::vec2(25.0, 15.0);
                h.frame_with(vec![egui::Event::PointerMoved(to)]);
                h.frame_with(vec![button(to, Middle, false)]);
            }
            "focus" => {
                h.window_unfocused = true;
                h.frames(2);
                h.window_unfocused = false;
            }
            "gone" => {
                h.frame_with(vec![egui::Event::PointerGone]);
                h.frames(2);
                h.frame_with(vec![egui::Event::PointerMoved(to)]);
            }
            _ => {
                to.y = -30.0;
                h.frame_with(vec![egui::Event::PointerMoved(to)]);
            }
        }
        h.frames(2);
        assert_eq!([on_screen(0.0, 0.0), on_screen(420.0, 297.0)], sheet, "{way}: the sheet stays put under the drag");
        h.frame_with(vec![button(to, Primary, false)]);
        settle(&mut h);
        assert_eq!(h.app.session.undo.len(), undo + sent, "{way}: undo steps");
        let after = section_kept(&h, section).0;
        assert_eq!(after != before, sent == 1, "{way}: whether the line moved");
        h.frame_with(vec![egui::Event::PointerMoved(from + egui::vec2(-60.0, 40.0))]);
        h.frames(2);
        assert_eq!((section_kept(&h, section).0, h.app.session.undo.len()), (after, undo + sent), "{way}: the grip was let go");
        if sent == 1 {
            h.app.run("edit.undo", json!({})).unwrap();
            settle(&mut h);
            assert_eq!(section_kept(&h, section).0, before, "{way}: one undo puts it back");
        }
    }
}

/// Every set on the shared grips (#32740), a detail's region, a cutting line, a placed symbol and a
/// centre mark's arms, drops its drag on Esc, an undo, another selection and the pan tool: letting go
/// then sends nothing, and the next drag works.
#[test]
fn each_grip_set_cancels_on_undo_selection_and_navigation() {
    let (mut h, front) = plate_sheet();
    let detail = selected_detail(&mut h, &front, json!({"circle": {"centre": [140, 180], "radius": 10}}));
    let region = move |h: &Harness| format!("{:?}", h.app.session.drawing("drawing.inspect").unwrap().view(detail).map(|view| &view.kind));
    drop_each_way(&mut h, detail, "detail_region_radius", &region);

    let (mut h, _, section) = plate_section(full_line());
    drop_each_way(&mut h, section, "cut_end_1", &move |h| format!("{:?}", section_kept(h, section)));

    let (mut h, _) = plate_sheet();
    let symbol = placed_symbol(&mut h, false, json!({}));
    drop_each_way(&mut h, symbol, "symbol_turn", &move |h| format!("{:?}", placement(h, symbol)));

    let (mut h, front) = holed_plate_dimensioning();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    let mark = h.app.run("drawing.center_mark.add", json!({"view": front, "edge": [56, 0, 10], "overshoot_mm": 2.0})).unwrap()["mark"].clone();
    let mark = solidcraft_engine::doc::ids::decode(mark.as_str().unwrap()).unwrap();
    let arms = move |h: &Harness| format!("{:?}", h.app.session.drawing("drawing.inspect").unwrap().centre_mark(mark));
    drop_each_way(&mut h, mark, "centre_end_+x", &arms);
}

/// #36403: a drawing saved with ASME by 0.69.0 keeps its old border. Choosing ASME again in the
/// frame tool's panel gives its sheets ASME's zones; once they have them, the same choice changes
/// nothing.
#[test]
fn choosing_asme_again_gives_an_older_asme_drawing_its_zones() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/asme-zone-strip-0.69.0.sc");
    h.app.run("doc.open", json!({"path": path})).unwrap();
    h.app.run("drawing.open", json!({"drawing": "Saved ASME"})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.gdt"));
    h.frames(4);
    let keeps = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().keeps_saved_zones();
    let choose_asme = |h: &mut Harness| {
        crate::test_support::click(h, "drawing:gdt:standard");
        crate::test_support::click(h, "drawing:gdt:standard:asme");
    };
    assert!(keeps(&h), "opened with its old border");
    choose_asme(&mut h);
    assert!(!keeps(&h), "ASME chosen again");
    let steps = h.app.session.undo.len();
    choose_asme(&mut h);
    assert_eq!(h.app.session.undo.len(), steps, "nothing left to change");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(keeps(&h), "undo brings the old border back");
}

/// A flanged bush in a component, Part (#33758): a shaft Ø30 x 40 on a flange Ø60 x 8, a Ø12 bore
/// through both, and four Ø9 bolt holes on a Ø45 circle at 45°. On an A3 sheet at 1:1: section A-A
/// through its axis, centred at (280, 145), so paper x is 280 + x and y is 125 + z; and section B-B
/// across the shaft at z = 20, looking down at the flange, centred at (280, 60). The harness and
/// the part's occurrence.
fn sectioned_bush_sheet() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
    let mut cylinder = |radius: f64, height: f64, base: [f64; 3], operation: &str| {
        let mut p = json!({"radius": radius, "height": height, "base": base, "axis": "Z", "operation": operation});
        if operation == "new" {
            p["body_name"] = json!("Bush");
        } else {
            p["targets"] = json!(["Bush"]);
        }
        h.app.run("solid.cylinder", p).unwrap();
    };
    cylinder(15.0, 40.0, [0.0, 0.0, 0.0], "new");
    cylinder(30.0, 8.0, [0.0, 0.0, 0.0], "join");
    cylinder(6.0, 42.0, [0.0, 0.0, -1.0], "cut");
    let on_circle = 22.5 * std::f64::consts::FRAC_1_SQRT_2;
    for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
        cylinder(4.5, 10.0, [x * on_circle, y * on_circle, -1.0], "cut");
    }
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    let top = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [100, 230]})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [100, 80]})).unwrap();
    let full = |parent: &Value, points: Value, arrows: &str, at: [f64; 2]| json!({"parent": parent["view"], "line": {"kind": "full", "points": points, "arrows": arrows}, "place": {"at": at}});
    h.app.run("drawing.view.section", full(&top, json!([[-40, 0], [40, 0]]), "left", [280.0, 145.0])).unwrap();
    h.app.run("drawing.view.section", full(&front, json!([[-40, 20], [40, 20]]), "right", [280.0, 60.0])).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    (h, part)
}

/// The edge of the bush the circle of radius `radius` about `centre` is, as a drawing record names it.
fn bush_round_edge(h: &Harness, part: u64, centre: [f64; 3], radius: f64) -> solidcraft_engine::doc::drawing::dimension::ModelEdge {
    use cad_geom::vec_geom::Vec3Geom;
    use solidcraft_engine::doc::drawing::dimension::EdgePick;
    let centre = cad_values::Vec3::from(centre);
    let state = h.app.session.model.state();
    let mesh = state.body("Bush").unwrap().mesh();
    let index = mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - radius).abs() < 1e-6)).unwrap();
    h.app.session.doc.edge_reference(&h.app.session.model, &EdgePick::Index { body: "Bush".into(), index }, &[part]).unwrap()
}

/// On a section, the Dimension tool picks the lines drawn under the pointer (#33758): the bore's
/// two walls are its Ø12, and the flange's top and bottom, seen edge-on, are 8 apart. Walls on one
/// axis measure across: the shaft's wall is 9 thick beside the bore, the flange steps 15 out from
/// the shaft, and from the flange's wall across the axis to the shaft's it is 45. Before, the cut
/// half's own numbers named other edges of the part: the second wall was refused, and a Ø9.00 landed
/// on a bolt hole the section doesn't show; walls on one axis were refused.
#[test]
fn dimension_tool_picks_a_sections_walls_where_they_are_drawn() {
    let (mut h, _) = sectioned_bush_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    for (picks, place, text) in [
        ([(274.0, 155.0), (286.0, 155.0)], (280.0, 175.0), "⌀12.00"),
        ([(302.0, 133.0), (302.0, 125.0)], (320.0, 129.0), "8.00"),
        ([(286.0, 155.0), (295.0, 155.0)], (290.0, 175.0), "9.00"),
        ([(295.0, 155.0), (310.0, 129.0)], (302.0, 180.0), "15.00"),
        ([(250.0, 129.0), (295.0, 155.0)], (272.0, 190.0), "45.00"),
    ] {
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        for (x, y) in picks {
            click_paper(&mut h, x, y);
        }
        assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 2, "both lines for {text} are picked: {:?}", status(&h));
        click_paper(&mut h, place.0, place.1);
        assert_eq!(added_dimension(&mut h, &before)["text"], text);
    }
}

/// A shelf's section measures the lines picked (#33758, @dudedagger42's stand-in): a shelf beside a
/// side panel, cut level through the shelf and seen from above at 1:5. The shelf's end line alone is
/// its 300 long edge, and from it to the side panel's inner face is 22. Before, the end line's
/// number named another edge of the shelf, so its length was refused as reading 0, and a pair of
/// lines measured from an edge nobody picked.
#[test]
fn dimension_tool_measures_a_shelfs_section_lines_as_picked() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    let shelf = |name: &str, length: f64, height: f64, corner: [f64; 3]| json!({"length": length, "width": 300.0, "height": height, "corner": corner, "body_name": name});
    h.app.run("solid.box", shelf("Side", 18.0, 500.0, [0.0, 0.0, 0.0])).unwrap();
    h.app.run("solid.box", shelf("Shelf", 378.0, 18.0, [40.0, 0.0, 250.0])).unwrap();
    h.app.run("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a3"}, "orientation": "landscape", "dpi": 300}})).unwrap();
    let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:5", "position_mm": [120, 150]})).unwrap();
    let line = json!({"kind": "full", "points": [[-50, 259], [500, 259]], "arrows": "right"});
    h.app.run("drawing.view.section", json!({"parent": front["view"], "line": line, "place": {"at": [250.0, 150.0]}})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    // The view is centred on the parts (x 0 to 418, so 209) at 1:5; both lines run the view's height.
    let at_x = |x: f64| (250.0 + (x - 209.0) / 5.0) as f32;
    for (picks, place, text) in
        [(vec![at_x(40.0)], (at_x(40.0) + 8.0, 150.0), "300.00"), (vec![at_x(40.0), at_x(18.0)], (at_x(29.0), 190.0), "22.00")]
    {
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        for x in &picks {
            click_paper(&mut h, *x, 150.0);
        }
        assert_eq!(
            crate::drawing_workspace::dimension::picked_shapes(&h.app).len(),
            picks.len(),
            "the lines for {text} are picked: {:?}",
            status(&h)
        );
        click_paper(&mut h, place.0, place.1);
        assert_eq!(added_dimension(&mut h, &before)["text"], text, "{:?}", status(&h));
    }
}

/// On a section across the shaft, a bolt hole seen beyond the cut is dimensioned as that hole
/// (#33758, @dudedagger42's third note): its rim reads Ø9.00, not a size from another edge.
#[test]
fn dimension_tool_reads_a_hole_seen_beyond_a_sections_cut() {
    let (mut h, _) = sectioned_bush_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
    let on_circle = 22.5 * std::f64::consts::FRAC_1_SQRT_2;
    click_paper(&mut h, (280.0 + on_circle + 4.5) as f32, (60.0 + on_circle) as f32);
    assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1, "the rim is picked: {:?}", status(&h));
    click_paper(&mut h, (280.0 + on_circle + 14.0) as f32, (60.0 + on_circle + 10.0) as f32);
    assert_eq!(added_dimension(&mut h, &before)["text"], "⌀9.00", "{:?}", status(&h));
}

/// On a section across the shaft, the cut circles themselves are dimensioned and marked (#33758): the
/// shaft reads Ø30 and the bore Ø12, one click each, and Center Mark marks the shaft by a round edge
/// of its own. Before, the click was refused, as a cylinder seen end-on has no outline.
#[test]
fn a_sections_cut_circles_are_dimensioned_and_marked() {
    let (mut h, part) = sectioned_bush_sheet();
    let on = |radius: f64| {
        let turn = 20f64.to_radians();
        ((280.0 + radius * turn.det_cos()) as f32, (60.0 + radius * turn.det_sin()) as f32)
    };
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    for (radius, text) in [(15.0, "⌀30.00"), (6.0, "⌀12.00")] {
        let before: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        let (x, y) = on(radius);
        click_paper(&mut h, x, y);
        assert_eq!(crate::drawing_workspace::dimension::picked_shapes(&h.app).len(), 1, "the circle for {text} is picked: {:?}", status(&h));
        // Clear of the flange, whose radius is 30.
        click_paper(&mut h, 308.0, 88.0);
        assert_eq!(added_dimension(&mut h, &before)["text"], text, "{:?}", status(&h));
    }
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    let (x, y) = on(15.0);
    click_paper(&mut h, x, y);
    let marks = h.app.session.drawing("drawing.inspect").unwrap().centre_marks.clone();
    assert_eq!(marks.len(), 1, "one mark: {:?}", status(&h));
    let rims = [40.0, 8.0].map(|z| bush_round_edge(&h, part, [0.0, 0.0, z], 15.0));
    assert!(rims.contains(&marks[0].edge), "it marks the shaft: {:?}", marks[0].edge);
}

/// On a section across the shaft, Center Mark marks the bolt hole clicked, beyond the cut (#33758):
/// the mark names that hole's rim on the part, not the cut half's edge of the same number.
#[test]
fn center_mark_tool_marks_a_hole_seen_beyond_a_sections_cut() {
    let (mut h, part) = sectioned_bush_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
    h.frames(4);
    let on_circle = 22.5 * std::f64::consts::FRAC_1_SQRT_2;
    click_paper(&mut h, (280.0 + on_circle + 4.5) as f32, (60.0 + on_circle) as f32);
    let marks = h.app.session.drawing("drawing.inspect").unwrap().centre_marks.clone();
    assert_eq!(marks.len(), 1, "one mark: {:?}", status(&h));
    let holes = [1.0, -1.0].map(|y| bush_round_edge(&h, part, [on_circle, y * on_circle, 8.0], 4.5));
    assert!(holes.contains(&marks[0].edge), "it marks the hole's rim: {:?}", marks[0].edge);
}

/// On a section of the cut face alone, turned into the front view or beside it, Center Mark marks the bolt
/// hole whose circle is clicked. The cut runs halfway up the flange, so the circle is the hole's wall and
/// neither of its rims: the mark names a rim of that hole, and is drawn about the circle clicked.
#[test]
fn center_mark_tool_marks_a_hole_in_a_cut_face_shown_alone() {
    use solidcraft_engine::{doc::ids, drawing_scene, geom::Vec2Geom};
    let on_circle = 22.5 * std::f64::consts::FRAC_1_SQRT_2;
    // The line z = 4 of the front view is at y = 64 on paper.
    for (only, centre) in [("revolved", Vec2::new(100.0, 64.0)), ("removed", Vec2::new(190.0, 150.0))] {
        let (mut h, part) = sectioned_bush_sheet();
        let d = h.app.session.drawing("drawing.inspect").unwrap();
        let front = d.views.iter().find(|v| d.view_centre(v.id).unwrap() == Vec2::new(100.0, 80.0)).map(|v| ids::encode(v.id));
        let mut p = json!({"parent": front, "line": {"kind": "full", "points": [[-40, 4], [40, 4]], "arrows": "right"}, "cut_only": only});
        if only == "removed" {
            p["place"] = json!({"at": [centre.x, centre.y]});
        }
        let view = h.app.run("drawing.view.section", p).unwrap()["view"].clone();
        settle(&mut h);
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.centre_mark"));
        h.frames(4);
        let hole = centre + Vec2::new(on_circle, on_circle);
        click_paper(&mut h, (hole.x + 4.5) as f32, hole.y as f32);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        assert_eq!(d.centre_marks.len(), 1, "{only}: one mark: {:?}", status(&h));
        let mark = &d.centre_marks[0];
        assert_eq!(json!(ids::encode(mark.view)), view, "{only}: on the section");
        let rims = [1.0, -1.0].map(|y| [0.0, 8.0].map(|z| bush_round_edge(&h, part, [on_circle, y * on_circle, z], 4.5)));
        assert!(rims.concat().contains(&mark.edge), "{only}: it names the hole's rim: {:?}", mark.edge);
        let objects = drawing_scene::build(&h.app.session, &d, d.sheets[0].id).unwrap().objects;
        let drawn = objects.iter().find(|o| o.kind == ObjectKind::CentreMark && o.object == mark.id).unwrap().bounds_mm;
        assert!(drawn.center().dist(hole) < 1e-6, "{only}: about {hole:?}: {drawn:?}");
    }
}

/// On a section through the axis, the Balloon tool passes over a bore wall (the bore's outline, not
/// an edge) and points at the flange's rim where its top is drawn edge-on (#33758): the balloon names
/// that rim on the part.
#[test]
fn balloon_tool_points_at_the_edge_drawn_on_a_section() {
    let (mut h, part) = sectioned_bush_sheet();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.balloon"));
    h.frames(4);
    click_paper(&mut h, 274.0, 155.0);
    assert!(!crate::drawing_workspace::balloon::has_pick(&h.app), "a bore wall is an outline: nothing to point at");
    click_paper(&mut h, 302.0, 133.0);
    assert!(crate::drawing_workspace::balloon::has_pick(&h.app), "the flange's top is picked");
    click_paper(&mut h, 330.0, 150.0);
    let balloons = h.app.session.drawing("drawing.inspect").unwrap().balloons.clone();
    assert_eq!(balloons.len(), 1, "{:?}", status(&h));
    assert_eq!(balloons[0].edge, bush_round_edge(&h, part, [0.0, 0.0, 8.0], 30.0), "it points at the flange's rim");
}

/// #38838: with a slot's round end among its two picks, the Dimension tool's panel offers the slot's
/// centre. The slot's ends are at x = 20 and 40: from the plate's left edge its near end reads 20, and
/// with the option on, the slot's centre reads 30. Two edges without a slot don't offer it.
#[test]
fn dimension_tool_measures_from_a_slots_centre_when_asked() {
    use crate::drawing_workspace::dimension::{picked_shapes, set_slot_centres};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 5, "body_name": "Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.slot.center_to_center", json!({"p0": [20, 30], "p1": [40, 30], "width": 8})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5, "operation": "cut"})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [200, 180]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let values = |h: &mut Harness| -> Vec<f64> {
        let ids: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().dimensions.iter().map(|d| d.id).collect();
        let read = |id| h.app.run("drawing.dimension.inspect", json!({"dimension": solidcraft_engine::doc::ids::encode(id)})).unwrap();
        let mut values: Vec<f64> = ids.into_iter().map(read).map(|r| r["value"].as_f64().unwrap()).collect();
        values.sort_by(f64::total_cmp);
        values
    };
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
    h.frames(4);
    // The view's middle, (50, 30) of the plate, is at (200, 180) on paper.
    let (left_edge, near_end, bottom_edge, top_edge) = ((150.0, 165.0), (166.0, 180.0), (200.0, 150.0), (200.0, 210.0));
    for on in [false, true] {
        for (x, y) in [left_edge, near_end] {
            click_paper(&mut h, x, y);
        }
        assert_eq!(picked_shapes(&h.app).len(), 2, "two picks: {:?}", status(&h));
        assert!(set_slot_centres(&mut h.app, on), "a slot's end offers its slot's centre");
        h.frames(2);
        click_paper(&mut h, 160.0, 120.0);
        let want: &[f64] = if on { &[20.0, 30.0] } else { &[20.0] };
        let got = values(&mut h);
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?}: {:?}", status(&h));
    }
    for (x, y) in [bottom_edge, top_edge] {
        click_paper(&mut h, x, y);
    }
    assert!(!set_slot_centres(&mut h.app, true), "no slot is picked");
}

/// A circle or an arc picked with a straight edge is measured from its centre, or from the far side
/// by the panel's choice (#35223). A doorstop 40 wide, 30 high and round above that with radius 20:
/// from the bottom edge the centre reads 30 and the far side 50. The near side, the circle's lowest
/// point, isn't on the arc, so it is refused before the click.
#[test]
fn dimension_tool_measures_to_the_far_side_of_a_round_top() {
    use crate::drawing_workspace::dimension::{RoundEnd, picked_shapes, refusal, set_round_end};
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1400, "height": 900}));
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 30, "body_name": "Stop"})).unwrap();
    let top = json!({"radius": 20, "height": 10, "base": [20, 0, 30], "axis": "Y", "operation": "join", "targets": ["Stop"]});
    h.app.run("solid.cylinder", top).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [140, 150]})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    settle(&mut h);
    let click = |h: &mut Harness, x: f64, y: f64| {
        let at = on_screen(x, y);
        h.step(&json!({"move": at})).unwrap();
        h.frames(2);
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    };
    // At 1:1 the part (x 0..40, z 0..50) is centred on (140, 150): its bottom edge at y = 125 and the
    // round top's centre at (140, 155). The arc is picked 60 degrees up from there.
    for (end, value) in [(RoundEnd::Centre, 30.0), (RoundEnd::Far, 50.0)] {
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.dimension"));
        h.frames(4);
        click(&mut h, 130.0, 125.0);
        click(&mut h, 150.0, 155.0 + 10.0 * 3.0_f64.sqrt());
        assert_eq!(picked_shapes(&h.app).len(), 2, "{end:?}: {:?}", status(&h));
        assert!(set_round_end(&mut h.app, RoundEnd::Near), "the choice is offered");
        h.step(&json!({"move": on_screen(220.0, 150.0)})).unwrap();
        h.frames(2);
        assert!(refusal(&h.app).is_some(), "the arc doesn't reach its near side");
        assert!(set_round_end(&mut h.app, end));
        click(&mut h, 220.0, 150.0);
        let added = h.app.session.drawing("drawing.inspect").unwrap().dimensions.clone();
        let newest = added.iter().map(|d| d.id).find(|&id| {
            let id = solidcraft_engine::doc::ids::encode(id);
            let read = h.app.run("drawing.dimension.inspect", json!({"dimension": id})).unwrap();
            (read["value"].as_f64().unwrap() - value).abs() < 1e-6
        });
        assert!(newest.is_some(), "{end:?}: a dimension reading {value} was placed: {:?}", status(&h));
    }
    assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().dimensions.len(), 2);
}

/// The note panel's Angle field turns a note, shows the turn when it is opened again, refuses what
/// isn't a number of degrees, and levels the note when it is emptied (#34834).
#[test]
fn the_note_panel_turns_a_note_and_levels_it_again() {
    let (mut h, _) = plate_sheet();
    let made = h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[60,40],"content":"Fold line"})).unwrap();
    let id = solidcraft_engine::doc::ids::decode(made["note"].as_str().unwrap()).unwrap();
    let saved = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(id).unwrap().rotation;
    let click = |h: &mut Harness, name: &str| {
        let at = crate::scenario::rect_of(name).unwrap().center();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.frames(2);
    };
    let reopen = |h: &mut Harness| {
        crate::drawing_workspace::edit_object(&mut h.app, "note", id);
        h.frames(4);
    };
    let open = |h: &mut Harness| {
        reopen(h);
        click(h, "dialog:widget:Angle");
        h.step(&json!({"key":"A","cmd":true})).unwrap();
    };
    // What stands in the Angle field.
    let angle = |h: &Harness| {
        let field = crate::scenario::rect_of("dialog:widget:Angle").unwrap();
        h.shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if field.contains(text.visual_bounding_rect().center()) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    open(&mut h);
    h.step(&json!({"text":"-30,5"})).unwrap();
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), 329.5);
    reopen(&mut h);
    assert_eq!(angle(&h), ["329.5°"], "the panel shows the turn it saved");
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), 329.5, "OK on an untouched panel keeps the turn");
    assert!(crate::scenario::rect_of("dialog:widget:Angle").is_none(), "and closes it");
    open(&mut h);
    h.step(&json!({"text":"steep"})).unwrap();
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), 329.5, "OK is off while the angle isn't a number");
    h.step(&json!({"key":"Escape"})).unwrap();
    crate::drawing_workspace::close_panel(&mut h.app);
    h.frames(2);
    open(&mut h);
    h.step(&json!({"key":"Backspace"})).unwrap();
    click(&mut h, "dialog:button::OK");
    assert_eq!(saved(&h), 0.0);
}
