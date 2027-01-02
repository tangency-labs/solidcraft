use super::*;
use crate::scenario::Harness;
use solidcraft_theme::Tokens;
fn fixture() -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1440,"height":1000}));
    h.app.run("solid.box", json!({"length":20,"width":15,"height":10,"body_name":"Subject"})).unwrap();
    super::super::enter(&mut h.app, true).unwrap();
    h.app.run("view.render_stage", json!({"stage":"output"})).unwrap();
    h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
    h.frames(3);
    h
}

fn reveal_inspector_target(h: &mut Harness, target: &str) -> egui::Rect {
    for _ in 0..8 {
        let rect = crate::scenario::rect_of(target).unwrap();
        let panel = super::super::test_panel(&h.app, "render-inspector").unwrap();
        let body = crate::panel_runtime::egui_rect(panel.body.unwrap());
        if body.expand(0.5).contains_rect(rect) {
            return rect;
        }
        let delta = body.center().y - rect.center().y;
        h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":delta}));
        h.frames(20);
    }
    panic!("inspector target {target} is still clipped");
}

fn click_host_control(h: &mut Harness, bounds: solidcraft_engine::panels::LogicalRect) {
    let at = crate::panel_runtime::egui_rect(bounds).center();
    h.step(&json!({"click":[at.x, at.y]})).unwrap();
}

fn ordered_sections(keys: &[&str], app: &SolveApp) {
    let mut bottom = f32::NEG_INFINITY;
    for key in keys {
        let rect = crate::scenario::rect_of(&format!("dialog:section:{}", app.tr_by_id(key))).unwrap();
        assert!(rect.top() >= bottom, "{key} must follow the previous section");
        bottom = rect.bottom();
    }
}

#[test]
fn scene_method_switch_persists_producer_before_output_edit_and_reload() {
    use solidcraft_engine::doc::render_settings::RenderSetup;
    for (from_penumbra, to_penumbra) in [(false, true), (true, false)] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        let backend = |penumbra| {
            if penumbra { RenderSetup::penumbra_backend() } else { solidcraft_engine::render::builtin_backend().id }
        };
        let authored_camera = solidcraft_viewport::Camera { yaw: 0.41, ..Default::default() };
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Studio","set":{
                    "backend": backend(from_penumbra),"width":321,"height":241,"camera":authored_camera,
                    "job":{"method":"gpu_path","options":{"samples":24,"max_depth":5,"seed":37,"denoise":false}}
                }}),
            )
            .unwrap();
        setups::load(&mut h.app);
        assert_eq!(super::super::penumbra_selected(&h.app), from_penumbra);
        let camera = h.app.cam;
        h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
        h.frames(3);
        let history = h.app.session.undo.len();
        let document = h.app.session.doc.clone();
        h.frames(3);
        assert!(Arc::ptr_eq(&document, &h.app.session.doc), "painting Scene must not author a setup");
        h.step(&json!({"click":{"handle":"render:method"}})).unwrap();
        h.frames(2);
        let choice = if to_penumbra { "render:method-penumbra" } else { "render:method-gpu" };
        h.step(&json!({"click":{"handle":choice}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.render.setups["Studio"].backend, backend(to_penumbra));
        assert_eq!(h.app.session.undo.len(), history + 1, "one method selection, one edit");
        assert_eq!(h.app.session.doc.render.setups["Studio"].camera, authored_camera);
        assert_eq!(h.app.cam, camera);
        h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
        h.frames(3);
        let size = "render:size:720";
        reveal_inspector_target(&mut h, size);
        h.step(&json!({"click":{"handle":size}})).unwrap();
        h.frames(3);
        let saved = &h.app.session.doc.render.setups["Studio"];
        assert_eq!((saved.width, saved.height), (1280, 720));
        assert_eq!(saved.backend, backend(to_penumbra));
        assert_eq!(saved.camera, authored_camera);
        assert_eq!(h.app.session.undo.len(), history + 2);
        setups::load(&mut h.app);
        assert_eq!(super::super::penumbra_selected(&h.app), to_penumbra);
        assert_eq!(h.app.render_workspace.view.draft.backend, backend(to_penumbra));
        assert!(h.app.render_workspace.view.job.is_none());
    }
}

#[test]
fn render_workspace_shot_and_scene_widgets_fit_inspector_content_width() {
    let mut h = fixture();
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    super::super::shot::choose_aspect(&mut h.app, &name, 0).unwrap();
    h.app.cam.target = cad_values::Vec3::new(-18.0, 125.5, -18.0);
    let ctx = crate::fonts::test_context();
    let mut textures = std::collections::HashMap::new();
    for width in [350.0, 320.0] {
        for editor in ["scene", "raster", "cpu_raytrace", "gpu_path", "orthographic"] {
            if editor != "scene" {
                h.app.cam.fov = if editor == "orthographic" { 0.0 } else { 0.6 };
                let job = if editor == "orthographic" { "raster" } else { editor };
                let mut job = json!({"method":job});
                if editor == "gpu_path" {
                    job["options"] = json!({"lens":h.app.render_workspace.view.studio.lens});
                }
                let patch = json!({"job":job,"camera":h.app.cam});
                super::super::shot::edit_settings(&mut h.app, &name, patch).unwrap();
                h.app.cam.yaw += 0.1; // Include the changed-camera banner and enabled Update/Revert.
            }
            let before = h.app.session.doc.to_json();
            let content = egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(width, 1600.0));
            let mut widgets = Vec::new();
            for frame in 0..3 {
                crate::scenario::clear_handles();
                let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(content.expand(8.0)), ..Default::default() }, |ui| {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                        ui.painter().rect_filled(content, 0.0, solidcraft_theme::Tokens::get().dialog_body);
                        ui_kit::scope(ui, |ui| {
                            let preceding: std::collections::HashSet<_> = ctx.viewport(|vp| {
                                vp.this_pass.widgets.layers().flat_map(|(_, widgets)| widgets.iter().map(|widget| widget.id)).collect()
                            });
                            if editor == "scene" {
                                scene_controls(&mut h.app, ui);
                            } else {
                                super::super::shot::editor(&mut h.app, ui, &name);
                            }
                            widgets = ctx.viewport(|vp| {
                                vp.this_pass
                                    .widgets
                                    .layers()
                                    .flat_map(|(_, widgets)| widgets.iter().filter(|widget| !preceding.contains(&widget.id)).copied())
                                    .collect()
                            });
                        });
                    });
                });
                ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                output.textures_delta.clear();
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape
                        && [h.app.tr_by_id("render.perspective"), h.app.tr_by_id("render.stage_orthographic"), h.app.tr_by_id("render.shot_distance")]
                            .contains(&text.galley.text())
                    {
                        assert!(!text.galley.elided, "{editor} at {width} pt: {} is truncated", text.galley.text());
                        let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                        assert!(shape.clip_rect.expand(1.0).contains_rect(rect), "{} is clipped: {rect:?}", text.galley.text());
                    }
                }
                if frame == 2
                    && width == 350.0
                    && let Some(dir) = std::env::var_os("SOLIDCRAFT_SHOT_LAYOUT_EVIDENCE")
                {
                    std::fs::create_dir_all(&dir).unwrap();
                    ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, content, &textures)
                        .save(std::path::Path::new(&dir).join(format!("{editor}.png")))
                        .unwrap();
                }
            }
            assert!(widgets.len() > 10, "must inspect actual editor widgets");
            for widget in widgets {
                assert!(
                    widget.rect.left() >= content.left() - 0.5 && widget.rect.right() <= content.right() + 0.5,
                    "{editor} at {width} pt: widget {:?} extends outside {content:?}: {:?}",
                    widget.id,
                    widget.rect
                );
            }
            if editor != "scene" {
                let cells = crate::scenario::rects(&format!("dialog:widget:{}", h.app.tr_by_id("render.shot_target")));
                assert_eq!(cells.len(), 3);
                assert!(cells.windows(2).all(|pair| (pair[0].1.width() - pair[1].1.width()).abs() < 0.5));
            }
            assert_eq!(h.app.session.doc.to_json(), before, "layout must not edit saved intent");
        }
    }
}

#[test]
fn render_settings_keeps_sections_collapsed_from_before_the_inset() {
    let mut h = fixture();
    select_editor(&mut h.app, Editor::Scene);
    let ctx = crate::fonts::test_context();
    // Seed the two saved states in the original scroll area and editor scope.
    let mut output = ctx.run_ui(Default::default(), |ui| {
        egui::ScrollArea::vertical().id_salt(("render_inspector", "scene", h.app.docs.active)).show(ui, |ui| {
            ui.scope(|ui| {
                for section in ["render_quick_setup", "render_scene_stages"] {
                    let id = ui.make_persistent_id(section);
                    ui.ctx().data_mut(|data| data.insert_persisted(id, false));
                }
            });
        });
    });
    output.textures_delta.clear();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        crate::scenario::clear_handles();
        super::super::inspector_panel::shared_body(&mut h.app, ui);
    });
    output.textures_delta.clear();
    ordered_sections(&["render.quick_setup", "render.scene_stages"], &h.app);
    assert!(crate::scenario::rect_of("render:quick:quality:quick").is_none());
    assert!(crate::scenario::rect_of("render:scene:look").is_none());
}

#[test]
fn render_settings_has_an_inset_and_a_foldable_resolution_section() {
    let mut h = fixture();
    select_editor(&mut h.app, Editor::Scene);
    h.frames(3);
    let (title, _) = super::super::inspector_panel::shared_title(&h.app);
    assert_eq!(title, h.app.tr_by_id("render.page_settings"));
    assert_ne!(title, h.app.tr_by_id("render.page_scene"));

    let section = format!("dialog:section:{}", h.app.tr_by_id("render.quick_resolution"));
    let heading = reveal_inspector_target(&mut h, &section);
    let stages = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id("render.scene_stages"))).unwrap();
    let editor = crate::scenario::rect_of("render:editor:scene").unwrap();
    assert!(heading.left() > editor.left() && heading.right() < editor.right());
    assert!((heading.left() - stages.left()).abs() < 0.5);
    assert!(crate::scenario::rect_of("render:quick:resolution").is_some());
    h.step(&json!({"click":{"handle":section}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("render:quick:resolution").is_none());
}

#[test]
fn render_workspace_scene_overview_selection_order_links_and_readiness_are_read_only() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":1600}));
    setups::save(&mut h.app).unwrap();
    h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.frames(3);
    assert_eq!(selected_editor(&h.app), Editor::Scene);
    ordered_sections(&["render.scene_stages", "render.scene_ready", "render.scene_reminders"], &h.app);
    let mut bottom = f32::NEG_INFINITY;
    for id in ["look", "light", "frame", "output"] {
        let rect = crate::scenario::rect_of(&format!("render:scene:{id}")).unwrap();
        assert!(rect.top() >= bottom);
        bottom = rect.bottom();
    }
    for id in ["open-check", "check", "render", "all-shots"] {
        assert!(crate::scenario::rect_of(&format!("render:scene:{id}")).is_some());
    }
    assert!(crate::scenario::rect_of("dialog:note:render.batch_current_settings_help").is_some());
    assert!(super::super::ribbon::action_ready(&h.app, "render.batch").is_ok());
    h.step(&json!({"click":{"handle":"render:scene:frame"}})).unwrap();
    assert!(matches!(h.app.render_workspace.view.selection, super::super::RenderSelection::Shot(_)));
    assert_eq!(selected_editor(&h.app), Editor::Camera);
    h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:scene:output"}})).unwrap();
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Output);
    h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:scene:open-check"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Check);
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Check);
    assert!(crate::scenario::rect_of("render:check").is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.render_workspace.view.job.is_none());
}

#[test]
fn render_workspace_shot_e7_order_disabled_reasons_output_link_and_confirm_remove() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::Raster);
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    h.app.run("view.render_select", json!({"kind":"shot","id":name})).unwrap();
    let before = h.app.session.doc.to_json();
    h.frames(3);
    assert_eq!(selected_editor(&h.app), Editor::Camera);
    assert!(crate::scenario::rect_of("render:job-footer").is_none(), "Shot owns its actions");
    assert!(crate::scenario::rect_of("render:appearance-footer").is_none(), "Appearance footer stays in Appearance");
    let inspector = crate::scenario::rect_of("render:inspector").unwrap();
    let header = super::super::test_panel_header(&h.app, "render-inspector");
    assert!(inspector.contains_rect(header));
    assert!(h.widget(&name).is_some(), "selected Shot names the inspector");
    ordered_sections(&["render.page_camera", "render.shot_lens", "render.shot_exposure_section", "render.stage_frame"], &h.app);
    for key in ["render.shot_lens_raytrace_reason", "render.shot_exposure_reason", "render.shot_selection_reason"] {
        assert!(crate::scenario::rect_of(&format!("dialog:note:{key}")).is_some(), "{key}");
    }
    for id in ["name", "update", "revert", "duplicate", "remove", "output", "distance", "look-selection"] {
        assert!(crate::scenario::rect_of(&format!("render:shot:{id}")).is_some(), "{id}");
    }
    assert!(crate::scenario::rect_of("render:shot:width").is_none(), "size belongs in Output");
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"render:shot:remove"}})).unwrap();
    assert!(confirmation_open(&h.app));
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(!confirmation_open(&h.app));
    assert_eq!(h.app.session.doc.to_json(), before, "cancelling removal keeps the Shot");
    h.step(&json!({"click":{"handle":"render:shot:output"}})).unwrap();
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Output);
    assert_eq!(selected_editor(&h.app), Editor::Output);
}

#[test]
fn render_workspace_shot_camera_controls_save_undo_and_refuse_hostile_values() {
    let mut h = fixture();
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    let before = h.app.session.doc.to_json();
    let camera = solidcraft_viewport::Camera { yaw: 0.7, roll: 0.2, distance: 123.0, ..h.app.cam };
    super::super::shot::set_camera(&mut h.app, &name, camera).unwrap();
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.session.doc.render.setups[&name].camera, camera);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, f64::MAX] {
        let camera = solidcraft_viewport::Camera { distance: value, ..camera };
        assert!(super::super::shot::set_camera(&mut h.app, &name, camera).is_err());
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

#[test]
fn render_workspace_shot_lens_saves_only_lens_and_orthographic_keeps_faded_controls() {
    use solidcraft_engine::doc::render_settings::RenderJob;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    let name = "Lens shot";
    let camera = solidcraft_viewport::Camera { fov: 0.6, ..h.app.cam };
    h.app
        .run("render.settings.set", json!({"name":name,"set":{"camera":camera,"job":{"method":"gpu_path","options":{"samples":128,"seed":42}}}}))
        .unwrap();
    h.app.run("render.camera.set", json!({"camera":camera})).unwrap();
    h.app.follow_view_request(false);
    h.app.run("view.render_select", json!({"kind":"shot","id":name})).unwrap();
    let before = h.app.session.doc.render.setups[name].clone();
    let undo = h.app.session.undo.len();
    h.frames(3);
    h.step(&json!({"widget":h.app.tr_by_id("render.shot_dof")})).unwrap();
    let mut expected = before.clone();
    if let Some(RenderJob::GpuPath { options, .. }) = &mut expected.job {
        options.lens = Some(h.app.render_workspace.view.studio.lens);
    }
    assert_eq!(h.app.session.doc.render.setups[name], expected);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.render.setups[name], before);
    h.app.cam.fov = 0.0;
    h.frames(3);
    for key in ["render.shot_fov_reason", "render.shot_lens_perspective_reason"] {
        assert!(crate::scenario::rect_of(&format!("dialog:note:{key}")).is_some(), "{key}");
    }
    assert_eq!(h.app.session.doc.render.setups[name], before, "opening must not change saved intent or method");
}
#[test]
fn inspector_dispatch_has_one_editor_per_selection_independent_of_every_stage() {
    use super::super::{RenderSelection, Stage};
    for dark in [false, true] {
        for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
            let mut h = fixture();
            h.app.preferences.theme = if dark { "dark" } else { "light" }.into();
            h.app.ui.layout = layout;
            h.call("ui.resize", json!({"width":1440,"height":1000}));
            super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
            super::super::light::edit(&mut h.app, "render.lights.add", None, Some(json!({"kind":"point"}))).unwrap();
            let light = super::super::light::rows(&h.app).unwrap().last().unwrap().id.clone();
            let shot = h.app.render_workspace.view.name.clone();
            let before = h.app.session.doc.to_json();
            let undo = (h.app.session.undo.len(), h.app.session.redo.len());
            for (selection, kind) in [
                (RenderSelection::Nothing, "scene"),
                (RenderSelection::Object(vec![solidcraft_engine::Sel::Body { name: "Subject".into() }]), "appearance"),
                (RenderSelection::Environment, "environment"),
                (RenderSelection::Lighting, "lighting"),
                (RenderSelection::Light(light.clone()), "light"),
                (RenderSelection::Shot(shot.clone()), "shot"),
                (RenderSelection::Output, "output"),
                (RenderSelection::Sampling, "sampling"),
                (RenderSelection::Effects, "effects"),
                (RenderSelection::Check, "check"),
                (RenderSelection::Wear, "wear"),
            ] {
                if let RenderSelection::Object(_) = &selection {
                    h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body { name: "Subject".into() }]})).unwrap();
                } else {
                    let mut params = json!({"kind":if kind == "scene" { "nothing" } else { kind }});
                    if let RenderSelection::Light(id) | RenderSelection::Shot(id) = &selection {
                        params["id"] = json!(id);
                    }
                    h.app.run("view.render_select", params).unwrap();
                }
                assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), undo);
                let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
                for stage in Stage::ALL {
                    h.app.run("view.render_stage", json!({"stage":stage.key()})).unwrap();
                    h.frames(3);
                    assert_eq!(h.app.render_workspace.view.selection, selection);
                    let editors = crate::scenario::rects("render:editor:");
                    assert_eq!(editors.len(), 1, "{kind}/{stage:?}: {editors:?}");
                    assert!(crate::scenario::rect_of(&format!("render:editor:{kind}")).is_some());
                    assert!(crate::scenario::rect_of("render:job-footer").is_none());
                    assert!(crate::scenario::rect_of("render:setups").is_none());
                    assert!(crate::scenario::rect_of("render:setup-name").is_none());
                    assert_eq!(crate::scenario::rect_of("render:output-footer").is_some(), kind == "output");
                    assert_eq!(crate::scenario::rect_of("render:appearance-footer").is_some(), kind == "appearance");
                    assert!(h.widget(h.app.tr_by_id("render.studio_title")).is_none());
                    assert_eq!(h.app.render_workspace.view.method, ImageMethod::CpuRaytrace);
                    assert_eq!(h.app.session.doc.to_json(), before);
                    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
                    assert!(h.app.render_workspace.view.job.is_none());
                    assert!(h.app.render_workspace.view.completed.is_none());
                }
                if !dark && layout == crate::ui_kit::LayoutMode::Floating {
                    appearance_inspector_capture(&mut h, &format!("dispatch-{kind}"));
                }
            }
        }
    }
}

#[test]
fn stage_navigation_is_local_and_never_switches_executor_or_overwrites_drafts() {
    let mut h = fixture();
    let before = h.app.session.doc.to_json();
    h.app.render_workspace.view.samples = 37;
    h.app.render_workspace.view.draft.width = 777;
    for stage in super::super::Stage::ALL {
        h.step(&json!({"click":{"handle":format!("render:stage:{}",stage.key())}})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Output);
        assert_eq!(h.app.render_workspace.view.method, ImageMethod::Raster);
        assert_eq!(h.app.render_workspace.view.samples, 37);
        assert_eq!(h.app.render_workspace.view.draft.width, 777);
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

#[test]
fn numerical_editor_saves_before_switch_and_keeps_navigation_camera_explicit() {
    let mut h = fixture();
    h.app.render_workspace.view.name = "A".into();
    setups::save(&mut h.app).unwrap();
    h.app.run("render.settings.set", json!({"name":"B","set":{"width":321,"job":{"method":"raster"}}})).unwrap();
    let before = setups::draft(&h.app).unwrap();
    let camera = before.camera;
    h.app.render_workspace.view.draft.width = 123;
    h.app.cam.yaw += 0.25;
    setups::persist_editor(&mut h.app, &before).unwrap();
    assert_eq!(h.app.session.doc.render.setups["A"].width, 123);
    assert_eq!(h.app.session.doc.render.setups["A"].camera, camera);
    request_action(&mut h.app, PendingAction::Switch("B".into()));
    assert!(confirmation_open(&h.app), "persisting width must not silently discard the camera draft");
    assert_eq!(h.app.render_workspace.view.name, "A");
    h.frames(3);
    h.step(&json!({"widget":h.app.tr_by_id("render.discard_continue")})).unwrap();
    assert_eq!(h.app.render_workspace.view.name, "B");
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Shot("B".into()));
    assert_eq!(h.app.render_workspace.view.draft.width, 321);
    assert_eq!(h.app.session.doc.render.setups["A"].width, 123);
}

#[test]
fn translated_draft_choices_fit_and_keep_the_current_shot() {
    for language in ["es", "de", "fr"] {
        let mut h = fixture();
        h.call("ui.prefs", json!({"language":language}));
        h.call("ui.resize", json!({"width":900,"height":560}));
        h.app.render_workspace.view.name = "A".into();
        setups::save(&mut h.app).unwrap();
        h.app.run("render.settings.set", json!({"name":"B","set":{"width":321,"job":{"method":"raster"}}})).unwrap();
        h.app.render_workspace.view.draft.width = 777;
        request_action(&mut h.app, PendingAction::Switch("B".into()));
        h.frames(3);
        let rect = |name| crate::scenario::rect_of(name).unwrap();
        let message = rect("dialog:report:render-pending-shot");
        let discard = rect("dialog:apply");
        let keep = rect("dialog:cancel");
        let save = rect("dialog:ok");
        assert!(message.bottom() <= discard.top() && discard.left() >= 0.0 && save.right() <= 900.0);
        assert!(discard.right() <= keep.left() && keep.right() <= save.left() && save.bottom() <= 560.0);
        if language == "es" {
            assert!(discard.width() > 170.0, "Spanish discard label clipped: {discard:?}");
        }
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert_eq!(h.app.render_workspace.view.name, "A");
        assert_eq!(h.app.render_workspace.view.draft.width, 777);
        assert!(!confirmation_open(&h.app));
    }
}

#[test]
fn legacy_shot_switch_confirms_transient_inputs_and_current_shot_focus_preserves_them() {
    use solidcraft_engine::render::job::ReflectionMode;
    for kind in ["glass", "maps", "cpu", "camera"] {
        let mut h = fixture();
        h.app.preferences.render_legacy_image_defaults = true;
        h.app.render_workspace.view.name = "A".into();
        super::super::select_image_method(&mut h.app, if kind == "cpu" { ImageMethod::CpuRaytrace } else { ImageMethod::GpuRaytrace });
        setups::save(&mut h.app).unwrap();
        h.app.run("render.settings.set", json!({"name":"B","set":{"width":321,"job":{"method":"raster"}}})).unwrap();
        setups::load(&mut h.app);
        if kind == "cpu" {
            super::super::cpu::set_reflection(&mut h.app, "Subject", Some(ReflectionMode::Mirror)).unwrap();
        } else if kind == "camera" {
            h.app.cam.yaw += 0.25;
        } else {
            let target = materials::read_targets(&mut h.app).unwrap().remove(0);
            let mut binding = materials::Binding::new(target, &h.app);
            binding.glass_enabled = kind == "glass";
            binding.maps_enabled = kind == "maps";
            h.app.render_workspace.view.materials.enabled = true;
            h.app.render_workspace.view.materials.bindings.push(binding);
        }
        let camera = h.app.cam;
        let runtime = format!("{:?}", h.app.render_workspace.view.materials);
        let reflections = h.app.render_workspace.view.raytrace.reflections.clone();
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        switch_shot(&mut h.app, "A".into());
        assert!(!confirmation_open(&h.app), "focusing the current shot must not reload {kind}");
        assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Shot("A".into()));
        assert_eq!(format!("{:?}", h.app.render_workspace.view.materials), runtime);
        assert_eq!(h.app.render_workspace.view.raytrace.reflections, reflections);
        assert_eq!(h.app.cam, camera);
        switch_shot(&mut h.app, "B".into());
        h.frames(3);
        assert!(confirmation_open(&h.app), "unsaved {kind} must be reviewed");
        assert_eq!(h.app.render_workspace.view.name, "A");
        h.step(&json!({"widget":h.app.tr_by_id("render.keep_editing")})).unwrap();
        assert!(!confirmation_open(&h.app));
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert_eq!(format!("{:?}", h.app.render_workspace.view.materials), runtime);
        assert_eq!(h.app.render_workspace.view.raytrace.reflections, reflections);
        assert_eq!(h.app.cam, camera);
        switch_shot(&mut h.app, "B".into());
        h.frames(3);
        h.step(&json!({"widget":h.app.tr_by_id("render.discard_continue")})).unwrap();
        assert_eq!(h.app.render_workspace.view.name, "B");
        assert_eq!(h.app.render_workspace.view.draft.width, 321);
        assert_eq!(h.app.cam, camera, "legacy shot activation keeps the navigation camera after discarding {kind}");
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    }
}

#[test]
fn expired_confirmation_cannot_remove_a_changed_shot() {
    let mut h = fixture();
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    request_action(&mut h.app, PendingAction::Remove(name.clone()));
    h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Later"})).unwrap();
    h.frames(3);
    assert!(h.app.render_workspace.view.inspector.pending.is_none());
    assert!(h.app.session.doc.render.setups.contains_key(&name));
}
#[test]
fn projected_quality_changes_only_requested_budget_fields_and_has_no_runtime_claim() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.cam.fov = 0.6;
    h.app.render_workspace.view.studio.intensity = 0.42;
    h.app.render_workspace.view.draft.exposure_ev = 1.23;
    h.app.render_workspace.view.studio.ambient = [0.11, 0.22, 0.33];
    let before = h.app.session.doc.to_json();
    let camera = h.app.cam;
    let plan = h.app.run("render.quality.prepare", json!({"id":"Q-001","variant":"fixed_samples_png","acknowledge_omissions":true})).unwrap();
    apply_quality(&mut h.app, &plan).unwrap();
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (960, 540));
    assert_eq!(h.app.render_workspace.view.samples, 64);
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.render_workspace.view.studio.intensity, 0.42);
    assert_eq!(h.app.render_workspace.view.studio.ambient, [0.11, 0.22, 0.33]);
    assert_eq!(h.app.render_workspace.view.draft.exposure_ev, 1.23);
    assert_eq!(h.app.session.doc.to_json(), before);
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    assert!(apply_quality(&mut h.app, &plan).is_err());
}
#[test]
fn complete_native_studio_can_be_reviewed_and_applied_from_real_ui_controls() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    setups::save(&mut h.app).unwrap();
    library::open_category(&mut h.app, "native_scenes");
    h.frames(4);
    h.step(&json!({"click":{"handle":"render:light:NATIVE-STUDIO-002"}})).unwrap();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"click":{"handle":"render:light:review"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.render_workspace.view.library.review.is_some());
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(!h.app.render_workspace.view.draft.stage.is_empty());
    assert!(h.app.render_workspace.view.library.review.is_none());
    assert!(!h.app.render_workspace.view.dirty);
}

#[test]
fn surface_stage_contains_preview_target_plane_repeat_angle_and_method_reason_in_order() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body { name:"Subject".into() }]})).unwrap();
    library::open_category(&mut h.app, "surfaces");
    h.frames(3);
    let before = h.app.session.doc.to_json();
    h.step(&json!({"click":{"handle":"render:library:SURF-001"}})).unwrap();
    h.frames(3);
    let note = crate::scenario::rect_of("dialog:note:surface:note").unwrap();
    let target = crate::scenario::rect_of("render:surface:target").unwrap();
    let plane = crate::scenario::rect_of("render:surface:xy").unwrap();
    let repeat = crate::scenario::rect_of("render:surface:repeat").unwrap();
    let angle = crate::scenario::rect_of("render:surface:grain-angle").unwrap();
    let reason = crate::scenario::rect_of("dialog:note:surface:gpu:reason").unwrap();
    let panel_rect = |instance| crate::panel_runtime::egui_rect(super::super::test_panel(&h.app, instance).unwrap().outer);
    assert!(panel_rect("render-library").contains_rect(note));
    assert!(panel_rect("render-inspector").contains_rect(target));
    assert!(!note.intersect(target).is_positive());
    assert!(target.bottom() <= plane.top());
    assert!(plane.bottom() <= repeat.top());
    assert!(repeat.bottom() <= angle.top());
    assert!(angle.bottom() < reason.top());
    assert_eq!(h.app.render_workspace.view.method, ImageMethod::Raster);
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn stage_catalogs_fill_a_290_by_530_panel_and_keep_two_line_labels_inside_tiles() {
    use crate::{scenario, ui_kit};
    use egui::{Pos2, RawInput, Rect, vec2};
    let previous_theme = solidcraft_theme::is_dark();
    for dark in [false, true] {
        for (kind, selected, method, key) in [
            ("appearances", None, ImageMethod::Raster, "render:library:catalog"),
            ("surfaces", None, ImageMethod::Raster, "render:surface:catalog"),
            ("surfaces", Some("SURF-001"), ImageMethod::Raster, "render:surface:catalog"),
            ("physical_profiles", Some("steel-304-plate"), ImageMethod::Raster, "render:surface:catalog"),
            ("native_scenes", None, ImageMethod::Raster, "render:light:catalog"),
            ("native_scenes", Some("NATIVE-STUDIO-002"), ImageMethod::GpuRaytrace, "render:light:catalog"),
        ] {
            let mut h = fixture();
            // Capture the font atlas from its first upload along with panel textures.
            h.ctx = crate::fonts::test_context();
            solidcraft_theme::set_dark(dark);
            h.ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
            super::super::select_image_method(&mut h.app, method);
            library::open_category(&mut h.app, kind);
            h.app.publish_tab_accent(&h.ctx);
            let document = h.app.session.doc.to_json();
            let history = (h.app.session.undo.len(), h.app.session.redo.len());
            let bounds = Rect::from_min_size(Pos2::ZERO, vec2(290.0, 530.0));
            let mut textures = std::collections::HashMap::new();
            let mut output = None;
            let mut unselected_height = 0.0;
            for pass in 0..8 {
                if pass == 4 {
                    unselected_height = scenario::rect_of(&format!("{key}:body")).unwrap().height();
                    if let Some(id) = selected {
                        let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
                        library::choose(&mut h.app, &mut view, kind, id).unwrap();
                        h.app.render_workspace.view.library = view;
                    }
                }
                let mut frame = h.ctx.run_ui(RawInput { screen_rect: Some(bounds), ..Default::default() }, |ui| {
                    scenario::clear_handles();
                    library::shared_library(&mut h.app, ui);
                });
                ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
                frame.textures_delta.clear();
                output = Some(frame);
            }
            let panel = bounds;
            let content = scenario::rect_of(&format!("{key}:content")).unwrap();
            let body = scenario::rect_of(&format!("{key}:body")).unwrap();
            let footer = scenario::rect_of(&format!("{key}:footer")).unwrap();
            assert!(body.height() >= 0.7 * (content.height() - footer.height()), "{kind} {selected:?}: {content:?} {body:?} {footer:?}");
            assert!(panel.expand(0.5).contains_rect(body) && panel.expand(0.5).contains_rect(footer), "{kind}: {panel:?} {body:?} {footer:?}");
            assert!(body.bottom() <= footer.top() + 0.1, "{kind}: overlapping body and footer");
            assert!((content.bottom() - footer.bottom()).abs() <= 1.0, "{kind}: footer is not at the bottom");
            if key == "render:surface:catalog" {
                let row = scenario::rect_of("render:library:SURF-001").or_else(|| scenario::rect_of("render:library:steel-304-plate")).unwrap();
                assert!(body.height() >= row.height() * 3.0, "three complete list rows must remain visible");
                if selected.is_some() {
                    assert!(body.height() < unselected_height, "selecting a resource must make room for its detail card");
                }
            } else {
                let labels: Vec<_> = scenario::rects("render:").into_iter().filter(|(name, _)| name.ends_with(":galley")).collect();
                assert!(labels.len() >= 3, "{kind}: missing tile captions");
                for (name, galley) in labels {
                    let id = name.strip_suffix(":galley").unwrap();
                    let tile = scenario::rect_of(id).unwrap();
                    let label = scenario::rect_of(&format!("{id}:label")).unwrap();
                    assert!(tile.contains_rect(label) && label.expand(0.1).contains_rect(galley), "{name}: {tile:?} {label:?} {galley:?}");
                }
                let frame = output.as_ref().unwrap();
                let captions: Vec<_> = crate::test_support::text_shapes(frame).filter(|text| text.galley.job.wrap.max_rows == 2).collect();
                assert!(captions.iter().any(|text| text.galley.rows.len() == 2), "{kind}: exercise a two-line caption");
                assert!(captions.iter().all(|text| text.galley.rows.len() <= 2 && !text.galley.job.wrap.break_anywhere));
                let note =
                    h.app.tr_by_id(if kind == "appearances" { "render.stage_layout.appearance_note" } else { "render.stage_layout.studio_note" });
                let note = crate::test_support::text_shapes(frame).find(|text| text.galley.job.text == note).unwrap();
                assert_eq!(note.galley.rows.len(), 1, "catalog notes must stay on one line");
            }
            assert_eq!(h.app.session.doc.to_json(), document);
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
            if let Some(dir) = std::env::var_os("SOLIDCRAFT_STAGE_LAYOUT_EVIDENCE") {
                std::fs::create_dir_all(&dir).unwrap();
                let frame = output.unwrap();
                let image = ui_kit::test_raster(&h.ctx, frame.shapes, frame.pixels_per_point, panel, &textures);
                image
                    .save(std::path::Path::new(&dir).join(format!(
                        "{kind}-{}-{}-{}.png",
                        selected.unwrap_or("none"),
                        method.label(),
                        if dark { "dark" } else { "light" }
                    )))
                    .unwrap();
            }
        }
    }
    solidcraft_theme::set_dark(previous_theme);
}

#[test]
fn review_expires_when_the_reviewed_settings_or_document_change() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    library::review::quality(&mut h.app, "Q-002").unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.app.render_workspace.view.draft.width = 333;
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:report:review:stale").is_some());
    let before = h.app.session.doc.to_json();
    let ok = crate::scenario::rect_of("dialog:ok").unwrap().center();
    h.step(&json!({"click":[ok.x,ok.y]})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.render_workspace.view.draft.width, 333);
    assert!(h.app.render_workspace.view.library.review.is_some());
}

#[test]
fn quality_review_is_callable_by_command_and_saves_only_after_acknowledgement() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let mut view = library::View::default();
    library::choose(&mut h.app, &mut view, "quality", "Q-001").unwrap();
    h.app.render_workspace.view.library = view;
    let before = h.app.session.doc.to_json();
    h.app.start("render.quality.prepare");
    h.frames(3);
    assert!(h.app.render_workspace.view.library.review.is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    let saved = &h.app.session.doc.render.setups[&h.app.render_workspace.view.name];
    assert_eq!((saved.width, saved.height), (960, 540));
    assert_eq!(h.app.render_workspace.view.samples, 64);
    assert!(h.app.render_workspace.view.library.review.is_none());

    // Balanced keeps its canonical budget and remains read-only until acknowledged.
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    library::review::quality(&mut h.app, "Q-002").unwrap();
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.library.review.as_ref().unwrap().plan["gpu_options"]["samples"], json!(512));
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.render_workspace.view.samples, 512);
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (1600, 900));
    assert!(h.app.render_workspace.view.library.review.is_none());
    assert!(h.app.render_workspace.view.job.is_none());
}

#[test]
fn physical_review_is_read_only_and_can_be_closed_after_acknowledgement() {
    let mut h = fixture();
    let before = h.app.session.doc.to_json();
    let plan = h.app.run("render.library.physical.prepare", json!({"id":"steel-304-plate","name":"Reference","acknowledge_reference":true})).unwrap();
    library::review::open(&mut h.app, "physical", "304 steel".into(), plan.clone(), library::review::Apply::Physical(plan)).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:note:review:physical").is_some());
    assert!(crate::scenario::rect_of("dialog:apply").is_some());
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.session.doc.user_materials.is_empty());
}

#[test]
fn quality_review_rejects_hostile_ids_and_preserves_the_design() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let before = h.app.session.doc.to_json();
    for id in ["", "../Q-002", "\0", "Q-999999999999999999999999999"] {
        assert!(library::review::quality(&mut h.app, id).is_err());
    }
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.render_workspace.view.library.review.is_none());
}

#[test]
fn saved_optics_removal_requires_confirmation_and_keeps_geometry() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    h.app
        .run(
            "render.optics.bind",
            json!({"name":name,"body_index":0,"body_name":"Subject", "expected_revision":h.app.session.revision,"optics":{"ior":1.4}}),
        )
        .unwrap();
    setups::load(&mut h.app);
    let target = h.app.render_workspace.view.draft.optics.iter().next().unwrap().target.clone();
    let before = h.app.session.doc.to_json();
    let geometry = h.app.session.doc.features.clone();
    let revision = h.app.session.revision;
    library::review::remove(&mut h.app, "render.optics.unbind", json!({"name":name,"target":target,"expected_revision":revision}));
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    library::review::remove(&mut h.app, "render.optics.unbind", json!({"name":name,"target":target,"expected_revision":revision}));
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.session.doc.render.setups[&name].optics.is_empty());
    assert_eq!(h.app.session.doc.features, geometry);
}

#[test]
fn temporary_maps_review_keeps_plane_scale_angle_and_requires_acknowledgement() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let target: materials::Target = serde_json::from_value(h.app.run("render.scene", json!({})).unwrap()["bodies"][0].clone()).unwrap();
    let plan = h
        .app
        .run("render.library.surface.prepare", json!({"id":"SURF-001","body_index":target.ordinal,"body_name":target.name,"plane":"yz","scale":2.5,"rotation_rad":std::f64::consts::FRAC_PI_2}))
        .unwrap();
    let before = h.app.session.doc.to_json();
    library::review::open(
        &mut h.app,
        "maps",
        "Brushed stainless".into(),
        plan,
        library::review::Apply::Maps { id: "SURF-001".into(), target, plane: "yz".into(), scale: 2.5, rotation_rad: std::f64::consts::FRAC_PI_2 },
    )
    .unwrap();
    h.frames(3);
    assert!(h.app.render_workspace.view.materials.bindings.is_empty());
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    let binding = &h.app.render_workspace.view.materials.bindings[0];
    assert!((binding.maps.frame.u[2] - 250.0).abs() < 1e-10);
    assert!((binding.maps.frame.v[1] + 250.0).abs() < 1e-10);
    assert!(binding.maps.frame.u[1].abs() < 1e-10 && binding.maps.frame.v[2].abs() < 1e-10);
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn rig_review_contains_fit_and_consent_controls_in_design_order_without_applying() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let mut view = library::View::default();
    library::choose(&mut h.app, &mut view, "rigs", "RIG-002").unwrap();
    let before = h.app.session.doc.to_json();
    library::review::light(&mut h.app, &view, "RIG-002").unwrap();
    h.frames(3);
    let mut previous = crate::scenario::rect_of("review:sphere").unwrap().bottom();
    for key in ["render:review:center:0", "render:review:extent", "render:review:bounds", "render:review:emitters-only", "render:review:acknowledge"]
    {
        let rect = crate::scenario::rect_of(key).unwrap();
        assert!(rect.top() >= previous, "{key} is out of design order");
        previous = rect.bottom();
    }
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(!h.app.render_workspace.view.library.review.as_ref().unwrap().acknowledged);
}

#[test]
fn returning_between_look_and_light_restores_catalogs_for_the_selected_scope() {
    let mut h = fixture();
    let catalog = h.app.run("appearance.library", json!({})).unwrap();
    let id = catalog["appearances"].as_array().unwrap().iter().find_map(|entry| entry["id"].as_str()).unwrap().to_string();
    let before = h.app.session.doc.to_json();
    library::open_category(&mut h.app, "native_scenes");
    h.frames(3);
    assert!(crate::scenario::rect_of("render:light:NATIVE-STUDIO-001").is_some());
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of(&format!("render:library:{id}")).is_some());
    library::open_category(&mut h.app, "scenes");
    h.frames(3);
    assert!(crate::scenario::rect_of("render:light:SCENE-001").is_some());
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    h.app.run("view.render_stage", json!({"stage":"light"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("render:light:SCENE-001").is_some());
    assert!(crate::scenario::rect_of("dialog:note:render:light:reason").is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn surface_target_dropdown_keeps_the_chosen_body_through_review() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Other"})).unwrap();
    h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body { name:"Subject".into() }]})).unwrap();
    library::open_category(&mut h.app, "surfaces");
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:library:SURF-001"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:surface:target"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:list:Other"}})).unwrap();
    h.frames(3);
    h.step(&json!({"widget":h.app.tr_by_id("render.stage_panels.use_uniform")})).unwrap();
    h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.session.doc.appearances.bodies.contains_key("Other"));
    assert!(!h.app.session.doc.appearances.bodies.contains_key("Subject"));
}
#[test]
fn unsupported_output_is_visible_and_never_fakes_export_or_clamps_intent() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    select_editor(&mut h.app, Editor::Output);
    h.app.render_workspace.view.draft.width = 7000;
    h.app.render_workspace.view.draft.height = 6000;
    h.app.render_workspace.view.samples = 37;
    h.frames(4);
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (7000, 6000));
    assert_eq!(h.app.render_workspace.view.samples, 37);
    assert!(super::super::image_request(&h.app).is_err());
    assert!(h.app.render_workspace.view.completed.is_none());
    assert!(h.app.tr_by_id("render.output_format_status").contains("EXR"));
}

#[test]
fn rational_resolution_lock_preserves_anchor_rounding_and_rejects_without_partial_changes() {
    let mut edit = Resolution { locked: true, ..Default::default() };
    let mut size = [3840, 2160];
    size = edit.edit(size, 0, 1920, 8192).unwrap();
    assert_eq!(size, [1920, 1080]);
    size = edit.edit(size, 1, 720, 8192).unwrap();
    assert_eq!(size, [1280, 720]);
    let anchor = edit.anchor;
    for _ in 0..100 {
        size = edit.edit(size, 0, 1001, 8192).unwrap();
        assert_eq!(size, [1001, 563]);
        size = edit.edit(size, 0, 1920, 8192).unwrap();
        assert_eq!(size, [1920, 1080]);
    }
    assert_eq!(edit.anchor, anchor, "rounded edits must not drift the anchor");
    assert!(edit.edit(size, 1, 8192, 8192).is_none());
    assert_eq!(edit.observed, Some(size), "a refused linked dimension must not partly change size");
    assert!(edit.rejected);
    assert!(edit.edit(size, 0, 0, 8192).is_none());
    assert!(edit.edit(size, 2, 100, 8192).is_none());
    let mut extreme = Resolution { locked: true, ..Default::default() };
    assert!(extreme.edit([1, u32::MAX], 0, u32::MAX, u32::MAX).is_none());
    assert!(Resolution { locked: true, ..Default::default() }.edit([0, 1], 0, 1, 8192).is_none());
}

#[test]
fn resolution_lock_reanchors_for_explicit_presets_and_does_not_affect_other_intent() {
    let mut edit = Resolution { locked: true, ..Default::default() };
    assert_eq!(edit.edit([3840, 2160], 0, 1920, 8192), Some([1920, 1080]));
    edit.observe([1080, 1920]);
    assert_eq!(edit.edit([1080, 1920], 1, 960, 8192), Some([540, 960]));
    edit.observe([1000, 1000]);
    assert_eq!(edit.edit([1000, 1000], 0, 777, 8192), Some([777, 777]));
    edit.locked = false;
    assert_eq!(edit.edit([777, 777], 0, 555, 8192), Some([555, 777]));
    edit.locked = true;
    assert_eq!(edit.edit([555, 777], 0, 1110, 8192), Some([1110, 1554]));
}

#[test]
fn output_dimensions_preserve_legacy_size_until_an_explicit_bounded_edit() {
    use solidcraft_engine::render::job::CpuBudget;
    for (width, height, field) in [(16384, 1, "render:output-width"), (1, 16384, "render:output-height")] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Legacy native","set":{
                    "width":width,"height":height,
                    "job":{"method":"cpu_raytrace","options":{"budget":"workstation"}}
                }}),
            )
            .unwrap();
        h.app.render_workspace.view.name = "Legacy native".into();
        setups::load(&mut h.app);
        let saved = h.app.session.doc.render.setups["Legacy native"].clone();
        saved.validate().unwrap();
        assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Workstation);
        assert_eq!(h.app.render_workspace.view.studio.supersampling, 1);
        assert!(!h.app.render_workspace.view.studio.denoise);
        assert!(!h.app.render_workspace.view.studio.denoise_diagnostics);
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());

        // Revealing either field and navigating between editors must not turn the
        // new 8K edit bound into a saved size change for an admitted legacy job.
        for kind in ["output", "sampling", "output"] {
            h.app.run("view.render_select", json!({"kind":kind})).unwrap();
            h.frames(3);
            assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (width, height));
            assert_eq!(h.app.session.doc.render.setups["Legacy native"], saved);
            assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "painting must not issue a settings command");
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
            assert!(h.app.render_workspace.view.job.is_none());
        }

        // An actual text edit still clamps to the current UI side limit.
        let at = reveal_inspector_target(&mut h, field).center();
        h.step(&json!({"click":[at.x,at.y],"double":true})).unwrap();
        h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
        h.step(&json!({"text":"20000"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        let edited = if width > 8192 { (8192, height) } else { (width, 8192) };
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), edited);
        let mut expected = saved.clone();
        (expected.width, expected.height) = edited;
        assert_eq!(h.app.session.doc.render.setups["Legacy native"], expected);
        assert_eq!(h.app.session.undo.len(), history.1 + 1);

        // Undo restores the authored size, which must remain unchanged on paint.
        h.app.run("edit.undo", json!({})).unwrap();
        setups::sync_revision(&mut h.app);
        h.frames(3);
        assert_eq!(h.app.session.doc.render.setups["Legacy native"], saved);
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (width, height));

        reveal_inspector_target(&mut h, "render:size:8k");
        h.step(&json!({"click":{"handle":"render:size:8k"}})).unwrap();
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (7680, 4320));
        assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Workstation);
        assert!(h.app.render_workspace.view.job.is_none());
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        for (width, height) in [(8193, 1), (1, 8193), (8192, 8192)] {
            assert!(apply_size(&mut h.app, width, height, true).is_err());
            assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "side and pixel bounds must still reject explicit requests");
            assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (7680, 4320));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_cpu_legacy_dimensions_remain_checkable_renderable_and_saveable_with_bounded_new_choices() {
    use solidcraft_engine::render::job::{CpuBudget, CpuHost, MAX_OUTPUT_DIMENSION, MAX_OUTPUT_PIXELS};
    // Exercise both legacy side limits and a native pixel count above the new
    // output envelope, including progressive sampling and explicit identity output.
    for (width, height, progressive, identity_output) in [(16384, 1, false, false), (1, 16384, true, true), (8192, 8192, true, false)] {
        let mut h = fixture();
        h.app.render_workspace.view.live_paused = true;
        let host = CpuHost::for_platform().unwrap();
        h.app.session.set_render_job_host(Some(host.clone())).unwrap();
        h.app.render_workspace.image_host = Some(host);
        if super::super::image_host(&h.app, ImageMethod::CpuRaytrace).is_err() {
            eprintln!("legacy native dimension test requires raytrace-cpu");
            return;
        }
        let mut options = json!({"budget":"workstation","threads":1});
        if progressive {
            options["progressive"] = json!({"samples_per_pixel":32,"seed":81});
        }
        if identity_output {
            options["output"] = json!({});
        }
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Legacy native","set":{
                    "width":width,"height":height,"camera":h.app.cam,
                    "job":{"method":"cpu_raytrace","options":options}
                }}),
            )
            .unwrap();
        h.app.render_workspace.view.name = "Legacy native".into();
        setups::load(&mut h.app);
        h.frames(3);
        let native_size = (u64::from(width), u64::from(height));
        assert_eq!(cpu::image_limits(&h.app).fit(native_size.0, native_size.1, None), Some(native_size));
        assert_ne!(cpu::size_selection_limits(&h.app).fit(native_size.0, native_size.1, None), Some(native_size));
        assert!(cpu::progressive_adoption_reason(&h.app).is_none());
        cpu::validate_progressive_image(&h.app).unwrap();
        let original = h.app.session.doc.render.setups["Legacy native"].clone();
        let snapshot = setups::snapshot(&h.app).unwrap();
        assert_eq!((snapshot.width, snapshot.height), (width, height));
        assert_eq!(snapshot.job, original.job, "an explicit identity output object must remain native");
        let request = super::super::image_request(&h.app).unwrap();
        assert_eq!((request["settings"]["width"].as_u64(), request["settings"]["height"].as_u64()), (Some(native_size.0), Some(native_size.1)));
        for action in ["render.preflight", "render.start"] {
            super::super::ribbon::action_ready(&h.app, action).unwrap();
        }
        // Save uses the same validation as Check and Render. No image allocation or
        // execution is necessary to prove that those routes accept the native intent.
        setups::save_numerical(&mut h.app).unwrap();
        assert_eq!(h.app.session.doc.render.setups["Legacy native"].job, original.job);
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (width, height));
        let saved = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let studio = h.app.render_workspace.view.studio.clone();

        for feature in ["supersampling", "denoise", "diagnostics", "exr", "presentation"] {
            h.app.render_workspace.view.studio = studio.clone();
            match feature {
                "supersampling" => h.app.render_workspace.view.studio.supersampling = 2,
                "denoise" => h.app.render_workspace.view.studio.denoise = true,
                "diagnostics" => h.app.render_workspace.view.studio.denoise_diagnostics = true,
                "exr" => h.app.render_workspace.view.studio.linear_exr = true,
                _ => h.app.render_workspace.view.studio.finishing.contrast = 1.1,
            }
            assert!(setups::draft(&h.app).unwrap().validate().is_err(), "{feature}: saved validation owns the output envelope");
            assert!(cpu::validate_progressive_image(&h.app).is_err(), "{feature}: UI must agree with saved/native output admission");
            assert!(super::super::image_request(&h.app).is_err());
            assert!(setups::snapshot(&h.app).is_err());
            for action in ["render.preflight", "render.start"] {
                assert!(super::super::ribbon::action_ready(&h.app, action).is_err(), "{feature}: {action}");
            }
            assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (width, height));
            assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Workstation);
            assert!(Arc::ptr_eq(&saved, &h.app.session.doc), "refusal must not downgrade or rewrite native intent");
        }
        h.app.render_workspace.view.studio = studio;
        cpu::validate_progressive_image(&h.app).unwrap();

        let largest = largest_output(&h.app).unwrap();
        assert!(largest.0 <= u64::from(MAX_OUTPUT_DIMENSION) && largest.1 <= u64::from(MAX_OUTPUT_DIMENSION));
        assert!(largest.0 * largest.1 <= MAX_OUTPUT_PIXELS);
        assert_eq!(cpu::size_selection_limits(&h.app).fit(largest.0, largest.1, None), Some(largest));
        for (new_width, new_height) in [(16384, 1), (1, 16384), (8192, 8192)] {
            let refusal = apply_size(&mut h.app, new_width, new_height, true).unwrap_err();
            assert!(refusal.contains("8192"), "the explicit size refusal must name the UI envelope: {refusal}");
            assert!(h.app.run("render.output.size", json!({"width":new_width,"height":new_height,"custom":true})).is_err());
            assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (width, height));
            assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        }
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert!(h.app.render_workspace.view.job.is_none());
        assert_eq!(h.app.session.render_job_host().unwrap().admitted_bytes(), 0);
    }
}

#[test]
fn actual_output_ratio_is_local_and_orientation_saves_once_preserving_other_capture_fields() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.draft.width = 1920;
    h.app.render_workspace.view.draft.height = 1080;
    h.app.render_workspace.view.samples = 37;
    select_editor(&mut h.app, Editor::Output);
    setups::save(&mut h.app).unwrap();
    let saved = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let camera = h.app.cam;
    reveal(&mut h.app, "render_output_advanced");
    h.frames(24);
    h.step(&json!({"click":{"handle":"render:aspect-lock"}})).unwrap();
    assert!(h.app.render_workspace.view.inspector.resolution.locked);
    assert!(!h.app.render_workspace.view.dirty, "coupling editor coordinates is not a saved numerical edit");
    assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
    assert_eq!(undo, h.app.session.undo.len());
    h.step(&json!({"click":{"handle":"render:swap-size"}})).unwrap();
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (1080, 1920));
    assert_eq!(h.app.render_workspace.view.samples, 37);
    assert_eq!(h.app.cam, camera);
    let mut expected = saved.render.setups[&h.app.render_workspace.view.name].clone();
    expected.width = 1080;
    expected.height = 1920;
    assert_eq!(h.app.session.doc.render.setups[&h.app.render_workspace.view.name], expected);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(!h.app.render_workspace.view.dirty, "the numeric edit is already saved");
    setups::load(&mut h.app);
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.inspector.resolution.anchor, Some([1080, 1920]));
}

#[test]
fn contextual_scope_notes_wrap_with_native_tokens_instead_of_clipping() {
    let mut h = fixture();
    select_editor(&mut h.app, Editor::Scene);
    h.frames(3);
    let top = "dialog:note:render.scene_preserves_design";
    let bottom = "dialog:note:render.scene_reminder";
    for id in [top, bottom] {
        assert_eq!(crate::scenario::rects(id).iter().filter(|(name, _)| name == id).count(), 1, "{id} has a single publisher");
    }
    let rect = crate::scenario::rect_of(top).unwrap();
    let inspector = crate::scenario::rect_of("render:inspector").unwrap();
    assert!(rect.height() > Tokens::get().font_small + Tokens::get().space_8, "long scope notice must have more than one line");
    assert!(inspector.contains_rect(rect));
    assert!(rect.bottom() < inspector.bottom());
    assert!(crate::scenario::rect_of("render:job-footer").is_none());
}

#[test]
fn temporary_library_maps_preserve_the_reviewed_plane_scale_and_optical_exclusivity() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let targets = h.app.run("render.scene", json!({})).unwrap();
    let target: materials::Target = serde_json::from_value(targets["bodies"][0].clone()).unwrap();
    let before = h.app.session.doc.to_json();
    materials::install_library_surface(&mut h.app, "SURF-001", target.clone(), "yz", 2.5, 0.0).unwrap();
    let binding = &h.app.render_workspace.view.materials.bindings[0];
    assert_eq!(binding.maps.frame.u, [0.0, 250.0, 0.0]);
    assert_eq!(binding.maps.frame.v, [0.0, 0.0, 250.0]);
    assert_eq!(h.app.session.doc.to_json(), before, "temporary maps must not change the native model");
    let original = binding.maps.frame;
    assert!(materials::install_library_surface(&mut h.app, "SURF-001", target.clone(), "unknown", 1.0, 0.0).is_err());
    assert!(materials::install_library_surface(&mut h.app, "SURF-001", target.clone(), "xy", 0.0, 0.0).is_err());
    for scale in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, f64::MAX] {
        assert!(materials::install_library_surface(&mut h.app, "SURF-001", target.clone(), "xy", scale, 0.0).is_err());
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps.frame, original);
    }
    assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps.frame, original);
    h.app.render_workspace.view.materials.bindings[0].glass_enabled = true;
    assert!(materials::install_library_surface(&mut h.app, "SURF-001", target, "xy", 1.0, 0.0).is_err());
    assert!(h.app.render_workspace.view.materials.bindings[0].glass_enabled);
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn native_composition_review_actions_are_visible_in_shared_dialog() {
    for dark in [false, true] {
        let mut h = fixture();
        h.call("ui.set", json!({"dark":dark}));
        super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
        setups::save(&mut h.app).unwrap();
        library::open_category(&mut h.app, "native_scenes");
        h.frames(3);
        h.step(&json!({"click":{"handle":"render:light:NATIVE-STUDIO-002"}})).unwrap();
        h.step(&json!({"click":{"handle":"render:light:review"}})).unwrap();
        h.frames(3);
        let card = crate::scenario::rect_of("review:sphere").unwrap();
        let replaces = crate::scenario::rect_of("dialog:note:review:replaces").unwrap();
        let kept = crate::scenario::rect_of("dialog:note:review:kept").unwrap();
        let ack = crate::scenario::rect_of("render:review:acknowledge").unwrap();
        assert!(card.bottom() <= replaces.top());
        assert!(replaces.bottom() <= kept.top());
        assert!(kept.bottom() <= ack.top());
        assert!(crate::scenario::rect_of("dialog:ok").is_some());
        assert!(!h.app.render_workspace.view.library.review.as_ref().unwrap().acknowledged);
    }
}

#[test]
fn native_composition_review_actions_are_visible_before_auxiliary_resource_details() {
    for dark in [false, true] {
        let mut h = fixture();
        h.call("ui.set", json!({"dark":dark}));
        super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
        setups::save(&mut h.app).unwrap();
        library::open_category(&mut h.app, "native_scenes");
        h.frames(3);
        let before = h.app.session.doc.to_json();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        h.step(&json!({"click":{"handle":"render:light:NATIVE-STUDIO-002"}})).unwrap();
        let library = crate::panel_runtime::egui_rect(super::super::test_panel(&h.app, "render-library").unwrap().outer);
        let review = crate::scenario::rect_of("render:light:review").unwrap();
        let note = crate::scenario::rect_of("catalog:footer").unwrap();
        assert!(library.contains_rect(review), "the review action must remain inside the library card: {library:?} {review:?}");
        assert!(review.bottom() <= note.top(), "the review action must precede supplementary prose");
        h.step(&json!({"click":{"handle":"render:light:review"}})).unwrap();
        h.frames(3);
        let card = crate::scenario::rect_of("review:sphere").unwrap();
        let replaces = crate::scenario::rect_of("dialog:note:review:replaces").unwrap();
        let kept = crate::scenario::rect_of("dialog:note:review:kept").unwrap();
        let ack = crate::scenario::rect_of("render:review:acknowledge").unwrap();
        assert!(card.bottom() <= replaces.top());
        assert!(replaces.bottom() <= kept.top());
        assert!(kept.bottom() <= ack.top());
        let apply = crate::scenario::rect_of("dialog:ok").unwrap();
        assert!(ack.bottom() <= apply.top());
        let dialog = crate::scenario::rect_of("dialog:window").unwrap();
        for (name, rect) in [("acknowledge", ack), ("apply", apply)] {
            assert!(dialog.contains_rect(rect), "{name} must remain inside the review dialog: {dialog:?} {rect:?}");
            assert!(h.ctx.content_rect().contains_rect(rect), "{name} must remain on screen: rect={rect:?}, dark={dark}");
        }
        assert!(!h.app.render_workspace.view.library.review.as_ref().unwrap().acknowledged);
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert!(h.app.render_workspace.view.job.is_none());
        assert!(h.app.render_workspace.view.completed.is_none());
    }
}

#[test]
fn ribbon_navigation_reuses_inspector_and_preserves_exact_unsaved_intent() {
    let mut h = fixture();
    h.app.render_workspace.view.samples = 37;
    h.app.render_workspace.view.draft.width = 777;
    let doc = h.app.session.doc.to_json();
    let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
    for (id, page) in [
        ("render.preset.resolve", Editor::Scene),
        ("render.settings.get", Editor::Camera),
        ("render.library.appearance.apply", Editor::Appearance),
        ("render.library.surface.bind", Editor::Appearance),
        ("render.surface.import", Editor::Appearance),
        ("render.library.studio.prepare", Editor::Lighting),
        ("render.library.studio.apply", Editor::Lighting),
        ("render.library.environment.apply", Editor::Environment),
        ("render.stage.backdrop", Editor::Environment),
        ("render.quality.prepare", Editor::Sampling),
        ("render.status", Editor::Check),
        ("render.camera.get", Editor::Camera),
        ("render.camera.set", Editor::Camera),
        ("render.preset.apply", Editor::Scene),
        ("render.shot.duplicate", Editor::Camera),
        ("render.shot.rename", Editor::Camera),
        ("render.shot.remove", Editor::Camera),
        ("render.optics.bind", Editor::Appearance),
        ("render.optics.unbind", Editor::Appearance),
        ("render.library.surface.prepare", Editor::Appearance),
        ("render.library.surface.unbind", Editor::Appearance),
        ("render.library.physical.prepare", Editor::Appearance),
        ("render.stage.ground", Editor::Environment),
        ("render.stage.clear", Editor::Environment),
        ("render.hdr.inspect", Editor::Environment),
        ("render.environment.set", Editor::Environment),
        ("render.settings.capture_hdr", Editor::Environment),
        ("render.aging.describe", Editor::Wear),
        ("render.effects.describe", Editor::Effects),
        ("render.backends", Editor::Check),
    ] {
        h.app.start(id);
        h.frames(3);
        let expected = if matches!(page, Editor::Appearance | Editor::Camera) { Editor::Scene } else { page };
        assert_eq!(selected_editor(&h.app), expected, "{id}");
        assert_eq!(h.app.render_workspace.view.samples, 37);
        assert_eq!(h.app.render_workspace.view.draft.width, 777);
        assert_eq!(h.app.session.doc.to_json(), doc, "navigation may not execute a parameterless apply");
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert!(h.app.render_workspace.view.job.is_none());
        assert!(h.app.render_workspace.view.completed.is_none());
        assert!(!crate::icon_svg::resolve(solidcraft_engine::find_command(id).unwrap().icon).placeholder);
    }
}

#[test]
fn render_stage_bar_keeps_actions_and_personal_preferences_in_both_layouts() {
    assert!(crate::workspace::panels("RENDER").is_empty());
    for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
        let mut h = fixture();
        h.app.ui.layout = layout;
        h.app.toolbar_custom.panels.insert("DESIGN/RENDER/RESULT".into(), vec!["render.export".into()]);
        let preferences = h.app.toolbar_custom.prefs();
        for width in [800, 1024, 1440, 2000] {
            h.call("ui.resize", json!({"width":width,"height":900}));
            h.frames(3);
            let bar = crate::scenario::rect_of("render:stage_bar").unwrap();
            let workspace = crate::scenario::rect_of("ribbon:workspace").unwrap();
            assert_eq!(bar.height(), workspace.height());
            assert_eq!(bar.top(), workspace.top());
            for id in ["render:stage:render.start", "render:stage:render.cancel"] {
                if let Some(action) = crate::scenario::rect_of(id) {
                    assert!(bar.contains_rect(action));
                }
            }
            assert!(crate::scenario::rect_of("ribbon:card").is_none());
            assert!(super::super::job_ready(&h.app, "render.cancel").is_err());
            assert!(h.app.render_workspace.view.job.is_none());
            assert_eq!(h.app.toolbar_custom.prefs(), preferences);
        }
    }
}

#[test]
fn ribbon_and_sticky_footer_submit_the_current_draft_not_defaults_or_saved_shot() {
    let mut h = fixture();
    h.app.render_workspace.view.draft.width = 32;
    h.app.render_workspace.view.draft.height = 24;
    h.app.render_workspace.view.draft.background = [24, 63, 107];
    let before = h.app.session.doc.to_json();
    let export = solidcraft_engine::find_command("render.export").unwrap();
    assert!(!super::super::interactive_command_info(&h.app, export).enabled);
    assert!(export.info(&h.app.session).enabled, "UI state must not alter direct engine API semantics");
    h.app.start("render.preflight");
    let request = super::super::image_request(&h.app).unwrap();
    h.step(&json!({"click":{"handle":"render:stage:render.start"}})).unwrap();
    let job = h.app.render_workspace.view.job.expect("ribbon submitted an actual job");
    let handle = h.app.session.render_job_handle(job).unwrap();
    assert_eq!((handle.status().unwrap().request.width, handle.status().unwrap().request.height), (32, 24));
    assert_eq!(handle.status().unwrap().request.background, [24, 63, 107]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.app.render_workspace.view.completed != Some(job) {
        assert!(std::time::Instant::now() < deadline, "CPU fixture did not complete");
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(super::super::image_request(&h.app).unwrap(), request);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(super::super::interactive_command_info(&h.app, export).enabled);
    h.app.render_workspace.view.studio.export_exr = true;
    assert!(!super::super::interactive_command_info(&h.app, export).enabled, "a PNG-only result never pretends to have EXR");
}

#[test]
fn saved_bloom_intent_roundtrips_and_rejects_unsupported_transparent_output() {
    use solidcraft_engine::render::job::bloom::Bloom;
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.studio.finishing.bloom = Some(Bloom { strength: 0.25, threshold: 2.5, radius: 12 });
    let expected = setups::snapshot(&h.app).unwrap();
    setups::save(&mut h.app).unwrap();
    h.app.render_workspace.view.studio.finishing.bloom = None;
    setups::load(&mut h.app);
    assert_eq!(setups::snapshot(&h.app).unwrap(), expected);
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.render.setups[&h.app.render_workspace.view.name], expected);
    h.app.render_workspace.view.transparent = true;
    assert!(setups::snapshot(&h.app).is_err());
    h.app.render_workspace.view.transparent = false;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    assert!(super::super::image_request(&h.app).is_ok(), "inactive GPU settings remain portable but are not sent to CPU");
}

#[test]
fn ribbon_frame_preserves_explicit_roll_world_up_and_saved_view_authority() {
    let mut h = fixture();
    h.app.cam.roll = 0.37;
    h.app.cam.yaw = 0.21;
    h.app.cam.pitch = 0.43;
    h.app.cam.up = solidcraft_viewport::UpAxis::Y;
    let orientation = (h.app.cam.roll, h.app.cam.yaw, h.app.cam.pitch, h.app.cam.up);
    let document = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.app.start("render.camera.fit");
    assert_eq!((h.app.cam.roll, h.app.cam.yaw, h.app.cam.pitch, h.app.cam.up), orientation);
    assert_eq!(h.app.session.doc.to_json(), document);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.session.camera.is_none(), "the explicit view request was consumed by the viewport");
    assert_eq!(h.app.ui.up_axis, h.app.cam.up);
}

#[test]
fn independent_sampling_and_volume_intent_roundtrip_offline_without_silent_conflict_repairs() {
    use solidcraft_engine::render::job::{adaptive::AdaptiveSampling, volume::HomogeneousVolume};
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.samples = 64;
    h.app.render_workspace.view.studio.adaptive =
        Some(AdaptiveSampling { pilot_samples: 16, min_samples: 32, relative_error: 0.03, absolute_error: 0.004, coverage_error: 0.02 });
    h.app.render_workspace.view.studio.volume = Some(HomogeneousVolume {
        min_mm: [-30.0, -20.0, -1.0],
        max_mm: [30.0, 20.0, 40.0],
        extinction_per_mm: 0.002,
        scattering_albedo: [0.7, 0.8, 0.9],
        anisotropy: 0.35,
    });
    h.app.render_workspace.view.studio.linear_exr = true;
    let expected = setups::snapshot(&h.app).unwrap();
    setups::save(&mut h.app).unwrap();
    h.app.render_workspace.view.studio.adaptive = None;
    h.app.render_workspace.view.studio.volume = None;
    setups::load(&mut h.app);
    assert_eq!(setups::snapshot(&h.app).unwrap(), expected);
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.render.setups[&h.app.render_workspace.view.name], expected);
    let original = h.app.session.doc.to_json();
    h.app.render_workspace.view.studio.denoise = true;
    assert!(setups::snapshot(&h.app).is_err());
    assert_eq!(h.app.session.doc.to_json(), original);
    h.app.render_workspace.view.studio.denoise = false;
    h.app.render_workspace.view.studio.transmission_samples = 4;
    assert!(setups::snapshot(&h.app).is_err(), "active volume does not silently replace transmission strata");
    h.app.render_workspace.view.studio.volume = None;
    assert!(setups::snapshot(&h.app).is_ok());
    h.app.render_workspace.view.samples = 16;
    assert!(setups::snapshot(&h.app).is_err(), "minimum production count may not be silently clamped to the ceiling");
    h.app.render_workspace.view.samples = 64;
    setups::save(&mut h.app).unwrap();
    let stored = setups::snapshot(&h.app).unwrap();
    h.app.render_workspace.view.studio.transmission_samples = 1;
    setups::load(&mut h.app);
    assert_eq!(setups::snapshot(&h.app).unwrap(), stored);
}

#[test]
fn master_regrade_requires_a_retained_master_instead_of_reconstructing_a_png() {
    let mut h = fixture();
    let spec = solidcraft_engine::find_command("render.result.regrade").unwrap();
    assert!(spec.info(&h.app.session).enabled, "direct API is validated by exact explicit source identity");
    assert!(!super::super::interactive_command_info(&h.app, spec).enabled);
    let document = h.app.session.doc.to_json();
    h.app.start("render.result.regrade");
    assert!(h.app.render_workspace.view.job.is_none());
    assert_eq!(h.app.session.doc.to_json(), document);
    assert!(!crate::icon_svg::resolve(spec.icon).placeholder);
    h.app.render_workspace.view.draft.width = 8;
    h.app.render_workspace.view.draft.height = 8;
    h.app.start("render.start");
    let job = h.app.render_workspace.view.job.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.app.render_workspace.view.completed != Some(job) {
        assert!(std::time::Instant::now() < deadline);
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!super::super::interactive_command_info(&h.app, spec).enabled);
    assert_eq!(h.app.session.doc.to_json(), document);
}

#[test]
fn public_render_inspection_exposes_exact_identities_without_execution_or_document_mutation() {
    let mut h = fixture();
    let doc = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let camera = h.app.cam;
    let inspected = h.call("ui.inspect", json!({}));
    assert_eq!(inspected["result"]["render"]["active"], true);
    assert_eq!(inspected["result"]["render"]["method"], "raster");
    assert!(inspected["result"]["render"]["job"].is_null());
    h.app.render_workspace.view.draft.width = 8;
    h.app.render_workspace.view.draft.height = 8;
    h.app.start("render.start");
    let identity = h.app.render_workspace.view.job.unwrap();
    let inspected = h.call("ui.inspect", json!({}));
    assert_eq!(inspected["result"]["render"]["job"], json!(identity));
    assert_eq!(h.app.session.doc.to_json(), doc);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.cam, camera);
    h.app.session.execute("render.cancel", &json!({"job":identity})).unwrap();
}

#[test]
fn aging_tab_adds_reorders_disables_and_persists_layers_without_engineering_edits() {
    use solidcraft_engine::render::job::aging::AgingKind;
    for method in [ImageMethod::CpuRaytrace, ImageMethod::GpuRaytrace] {
        let mut h = fixture();
        super::super::select_image_method(&mut h.app, method);
        let before = h.app.session.doc.to_json();
        h.app.start("render.aging.describe");
        h.frames(3);
        assert_eq!(selected_editor(&h.app), Editor::Wear);
        assert!(!crate::icon_svg::resolve(solidcraft_engine::find_command("render.aging.describe").unwrap().icon).placeholder);
        for code in [1, 3] {
            h.step(&json!({"click":{"handle":"render:aging-add"}})).unwrap();
            h.frames(2);
            h.step(&json!({"click":{"handle":format!("dialog:list:aging-add-{code}")}})).unwrap();
            h.frames(2);
        }
        assert_eq!(h.app.render_workspace.view.studio.aging.len(), 2);
        assert_eq!(h.app.render_workspace.view.studio.aging.get(1).unwrap().kind, AgingKind::Dust);
        h.step(&json!({"click":{"handle":"render:aging-up"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.studio.aging.get(0).unwrap().kind, AgingKind::Dust);
        h.step(&json!({"click":{"handle":"render:aging-enabled"}})).unwrap();
        h.frames(2);
        assert!(!h.app.render_workspace.view.studio.aging.get(0).unwrap().enabled);
        assert_ne!(h.app.session.doc.to_json(), before, "Wear saves its stack through render.settings.set");
        assert_eq!(setups::snapshot(&h.app).unwrap().job, h.app.session.doc.render.setups[&h.app.render_workspace.view.name].job);
        let targets = super::super::materials::read_targets(&mut h.app).unwrap();
        let identity = targets.iter().find(|target| target.name == "Subject").unwrap().stable_target.clone().unwrap();
        h.app.render_workspace.view.studio.aging.get_mut(0).unwrap().target = Some(identity.clone());
        let expected = setups::snapshot(&h.app).unwrap();
        let wire = serde_json::to_value(&expected).unwrap();
        assert_eq!(wire["job"]["options"]["aging"][0]["target"]["definition"], "Subject");
        assert!(wire["job"]["options"]["aging"][0]["target"].get("body_index").is_none());
        setups::save(&mut h.app).unwrap();
        h.app.render_workspace.view.studio.aging = Default::default();
        setups::load(&mut h.app);
        assert_eq!(setups::snapshot(&h.app).unwrap(), expected);
        let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
        assert_eq!(reopened.render.setups[&h.app.render_workspace.view.name], expected);
        assert_eq!(h.app.render_workspace.view.studio.aging.get(0).unwrap().target.as_ref(), Some(&identity));
        h.step(&json!({"click":{"handle":"render:aging-remove"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.studio.aging.len(), 1);
    }
}

#[test]
fn wear_selection_precedes_output_page_and_appearance_selection_chrome() {
    fn assert_header(h: &Harness, title: &str) {
        let inspector = crate::scenario::rect_of("render:inspector").unwrap();
        let header = super::super::test_panel_header(&h.app, "render-inspector");
        assert!(inspector.contains_rect(header));
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let context = format!(
            "layout={:?}, page={:?}, title={title:?}, header={header:?}, pixels_per_point={}",
            h.app.ui.layout,
            selected_editor(&h.app),
            h.ctx.pixels_per_point(),
        );
        // The shared draggable title is a button with the current selection as its accessible name.
        let titles: Vec<_> =
            tree.nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::Button && node.label() == Some(title)).collect();
        assert!(!titles.is_empty(), "missing inspector title: {context}");
        let bounds: Vec<_> = titles.iter().map(|(id, node)| (id, node.bounds())).collect();
        eprintln!(
            "header diagnostic: {context}, bounds={bounds:?}, label_matches={}",
            tree.nodes.iter().filter(|(_, node)| node.label() == Some(title)).count()
        );
        assert!(
            titles.iter().any(|(_, node)| {
                node.bounds().is_some_and(|bounds| {
                    bounds.x1 > bounds.x0
                        && bounds.y1 > bounds.y0
                        && header.contains_rect(egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        ))
                })
            }),
            "inspector title has missing, empty or out-of-header bounds: {context}, bounds={bounds:?}"
        );
    }
    for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
        let mut h = fixture();
        h.app.ui.layout = layout;
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Subject".into() }];
        {
            let selection = super::super::object_selection(&h.app);
            super::super::selection_editor(&mut h.app, &selection);
        }
        let before = h.app.session.doc.to_json();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        h.app.run("view.render_select", json!({"kind":"wear"})).unwrap();
        assert!(h.app.session.selection.is_empty(), "Render focus clears object picks");
        let wear_history = (history.0 + 1, history.1, history.2);
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), wear_history);
        for stage in super::super::Stage::ALL {
            h.app.run("view.render_stage", json!({"stage":stage.key()})).unwrap();
            h.frames(3);
            assert_header(&h, h.app.tr_by_id("render.wear_title"));
            assert!(crate::scenario::rect_of("render:wear:controls").is_some());
            assert!(crate::scenario::rect_of("render:appearance-footer").is_none());
            assert!(crate::scenario::rect_of("render:job-footer").is_none());
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), wear_history);
        }
        h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
        assert!(h.app.session.selection.is_empty());
        let output_history = wear_history;
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), output_history);
        h.frames(3);
        assert_header(&h, h.app.tr_by_id("render.page_output"));
        assert!(crate::scenario::rect_of("render:wear:controls").is_none());
        assert!(crate::scenario::rect_of("render:job-footer").is_none());
        h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
        // Clearing semantic focus opens Scene; choose Appearance to test its header recovery.
        assert_eq!(selected_editor(&h.app), Editor::Scene);
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Subject".into() }];
        {
            let selection = super::super::object_selection(&h.app);
            super::super::selection_editor(&mut h.app, &selection);
        }
        h.frames(3);
        assert_header(&h, "Subject");
        let inspector = crate::scenario::rect_of("render:inspector").unwrap();
        let header = super::super::test_panel_header(&h.app, "render-inspector");
        let menu = super::super::test_panel(&h.app, "render-inspector").unwrap().menu;
        assert!(header.contains_rect(crate::panel_runtime::egui_rect(menu)));
        assert!(inspector.contains_rect(crate::scenario::rect_of("render:appearance-footer").unwrap()));
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), output_history);
    }
}

#[test]
fn wear_selection_shows_disabled_controls_with_reason_and_never_changes_method() {
    use solidcraft_engine::render::job::aging::{AgingKind, AgingLayer};
    fn text_color(shape: &egui::Shape, label: &str) -> Option<egui::Color32> {
        match shape {
            egui::Shape::Text(text) if text.galley.text().to_lowercase().contains(&label.to_lowercase()) => Some(text.fallback_color),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_color(shape, label)),
            _ => None,
        }
    }
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":1800}));
    h.app.render_workspace.view.studio.aging.push(AgingLayer::preset(AgingKind::Rust)).unwrap();
    h.app.render_workspace.view.dirty = true;
    let document = h.app.session.doc.to_json();
    let stack = h.app.render_workspace.view.studio.aging.clone();
    h.app.run("view.render_select", json!({"kind":"wear"})).unwrap();
    let mut colours = Vec::new();
    for method in [ImageMethod::Raster, ImageMethod::CpuRaytrace, ImageMethod::GpuRaytrace] {
        h.app.render_workspace.view.method = method;
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.method, method);
        assert!(crate::scenario::rect_of("render:wear:controls").is_some());
        assert!(crate::scenario::rect_of("render:aging-enabled").is_some());
        assert!(crate::scenario::rect_of("render:aging-target").is_some());
        assert!(crate::scenario::rect_of("render:page:aging").is_none(), "Wear has no master page switcher");
        assert!(h.shapes.iter().any(|s| text_color(&s.shape, h.app.tr_by_id("render.aging_raytrace_help")).is_some()));
        colours.push(h.shapes.iter().find_map(|s| text_color(&s.shape, h.app.tr_by_id("render.wear_layers"))).unwrap());
        if method == ImageMethod::Raster {
            for handle in ["render:aging-add", "render:aging-enabled", "render:aging-layer:0:enabled", "render:aging-remove"] {
                h.step(&json!({"click":{"handle":handle}})).unwrap();
                assert_eq!(h.app.render_workspace.view.studio.aging, stack);
            }
        }
        assert_eq!(h.app.session.doc.to_json(), document);
    }
    assert!(colours[0].a() < colours[1].a(), "Raster keeps the unsupported editor visibly disabled");
    assert_eq!(colours[1], colours[2], "both raytracers expose the same aging editor");
    h.step(&json!({"click":{"handle":"render:aging-layer:0:enabled"}})).unwrap();
    assert!(!h.app.render_workspace.view.studio.aging.get(0).unwrap().enabled);
    h.app.start("render.aging.describe");
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Wear);
    assert!(crate::scenario::rect_of("render:wear:controls").is_some());
    assert!(h.shapes.iter().all(|s| text_color(&s.shape, h.app.tr_by_id("render.aging_airborne")).is_none()));
}

#[test]
fn wear_editor_bounds_stale_selection_and_hostile_layer_values_never_panic() {
    use solidcraft_engine::render::job::aging::{AgingKind, AgingLayer};
    let mut h = fixture();
    h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
    h.app.run("view.render_select", json!({"kind":"wear"})).unwrap();
    h.app.render_workspace.view.inspector.effects.selected_aging = usize::MAX;
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.inspector.effects.selected_aging, 0);
    h.app.render_workspace.view.studio.aging.push(AgingLayer::preset(AgingKind::Dust)).unwrap();
    h.app.render_workspace.view.dirty = true;
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1e300, 1e300] {
        let layer = h.app.render_workspace.view.studio.aging.get_mut(0).unwrap();
        layer.strength = value;
        layer.coverage = value;
        layer.scale_mm = value;
        layer.roughness = value;
        layer.metallic = value;
        layer.upward_bias = value;
        layer.origin_mm = [value; 3];
        layer.seed = u32::MAX;
        h.app.render_workspace.view.inspector.effects.selected_aging = usize::MAX;
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.inspector.effects.selected_aging, 0);
    }
    let model = h.app.session.doc.features.clone();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"render:aging-remove"}})).unwrap();
    assert!(h.app.render_workspace.view.studio.aging.is_empty());
    let saved = &h.app.session.doc.render.setups[&h.app.render_workspace.view.name];
    assert!(matches!(&saved.job, Some(solidcraft_engine::doc::render_settings::RenderJob::GpuPath { options, .. }) if options.aging.is_empty()));
    assert_eq!(h.app.session.doc.features, model);
    assert_eq!(h.app.session.undo.len(), undo + 1, "removing an invalid layer saves one corrective command");
    h.frames(3);
    assert!(crate::scenario::rect_of("render:aging-enabled").is_none());
}

#[test]
fn output_effects_retains_ordered_looks_and_photographic_intent_across_save_and_reload() {
    use solidcraft_engine::render::job::looks::LookKind;
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let before = h.app.session.doc.to_json();
    h.app.start("render.effects.describe");
    h.frames(24);
    assert_eq!(selected_editor(&h.app), Editor::Effects);
    assert_eq!(h.app.session.doc.to_json(), before, "opening Effects is read-only");
    let undo = h.app.session.undo.len();

    for code in [3, 6] {
        h.step(&json!({"click":{"handle":"render:look-add"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":format!("dialog:list:look-add-{code}")}})).unwrap();
        h.frames(2);
    }
    assert_eq!(h.app.render_workspace.view.studio.finishing.looks.len(), 2);
    assert_eq!(h.app.render_workspace.view.studio.finishing.looks.get(0).unwrap().kind, LookKind::Warm);
    h.step(&json!({"click":{"handle":"render:look-up"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.render_workspace.view.studio.finishing.looks.get(0).unwrap().kind, LookKind::Faded);
    assert_eq!(h.app.session.undo.len(), undo + 3);
    assert_eq!(setups::snapshot(&h.app).unwrap().job, h.app.session.doc.render.setups[&h.app.render_workspace.view.name].job);
    h.app.render_workspace.view.studio.finishing.photographic.chromatic_pixels = 1.5;
    h.app.render_workspace.view.studio.finishing.photographic.flare.strength = 0.4;
    let expected = setups::snapshot(&h.app).unwrap();
    setups::save(&mut h.app).unwrap();
    h.app.render_workspace.view.studio.finishing = Default::default();
    setups::load(&mut h.app);
    assert_eq!(setups::snapshot(&h.app).unwrap(), expected);
    let doc = h.app.session.doc.to_json();
    h.app.render_workspace.view.transparent = true;
    assert!(super::super::ribbon::presentation(&h.app).validate().is_err(), "spatial lens effects cannot silently flatten alpha");
    assert_eq!(h.app.session.doc.to_json(), doc);
}

#[test]
fn backgrounds_ribbon_exposes_camera_and_physical_options_without_mutating_draft_or_switching_renderer() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.studio.backdrop_enabled = true;
    h.app.render_workspace.view.studio.backdrop.first_srgb = [30, 60, 90];
    h.app.render_workspace.view.dirty = true;
    let draft = setups::snapshot(&h.app).unwrap();
    let doc = h.app.session.doc.to_json();
    let revision = h.app.session.revision;
    h.app.start("render.stage.backdrop");
    h.frames(3);
    assert_eq!(selected_editor(&h.app), Editor::Environment);
    assert_eq!(setups::snapshot(&h.app).unwrap(), draft);
    assert_eq!(h.app.session.doc.to_json(), doc);
    assert_eq!(h.app.session.revision, revision);
    assert!(crate::scenario::rect_of("dialog:section:Backdrop").is_some());
    assert!(crate::scenario::rect_of("dialog:section:Ground and stage").is_some());
    assert!(crate::scenario::rect_of("dialog:section:Atmosphere").is_some());
    assert!(h.app.render_workspace.view.job.is_none());
    assert!(
        super::super::ribbon::action_ready(&h.app, "render.result.regrade").is_err(),
        "no raw master cannot be silently reconstructed from the viewport"
    );
}

#[test]
fn clearing_physical_stage_preserves_unsaved_camera_background_and_output_intent() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":2600}));
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    h.app.run("render.stage.ground", json!({"name":name})).unwrap();
    setups::load(&mut h.app);
    assert_eq!(h.app.render_workspace.view.draft.stage.len(), 1);
    h.app.render_workspace.view.draft.background = [17, 53, 89];
    h.app.render_workspace.view.draft.width = 421;
    h.app.render_workspace.view.draft.height = 239;
    h.app.render_workspace.view.draft.exposure_ev = 1.25;
    h.app.render_workspace.view.studio.backdrop_enabled = true;
    h.app.render_workspace.view.studio.backdrop.mode = solidcraft_engine::render::job::finishing::BackdropMode::Radial;
    h.app.render_workspace.view.studio.backdrop.center = [0.3, 0.6];
    h.app.render_workspace.view.dirty = true;
    let mut expected = setups::snapshot(&h.app).unwrap();
    expected.stage = Default::default();
    let geometry = h.app.session.doc.features.clone();
    let materials = h.app.session.doc.materials.clone();
    h.app.start("render.stage.clear");
    h.frames(4);
    assert_eq!(selected_editor(&h.app), Editor::Environment);
    h.step(&json!({"click":{"handle":"render:stage-clear"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.draft.stage.len(), 1, "removal needs consent");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.frames(3);
    assert_eq!(setups::snapshot(&h.app).unwrap(), expected, "clearing stage must keep the unsaved numerical draft, not reload an older one");
    assert_eq!(h.app.session.doc.render.setups[&name], expected);
    assert_eq!(h.app.session.doc.features, geometry);
    assert_eq!(h.app.session.doc.materials, materials);
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.render.setups[&name], expected);
}

#[test]
fn render_camera_labels_do_not_shadow_mechanical_pitch_and_axes_remain_explicit() {
    crate::i18n::install();
    let en = solidcraft_ui_text::Locale::for_language("en");
    let de = solidcraft_ui_text::Locale::for_language("de");
    assert_eq!(de.label("Pitch"), "Steigung");
    assert_eq!(de.text("coupling.pitch"), "Steigung");
    assert_eq!(en.text("render.camera_pitch"), "Camera pitch");
    assert_ne!(en.text("render.camera_pitch"), en.text("coupling.pitch"));
    assert_eq!(de.text("render.camera_pitch"), "Kameraneigung");
    for locale in ["en", "de", "es", "ja", "zh"] {
        let locale = solidcraft_ui_text::Locale::for_language(locale);
        assert_eq!(locale.text("material.editor.axes_numeric"), "1 / 2 / 3");
        assert_eq!(locale.text("material.editor.axes_wood"), "L / R / T");
    }
}

#[test]
fn camera_draft_uses_render_command_and_keeps_saved_design_unchanged() {
    let mut h = fixture();
    let document = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
        let mut camera = h.app.cam;
        camera.up = up;
        camera.roll = 0.41;
        camera.pitch = 0.27;
        apply_camera_draft(&mut h.app, camera).unwrap();
        assert_eq!(h.app.cam, camera);
        assert!(h.app.render_workspace.view.dirty);
        let mut invalid = camera;
        invalid.distance = 0.0;
        assert!(apply_camera_draft(&mut h.app, invalid).is_err());
        assert_eq!(h.app.cam, camera);
        fit_subject(&mut h.app).unwrap();
        assert_eq!((h.app.cam.up, h.app.cam.roll, h.app.cam.pitch), (up, camera.roll, camera.pitch));
        assert_eq!(h.app.session.doc.to_json(), document);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn shots_strip_switch_keeps_numeric_edits_saved_and_opens_the_selected_shot() {
    let mut h = fixture();
    h.app.render_workspace.view.name = "A".into();
    setups::save(&mut h.app).unwrap();
    h.app.run("render.settings.set", json!({"name":"B","set":{"width":321,"job":{"method":"raster"}}})).unwrap();
    let before = setups::draft(&h.app).unwrap();
    h.app.render_workspace.view.draft.width = 123;
    setups::persist_editor(&mut h.app, &before).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:shots:setup:B"}})).unwrap();
    assert!(!confirmation_open(&h.app));
    assert_eq!(h.app.render_workspace.view.name, "B");
    assert_eq!(h.app.render_workspace.view.draft.width, 321);
    assert_eq!(h.app.session.doc.render.setups["A"].width, 123);
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Shot("B".into()));
}

#[test]
fn output_sections_bloom_tone_and_grading_save_one_command_per_edit_without_starting() {
    use solidcraft_engine::render::job::ToneMap;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":3000}));
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    let document = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.start("render.effects.describe");
    h.frames(24);
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!(undo, h.app.session.undo.len());
    let tone = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id("render.children.tone"))).unwrap();
    let grading = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id("render.children.finishing"))).unwrap();
    let bloom = crate::scenario::rect_of("render:bloom-enable").unwrap();
    let reset = crate::scenario::rect_of("render:post-reset").unwrap();
    assert!(tone.bottom() <= grading.top());
    assert!(grading.bottom() <= bloom.top() && bloom.bottom() <= reset.top(), "Bloom belongs to the Finishing section");
    reveal_inspector_target(&mut h, "render:bloom-enable");
    h.step(&json!({"click":{"handle":"render:bloom-enable"}})).unwrap();
    assert_eq!(undo + 1, h.app.session.undo.len());
    assert!(h.app.render_workspace.view.studio.finishing.bloom.is_some());
    let (next, expected) = if h.app.render_workspace.view.studio.tone_map == ToneMap::Reinhard {
        ("render:tone:aces", ToneMap::AcesFitted)
    } else {
        ("render:tone:reinhard", ToneMap::Reinhard)
    };
    reveal_inspector_target(&mut h, next);
    h.step(&json!({"click":{"handle":next}})).unwrap();
    assert_eq!(h.app.render_workspace.view.studio.tone_map, expected);
    assert_eq!(undo + 2, h.app.session.undo.len());
    let contrast = reveal_inspector_target(&mut h, "render.post_contrast");
    h.step(&json!({"click":[contrast.right()-10.0,contrast.center().y],"double":true})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"1.4"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.render_workspace.view.studio.finishing.contrast, 1.4);
    assert_eq!(undo + 3, h.app.session.undo.len());
    assert_eq!(setups::snapshot(&h.app).unwrap().job, h.app.session.doc.render.setups[&h.app.render_workspace.view.name].job);
    assert!(h.app.render_workspace.view.job.is_none());
    assert_eq!(h.app.session.doc.features, document.features);
}

#[test]
fn output_sections_check_report_copies_success_staleness_and_errors_through_platform_queue() {
    let mut h = fixture();
    h.app.session.set_render_job_host(Some(solidcraft_engine::render::job::CpuHost::cooperative())).unwrap();
    let doc = h.app.session.doc.clone();
    let state = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.is_dirty());
    super::super::ribbon::perform_job(&mut h.app, "render.preflight").unwrap();
    let report = check_report(&h.app).unwrap();
    assert!(report.contains(h.app.tr_by_id("render.output_ready")));
    assert!(report.contains("cpu-raster"));
    h.app.run("render.preflight.copy", json!({"text":report})).unwrap();
    assert_eq!(h.app.render_workspace.clipboard_text.as_deref(), Some(report.as_str()));
    h.frames(1);
    assert!(h.output.commands.iter().any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == &report)));
    assert!(h.app.render_workspace.clipboard_text.is_none());
    assert!(h.app.render_workspace.view.job.is_none());
    assert_eq!(h.app.session.render_job_host().unwrap().admitted_bytes(), 0);
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(state, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.is_dirty()));
    h.app.render_workspace.view.draft.width = 32;
    let lines = check_lines(&h.app);
    assert_eq!(lines[0].key, "stale");
    assert_eq!(lines[0].status, ui_kit::CheckStatus::Warning);
    assert!(check_report(&h.app).unwrap().contains(h.app.tr_by_id("render.review_stale")));
    let request = super::super::image_params(&h.app).unwrap();
    record_check(&mut h.app, &request, &json!({"error":"host refused the request"}));
    let lines = check_lines(&h.app);
    assert_eq!(lines[0].status, ui_kit::CheckStatus::Error);
    assert_eq!(lines[0].label, "host refused the request");
    assert!(check_report(&h.app).unwrap().contains("host refused the request"));

    let quality = json!({"name":"Quality report regression", "gpu_options":{"samples":128}});
    library::review::open(&mut h.app, "quality", "Quality".into(), quality.clone(), library::review::Apply::Quality(quality.clone())).unwrap();
    let report = check_report(&h.app).unwrap();
    assert!(report.contains(h.app.tr_by_id("render.quality_review")));
    assert!(report.contains(&quality.to_string()));
    h.app.run("render.preflight.copy", json!({"text":report})).unwrap();
    assert_eq!(h.app.render_workspace.clipboard_text.as_deref(), Some(report.as_str()));
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(state, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.is_dirty()));
}

#[test]
fn output_size_chips_show_profile_advice_for_selectable_full_hd() {
    let mut h = fixture();
    h.app.preferences.render_legacy_image_defaults = true;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    h.app.render_workspace.view.raytrace.primary_samples = 16;
    assert_eq!(cpu::size_selection_limits(&h.app).fit(1920, 1080, None), Some((1920, 1080)));
    let hint = size_mark(&h.app, h.app.tr_by_id("render.size_full_hd"), Some((1920, 1080))).unwrap();
    let ctx = crate::fonts::test_context();
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    crate::scenario::clear_handles();
    let mut events = Vec::new();
    for frame in 0..6 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 900.0))),
            events,
            time: Some(f64::from(frame)),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| ui_kit::scope(ui, |ui| output_controls(&mut h.app, ui)));
        let chip = crate::scenario::rect_of("render:size:1080").unwrap();
        let shown = output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == hint));
        if frame == 0 {
            assert!(!shown);
        } else if shown {
            return;
        }
        events = vec![egui::Event::PointerMoved(chip.center())];
    }
    panic!("missing selectable size tooltip: {hint}");
}

#[test]
fn output_size_chips_keep_disabled_presets_inside_the_inspector() {
    let mut h = fixture();
    h.app.preferences.render_legacy_image_defaults = true;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    assert!(size_mark(&h.app, "4K UHD", Some((3840, 2160))).is_some());
    let ctx = crate::fonts::test_context();
    let before = h.app.render_workspace.view.draft.clone();
    for language in ["es", "en", "ja", "fi"] {
        h.app.preferences.language = language.into();
        let _language = solidcraft_ui_text::scope(language);
        for width in [258.0, 297.0, 640.0] {
            let content = egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(width, 900.0));
            crate::scenario::clear_handles();
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(content.expand(8.0)), ..Default::default() }, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| ui_kit::scope(ui, |ui| output_controls(&mut h.app, ui)));
            });
            output.textures_delta.clear();
            let mut chips = Vec::new();
            for key in ["720", "1080", "4k", "8k", "largest"] {
                let chip = crate::scenario::rect_of(&format!("render:size:{key}")).unwrap();
                assert!(content.expand(1.0).contains_rect(chip), "{language} {width} {key}: {chip:?}");
                assert!(chips.iter().all(|other| !chip.intersects(*other)));
                chips.push(chip);
                let label = match key {
                    "720" => h.app.tr_by_id("render.size_hd"),
                    "1080" => h.app.tr_by_id("render.size_full_hd"),
                    "4k" => h.app.tr_by_id("render.size_4k_uhd"),
                    "8k" => h.app.tr_by_id("render.size_8k_uhd"),
                    _ => continue,
                };
                assert!(
                    output.shapes.iter().any(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label && !text.galley.elided => {
                            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                            shape.clip_rect.intersect(chip).expand(1.0).contains_rect(rect)
                        }
                        _ => false,
                    }),
                    "{language} {width}: missing or clipped {label}"
                );
            }
        }
    }
    assert_eq!(h.app.render_workspace.view.draft, before);
}

#[test]
fn output_sections_sizes_refuse_hostile_input_and_4k_follows_the_selected_budget() {
    let mut h = fixture();
    let before = h.app.render_workspace.view.draft.clone();
    let doc = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    for (width, height) in [(0, 1), (1, 0), (u32::MAX, 1), (4096, 4096), (3840, 2160)] {
        assert!(apply_size(&mut h.app, width, height, false).is_err());
        assert_eq!(h.app.render_workspace.view.draft, before);
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);
    }
    let reason = size_limit_reason(&h.app, 3840, 2160);
    assert!(reason.contains("4194304"));
    assert!(reason.contains("2730 × 1536"));
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    h.app.render_workspace.view.raytrace.budget = solidcraft_engine::render::job::CpuBudget::Studio;
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:preset:4k"}})).unwrap();
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (3840, 2160));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(h.app.render_workspace.view.job.is_none());
}

/// #8941: the Shots strip offers 4K UHD whatever the method. Under the default CPU raster, which
/// has no profiles, the list and the refusal name CPU ray tracing with Studio; neither is selected.
#[test]
fn cpu_raster_refusing_a_size_names_the_method_and_profile_that_render_it() {
    use solidcraft_engine::render::job::CpuBudget;
    let mut h = fixture();
    assert_eq!(h.app.render_workspace.view.method, ImageMethod::Raster, "the default method is unchanged");
    let doc = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"render:shots:size"}})).unwrap();
    h.step(&json!({"widget":"Full HD · 1920 × 1080"})).unwrap();
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (1920, 1080));
    assert!(super::super::image_request(&h.app).is_ok());
    h.step(&json!({"click":{"handle":"render:shots:size"}})).unwrap();
    h.step(&json!({"widget":"4K UHD · 3840 × 2160 · needs Studio"})).unwrap();
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (3840, 2160));
    let refusal = super::super::image_request(&h.app).unwrap_err();
    assert!(refusal.contains("Largest fitting size: 2730 × 1536."), "{refusal}");
    assert!(refusal.contains("To render 3840 × 2160, choose CPU ray tracing with the Studio CPU resource profile, or a smaller size."), "{refusal}");
    assert_eq!(refusal, size_limit_reason(&h.app, 3840, 2160));
    assert_eq!(h.app.render_workspace.view.method, ImageMethod::Raster);
    assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact);
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(!size_limit_reason(&h.app, 16384, 16384).contains("CPU resource profile"), "past Workstation no profile is named");
    assert_eq!(size_mark(&h.app, "fits", Some((2048, 2048))), None);
    h.app.preferences.language = "de".into();
    let _language = solidcraft_ui_text::scope("de");
    assert!(super::super::image_request(&h.app).unwrap_err().contains("CPU-Ressourcenprofil Studio"));
}

/// #8941: under the default Compact CPU profile 4K UHD is refused with a translated reason that
/// names Studio, and the size lists mark only the presets the selected profile can't render.
/// Nothing switches the profile or the size; GPU path tracing shows no CPU profile.
#[test]
fn a_size_the_cpu_profile_refuses_names_the_profile_that_renders_it() {
    use solidcraft_engine::render::job::CpuBudget;
    let mut h = fixture();
    // This checks fixed CPU image limits; progressive has its separate camera-sample bound.
    h.app.preferences.render_legacy_image_defaults = true;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:shots:size"}})).unwrap();
    h.step(&json!({"widget":"4K UHD · 3840 × 2160 · needs Studio"})).unwrap();
    assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact, "the default profile is unchanged");
    let reason = size_limit_reason(&h.app, 3840, 2160);
    assert!(reason.contains("Largest fitting size: 2730 × 1536."), "{reason}");
    assert!(reason.contains("To render 3840 × 2160, choose the Studio CPU resource profile, or a smaller size."), "{reason}");
    assert_eq!(size_mark(&h.app, "4K UHD", Some((3840, 2160))).as_deref(), Some("4K UHD · needs Studio"));
    for fits in [(1280, 720), (1920, 1080), (2048, 2048)] {
        assert_eq!(size_mark(&h.app, "fits", Some(fits)), None, "{fits:?}");
    }
    assert_eq!(size_mark(&h.app, "custom", None), None);
    assert_eq!(size_mark(&h.app, "past every profile", Some((16385, 16385))), None);
    let reason = size_limit_reason(&h.app, 16384, 16384);
    assert!(!reason.contains("CPU resource profile"), "past Workstation no profile is named: {reason}");

    // Render and Check are refused with the same translated reason, and nothing is changed.
    h.app.render_workspace.view.draft.width = 3840;
    h.app.render_workspace.view.draft.height = 2160;
    let doc = h.app.session.doc.clone();
    h.frames(3);
    assert_eq!(cpu::validate_progressive_image(&h.app).unwrap_err(), size_limit_reason(&h.app, 3840, 2160));
    assert!(super::super::image_request(&h.app).unwrap_err().contains("choose the Studio CPU resource profile"));
    assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact);
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (3840, 2160));
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));

    // Studio renders 4K; 8K UHD needs Workstation within the new UI output envelope.
    h.app.render_workspace.view.raytrace.budget = CpuBudget::Studio;
    assert_eq!(h.app.render_workspace.view.studio.supersampling, 1);
    assert!(h.app.render_workspace.view.raytrace.progressive.is_none());
    cpu::validate_progressive_image(&h.app).unwrap();
    assert_eq!(size_mark(&h.app, "4K UHD", Some((3840, 2160))), None);
    assert_eq!(size_mark(&h.app, "8K UHD", Some((7680, 4320))).as_deref(), Some("8K UHD · needs Workstation"));
    assert!(size_limit_reason(&h.app, 7680, 4320).contains("choose the Workstation CPU resource profile"));
    assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Studio, "a hint does not change the profile");
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (3840, 2160));
    // Existing native requests retain their profile hint, while size selectors do
    // not advertise a new over-8K choice.
    assert_eq!(cpu::profile_for_size(&h.app, 15360, 4320), Some(CpuBudget::Workstation));
    assert_eq!(size_mark(&h.app, "16K", Some((15360, 4320))), None);
    assert!(size_limit_reason(&h.app, 15360, 4320).contains("choose the Workstation CPU resource profile"));
    assert!(!size_selection_limit_reason(&h.app, 15360, 4320).contains("CPU resource profile"));
    h.app.render_workspace.view.raytrace.budget = CpuBudget::Workstation;
    assert_eq!(size_mark(&h.app, "8K UHD", Some((7680, 4320))), None);

    // Progressive sampling's camera-sample budget counts: 4K at 64 spp needs Studio too.
    h.app.render_workspace.view.raytrace.budget = CpuBudget::Compact;
    h.app.render_workspace.view.raytrace.progressive = Some(solidcraft_engine::render::job::CpuProgressiveOptions { samples_per_pixel: 64, seed: 0 });
    assert_eq!(cpu::profile_for_size(&h.app, 3840, 2160), Some(CpuBudget::Studio));
    h.app.render_workspace.view.raytrace.progressive = None;

    // Translated: the profile is named as the profile selector names it.
    h.app.preferences.language = "ja".into();
    {
        let _language = solidcraft_ui_text::scope("ja");
        let reason = size_limit_reason(&h.app, 3840, 2160);
        assert!(reason.contains("CPUリソースプロファイル「スタジオ」"), "{reason}");
        assert_eq!(size_mark(&h.app, "4K UHD", Some((3840, 2160))).as_deref(), Some("4K UHD・「スタジオ」が必要"));
    }
    h.app.preferences.language = "en".into();
    h.frames(3);

    // GPU path tracing renders 4K and never names a CPU profile.
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:shots:size"}})).unwrap();
    h.step(&json!({"widget":"4K UHD · 3840 × 2160"})).unwrap();
    assert_eq!(size_mark(&h.app, "4K UHD", Some((3840, 2160))), None);
    // An over-8K UI size never names a CPU profile, including on the GPU method.
    assert_eq!(size_mark(&h.app, "16K", Some((15360, 4320))), None);
    assert!(!size_limit_reason(&h.app, 15360, 4320).contains("CPU resource profile"));
    cpu::validate_progressive_image(&h.app).unwrap();
}

/// #23754: the workspace refuses a fixed CPU draft that asks for more camera samples than its
/// profile publishes, in the very words the engine refuses with, and the size lists mark the
/// presets those samples cannot render. Neither the profile nor the samples are switched.
#[test]
fn samples_over_the_cpu_camera_envelope_are_refused_in_the_words_the_engine_uses() {
    use solidcraft_engine::render::job::CpuBudget;
    let mut h = fixture();
    h.app.preferences.render_legacy_image_defaults = true;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    h.frames(3);
    h.app.render_workspace.view.draft.width = 2400;
    h.app.render_workspace.view.draft.height = 1600;
    h.app.render_workspace.view.raytrace.primary_samples = 16;
    h.frames(3);
    let reason = cpu::validate_progressive_image(&h.app).unwrap_err();
    assert_eq!(reason, CpuBudget::Compact.validate_camera_sample_total(2400, 1600, 16).unwrap_err().to_string());
    assert!(reason.contains("admits at most 16777216 camera samples: width x height x primary samples is 61440000"), "{reason}");
    assert!(reason.contains("choose the Studio CPU resource profile, fewer samples or a smaller image"), "{reason}");
    // The size lists agree: a preset the chosen samples cannot render names the profile that can.
    assert_eq!(size_mark(&h.app, "1080p", Some((1920, 1080))).as_deref(), Some("1080p · needs Studio"));
    assert_eq!(cpu::profile_for_size(&h.app, 2400, 1600), Some(CpuBudget::Studio));
    assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact, "a hint does not change the profile");
    assert_eq!(h.app.render_workspace.view.raytrace.primary_samples, 16, "nothing is resampled");
    assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (2400, 1600));

    // The profile that admits the draft renders it without a word, and the lists stop marking.
    h.app.render_workspace.view.raytrace.budget = CpuBudget::Studio;
    h.frames(3);
    cpu::validate_progressive_image(&h.app).unwrap();
    assert_eq!(size_mark(&h.app, "1080p", Some((1920, 1080))), None);
    // So does the same size back inside the envelope on the compact profile.
    h.app.render_workspace.view.raytrace.budget = CpuBudget::Compact;
    h.app.render_workspace.view.raytrace.primary_samples = 4;
    h.frames(3);
    cpu::validate_progressive_image(&h.app).unwrap();
    assert_eq!(size_mark(&h.app, "1080p", Some((1920, 1080))), None);
}

#[test]
fn shots_strip_render_submits_the_current_job_request() {
    let mut h = fixture();
    h.app.render_workspace.view.draft.width = 24;
    h.app.render_workspace.view.draft.height = 16;
    h.app.render_workspace.view.draft.background = [31, 57, 83];
    let document = h.app.session.doc.clone();
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:shots:render"}})).unwrap();
    let job = h.app.render_workspace.view.job.unwrap();
    let status = h.app.session.render_job_handle(job).unwrap().status().unwrap();
    assert_eq!((status.request.width, status.request.height), (24, 16));
    assert_eq!(status.request.background, [31, 57, 83]);
    assert_eq!(h.app.session.doc, document);
}

#[test]
fn browser_shot_remove_keeps_confirmation_and_rejects_stale_actions() {
    let mut h = fixture();
    h.app.render_workspace.view.name = "A".into();
    setups::save(&mut h.app).unwrap();
    h.app.run("render.settings.set", json!({"name":"B","set":{"width":321,"job":{"method":"raster"}}})).unwrap();
    let before = h.app.session.doc.to_json();
    shot_row_action(&mut h.app, "B".into(), "render.shot.remove");
    h.frames(3);
    assert!(confirmation_open(&h.app));
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    shot_row_action(&mut h.app, "B".into(), "render.shot.remove");
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(!h.app.session.doc.render.setups.contains_key("B"));
    assert_eq!(h.app.render_workspace.view.name, "A");
}

#[test]
fn appearance_inspector_targets_and_chain_follow_body_face_and_component() {
    use super::selection_appearance::{chains, inspected_look, targets};
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Part"})).unwrap();
    h.app.run("solid.box", json!({"body_name":"Subject","length":20,"width":15,"height":10})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Subject"],"material":"Steel"})).unwrap();
    h.app.run("appearance.assign", json!({"components":["Part"],"appearance":"ABS - Blue"})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.app.run("appearance.assign", json!({"body":"Subject","faces":[[10,7,10]],"appearance":"Copper"})).unwrap();
    let face = h.app.run("model.faces", json!({"body":"Subject"})).unwrap()["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["point"][2] == 10.0)
        .unwrap()["index"]
        .as_u64()
        .unwrap() as usize;
    h.app.session.selection = vec![Sel::Face { body: "Subject".into(), index: face, point: Vec3::new(10.0, 7.0, 10.0) }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    let before = h.app.session.doc.to_json();
    for (step, present) in [
        (ui_kit::LookStep::Face, [true, true, true, true]),
        (ui_kit::LookStep::Body, [false, true, true, true]),
        (ui_kit::LookStep::Component, [false, false, true, true]),
    ] {
        let target = targets(&h.app, step);
        let chain = chains(&mut h.app, &target).unwrap();
        assert_eq!(chain[0].each_ref().map(Option::is_some), present);
        assert_eq!(inspected_look(&chain[0], Some(ui_kit::LookStep::Component)).unwrap().name, "ABS - Blue");
        assert_eq!(inspected_look(&chain[0], Some(ui_kit::LookStep::Material)).unwrap().name, "Steel");
        let mut inherited = chain[0].clone();
        inherited[1] = None;
        inherited[2] = None;
        assert_eq!(inspected_look(&inherited, Some(ui_kit::LookStep::Body)).unwrap().name, "Steel");
    }
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn appearance_inspector_all_users_replaces_exact_look_once_without_changing_mass() {
    use super::selection_appearance::{assign, chains, targets, users};
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Subject","Other"],"material":"Steel"})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Subject","Other"],"appearance":"ABS - Red"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    let target = targets(&h.app, ui_kit::LookStep::Body);
    let from = chains(&mut h.app, &target).unwrap()[0][1].clone().unwrap();
    assert_eq!(users(&h.app, &from), 2);
    let mut to = from.clone();
    to.color = [12, 34, 56];
    let mass = h.app.run("component.properties", json!({})).unwrap();
    let undo = h.app.session.undo.len();
    assign(&mut h.app, &target, &from, &to, true).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    for name in ["Subject", "Other"] {
        assert_eq!(h.app.session.doc.appearances.bodies.get(name), Some(&to));
    }
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(users(&h.app, &from), 2);
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("dialog:{}:{}", h.app.tr_by_id("render.inspector_applies_to"), tr!("render.inspector_all_users", count = "2"))}}))
        .unwrap();
    h.step(&json!({"click":{"handle":"render:appearance:preview:replace"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog: search"}})).unwrap();
    h.step(&json!({"text":"ABS - Blue"})).unwrap();
    let blue = crate::dialogs_appearance::replacement_library(&mut h.app).iter().position(|look| look.name == "ABS - Blue").unwrap();
    h.step(&json!({"click":{"handle":format!("render:appearance:replace:{blue}")}})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    for name in ["Subject", "Other"] {
        assert_eq!(h.app.session.doc.appearances.bodies[name].name, "ABS - Blue");
    }
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("dialog:{}:{}",h.app.tr_by_id("render.inspector_finish"),h.app.tr_by_id("render.inspector_matte"))}}))
        .unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1, "an all-users field edit is one replacement command");
    for name in ["Subject", "Other"] {
        assert_eq!(h.app.session.doc.appearances.bodies[name].pbr.unwrap().roughness(), 0.85);
    }
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

#[test]
fn appearance_inspector_finish_presets_mixed_set_all_and_clear_use_existing_assignments() {
    use super::selection_appearance::{assign, chains, clear, finish, mixed, targets};
    use solidcraft_engine::{Sel, doc::appearance::Look};
    let mut h = fixture();
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Subject","Other"],"material":"Steel"})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Other"],"appearance":"ABS - Blue"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }, Sel::Body { name: "Other".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    let target = targets(&h.app, ui_kit::LookStep::Body);
    let looks: Vec<_> = chains(&mut h.app, &target).unwrap().into_iter().map(|c| c[1].clone().unwrap()).collect();
    assert!(mixed(&looks, |l| l.color));
    assert!(!mixed(&looks, |l| l.opacity));
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    assert!(h.widget(h.app.tr_by_id("render.tree_mixed")).is_some());
    appearance_inspector_capture(&mut h, "mixed");
    let mass = h.app.run("component.properties", json!({})).unwrap();
    let mut to = Look::custom([40, 50, 60], 0.5);
    for (index, metallic, roughness) in [(0, 0.0, 0.85), (1, 0.0, 0.5), (2, 0.0, 0.12), (3, 1.0, 0.32)] {
        finish(&mut to, index).unwrap();
        let pbr = to.pbr.unwrap();
        assert_eq!((pbr.metallic(), pbr.roughness(), to.opacity), (metallic, roughness, 1.0));
    }
    let undo = h.app.session.undo.len();
    assign(&mut h.app, &target, &looks[0], &to, false).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.appearances.bodies.get("Subject"), h.app.session.doc.appearances.bodies.get("Other"));
    clear(&mut h.app, &target, &to).unwrap();
    assert!(h.app.session.doc.appearances.bodies.is_empty());
    assert!(chains(&mut h.app, &target).unwrap().iter().all(|c| c[3].as_ref().is_some_and(|l| l.name == "Steel")));
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

#[test]
fn appearance_inspector_real_controls_switch_targets_inspect_chain_and_edit_finish() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    let face = h.app.run("model.faces", json!({"body":"Subject"})).unwrap()["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["point"][2] == 10.0)
        .unwrap()["index"]
        .as_u64()
        .unwrap() as usize;
    h.app.session.selection = vec![Sel::Face { body: "Subject".into(), index: face, point: Vec3::new(10.0, 7.0, 10.0) }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    let before = h.app.session.doc.to_json();
    h.step(&json!({"click":{"handle":"render:appearance:chain-menu"}})).unwrap();
    h.step(&json!({"click":{"handle":"render:appearance:chain:body"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    appearance_inspector_capture(&mut h, "face");
    h.frames(3);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("dialog:{}:{}",h.app.tr_by_id("render.inspector_finish"),h.app.tr_by_id("render.inspector_metal"))}}))
        .unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.appearances.bodies["Subject"].pbr.unwrap().metallic(), 1.0);
    let roughness = crate::scenario::rect_of(&format!("dialog:scalar:{}", h.app.tr_by_id("appearance.roughness"))).unwrap().center();
    let drag_undo = h.app.session.undo.len();
    h.step(&json!({"drag":[[roughness.x,roughness.y],[roughness.x+20.0,roughness.y]],"steps":12})).unwrap();
    assert_eq!(h.app.session.undo.len(), drag_undo + 1, "a multi-frame field edit is one undo step");
    assert_ne!(h.app.session.doc.appearances.bodies["Subject"].pbr.unwrap().roughness(), 0.32);
    let edited_undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id("render.pick_body"))}})).unwrap();
    assert!(h.app.picks_bodies());
    assert_eq!(h.app.session.undo.len(), edited_undo);
    h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id("render.pick_component"))}})).unwrap();
    assert!(h.app.picks_components());
    assert!(h.widget(h.app.tr_by_id("render.inspector_pick_target")).is_some(), "root bodies have no component override target");
    h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id("render.pick_face"))}})).unwrap();
    assert!(!h.app.picks_components() && !h.app.picks_bodies());
    h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id("render.pick_body"))}})).unwrap();
    assert_eq!(h.app.session.undo.len(), edited_undo);
    appearance_inspector_capture(&mut h, "body");
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(3);
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Nothing);
    appearance_inspector_capture(&mut h, "explicit-target");
}

#[test]
fn appearance_inspector_mixed_fields_are_inert_until_edited_and_accept_the_first_value() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    for (name, opacity) in [("Subject", 0.25), ("Other", 0.75)] {
        h.app.run("appearance.assign", json!({"bodies":[name],"color":"#123456","opacity":opacity})).unwrap();
    }
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }, Sel::Body { name: "Other".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let field = format!("dialog:scalar:{}", h.app.tr_by_id("render.inspector_opacity"));
    h.step(&json!({"click":{"handle":field}})).unwrap();
    h.step(&json!({"key":"Tab"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before, "leaving Mixed without editing must be inert");
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":field}})).unwrap();
    h.step(&json!({"text":"NaN"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before, "invalid input must not set mixed targets");
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":field}})).unwrap();
    h.step(&json!({"text":"0.25"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo, "typing keeps a local draft until commit");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    for name in ["Subject", "Other"] {
        assert_eq!(h.app.session.doc.appearances.bodies[name].opacity, 0.25);
    }
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn appearance_inspector_optical_colour_and_opacity_edits_commit_once_with_shared_bounds() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app
        .run(
            "appearance.assign",
            json!({"bodies":["Subject"],"color":"#123456",
        "pbr":{"metallic":0.2,"roughness":0.4,"dielectric_ior":1.5}}),
        )
        .unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    let mass = h.app.run("component.properties", json!({})).unwrap();
    for (key, text) in [("appearance.metallic", "2"), ("appearance.roughness", "0"), ("render.inspector_opacity", "0.25")] {
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":format!("dialog:scalar:{}",h.app.tr_by_id(key))}})).unwrap();
        h.step(&json!({"text":text})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1, "{key}");
        let look = &h.app.session.doc.appearances.bodies["Subject"];
        match key {
            "appearance.metallic" => assert_eq!(look.pbr.unwrap().metallic(), 1.0),
            "appearance.roughness" => assert_eq!(look.pbr.unwrap().roughness(), 0.045),
            _ => assert_eq!((look.opacity, look.pbr), (0.25, None)),
        }
    }
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("dialog:scalar:{}",h.app.tr_by_id("render.appearance_editor.ior"))}})).unwrap();
    h.step(&json!({"text":"3.5"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let look = &h.app.session.doc.appearances.bodies["Subject"];
    assert_eq!((look.pbr.unwrap().dielectric_ior(), look.opacity), (3.0, 1.0));
    h.step(&json!({"click":{"handle":format!("dialog:color:{}",h.app.tr_by_id("render.inspector_colour"))}})).unwrap();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"color:channel:R"}})).unwrap();
    h.step(&json!({"text":"200"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.appearances.bodies["Subject"].color[0], 200);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

#[test]
fn appearance_inspector_hex_edits_validate_and_commit_once() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    appearance_picker_open(&mut h);
    let hex = "color:hex";
    h.step(&json!({"click":{"handle":hex}})).unwrap();
    h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
    h.step(&json!({"text":"#GG0000"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":hex}})).unwrap();
    h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
    h.step(&json!({"text":"#123456"})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.appearances.bodies["Subject"].color, [0x12, 0x34, 0x56]);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Other"],"color":"#ABCDEF"})).unwrap();
    h.app.session.selection.push(Sel::Body { name: "Other".into() });
    h.frames(3);
    let mixed_before = h.app.session.doc.to_json();
    if crate::scenario::handle_at(hex).is_none() {
        appearance_picker_open(&mut h);
    }
    h.step(&json!({"click":{"handle":hex}})).unwrap();
    h.step(&json!({"key":"Tab"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), mixed_before);
    h.step(&json!({"click":{"handle":hex}})).unwrap();
    h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
    h.step(&json!({"text":"#123456"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.appearances.bodies["Other"].color, [0x12, 0x34, 0x56]);
}

fn appearance_picker_open(h: &mut Harness) {
    h.step(&json!({"click":{"handle":format!("dialog:color:{}", h.app.tr_by_id("render.inspector_colour"))}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"color:format:Hex"}})).unwrap();
}

fn appearance_picker_paste(h: &mut Harness, text: &str) {
    h.step(&json!({"click":{"handle":"color:hex"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
    h.frame_with(vec![egui::Event::Paste(text.into())]);
}

#[test]
fn appearance_inspector_shared_picker_preserves_exact_opacity_and_commits_alpha() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"color":"#abcdef","opacity":0.123456,"appearance":"Tint"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let mass = h.app.run("component.properties", json!({})).unwrap();
    appearance_picker_open(&mut h);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for mode in ["F", "U8", "Hex"] {
        h.step(&json!({"click":{"handle":format!("color:format:{mode}")}})).unwrap();
        let draft = h.app.render_workspace.view.inspector.selection_appearance.draft().unwrap();
        assert_eq!((draft.color, draft.opacity, draft.pbr), ([171, 205, 239], 0.123456, None));
    }
    for text in ["#abc", "#abcdefz0"] {
        appearance_picker_paste(&mut h, text);
        h.frames(2);
        let draft = h.app.render_workspace.view.inspector.selection_appearance.draft().unwrap();
        assert_eq!((draft.color, draft.opacity), ([171, 205, 239], 0.123456));
        assert!(h.widget(text).is_some(), "invalid text remains editable inside the picker");
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);
    }
    for (text, color, opacity) in [
        ("#0102fe", [1, 2, 254], 0.123456),
        ("#0102fe80", [1, 2, 254], 128.0 / 255.0),
        ("#fE8001", [254, 128, 1], 128.0 / 255.0),
        ("#22334400", [34, 51, 68], 0.0),
    ] {
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        appearance_picker_paste(&mut h, text);
        let draft = h.app.render_workspace.view.inspector.selection_appearance.draft().unwrap();
        assert_eq!((draft.color, draft.opacity, draft.pbr), (color, opacity, None), "{text} updates the exact draft immediately");
        assert_eq!(h.app.session.doc.to_json(), before, "typing does not commit the model");
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        let look = &h.app.session.doc.appearances.bodies["Subject"];
        assert_eq!((look.color, look.opacity, look.pbr), (color, opacity, None));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one committed edit for {text}");
    }
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

#[test]
fn appearance_inspector_shared_picker_pbr_rejects_nonopaque_alpha() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app
        .run("appearance.assign", json!({"bodies":["Subject"],"color":"#123456", "pbr":{"metallic":0.2,"roughness":0.4,"dielectric_ior":1.6}}))
        .unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let pbr = h.app.session.doc.appearances.bodies["Subject"].pbr;
    appearance_picker_open(&mut h);
    for text in ["#abcdef80", "#abcdef00"] {
        appearance_picker_paste(&mut h, text);
        let draft = h.app.render_workspace.view.inspector.selection_appearance.draft().unwrap();
        assert_eq!((draft.color, draft.opacity, draft.pbr), ([18, 52, 86], 1.0, pbr));
        assert!(h.widget(text).is_some());
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);
    }
    appearance_picker_paste(&mut h, "#abcdefFF");
    h.step(&json!({"key":"Enter"})).unwrap();
    let look = &h.app.session.doc.appearances.bodies["Subject"];
    assert_eq!((look.color, look.opacity, look.pbr), ([171, 205, 239], 1.0, pbr));
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn appearance_inspector_shared_picker_has_no_outer_hex_editor_and_keeps_mixed_values_visible() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    for (body, color) in [("Subject", "#123456"), ("Other", "#abcdef")] {
        h.app.run("appearance.assign", json!({"bodies":[body],"color":color,"opacity":0.123456})).unwrap();
    }
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }, Sel::Body { name: "Other".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let outer = format!("dialog:color_hex:{}", h.app.tr_by_id("render.inspector_colour"));
    assert!(crate::scenario::handle_at(&outer).is_none(), "Hex editing belongs only inside the shared picker");
    assert!(crate::scenario::rect_of("dialog:note:color:mixed").is_some(), "mixed colour remains visibly labelled beside the swatch");
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    appearance_picker_open(&mut h);
    assert!(crate::scenario::handle_at(&outer).is_none());
    assert!(crate::scenario::handle_at("color:hex").is_some());
    h.step(&json!({"click":{"handle":"color:hex"}})).unwrap();
    h.step(&json!({"key":"Tab"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before, "opening and leaving mixed input is inert");
    assert_eq!(h.app.session.undo.len(), undo);
    appearance_picker_paste(&mut h, "#123456");
    h.step(&json!({"key":"Enter"})).unwrap();
    for body in ["Subject", "Other"] {
        let look = &h.app.session.doc.appearances.bodies[body];
        assert_eq!((look.color, look.opacity, look.pbr), ([18, 52, 86], 0.123456, None));
    }
    assert_eq!(h.app.session.undo.len(), undo + 1, "accepting the first colour still sets mixed targets once");
}

#[test]
fn appearance_inspector_component_and_face_overrides_remove_to_material_from_real_controls() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1440,"height":1000}));
    h.app.run("component.create", json!({"name":"Part"})).unwrap();
    h.app.run("solid.box", json!({"body_name":"Subject","length":20,"width":15,"height":10})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Subject"],"material":"Steel"})).unwrap();
    h.app.run("appearance.assign", json!({"components":["Part"],"appearance":"ABS - Blue"})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.app.run("appearance.assign", json!({"body":"Subject","faces":[[10,7,10]],"appearance":"Copper"})).unwrap();
    let face = h.app.run("model.faces", json!({"body":"Subject"})).unwrap()["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["point"][2] == 10.0)
        .unwrap()["index"]
        .as_u64()
        .unwrap() as usize;
    h.app.session.selection = vec![Sel::Face { body: "Subject".into(), index: face, point: Vec3::new(10.0, 7.0, 10.0) }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    super::super::enter(&mut h.app, true).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:stage:look"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Appearance);
    let mass = h.app.run("component.properties", json!({})).unwrap();
    for (step, name) in [("face", "Copper"), ("body", "ABS - Red"), ("component", "ABS - Blue"), ("material", "Steel")] {
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":{"handle":"render:appearance:chain-menu"}})).unwrap();
        h.step(&json!({"click":{"handle":format!("render:appearance:chain:{step}")}})).unwrap();
        assert!(h.widget(name).is_some(), "inspecting {step} must show {name}");
        assert_eq!(h.app.session.doc.to_json(), before);
    }
    h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id("render.pick_component"))}})).unwrap();
    appearance_inspector_capture(&mut h, "component");
    h.frames(3);
    for step in ["component", "body", "face"] {
        h.step(&json!({"click":{"handle":format!("dialog::{}",h.app.tr_by_id(match step {
            "component" => "render.pick_component", "body" => "render.pick_body", _ => "render.pick_face",
        }))}}))
        .unwrap();
        h.frames(3);
        let undo = h.app.session.undo.len();
        let panel = super::super::test_panel(&h.app, "render-inspector").unwrap();
        let remove = panel.actions.iter().find(|(id, _)| id.0 == "remove").unwrap().1;
        click_host_control(&mut h, remove);
        h.frames(3);
        assert_eq!(h.app.session.undo.len(), undo + 1, "clearing {step}: {:?}", h.app.render_workspace.view.inspector.selection_appearance);
    }
    assert!(h.app.session.doc.appearances.is_empty());
    assert!(h.widget("Steel").is_some());
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

// Opt-in evidence from the actual application UI, without requiring a window server.
fn appearance_inspector_capture(h: &mut Harness, name: &str) {
    let Some(dir) = std::env::var_os("SOLIDCRAFT_INSPECTOR_EVIDENCE") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    for dark in [false, true] {
        h.app.preferences.theme = if dark { "dark" } else { "light" }.into();
        h.app.ui.dark = dark;
        // Texture handles belong to the Harness context. Keep that context and
        // reupload cached artwork so this CPU renderer has the complete images,
        // including textures uploaded before evidence recording began.
        let ctx = h.ctx.clone();
        crate::icons::clear_texture_cache(&ctx);
        super::super::library::clear_preview_texture(&mut h.app);
        let thumbnails = std::mem::take(&mut h.app.render_workspace.thumbnails);
        let mut textures = std::collections::HashMap::new();
        textures.insert(egui::TextureId::default(), ctx.fonts(|fonts| fonts.image()));
        let start = ctx.input(|input| input.time);
        let mut last = None;
        for frame in 0..10 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                    time: Some(start + (frame + 1) as f64 / 10.0),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                },
            );
            ui_kit::update_test_textures(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
            last = Some(output);
        }
        let output = last.unwrap();
        let card = crate::scenario::rect_of("render:inspector").unwrap();
        let crop = ui_kit::raster_ui(&ctx, output.shapes.clone(), output.pixels_per_point, card, &textures);
        crop.save(std::path::Path::new(&dir).join(format!("{name}-{}-305.png", if dark { "dark" } else { "light" }))).unwrap();
        let image = ui_kit::raster_ui(&ctx, output.shapes, output.pixels_per_point, ctx.content_rect(), &textures);
        image.save(std::path::Path::new(&dir).join(format!("{name}-{}.png", if dark { "dark" } else { "light" }))).unwrap();
        h.app.render_workspace.thumbnails = thumbnails;
    }
}

#[test]
fn appearance_inspector_approved_layout_is_305_wide_and_preserves_stage_bounds() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("solid.box", json!({"body_name":"Boss","length":10,"width":10,"height":10,"corner":[30,0,0]})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Boss","Subject"],"appearance":"Aluminum - Anodized Blue"})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Boss","Subject"],"material":"Steel"})).unwrap();
    h.app.run("select.filter", json!({"mode":"body"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Boss".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    appearance_inspector_capture(&mut h, "approved");
    h.frames(3);
    let inspector = crate::scenario::rect_of("render:inspector").unwrap();
    let browser = crate::panel_runtime::egui_rect(super::super::test_panel(&h.app, "render-browser").unwrap().outer);
    let shots = crate::scenario::rect_of("render:shots_strip").unwrap();
    assert!((inspector.width() - 305.0).abs() <= 1.0, "{inspector:?}");
    assert!((inspector.top() - browser.top()).abs() <= 1.0);
    assert!(inspector.bottom() < shots.top());
    assert!(h.widget(&tr!("render.inspector_all_users", count = "2")).is_some());
    assert!(h.widget(h.app.tr_by_id("render.inspector_save_library")).is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    use crate::panel_runtime::{HostControlTarget, HostSharedAction};
    let menu = super::super::test_panel(&h.app, "render-inspector").unwrap().menu;
    click_host_control(&mut h, menu);
    h.frames(3);
    let close = h.app.universal_panel_frame().unwrap().controls.iter().find(|control| {
        matches!(&control.target, HostControlTarget::Shared { instance, action: HostSharedAction::Close } if instance.0 == "render-inspector")
    }).unwrap().bounds;
    click_host_control(&mut h, close);
    h.frames(3);
    assert!(h.app.render_workspace.view.inspector.hidden);
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    assert!(!h.app.render_workspace.view.inspector.hidden);
    h.step(&json!({"click":{"handle":format!("dialog:{}:{}",h.app.tr_by_id("render.inspector_finish"),h.app.tr_by_id("render.inspector_matte"))}}))
        .unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:action:{}", h.app.tr_by_id("render.inspector_reset"))}})).unwrap();
    assert_eq!(h.app.session.doc.appearances.bodies.get("Boss"), h.app.session.doc.appearances.bodies.get("Subject"));
    assert!(h.app.session.doc.appearances.bodies.contains_key("Subject"));
    assert_eq!(h.app.session.undo.len(), undo + 2);
}

#[test]
fn appearance_editor_e2_sections_are_ordered_collapsed_and_expand_for_each_method() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":4000}));
    super::super::resize_test_panel(&mut h, "render-inspector", 308.0);
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    let titles = [
        "render.inspector_edit",
        "render.appearance_editor.glass",
        "render.appearance_editor.coat",
        "render.appearance_editor.maps",
        "render.appearance_editor.saved",
        "render.appearance_editor.reflections",
    ];
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let mut last = 0.0;
    for title in titles {
        let rect = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id(title))).unwrap();
        assert!(rect.top() > last, "{title} follows the preceding design section");
        last = rect.bottom();
    }
    assert!(h.widget(h.app.tr_by_id("render.appearance_editor.glass_enable")).is_none(), "optics default to collapsed");
    assert!(h.widget(h.app.tr_by_id("render.appearance_editor.gpu_reason")).is_some());
    for title in titles.into_iter().skip(1) {
        h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id(title))}})).unwrap();
    }
    fn painted_reason(shape: &egui::Shape, expected: &str, scope: egui::Rect, clip: egui::Rect) -> bool {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == expected => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                rect.is_positive() && !text.galley.elided && scope.contains_rect(rect) && clip.contains_rect(rect)
            }
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| painted_reason(shape, expected, scope, clip)),
            _ => false,
        }
    }
    let glass_has_reason = |h: &Harness, key: &str| {
        let glass = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id("render.appearance_editor.glass"))).unwrap();
        let coat = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id("render.appearance_editor.coat"))).unwrap();
        let scope = egui::Rect::from_min_max(egui::pos2(glass.left(), glass.bottom()), egui::pos2(glass.right(), coat.top()));
        let expected = h.app.tr_by_id(key);
        let accessible = h.output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Label
                && node.value() == Some(expected)
                && node.bounds().is_some_and(|bounds| {
                    bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0 && bounds.y0 >= f64::from(glass.bottom()) && bounds.y1 <= f64::from(coat.top())
                })
        });
        let painted = h.shapes.iter().any(|shape| painted_reason(&shape.shape, expected, scope, shape.clip_rect.intersect(h.ctx.content_rect())));
        assert_eq!(accessible, painted, "{key}: Glass note metadata and clipped paint disagree in {scope:?}");
        accessible && painted
    };
    for method in [ImageMethod::Raster, ImageMethod::GpuRaytrace, ImageMethod::CpuRaytrace] {
        h.app.render_workspace.view.method = method;
        h.frames(3);
        for key in [
            "render.appearance_editor.glass_enable",
            "render.appearance_editor.recipe",
            "render.appearance_editor.boundary",
            "render.appearance_editor.thickness",
            "render.material_shadow",
            "render.subsurface_enable",
            "render.material_coat_enable",
            "render.appearance_editor.weight",
            "render.material_maps_enable",
            "render.appearance_editor.base_colour",
            "render.appearance_editor.normal",
            "appearance.metallic",
            "appearance.roughness",
            "render.appearance_editor.origin",
            "render.appearance_editor.u_repeat",
            "render.appearance_editor.v_repeat",
            "render.appearance_editor.normal_strength",
            "render.appearance_editor.v_up",
            "render.material_color_replace",
            "render.appearance_editor.save",
            "render.appearance_editor.remove",
            "render.appearance_editor.replace",
            "render.appearance_editor.revalidate",
            "render.cpu_reflection_off",
            "render.cpu_reflection_mirror",
            "render.cpu_reflection_rough",
        ] {
            assert!(h.widget(h.app.tr_by_id(key)).is_some(), "expanded E2 is missing {key} for {method:?}");
        }
        let absorption = h.app.tr_by_id("render.appearance_editor.absorption");
        for (axis, channel) in ["R", "G", "B"].into_iter().enumerate() {
            assert!(h.widget(&format!("{absorption} {channel}")).is_some(), "expanded E2 is missing absorption{channel} for {method:?}");
            assert!(crate::scenario::rect_of(&format!("dialog:vector:{absorption}:{axis}")).is_some(), "absorption{channel} keeps its vector handle");
        }
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let glass = tree.nodes.iter().find(|(_, n)| n.label() == Some(h.app.tr_by_id("render.appearance_editor.glass_enable"))).unwrap();
        assert_eq!(glass.1.is_disabled(), method == ImageMethod::Raster);
        assert_eq!(glass_has_reason(&h, "render.material_raytrace_required"), method == ImageMethod::Raster);
        assert!(!glass_has_reason(&h, "render.appearance_editor.gpu_reason"), "Glass is shared by CPU and GPU; Maps keeps its own GPU reason");
        assert!(!glass_has_reason(&h, "render.appearance_editor.body_reason"));
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.render_workspace.view.materials.bindings.is_empty(), "opening never installs temporary bindings");
    }
    for selection in [Sel::Face { body: "Subject".into(), index: 0, point: cad_values::Vec3::ZERO }, Sel::Body { name: "Subject".into() }] {
        h.app.session.selection = vec![selection];
        {
            let selection = super::super::object_selection(&h.app);
            super::super::selection_editor(&mut h.app, &selection);
        }
        if matches!(h.app.session.selection.first(), Some(Sel::Body { .. })) {
            h.app.ui.render_pick = "component".into();
        }
        h.frames(3);
        assert!(h.widget(h.app.tr_by_id("render.appearance_editor.body_reason")).is_some());
        assert!(glass_has_reason(&h, "render.appearance_editor.body_reason"), "unsupported selections retain the whole-body reason for Glass");
        for title in titles.into_iter().skip(1) {
            assert!(crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id(title))).is_some());
        }
    }
}

#[test]
fn output_children_select_their_editor_with_all_sections_in_design_order() {
    use super::super::RenderSelection;
    for method in [ImageMethod::Raster, ImageMethod::CpuRaytrace, ImageMethod::GpuRaytrace] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":3000}));
        super::super::select_image_method(&mut h.app, method);
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        for (kind, selection, page, sections) in [
            (
                "sampling",
                RenderSelection::Sampling,
                Editor::Sampling,
                vec!["render.output_quality", "render.children.path", "render.children.adaptive", "render.children.glass", "render.children.cpu"],
            ),
            (
                "effects",
                RenderSelection::Effects,
                Editor::Effects,
                vec![
                    "render.children.tone",
                    "render.children.looks",
                    "render.children.lens_effects",
                    "render.children.finishing",
                    "render.children.regrade",
                ],
            ),
            (
                "check",
                RenderSelection::Check,
                Editor::Check,
                vec!["render.children.check", "render.children.request", "render.children.renderers", "render.children.under_hood"],
            ),
            (
                "output",
                RenderSelection::Output,
                Editor::Output,
                vec!["render.children.renderer", "render.output_image", "render.output_destination", "render.children.render"],
            ),
        ] {
            let handle = if kind == "output" { "render:tree:output".to_string() } else { format!("render:tree:output:{kind}") };
            // The capped Browser can publish rows below its clip after Lights adds more entries.
            // Reveal the Output group before exercising each real child-row click.
            h.frames(3);
            let browser = crate::panel_runtime::egui_rect(super::super::test_panel(&h.app, "render-browser").unwrap().outer);
            let header = super::super::test_panel_header(&h.app, "render-browser");
            h.call("ui.scroll", json!({"x":browser.center().x,"y":(header.bottom()+browser.bottom())/2.0,"delta":-2000}));
            h.frames(20);
            let browser = crate::panel_runtime::egui_rect(super::super::test_panel(&h.app, "render-browser").unwrap().outer);
            let header = super::super::test_panel_header(&h.app, "render-browser");
            let target = crate::scenario::handle_at(&handle).unwrap();
            assert!(browser.shrink(Tokens::get().space_8).contains(target) && target.y > header.bottom(), "{handle} is outside the visible Browser");
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            h.frames(3);
            assert_eq!(h.app.render_workspace.view.selection, selection);
            assert_eq!(selected_editor(&h.app), page);
            let mut bottom = 0.0;
            for key in sections {
                let rect = crate::scenario::rect_of(&format!("dialog:section:{}", h.app.tr_by_id(key)))
                    .unwrap_or_else(|| panic!("missing {key} for {method:?}/{kind}"));
                assert!(rect.top() >= bottom, "section order for {method:?}/{kind}/{key}");
                bottom = rect.bottom();
            }
            assert!(crate::scenario::rect_of("render:job-footer").is_none());
            assert!(crate::scenario::rect_of("render:page:output").is_none());
            assert_eq!(h.app.render_workspace.view.method, method);
            assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
            assert_eq!(history, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()));
        }
        h.step(&json!({"click":{"handle":"render:output:check"}})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, RenderSelection::Check);
        h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"render:stage:check"}})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, RenderSelection::Check);
        assert!(h.app.render_workspace.view.inspector.checked.is_none(), "opening Check never runs preflight");
        h.frames(3);
        h.step(&json!({"click":{"handle":"render:quality:custom"}})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, RenderSelection::Sampling);
    }
}

#[test]
fn appearance_editor_reset_restores_each_picked_saved_look() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    let saved = h.app.session.doc.appearances.bodies["Subject"].clone();
    let target = selection_appearance::targets(&h.app, ui_kit::LookStep::Body);
    let changed = solidcraft_engine::doc::appearance::Look::custom([10, 20, 30], 0.3);
    selection_appearance::assign(&mut h.app, &target, &saved, &changed, false).unwrap();
    h.frames(3);
    selection_appearance::reset(&mut h.app);
    assert_eq!(h.app.session.doc.appearances.bodies["Subject"], saved);
}

#[test]
fn appearance_editor_saved_optics_removal_confirms_and_preserves_other_drafts() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":2200}));
    h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
    let set = setups::snapshot(&h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    h.app
        .run(
            "render.optics.bind",
            json!({"name":name,"set":set,"body_index":0,"body_name":"Subject",
        "optics":{"ior":1.5,"absorption_per_mm":[0.0,0.0,0.0],"boundary":"closed_mesh","thickness_mm":0.0,"shadow_transmission":false},
        "expected_revision":h.app.session.revision}),
        )
        .unwrap();
    setups::load(&mut h.app);
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id("render.appearance_editor.saved"))}})).unwrap();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"click":{"handle":"render:optics-remove"}})).unwrap();
    assert!(materials::confirmation_open(&h.app));
    assert!(h.widget(h.app.tr_by_id("render.appearance_editor.remove_title")).is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(!materials::confirmation_open(&h.app));
    assert_eq!(h.app.session.doc.to_json(), before);
    h.step(&json!({"click":{"handle":"render:optics-remove"}})).unwrap();
    h.app.run("appearance.assign", json!({"bodies":["Subject"],"appearance":"ABS - Red"})).unwrap();
    h.frames(3);
    assert!(!materials::confirmation_open(&h.app), "a changed document expires the pending confirmation");
    assert_eq!(h.app.session.doc.render.setups[&name].optics.len(), 1);
    h.app.render_workspace.view.draft.width = 777;
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:optics-remove"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.session.doc.render.setups[&name].optics.is_empty());
    assert!(h.app.render_workspace.view.draft.optics.is_empty());
    assert_eq!(h.app.render_workspace.view.draft.width, 777);
    assert_eq!(h.app.session.doc.appearances.bodies["Subject"].name, "ABS - Red");
}

#[test]
fn appearance_editor_save_optics_keeps_other_temporary_bindings() {
    use solidcraft_engine::Sel;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":2600}));
    h.app.run("solid.box", json!({"body_name":"Other","length":5,"width":5,"height":5,"corner":[30,0,0]})).unwrap();
    h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
    let other = materials::read_targets(&mut h.app).unwrap().into_iter().find(|t| t.name == "Other").unwrap();
    let mut binding = materials::Binding::new(other, &h.app);
    binding.coat_enabled = true;
    h.app.render_workspace.view.materials.bindings.push(binding);
    h.app.render_workspace.view.materials.enabled = true;
    h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
    {
        let selection = super::super::object_selection(&h.app);
        super::super::selection_editor(&mut h.app, &selection);
    }
    h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id("render.appearance_editor.glass"))}})).unwrap();
    h.step(&json!({"widget":h.app.tr_by_id("render.material_custom")})).unwrap();
    h.step(&json!({"click":{"handle":"render:glass:starter.glass.amber-tint"}})).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id("render.appearance_editor.saved"))}})).unwrap();
    let geometry = h.app.run("component.properties", json!({})).unwrap();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"render:optics-save"}})).unwrap();
    let view = &h.app.render_workspace.view;
    assert_eq!(h.app.session.doc.render.setups[&view.name].optics.len(), 1);
    assert_eq!(view.materials.bindings.len(), 1);
    assert_eq!(view.materials.bindings[0].target.name, "Other");
    assert!(view.materials.bindings[0].coat_enabled);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), geometry);
}

#[test]
fn output_children_unsupported_controls_stay_visible_with_reason_and_cannot_edit() {
    fn has_text(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(s) => s.galley.text().contains(text),
            egui::Shape::Vec(s) => s.iter().any(|s| has_text(s, text)),
            _ => false,
        }
    }
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":3000}));
    let doc = h.app.session.doc.clone();
    h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
    h.frames(3);
    assert!(h.shapes.iter().any(|s| has_text(&s.shape, h.app.tr_by_id("render.effects_gpu_only"))));
    assert!(h.shapes.iter().any(|s| has_text(&s.shape, h.app.tr_by_id("render.children.needs_cpu"))));
    h.step(&json!({"click":{"handle":format!("dialog:section:{}", h.app.tr_by_id("render.children.adaptive"))}})).unwrap();
    h.frames(3);
    let before = h.app.render_workspace.view.studio.clone();
    let point = reveal_inspector_target(&mut h, "render:adaptive-enable").center();
    h.step(&json!({"click":[point.x,point.y]})).unwrap();
    assert_eq!(h.app.render_workspace.view.studio.adaptive, before.adaptive);
    h.app.run("view.render_select", json!({"kind":"effects"})).unwrap();
    h.frames(3);
    assert!(h.shapes.iter().any(|s| has_text(&s.shape, h.app.tr_by_id("render.presentation_banner"))));
    let point = reveal_inspector_target(&mut h, "render:bloom-enable").center();
    h.step(&json!({"click":[point.x,point.y]})).unwrap();
    assert_eq!(h.app.render_workspace.view.studio.finishing, before.finishing);
    assert_eq!(h.app.render_workspace.view.method, ImageMethod::Raster);
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
}

#[test]
fn output_children_hostile_drafts_are_readable_without_normalizing_or_saving() {
    let mut h = fixture();
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.samples = u32::MAX;
    h.app.render_workspace.view.max_depth = u32::MAX;
    h.app.render_workspace.view.studio.finishing.contrast = f64::NAN;
    h.app.render_workspace.view.dirty = true;
    let doc = h.app.session.doc.clone();
    for kind in ["sampling", "effects", "check", "output"] {
        h.app.run("view.render_select", json!({"kind":kind})).unwrap();
        h.frames(3);
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.render_workspace.view.samples, u32::MAX);
        assert_eq!(h.app.render_workspace.view.max_depth, u32::MAX);
        assert!(h.app.render_workspace.view.studio.finishing.contrast.is_nan());
        assert!(h.app.render_workspace.view.job.is_none());
    }
}

#[test]
fn output_children_check_diagnostics_are_collapsed_and_copy_the_current_request() {
    let mut h = fixture();
    setups::save(&mut h.app).unwrap();
    h.call("ui.resize", json!({"width":1440,"height":3000}));
    h.app.session.set_render_job_host(Some(solidcraft_engine::render::job::CpuHost::cooperative())).unwrap();
    h.app.pending_fit = None;
    h.app.cancel_view_animation();
    h.app.run("view.render_select", json!({"kind":"check"})).unwrap();
    h.frames(3);
    assert!(h.widget(h.app.tr_by_id("render.children.copy_request")).is_none());
    h.step(&json!({"click":{"handle":"render:check"}})).unwrap();
    assert!(h.app.render_workspace.view.inspector.checked.is_some());
    assert!(h.app.render_workspace.view.job.is_none());
    let request = super::super::image_request(&h.app).unwrap();
    let expected = serde_json::to_string_pretty(&request).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id("render.children.under_hood"))}})).unwrap();
    h.frames(3);
    let button = crate::scenario::rect_of("render:check:copy-request").unwrap();
    assert!(crate::scenario::rect_of("render:inspector").unwrap().contains_rect(button));
    // The control-channel click helper settles four extra frames, which discards
    // one-frame platform events. Drive the native button and observe every frame.
    let at = button.center();
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        h.frame_with(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
    }
    let copied = |h: &Harness| {
        h.output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
    };
    let mut text = copied(&h);
    if text.is_none() {
        assert_eq!(h.app.render_workspace.clipboard_text.as_deref(), Some(expected.as_str()));
        h.frame();
        text = copied(&h);
    }
    assert_eq!(text.as_deref(), Some(expected.as_str()));
    let request = super::super::image_params(&h.app).unwrap();
    record_check(&mut h.app, &request, &json!({"warnings":["Sampling budget needs review"]}));
    h.frames(3);
    assert!(crate::scenario::rect_of("render:check:go-to:1").is_some());
    h.step(&json!({"click":{"handle":"render:check:go-to:1"}})).unwrap();
    assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Sampling);
    h.app.run("view.render_select", json!({"kind":"check"})).unwrap();
    record_check(&mut h.app, &request, &json!({"error":"Exposure exceeds the CPU limit"}));
    h.frames(3);
    h.step(&json!({"click":{"handle":"render:check:go-to:0"}})).unwrap();
    assert_eq!(selected_editor(&h.app), Editor::Camera);
}

// U10: reversible canonical budgets and separately acknowledged library specifications.
mod quality_button_contract {
    use super::*;

    fn gpu_fixture() -> Harness {
        let mut h = fixture();
        super::super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
        h.app.cam.fov = 0.6;
        h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
        h.frames(3);
        h
    }

    fn assert_penumbra_preset_disabled(h: &mut Harness, target: &str, include_size: bool) {
        reveal_inspector_target(h, target);
        let before = setups::draft(&h.app).unwrap();
        let history = (h.app.session.revision, h.app.session.undo.len());
        let reason = h.app.tr_by_id("render.penumbra.samples_unavailable").to_string();
        assert_eq!(quality_reason(&h.app, 2), Some(reason.as_str()));
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(3);
        assert_eq!(setups::draft(&h.app).unwrap(), before);
        // A fresh plan must be checked too, even if a stale UI dispatched it.
        assert_eq!(choose_quality_with_size(&mut h.app, 2, include_size), Err(reason));
        assert_eq!(setups::draft(&h.app).unwrap(), before);
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), history);
        assert_eq!(quality_selection_with_size(&h.app, include_size), 1);
        assert!(super::super::super::penumbra_selected(&h.app));
        assert!(h.app.render_workspace.view.job.is_none());
    }

    #[test]
    fn penumbra_inline_presets_keep_budget_and_report_unavailable_denoise_and_high_samples() {
        let mut h = gpu_fixture();
        super::super::super::select_image_producer(&mut h.app, ImageMethod::GpuRaytrace, true);
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
        h.frames(3);
        let history = h.app.session.undo.len();
        let label = "render:quality:balanced";
        reveal_inspector_target(&mut h, label);
        h.step(&json!({"click":{"handle":label}})).unwrap();
        h.frames(3);
        let view = &h.app.render_workspace.view;
        assert_eq!((view.draft.width, view.draft.height, view.samples, view.max_depth, view.seed), (1600, 900, 512, 8, 21026));
        assert!(!view.studio.denoise);
        assert_eq!(h.app.session.undo.len(), history + 1);
        assert_eq!(quality_selection(&h.app), 1);
        assert_eq!(penumbra_quality_refusal(&h.app), None);
        assert_penumbra_preset_disabled(&mut h, "render:quality:high", true);
        let high = h.app.run("render.quality.prepare", json!({"id":"Q-003","variant":"fixed_samples_png","acknowledge_omissions":true})).unwrap();
        assert_eq!(high["gpu_options"]["samples"], 2048);
        assert_eq!(high["gpu_options"]["max_depth"], 12);
        if crate::scenario::rect_of("render:gpu-samples").is_none() {
            h.step(&json!({"click":{"handle":"dialog:section:Path tracing"}})).unwrap();
            h.frames(3);
        }
        let history = h.app.session.undo.len();
        let target = "render:gpu-samples-preset:1024";
        reveal_inspector_target(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.samples, 512);
        assert_eq!(h.app.session.undo.len(), history);
        // Existing custom shots remain editable at their original sample count.
        h.app.render_workspace.view.samples = 2048;
        h.frames(3);
        assert_eq!(penumbra_quality_refusal(&h.app), Some("render.penumbra.samples_unavailable"));
        for id in ["render.start", "render.preflight", "render.batch"] {
            let reason = super::super::super::ribbon::action_ready(&h.app, id).unwrap_err();
            assert_eq!(reason, h.app.tr_by_id("render.penumbra.samples_unavailable"));
        }
        assert_eq!(h.app.render_workspace.view.samples, 2048);
        h.app.render_workspace.view.samples = 512;
        let source = quality_source(&h.app);
        let canonical =
            h.app.run("render.quality.prepare", json!({"id":"Q-002","variant":"fixed_samples_png","acknowledge_omissions":true})).unwrap();
        assert_eq!(canonical["gpu_options"]["denoise"], true, "catalogue plan is unchanged");
        let before = setups::draft(&h.app).unwrap();
        assert!(apply_quality_transaction(&mut h.app, &canonical).is_err());
        assert_eq!(setups::draft(&h.app).unwrap(), before);
        super::super::super::select_image_producer(&mut h.app, ImageMethod::GpuRaytrace, false);
        assert_ne!(quality_source(&h.app), source);
        apply_quality_transaction(&mut h.app, &canonical).unwrap();
        assert!(h.app.render_workspace.view.studio.denoise, "legacy GPU is unchanged");
    }

    #[test]
    fn penumbra_quick_standard_and_final_keep_size_and_explicit_clear_is_not_paint_mutation() {
        let mut h = gpu_fixture();
        super::super::super::select_image_producer(&mut h.app, ImageMethod::GpuRaytrace, true);
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app.render_workspace.view.draft.width = 1200;
        h.app.render_workspace.view.draft.height = 800;
        h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
        h.frames(3);
        let target = "render:quick:quality:standard";
        reveal_inspector_target(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(3);
        let view = &h.app.render_workspace.view;
        assert_eq!((view.draft.width, view.draft.height, view.samples, view.max_depth, view.seed), (1200, 800, 512, 8, 21026));
        assert!(!view.studio.denoise);
        assert_eq!(quality_selection_with_size(&h.app, false), 1);
        assert_penumbra_preset_disabled(&mut h, "render:quick:quality:final", false);
        h.app.render_workspace.view.studio.denoise = true;
        h.app.render_workspace.view.studio.denoise_diagnostics = true;
        h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
        h.frames(3);
        assert!(h.app.render_workspace.view.studio.denoise, "paint must not clear authored settings");
        assert_eq!(penumbra_quality_refusal(&h.app), Some("render.penumbra.clear_denoise_required"));
        let draft = setups::draft(&h.app).unwrap();
        assert!(choose_quality(&mut h.app, 1).is_err());
        assert_eq!(setups::draft(&h.app).unwrap(), draft, "preset cannot silently clear saved denoise");
        for id in ["render.start", "render.preflight", "render.batch"] {
            let reason = super::super::super::ribbon::action_ready(&h.app, id).unwrap_err();
            assert_eq!(reason, h.app.tr_by_id("render.penumbra.clear_denoise_required"));
        }
        if crate::scenario::rect_of("render:gpu-samples").is_none() {
            h.step(&json!({"click":{"handle":"dialog:section:Path tracing"}})).unwrap();
            h.frames(3);
        }
        let target = "render:penumbra:clear-denoise";
        reveal_inspector_target(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(3);
        assert!(!h.app.render_workspace.view.studio.denoise);
        assert!(!h.app.render_workspace.view.studio.denoise_diagnostics);
        assert!(h.app.render_workspace.view.job.is_none());
    }

    #[test]
    fn quick_setup_environment_buttons_open_native_review_without_editing_shot() {
        for (key, id, hdr) in [
            ("studio", "NATIVE-STUDIO-001", "HDR-001"),
            ("workbench", "NATIVE-STUDIO-006", "HDR-013"),
            ("dark", "NATIVE-STUDIO-005", "HDR-003"),
            ("overcast", "NATIVE-STUDIO-017", "HDR-015"),
        ] {
            let mut h = gpu_fixture();
            h.call("ui.resize", json!({"width":1440,"height":1600}));
            h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
            let document = h.app.session.doc.clone();
            let history = (h.app.session.revision, h.app.session.undo.len());
            h.frames(3);
            let target = format!("render:quick:environment:{key}");
            reveal_inspector_target(&mut h, &target);
            h.step(&json!({"click":{"handle":target}})).unwrap();
            let review = h.app.render_workspace.view.library.review.as_ref().unwrap();
            assert_eq!(review.variant, "studio");
            assert_eq!(review.plan["source"]["id"], id);
            assert_eq!(review.plan["source"]["hdr"], hdr);
            assert!(!review.acknowledged);
            assert!(Arc::ptr_eq(&document, &h.app.session.doc));
            assert_eq!(history, (h.app.session.revision, h.app.session.undo.len()));
            assert!(h.app.render_workspace.view.job.is_none());
        }
    }

    #[test]
    fn quick_setup_quality_buttons_keep_resolution_camera_and_other_shot_settings() {
        let mut h = gpu_fixture();
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app.render_workspace.view.draft.width = 1200;
        h.app.render_workspace.view.draft.height = 800;
        h.app.render_workspace.view.draft.exposure_ev = 0.42;
        h.app.render_workspace.view.studio.intensity = 0.5;
        h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
        for (index, (key, samples, depth, denoise)) in
            [("quick", 64, 4, false), ("standard", 512, 8, true), ("final", 2048, 12, true)].into_iter().enumerate()
        {
            h.frames(3);
            let before = setups::snapshot(&h.app).unwrap();
            let history = (h.app.session.revision, h.app.session.undo.len());
            let target = format!("render:quick:quality:{key}");
            reveal_inspector_target(&mut h, &target);
            h.step(&json!({"click":{"handle":target}})).unwrap();
            let mut after = setups::snapshot(&h.app).unwrap();
            let solidcraft_engine::doc::render_settings::RenderJob::GpuPath { options, .. } = after.job.as_mut().unwrap() else {
                panic!("quick quality cannot switch job methods");
            };
            assert_eq!((options.samples, options.max_depth, options.seed, options.denoise), (samples, depth, 21026, denoise));
            let solidcraft_engine::doc::render_settings::RenderJob::GpuPath { options: old, .. } = before.job.as_ref().unwrap() else {
                panic!("GPU fixture");
            };
            (options.samples, options.max_depth, options.seed, options.denoise) = (old.samples, old.max_depth, old.seed, old.denoise);
            assert_eq!(after, before);
            assert_eq!((after.width, after.height), (1200, 800));
            assert_eq!(quality_selection_with_size(&h.app, false), index);
            assert_eq!((h.app.session.revision, h.app.session.undo.len()), (history.0 + 1, history.1 + 1));
            assert!(h.app.render_workspace.view.library.review.is_none());
            assert!(h.app.render_workspace.view.job.is_none());
        }
    }

    #[test]
    fn quick_setup_resolution_changes_only_dimensions_and_keeps_quality() {
        let mut h = gpu_fixture();
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app.render_workspace.view.draft.exposure_ev = 0.42;
        h.app.render_workspace.view.studio.intensity = 0.5;
        h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
        prepare_quality_choices(&mut h.app);
        choose_quality_with_size(&mut h.app, 2, false).unwrap();
        h.frames(3);
        let before = setups::snapshot(&h.app).unwrap();
        let target = "render:quick:resolution";
        reveal_inspector_target(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"render:quick:resolution:1080"}})).unwrap();
        h.frames(3);
        let mut after = setups::snapshot(&h.app).unwrap();
        assert_eq!((after.width, after.height), (1920, 1080));
        (after.width, after.height) = (before.width, before.height);
        assert_eq!(after, before);
        assert_eq!(quality_selection_with_size(&h.app, false), 2);
        assert!(h.app.render_workspace.view.job.is_none());
    }

    #[test]
    fn quality_buttons_apply_canonical_catalog_budgets_within_ui_limit() {
        for (index, id, width, height, samples, depth, denoise) in
            [(0, "Q-001", 960, 540, 64, 4, false), (1, "Q-002", 1600, 900, 512, 8, true), (2, "Q-003", 2560, 1440, 2048, 12, true)]
        {
            let mut h = gpu_fixture();
            let before = setups::snapshot(&h.app).unwrap();
            let history = (h.app.session.revision, h.app.session.undo.len());
            let plan = h.app.run("render.quality.prepare", json!({"id":id,"variant":"fixed_samples_png","acknowledge_omissions":true})).unwrap();
            assert_eq!(plan["id"], id);
            assert_eq!(plan["status"], "fixed_budget_projection_not_full_quality_profile");
            assert_eq!(plan["settings"], json!({"width":width,"height":height}));
            assert_eq!(plan["gpu_options"], json!({"samples":samples,"max_depth":depth,"seed":21026,"denoise":denoise}));
            assert!(plan["omitted"].as_array().unwrap().iter().any(|v| v == "convergence_certification"));
            prepare_quality_choices(&mut h.app);
            assert_eq!(quality_reason(&h.app, index), None);
            choose_quality(&mut h.app, index).unwrap();
            assert!(h.app.render_workspace.view.library.review.is_none());
            assert_eq!((h.app.session.revision, h.app.session.undo.len()), (history.0 + 1, history.1 + 1));
            let mut after = setups::snapshot(&h.app).unwrap();
            assert_eq!((after.width, after.height), (width, height));
            let solidcraft_engine::doc::render_settings::RenderJob::GpuPath { options, .. } = after.job.as_mut().unwrap() else {
                panic!("GPU budget must keep its method")
            };
            assert_eq!((options.samples, options.max_depth, options.seed, options.denoise), (samples, depth, 21026, denoise));
            // Normalise only the advertised fields: every other authored setting must survive.
            let solidcraft_engine::doc::render_settings::RenderJob::GpuPath { options: old, .. } = before.job.as_ref().unwrap() else {
                panic!("GPU fixture")
            };
            (options.samples, options.max_depth, options.seed, options.denoise) = (old.samples, old.max_depth, old.seed, old.denoise);
            (after.width, after.height) = (before.width, before.height);
            assert_eq!(after, before);
            assert!(h.app.render_workspace.view.job.is_none());
            assert!(h.app.session.render_retained_results().unwrap().is_empty());
        }
    }

    #[test]
    fn quality_button_pointer_click_saves_one_current_shot_action_without_a_dialog() {
        let mut h = gpu_fixture();
        h.app.render_workspace.view.studio.intensity = 0.42;
        h.app.render_workspace.view.draft.exposure_ev = 1.23;
        h.app.render_workspace.view.studio.ambient = [0.11, 0.22, 0.33];
        let camera = h.app.cam;
        let shot = h.app.render_workspace.view.name.clone();
        let stage = h.app.render_workspace.view.stage;
        let history = (h.app.session.revision, h.app.session.undo.len());
        h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"render:quality:draft"}})).unwrap();
        h.frames(3);
        assert!(h.app.render_workspace.view.library.review.is_none());
        assert_eq!(h.app.session.revision, history.0 + 1);
        assert_eq!(h.app.session.undo.len(), history.1 + 1);
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (960, 540));
        assert_eq!((h.app.render_workspace.view.samples, h.app.render_workspace.view.max_depth, h.app.render_workspace.view.seed), (64, 4, 21026));
        assert!(!h.app.render_workspace.view.studio.denoise);
        assert_eq!(h.app.render_workspace.view.name, shot);
        assert_eq!(h.app.render_workspace.view.stage, stage);
        assert_eq!(h.app.render_workspace.view.method, ImageMethod::GpuRaytrace);
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.render_workspace.view.studio.intensity, 0.42);
        assert_eq!(h.app.render_workspace.view.studio.ambient, [0.11, 0.22, 0.33]);
        assert_eq!(h.app.render_workspace.view.draft.exposure_ev, 1.23);
        assert_eq!(h.app.session.doc.render.setups[&shot].width, 960);
        assert_eq!(quality_selection(&h.app), 0);
        let summary = quality_summary(&h.app, 960, 540, 64, 4, 21026, false);
        assert!(h.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == summary)));
        assert!(crate::scenario::rect_of("render:review:acknowledge").is_none());
        assert!(h.app.render_workspace.view.job.is_none(), "choosing quality never starts a renderer");
    }

    #[test]
    fn quality_highlight_derives_every_projected_field_and_returns_to_custom() {
        let mut h = gpu_fixture();
        for index in 0..3 {
            let plan = h
                .app
                .run(
                    "render.quality.prepare",
                    json!({"id":(["Q-001","Q-002","Q-003"][index]),"variant":"fixed_samples_png","acknowledge_omissions":true}),
                )
                .unwrap();
            apply_quality(&mut h.app, &plan).unwrap();
            assert_eq!(quality_selection(&h.app), index);
            for field in 0..6 {
                let original = (
                    h.app.render_workspace.view.draft.width,
                    h.app.render_workspace.view.draft.height,
                    h.app.render_workspace.view.samples,
                    h.app.render_workspace.view.max_depth,
                    h.app.render_workspace.view.seed,
                    h.app.render_workspace.view.studio.denoise,
                );
                match field {
                    0 => h.app.render_workspace.view.draft.width += 1,
                    1 => h.app.render_workspace.view.draft.height += 1,
                    2 => h.app.render_workspace.view.samples += 1,
                    3 => h.app.render_workspace.view.max_depth += 1,
                    4 => h.app.render_workspace.view.seed += 1,
                    _ => h.app.render_workspace.view.studio.denoise = !original.5,
                }
                assert_eq!(quality_selection(&h.app), 3, "changed projected field {field}");
                (
                    h.app.render_workspace.view.draft.width,
                    h.app.render_workspace.view.draft.height,
                    h.app.render_workspace.view.samples,
                    h.app.render_workspace.view.max_depth,
                    h.app.render_workspace.view.seed,
                    h.app.render_workspace.view.studio.denoise,
                ) = original;
            }
            h.app.render_workspace.view.draft.exposure_ev = 0.37;
            assert_eq!(quality_selection(&h.app), index, "highlight describes the budget, not a complete scene-quality tier");
        }
    }

    #[test]
    fn quality_buttons_refuse_other_methods_and_invalid_choices_without_mutation() {
        let mut h = gpu_fixture();
        for method in [ImageMethod::CpuRaytrace, ImageMethod::Raster] {
            h.app.render_workspace.view.method = method;
            h.app.render_workspace.view.raytrace.progressive = None;
            let before = format!("{:?}", h.app.render_workspace.view.draft);
            let doc = h.app.session.doc.to_json();
            for index in 0..3 {
                assert!(choose_quality(&mut h.app, index).is_err());
                assert!(quality_reason(&h.app, index).is_some());
            }
            assert_eq!(quality_selection(&h.app), 3);
            assert_eq!(h.app.render_workspace.view.method, method);
            assert_eq!(format!("{:?}", h.app.render_workspace.view.draft), before);
            assert_eq!(h.app.session.doc.to_json(), doc);
            assert!(h.app.render_workspace.view.library.review.is_none());
        }
        h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
        assert!(choose_quality(&mut h.app, usize::MAX).is_err());
        assert!(h.app.render_workspace.view.library.review.is_none());
    }

    #[test]
    fn imported_quality_review_stays_bound_to_captured_draft_shot_method_and_document() {
        for change in 0..5 {
            let mut h = gpu_fixture();
            library::review::quality(&mut h.app, "Q-001").unwrap();
            h.frames(3);
            h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
            match change {
                0 => h.app.render_workspace.view.draft.width = 333,
                1 => h.app.render_workspace.view.name = "Different shot".into(),
                2 => h.app.render_workspace.view.method = ImageMethod::CpuRaytrace,
                3 => h.app.session.doc = Arc::new((*h.app.session.doc).clone()),
                _ => h.app.cam.yaw += 0.25,
            }
            let doc = h.app.session.doc.to_json();
            let width = h.app.render_workspace.view.draft.width;
            let history = (h.app.session.revision, h.app.session.undo.len());
            h.frames(3);
            assert!(crate::scenario::rect_of("dialog:report:review:stale").is_some());
            let ok = crate::scenario::rect_of("dialog:ok").unwrap().center();
            h.step(&json!({"click":[ok.x,ok.y]})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), doc);
            assert_eq!(h.app.render_workspace.view.draft.width, width);
            assert_eq!(history, (h.app.session.revision, h.app.session.undo.len()));
            assert!(h.app.render_workspace.view.library.review.is_some());
        }
    }

    #[test]
    fn canonical_quality_click_ignores_cached_comparison_plans() {
        let mut h = gpu_fixture();
        prepare_quality_choices(&mut h.app);
        let cache = h.app.render_workspace.view.inspector.quality_plans.as_mut().unwrap();
        let forged = cache[0].as_mut().unwrap();
        forged["settings"] = json!({"width":777,"height":333});
        forged["gpu_options"] = json!({"samples":7,"max_depth":2,"seed":999,"denoise":true});
        choose_quality(&mut h.app, 0).unwrap();
        let view = &h.app.render_workspace.view;
        assert_eq!(
            (view.draft.width, view.draft.height, view.samples, view.max_depth, view.seed, view.studio.denoise),
            (960, 540, 64, 4, 21026, false)
        );
        assert!(view.library.review.is_none());
        assert!(view.job.is_none());
    }

    #[test]
    fn quality_custom_keeps_existing_sampling_navigation_on_all_methods() {
        let mut h = gpu_fixture();
        for method in [ImageMethod::GpuRaytrace, ImageMethod::CpuRaytrace, ImageMethod::Raster] {
            h.app.render_workspace.view.method = method;
            let doc = h.app.session.doc.to_json();
            choose_quality(&mut h.app, 3).unwrap();
            assert_eq!(h.app.render_workspace.view.selection, super::super::super::RenderSelection::Sampling);
            assert_eq!(h.app.render_workspace.view.method, method);
            assert_eq!(h.app.session.doc.to_json(), doc);
        }
    }

    #[test]
    fn quality_button_repaint_and_imported_review_cancel_preserve_unsaved_draft_and_design() {
        let mut h = gpu_fixture();
        h.app.render_workspace.view.draft.width = 777;
        h.app.render_workspace.view.samples = 99;
        let draft = serde_json::to_value(setups::snapshot(&h.app).unwrap()).unwrap();
        let doc = h.app.session.doc.to_json();
        let history = (h.app.session.revision, h.app.session.undo.len());
        h.frames(3);
        assert_eq!(quality_selection(&h.app), 3);
        library::review::quality(&mut h.app, "Q-003").unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_none());
        assert_eq!(serde_json::to_value(setups::snapshot(&h.app).unwrap()).unwrap(), draft);
        assert_eq!(h.app.session.doc.to_json(), doc);
        assert_eq!(history, (h.app.session.revision, h.app.session.undo.len()));
    }

    #[test]
    fn quality_budget_apply_preserves_saved_camera_navigation_and_one_step_undo() {
        let mut h = gpu_fixture();
        setups::save(&mut h.app).unwrap();
        let shot = h.app.render_workspace.view.name.clone();
        let saved = h.app.session.doc.render.setups[&shot].clone();
        h.app.cancel_view_animation();
        h.app.cam.yaw += 0.4;
        h.app.cam.distance *= 1.3;
        h.frames(3);
        let navigation = h.app.cam;
        let history = (h.app.session.revision, h.app.session.undo.len());
        choose_quality(&mut h.app, 0).unwrap();
        h.frames(3);
        assert!(h.app.render_workspace.view.library.review.is_none());
        let updated = &h.app.session.doc.render.setups[&shot];
        assert_eq!(updated.camera, saved.camera, "a sample budget is not an Update shot action");
        assert_eq!((updated.width, updated.height), (960, 540));
        assert_eq!(h.app.cam, navigation);
        assert!(h.app.render_workspace.view.dirty, "the explicit camera draft remains unsaved");
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), (history.0 + 1, history.1 + 1));
        assert!(h.app.render_workspace.view.job.is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        setups::sync_revision(&mut h.app);
        assert_eq!(h.app.session.doc.render.setups[&shot], saved);
        assert_eq!(h.app.cam, navigation);
    }

    #[test]
    fn incompatible_quality_budget_restores_the_entire_valid_draft_and_saved_baseline() {
        use solidcraft_engine::render::job::adaptive::AdaptiveSampling;
        let mut h = gpu_fixture();
        h.app.render_workspace.view.samples = 512;
        h.app.render_workspace.view.studio.adaptive = Some(AdaptiveSampling { min_samples: 128, ..Default::default() });
        setups::save(&mut h.app).unwrap();
        h.frames(3);
        let before = setups::snapshot(&h.app).unwrap();
        let clean = h.app.render_workspace.view.clean_setup.clone();
        let dirty = h.app.render_workspace.view.dirty;
        let document = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let error = choose_quality(&mut h.app, 0).unwrap_err();
        assert!(error.contains("adaptive"));
        assert_eq!(setups::snapshot(&h.app).unwrap(), before, "Draft64 must refuse an authored minimum128 without rewriting it");
        assert_eq!(h.app.render_workspace.view.clean_setup, clean);
        assert_eq!(h.app.render_workspace.view.dirty, dirty);
        assert_eq!(h.app.render_workspace.view.samples, 512);
        assert_eq!(h.app.render_workspace.view.studio.adaptive.unwrap().min_samples, 128);
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert!(h.app.render_workspace.view.library.review.is_none());
        assert!(h.app.render_workspace.view.job.is_none());
    }
}

#[test]
fn explicit_shot_thumbnail_restores_saved_cameras_and_keeps_dirty_current_shot_confirmation() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":1400}));
    h.app.render_workspace.view.live_paused = true;
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    h.app.render_workspace.view.name = "A".into();
    let saved_a = solidcraft_viewport::Camera { fov: 0.6, distance: 123.0, yaw: 0.7, roll: 0.2, ..h.app.cam };
    apply_camera_draft(&mut h.app, saved_a).unwrap();
    setups::save(&mut h.app).unwrap();
    let saved_b = solidcraft_viewport::Camera { fov: 0.8, distance: 170.0, yaw: -0.2, up: solidcraft_viewport::UpAxis::Y, ..saved_a };
    h.app.run("render.settings.set", json!({"name":"B","set":{"camera":saved_b,"width":321,"job":{"method":"gpu_path"}}})).unwrap();
    let document = h.app.session.doc.clone();
    let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
    let navigated = solidcraft_viewport::Camera { yaw: saved_a.yaw + 0.25, ..saved_a };
    apply_camera_draft(&mut h.app, navigated).unwrap();
    h.frames(3);
    h.app.run("view.render_select", json!({"kind":"shot","id":"A"})).unwrap();
    assert_eq!(h.app.cam, navigated, "programmatic editor focus stays distinct from shot activation");
    h.step(&json!({"click":{"handle":"render:shots:setup:A"}})).unwrap();
    assert!(confirmation_open(&h.app));
    assert_eq!(h.app.cam, navigated);
    h.step(&json!({"widget":h.app.tr_by_id("render.keep_editing")})).unwrap();
    assert_eq!(h.app.cam, navigated);
    h.step(&json!({"click":{"handle":"render:shots:setup:A"}})).unwrap();
    h.step(&json!({"widget":h.app.tr_by_id("render.discard_continue")})).unwrap();
    assert_eq!(h.app.cam, saved_a, "even the already-active thumbnail can restore its complete saved camera");
    assert!(!h.app.render_workspace.view.dirty);
    assert!(!confirmation_open(&h.app));

    // Focusing an already-restored camera cannot erase a separate numeric draft.
    h.app.render_workspace.view.draft.width = 777;
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:shots:setup:A"}})).unwrap();
    assert_eq!(h.app.render_workspace.view.draft.width, 777);
    assert!(!confirmation_open(&h.app));
    setups::load(&mut h.app);
    h.frames(2);
    h.step(&json!({"click":{"handle":"render:shots:setup:B"}})).unwrap();
    assert_eq!(h.app.cam, saved_b);
    assert_eq!(h.app.ui.up_axis, saved_b.up);
    assert!(h.app.ui.perspective);
    assert_eq!(h.app.render_workspace.view.name, "B");
    assert_eq!(h.app.render_workspace.view.draft.width, 321);
    assert!(!h.app.render_workspace.view.dirty);
    assert!(Arc::ptr_eq(&h.app.session.doc, &document));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert!(h.app.render_workspace.view.job.is_none());
}

#[test]
fn saved_numeric_reload_and_undo_do_not_activate_a_shot_camera() {
    let mut h = fixture();
    h.app.render_workspace.view.live_paused = true;
    super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    let saved = h.app.session.doc.render.setups[&name].clone();
    let navigation = solidcraft_viewport::Camera { yaw: h.app.cam.yaw + 0.4, distance: h.app.cam.distance * 1.2, ..h.app.cam };
    apply_camera_draft(&mut h.app, navigation).unwrap();
    let before = setups::draft(&h.app).unwrap();
    h.app.render_workspace.view.draft.width = 513;
    setups::persist_editor(&mut h.app, &before).unwrap();
    assert_eq!(h.app.cam, navigation);
    assert_eq!(h.app.session.doc.render.setups[&name].camera, saved.camera);
    setups::load(&mut h.app);
    assert_eq!(h.app.cam, navigation);
    h.app.run("edit.undo", json!({})).unwrap();
    setups::sync_revision(&mut h.app);
    assert_eq!(h.app.cam, navigation);
    assert_eq!(h.app.session.doc.render.setups[&name], saved);
    assert!(h.app.render_workspace.view.job.is_none());
}

#[test]
fn physical_tree_shot_activation_pairs_saved_cpu_lens_with_its_perspective_camera() {
    use solidcraft_engine::render::job::ThinLens;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    h.app.render_workspace.view.live_paused = true;
    super::super::select_image_method(&mut h.app, ImageMethod::Raster);
    h.app.render_workspace.view.name = "A".into();
    apply_camera_draft(&mut h.app, solidcraft_viewport::Camera::default()).unwrap();
    setups::save(&mut h.app).unwrap();
    let camera = solidcraft_viewport::Camera { fov: 35f64.to_radians(), distance: 168.6, ..h.app.cam };
    let lens = ThinLens { aperture_radius_mm: 1.0, focus_distance_mm: 168.6 };
    h.app
        .run(
            "render.settings.set",
            json!({"name":"Lens","set":{"width":8,"height":8,"camera":camera,
        "job":{"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":3,"seed":81},"lens":lens}}}}),
        )
        .unwrap();
    let document = h.app.session.doc.clone();
    let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
    h.frames(3);
    assert_eq!(h.app.cam.fov, 0.0);
    h.step(&json!({"click":{"handle":"render:tree:shot:Lens"}})).unwrap();
    h.frames(2);
    assert!(!confirmation_open(&h.app));
    assert_eq!(h.app.render_workspace.view.name, "Lens");
    assert_eq!(h.app.cam, camera);
    assert!(h.app.ui.perspective);
    assert_eq!(h.app.render_workspace.view.studio.lens, lens);
    assert!(h.app.render_workspace.view.studio.lens_enabled);
    assert_eq!(setups::snapshot(&h.app).unwrap(), document.render.setups["Lens"]);
    assert_eq!(super::super::image_request(&h.app).unwrap()["settings"]["camera"], json!(camera));
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert!(h.app.render_workspace.view.job.is_none());
}

#[test]
fn explicit_revert_and_restore_clean_only_the_saved_camera_and_keep_real_numeric_and_runtime_edits() {
    use solidcraft_engine::render::job::ReflectionMode;
    for through_shot in [false, true] {
        for kind in ["clean", "numeric", "runtime"] {
            let mut h = fixture();
            h.app.render_workspace.view.live_paused = true;
            super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
            h.app.render_workspace.view.name = "A".into();
            let camera = solidcraft_viewport::Camera { fov: 0.6, distance: 168.6, ..h.app.cam };
            apply_camera_draft(&mut h.app, camera).unwrap();
            setups::save(&mut h.app).unwrap();
            h.app.run("render.settings.set", json!({"name":"B","set":{"job":{"method":"raster"}}})).unwrap();
            // The observed cold failure loads numeric intent against an ortho camera,
            // making that transient camera the old clean baseline before Revert.
            h.app.cam.fov = 0.0;
            h.app.cam.yaw += 0.2;
            setups::load(&mut h.app);
            if kind == "numeric" {
                h.app.render_workspace.view.draft.width = 777;
            } else if kind == "runtime" {
                super::super::cpu::set_reflection(&mut h.app, "Subject", Some(ReflectionMode::Mirror)).unwrap();
            }
            let width = h.app.render_workspace.view.draft.width;
            let reflections = h.app.render_workspace.view.raytrace.reflections.clone();
            let mut clean = h.app.render_workspace.view.clean_setup.clone().unwrap();
            clean.camera = camera;
            let document = h.app.session.doc.clone();
            let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
            if through_shot {
                super::super::shot::revert(&mut h.app, "A").unwrap();
            } else {
                restore_camera(&mut h.app).unwrap();
            }
            assert_eq!(h.app.cam, camera);
            assert!(h.app.ui.perspective);
            assert_eq!(h.app.render_workspace.view.clean_setup.as_ref(), Some(&clean));
            assert_eq!(h.app.render_workspace.view.draft.width, width);
            assert_eq!(h.app.render_workspace.view.raytrace.reflections, reflections);
            assert_eq!(h.app.render_workspace.view.dirty, kind != "clean", "{through_shot}/{kind}");
            assert_eq!(setups::has_runtime_inputs(&h.app), kind == "runtime");
            assert!(Arc::ptr_eq(&h.app.session.doc, &document));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
            switch_shot(&mut h.app, "B".into());
            assert_eq!(confirmation_open(&h.app), kind != "clean", "{through_shot}/{kind}: only real edits require confirmation after Revert");
            assert!(Arc::ptr_eq(&h.app.session.doc, &document));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
            assert!(h.app.render_workspace.view.job.is_none());
        }
    }
}

#[test]
fn scene_all_shots_readiness_uses_saved_shot_and_limit_reasons_without_starting_on_paint() {
    let mut h = fixture();
    h.app.render_workspace.view.live_paused = true;
    let host = solidcraft_engine::render::job::CpuHost::cooperative();
    h.app.session.set_render_job_host(Some(host.clone())).unwrap();
    super::super::select_image_method(&mut h.app, ImageMethod::Raster);
    h.call("ui.resize", json!({"width":1600,"height":2200}));
    h.app.run("view.render_select", json!({"kind":"nothing"})).unwrap();
    h.frames(3);
    assert!(h.app.session.doc.render.setups.is_empty());
    assert!(
        h.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == h.app.tr_by_id("render.batch_empty")))
    );
    let document = h.app.session.doc.clone();
    let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
    h.step(&json!({"click":{"handle":"render:scene:all-shots"}})).unwrap();
    assert_eq!((h.app.session.render_queue_state().running, h.app.session.render_queue_state().waiting), (0, 0));
    assert_eq!(host.admitted_bytes(), 0);
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    setups::save(&mut h.app).unwrap();
    h.frames(3);
    assert!(super::super::ribbon::action_ready(&h.app, "render.batch").is_ok());
    assert!(crate::scenario::rect_of("dialog:note:render:batch:reason").is_none());
    assert_eq!((h.app.session.render_queue_state().running, h.app.session.render_queue_state().waiting), (0, 0));
    for index in 0..31 {
        h.app.run("render.settings.set", json!({"name":format!("Shot {index:02}"),"set":{"width":8,"height":8,"job":{"method":"raster"}}})).unwrap();
    }
    assert_eq!(h.app.session.doc.render.setups.len(), 32);
    h.app.session.doc.render.validate().unwrap();
    h.frames(3);
    assert!(super::super::ribbon::action_ready(&h.app, "render.batch").is_ok());
    assert!(crate::scenario::rect_of("dialog:note:render:batch:reason").is_none());
    assert_eq!((h.app.session.render_queue_state().running, h.app.session.render_queue_state().waiting), (0, 0));
    assert_eq!(host.admitted_bytes(), 0);
    let document = h.app.session.doc.clone();
    let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
    let error = h.app.run("render.settings.set", json!({"name":"Hostile extra","set":{"width":8,"height":8,"job":{"method":"raster"}}})).unwrap_err();
    assert!(error.contains("maximum 32"));
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    // The public API refuses a 33rd row. Inject a hostile cloned document to
    // exercise the defensive paint/button guard without weakening that API cap.
    let mut hostile = (*document).clone();
    let extra = hostile.render.setups.values().next().unwrap().clone();
    assert!(Arc::make_mut(&mut hostile.render).setups.insert("Hostile extra".into(), extra).is_none());
    assert!(hostile.render.validate().is_err());
    h.app.session.doc = Arc::new(hostile);
    let document = h.app.session.doc.clone();
    h.frames(3);
    assert_eq!(h.app.session.doc.render.setups.len(), 33);
    assert_eq!(super::super::ribbon::action_ready(&h.app, "render.batch").unwrap_err(), h.app.tr_by_id("render.batch_limit"));
    assert!(
        h.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == h.app.tr_by_id("render.batch_limit")))
    );
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert_eq!(host.admitted_bytes(), 0);
    h.step(&json!({"click":{"handle":"render:scene:all-shots"}})).unwrap();
    assert_eq!((h.app.session.render_queue_state().running, h.app.session.render_queue_state().waiting), (0, 0));
    assert_eq!(host.admitted_bytes(), 0);
    assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
}

#[test]
fn composed_cpu_environment_and_output_alpha_edits_preserve_gi_filter_and_master_flags() {
    use solidcraft_engine::doc::render_settings::RenderJob;
    use solidcraft_engine::render::job::CpuPathOptions;
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1440,"height":1600}));
    h.app.render_workspace.view.live_paused = true;
    super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
    h.app.render_workspace.view.raytrace.path = Some(CpuPathOptions { max_depth: 3 });
    h.app.render_workspace.view.studio.denoise = true;
    h.app.render_workspace.view.studio.linear_exr = true;
    setups::save(&mut h.app).unwrap();
    let name = h.app.render_workspace.view.name.clone();
    let camera = h.app.cam;
    let model = h.app.session.model.state();
    let undo = h.app.session.undo.len();
    h.app.run("view.render_select", json!({"kind":"environment"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:note:render.cpu_opaque_required").is_none());
    assert!(crate::scenario::rect_of("dialog:note:render.cpu_opaque_hint").is_none());
    reveal_inspector_target(&mut h, "render:environment:clear");
    h.step(&json!({"click":{"handle":"render:environment:clear"}})).unwrap();
    h.frames(2);
    let RenderJob::CpuRaytrace { options, transparent_background } = h.app.session.doc.render.setups[&name].job.as_ref().unwrap() else {
        panic!("CPU job")
    };
    assert!(*transparent_background);
    assert!(options.denoise && options.output.as_ref().unwrap().linear_exr);
    assert_eq!(options.path, Some(CpuPathOptions { max_depth: 3 }));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("view.render_select", json!({"kind":"output"})).unwrap();
    h.frames(3);
    reveal_inspector_target(&mut h, "render:transparent-background");
    h.step(&json!({"click":{"handle":"render:transparent-background"}})).unwrap();
    h.frames(2);
    let RenderJob::CpuRaytrace { options, transparent_background } = h.app.session.doc.render.setups[&name].job.as_ref().unwrap() else {
        panic!("CPU job")
    };
    assert!(!*transparent_background);
    assert!(options.denoise && options.output.as_ref().unwrap().linear_exr);
    assert_eq!(options.path, Some(CpuPathOptions { max_depth: 3 }));
    assert_eq!(h.app.session.undo.len(), undo + 2);
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.session.doc.render.setups[&name].camera, camera);
    assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
    assert!(h.app.render_workspace.view.job.is_none());
}

mod cpu_quality_button_contract {
    use super::*;
    use solidcraft_engine::doc::render_settings::{RenderJob, RenderSetup};
    use solidcraft_engine::render::job::{CpuBudget, CpuProgressiveOptions, adaptive::AdaptiveSampling};

    fn cpu_fixture(indirect: bool) -> Harness {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":2600}));
        h.app.render_workspace.view.live_paused = true;
        h.app.session.set_render_job_host(None).unwrap();
        h.app.cancel_view_animation();
        h.app.cam.fov = 0.6;
        let mut options = json!({"budget":"compact","progressive":{"samples_per_pixel":8,"seed":91},
            "shadows":false,"lights":[],"denoise":true,"lens":{"aperture_radius_mm":0.1,"focus_distance_mm":100.0},
            "output":{"tone_map":"aces_fitted","linear_exr":true,"finishing":{"rgb_gain":[1.2,0.8,1.1],
                "photographic":{"grain":0.03,"seed":42},"bloom":{"strength":0.2,"threshold":0.5,"radius":1}}}});
        if indirect {
            options["budget"] = json!("workstation");
            options["progressive"] = json!({"samples_per_pixel":48,"seed":91});
            options["adaptive"] = json!({"pilot_samples":16,"min_samples":16,"relative_error":0.15,"absolute_error":0.01,"coverage_error":0.02});
            options["path"] = json!({"max_depth":5});
            options["shadows"] = json!(true);
            // CPU alpha admits pointwise presentation and its spatial noise filter,
            // while bloom/photographic finishing requires the separate opaque case.
            options["output"]["finishing"] = json!({"rgb_gain":[1.2,0.8,1.1]});
        }
        h.app
            .run(
                "render.settings.set",
                json!({"name":"CPU costs","set":{"width":64,"height":32,"camera":h.app.cam,"exposure_ev":1.25,
            "job":{"method":"cpu_raytrace","transparent_background":indirect,"options":options}}}),
            )
            .unwrap();
        h.app.run("render.library.environment.apply", json!({"id":"HDR-001","name":"CPU costs","replace_environment":true})).unwrap();
        if !indirect {
            h.app
                .run(
                    "render.optics.bind",
                    json!({"name":"CPU costs","body_index":0,"body_name":"Subject","expected_revision":h.app.session.revision,
                "optics":{"boundary":"thin_sheet","thickness_mm":0.8,"ior":1.51,"absorption_per_mm":[0.1,0.2,0.0],"shadow_transmission":false}}),
                )
                .unwrap();
        }
        h.app.render_workspace.view.name = "CPU costs".into();
        setups::load(&mut h.app);
        h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.method, ImageMethod::CpuRaytrace);
        assert!(h.app.render_workspace.view.library.review.is_none());
        h
    }

    fn expected_budget(mut setup: RenderSetup, width: u32, height: u32, samples: u32, budget: CpuBudget) -> RenderSetup {
        (setup.width, setup.height) = (width, height);
        let Some(RenderJob::CpuRaytrace { options, .. }) = &mut setup.job else { panic!("CPU method") };
        options.progressive = Some(CpuProgressiveOptions { samples_per_pixel: samples, seed: 21026 });
        options.budget = budget;
        setup
    }

    #[test]
    fn cpu_quality_actual_chips_change_only_five_budgets_preserve_authored_optics_and_reopen_with_one_undo() {
        for (handle, width, height, samples, budget) in
            [("draft", 960, 540, 16, CpuBudget::Compact), ("balanced", 1600, 900, 32, CpuBudget::Studio), ("high", 2560, 1440, 64, CpuBudget::Studio)]
        {
            let mut h = cpu_fixture(false);
            let before = h.app.session.doc.render.setups["CPU costs"].clone();
            assert_eq!(before.optics.len(), 1, "the preservation fixture includes actual bound glass");
            let Some(RenderJob::CpuRaytrace { options, transparent_background, .. }) = &before.job else { panic!("CPU") };
            assert!(!*transparent_background && options.denoise && options.lens.is_some() && options.hdr.is_some());
            assert!(options.output.as_ref().unwrap().linear_exr);
            let presentation = json!(options.output);
            assert_eq!(presentation["finishing"]["bloom"]["strength"], json!(0.2));
            assert_eq!(presentation["finishing"]["photographic"]["grain"], json!(0.03));
            h.app.cancel_view_animation();
            h.app.cam.yaw += 0.3;
            let navigation = h.app.cam;
            let document = h.app.session.doc.clone();
            let history = (h.app.session.revision, h.app.session.undo.len());
            h.frames(3);
            assert!(Arc::ptr_eq(&document, &h.app.session.doc), "revealing the presets never saves a draft");
            h.step(&json!({"click":{"handle":format!("render:quality:{handle}")}})).unwrap();
            h.frames(3);
            let expected = expected_budget(before.clone(), width, height, samples, budget);
            assert_eq!(
                h.app.session.doc.render.setups["CPU costs"], expected,
                "only width/height/production cap/seed/profile may change; HDR, optical binding, lens, alpha, filter and output intent survive"
            );
            assert_eq!((h.app.session.revision, h.app.session.undo.len()), (history.0 + 1, history.1 + 1));
            assert_eq!(h.app.cam, navigation);
            assert!(h.app.render_workspace.view.dirty, "the unrelated navigated camera remains an explicit unsaved draft");
            let mut displayed = expected.clone();
            displayed.camera = navigation;
            assert_eq!(setups::snapshot(&h.app).unwrap(), displayed);
            assert_eq!(
                quality_selection(&h.app),
                match handle {
                    "draft" => 0,
                    "balanced" => 1,
                    _ => 2,
                }
            );
            let summary = cpu_quality_summary(&h.app, width, height, samples, 21026, budget);
            assert!(h.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == summary)));
            assert!(h.app.render_workspace.view.library.review.is_none());
            assert!(crate::scenario::rect_of("render:review:acknowledge").is_none());
            assert!(h.app.render_workspace.view.job.is_none());
            assert!(h.app.session.render_retained_results().unwrap().is_empty());
            h.app.run("edit.undo", json!({})).unwrap();
            setups::sync_revision(&mut h.app);
            assert_eq!(h.app.session.doc.render.setups["CPU costs"], before);
            assert_eq!(h.app.cam, navigation);
            h.app.run("edit.redo", json!({})).unwrap();
            setups::sync_revision(&mut h.app);
            assert_eq!(h.app.session.doc.render.setups["CPU costs"], expected);
            let bytes = solidcraft_engine::io::write_design_container(&h.app.session.doc).unwrap();
            let reopened = solidcraft_engine::io::read_design(&bytes).unwrap();
            assert_eq!(reopened.render.setups["CPU costs"], expected);
            h.app.session = solidcraft_engine::Session::new(reopened);
            crate::render_workspace::reset_document(&mut h.app);
            h.app.render_workspace.view.name = "CPU costs".into();
            h.app.render_workspace.view.live_paused = true;
            setups::load(&mut h.app);
            assert_eq!(setups::snapshot(&h.app).unwrap(), displayed);
        }
    }

    #[test]
    fn cpu_quality_keeps_larger_profile_adaptive_policy_and_indirect_depth_without_enabling_other_transport() {
        let mut h = cpu_fixture(true);
        let before = h.app.session.doc.render.setups["CPU costs"].clone();
        let camera = h.app.cam;
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"render:quality:draft"}})).unwrap();
        h.frames(3);
        let expected = expected_budget(before.clone(), 960, 540, 16, CpuBudget::Workstation);
        assert_eq!(h.app.session.doc.render.setups["CPU costs"], expected);
        let Some(RenderJob::CpuRaytrace { options, transparent_background, .. }) = &expected.job else { panic!("CPU") };
        assert!(*transparent_background && options.shadows);
        let presentation = json!(options.output);
        assert!(presentation["finishing"]["bloom"].is_null() && presentation["finishing"]["photographic"].is_null());
        assert_eq!(options.path.unwrap().max_depth, 5);
        assert_eq!(options.adaptive.unwrap().min_samples, 16);
        assert_eq!(options.adaptive.unwrap().pilot_samples, 16);
        assert!(options.denoise);
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(h.app.render_workspace.view.job.is_none());
        let bytes = solidcraft_engine::io::write_design_container(&h.app.session.doc).unwrap();
        assert_eq!(solidcraft_engine::io::read_design(&bytes).unwrap().render.setups["CPU costs"], expected);
    }

    #[test]
    fn cpu_quality_fixed_paint_then_explicit_adopt_refreshes_enabled_chips_without_changing_other_context() {
        let mut h = cpu_fixture(false);
        let mut fixed = h.app.session.doc.render.setups["CPU costs"].clone();
        let Some(RenderJob::CpuRaytrace { options, .. }) = &mut fixed.job else { panic!("CPU") };
        options.progressive = None;
        options.lens = None;
        h.app.run("render.settings.set", json!({"name":"CPU costs","set":fixed})).unwrap();
        setups::load(&mut h.app);
        h.frames(3); // Paint and cache the fixed-only refusal before explicit adoption.
        let document = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len());
        assert!(h.app.render_workspace.view.raytrace.progressive.is_none());
        assert!(quality_reason(&h.app, 0).unwrap().contains(h.app.tr_by_id("render.cpu_quality_progressive_required")));
        h.step(&json!({"click":{"handle":"render:quality:draft"}})).unwrap();
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!(history, (h.app.session.revision, h.app.session.undo.len()));
        if crate::scenario::rect_of("render:cpu-adopt-progressive").is_none() {
            h.step(&json!({"click":{"handle":format!("dialog:section:{}",h.app.tr_by_id("render.children.cpu"))}})).unwrap();
        }
        h.frames(3);
        let adopt = reveal_inspector_target(&mut h, "render:cpu-adopt-progressive");
        h.step(&json!({"click":[adopt.center().x,adopt.center().y]})).unwrap();
        h.frames(3);
        assert!(h.app.render_workspace.view.raytrace.progressive.is_some());
        assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact);
        assert!(h.app.render_workspace.view.studio.adaptive.is_none());
        assert!(quality_reason(&h.app, 0).is_none(), "fixed→progressive must invalidate the cached disabled plans");
        let adopted = h.app.session.doc.render.setups["CPU costs"].clone();
        let mut unchanged = adopted.clone();
        let Some(RenderJob::CpuRaytrace { options, .. }) = &mut unchanged.job else { panic!("CPU") };
        options.progressive = None;
        assert_eq!(unchanged, fixed, "only the explicit adoption may change fixed sampling");
        let chip = reveal_inspector_target(&mut h, "render:quality:draft");
        h.step(&json!({"click":[chip.center().x,chip.center().y]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.render.setups["CPU costs"], expected_budget(adopted, 960, 540, 16, CpuBudget::Compact));
        assert_eq!(h.app.session.undo.len(), history.1 + 2, "adoption and the budget are two explicit single-Undo actions");
    }

    #[test]
    fn cpu_quality_incompatible_adaptive_and_hostile_plan_refuse_atomically_with_all_draft_flags() {
        let mut h = cpu_fixture(true);
        h.app.render_workspace.view.studio.adaptive = Some(AdaptiveSampling { pilot_samples: 16, min_samples: 32, ..Default::default() });
        setups::save(&mut h.app).unwrap();
        h.frames(3);
        let before = setups::snapshot(&h.app).unwrap();
        let document = h.app.session.doc.clone();
        let clean = h.app.render_workspace.view.clean_setup.clone();
        let dirty = h.app.render_workspace.view.dirty;
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        assert!(quality_reason(&h.app, 0).is_some());
        h.step(&json!({"click":{"handle":"render:quality:draft"}})).unwrap();
        assert!(choose_quality(&mut h.app, 0).unwrap_err().contains("adaptive"));
        assert_eq!(setups::snapshot(&h.app).unwrap(), before);
        let mut plan = h
            .app
            .run(
                "render.quality.prepare",
                json!({"id":"Q-002","variant":"cpu_progressive_png","acknowledge_omissions":true,
            "cpu":{"minimum_budget":h.app.render_workspace.view.raytrace.budget,"adaptive":h.app.render_workspace.view.studio.adaptive}}),
            )
            .unwrap();
        plan["settings"]["width"] = json!(0);
        assert!(apply_quality_transaction(&mut h.app, &plan).is_err());
        assert_eq!(setups::snapshot(&h.app).unwrap(), before);
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!(h.app.render_workspace.view.clean_setup, clean);
        assert_eq!(h.app.render_workspace.view.dirty, dirty);
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert!(h.app.render_workspace.view.library.review.is_none());
        assert!(h.app.render_workspace.view.job.is_none());
    }

    #[test]
    fn cpu_quality_pointer_uses_fresh_canonical_plan_and_rejects_stale_profile_context() {
        let mut h = cpu_fixture(false);
        prepare_quality_choices(&mut h.app);
        let source = h.app.render_workspace.view.inspector.quality_source;
        let cache = h.app.render_workspace.view.inspector.quality_plans.as_mut().unwrap();
        let forged = cache[0].as_mut().unwrap();
        forged["settings"] = json!({"width":777,"height":333});
        forged["cpu_options"] = json!({"budget":"workstation","progressive":{"samples_per_pixel":7,"seed":999}});
        h.step(&json!({"click":{"handle":"render:quality:draft"}})).unwrap();
        h.frames(3);
        assert_eq!((h.app.render_workspace.view.draft.width, h.app.render_workspace.view.draft.height), (960, 540));
        assert_eq!(h.app.render_workspace.view.raytrace.progressive, Some(CpuProgressiveOptions { samples_per_pixel: 16, seed: 21026 }));
        assert_eq!(h.app.render_workspace.view.raytrace.budget, CpuBudget::Compact);
        let stale = h
            .app
            .run(
                "render.quality.prepare",
                json!({"id":"Q-002","variant":"cpu_progressive_png","acknowledge_omissions":true,
            "cpu":{"minimum_budget":"compact"}}),
            )
            .unwrap();
        h.app.render_workspace.view.raytrace.budget = CpuBudget::Workstation;
        let before = setups::snapshot(&h.app).unwrap();
        let document = h.app.session.doc.clone();
        assert!(apply_quality_transaction(&mut h.app, &stale).is_err());
        assert_eq!(setups::snapshot(&h.app).unwrap(), before);
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        prepare_quality_choices(&mut h.app);
        assert_ne!(h.app.render_workspace.view.inspector.quality_source, source);
        assert_eq!(
            h.app.render_workspace.view.inspector.quality_plans.as_ref().unwrap()[0].as_ref().unwrap()["cpu_options"]["budget"],
            "workstation"
        );
    }
}

#[test]
fn cpu_glass_transport_offers_explicit_path_adoption_and_never_shows_gpu_strata_or_mutates_on_paint() {
    for legacy in [false, true] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":2600}));
        h.app.preferences.render_legacy_image_defaults = legacy;
        super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
        h.app.render_workspace.view.raytrace.progressive = None;
        h.app.render_workspace.view.raytrace.primary_samples = 4;
        h.app.render_workspace.view.raytrace.path = None;
        h.app.render_workspace.view.draft.width = 8;
        h.app.render_workspace.view.draft.height = 8;
        h.app.run("view.render_select", json!({"kind":"sampling"})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, super::super::RenderSelection::Sampling);
        h.frames(3);
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let camera = h.app.cam;
        let mut expected = setups::snapshot(&h.app).unwrap();
        expected.camera = doc.render.setups.get(&h.app.render_workspace.view.name).map_or_else(Default::default, |setup| setup.camera);
        let glass = h.app.tr_by_id("render.children.glass").to_string();
        let glass_section = format!("dialog:section:{glass}");
        reveal_inspector_target(&mut h, &glass_section);
        h.step(&json!({"click":{"handle":glass_section}})).unwrap();
        h.frames(2);
        assert!(h.widget(h.app.tr_by_id("render.children.fresnel")).is_none());
        assert!(crate::scenario::rect_of("render:nested-enable").is_none(), "CPU has no GPU-only nested flag");
        assert!(h.app.render_workspace.view.raytrace.progressive.is_none());
        assert_eq!(h.app.render_workspace.view.raytrace.primary_samples, 4);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        reveal_inspector_target(&mut h, "render:cpu-glass-adopt-progressive");
        h.step(&json!({"click":{"handle":"render:cpu-glass-adopt-progressive"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.raytrace.progressive.unwrap().samples_per_pixel, 16);
        assert_eq!(h.app.render_workspace.view.raytrace.primary_samples, 1);
        let adopted = h.app.session.doc.clone();
        let saved = &adopted.render.setups[&h.app.render_workspace.view.name];
        let Some(solidcraft_engine::doc::render_settings::RenderJob::CpuRaytrace { options, .. }) = &mut expected.job else {
            panic!("CPU intent missing")
        };
        options.progressive = Some(Default::default());
        options.primary_samples = 1;
        assert_eq!(*saved, expected);
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.undo.len(), history.1 + 1, "the explicit sampling adoption saves once");
        reveal_inspector_target(&mut h, "render:cpu-glass-enable-path");
        h.step(&json!({"click":{"handle":"render:cpu-glass-enable-path"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.raytrace.path.unwrap().max_depth, 8);
        assert!(h.app.render_workspace.view.job.is_none());
        let completed = h.app.session.doc.clone();
        let saved = &completed.render.setups[&h.app.render_workspace.view.name];
        let Some(solidcraft_engine::doc::render_settings::RenderJob::CpuRaytrace { options, .. }) = &mut expected.job else {
            panic!("CPU intent missing")
        };
        options.path = Some(Default::default());
        assert_eq!(*saved, expected);
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.undo.len(), history.1 + 2, "enabling indirect transport is a second explicit edit");
        assert_eq!(completed.features, doc.features);
        assert_eq!(completed.materials, doc.materials);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, adopted);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, doc);
        h.app.run("edit.redo", json!({})).unwrap();
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, completed);
    }
}

mod saved_clear_coat_contract {
    use super::*;
    use solidcraft_engine::{Sel, doc::render_coat::CoatMaterial};

    fn body_editor(gpu: bool, rich: bool) -> Harness {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":2200}));
        h.app.render_workspace.view.live_paused = true;
        let mut options = if gpu { json!({"samples":4,"seed":81,"max_depth":2}) } else { json!({"progressive":{"samples_per_pixel":4,"seed":81}}) };
        let mut camera = h.app.cam;
        camera.fov = 0.6;
        if rich {
            options["lens"] = json!({"aperture_radius_mm":0.2,"focus_distance_mm":100});
            options["denoise"] = json!(true);
            options["aging"] = json!([{"kind":"dust","strength":0.2,"coverage":0.4}]);
            if gpu {
                options["linear_exr"] = json!(true);
                options["tone_map"] = json!("aces_fitted");
                options["finishing"] = json!({"rgb_gain":[1.1,0.9,1.2],"contrast":1.1,"saturation":0.8});
            } else {
                options["output"] =
                    json!({"linear_exr":true,"tone_map":"aces_fitted","finishing":{"rgb_gain":[1.1,0.9,1.2],"contrast":1.1,"saturation":0.8}});
            }
        }
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Coat","set":{"width":8,"height":8,"camera":camera,"exposure_ev":1.25,
            "job":{"method":if gpu {"gpu_path"}else{"cpu_raytrace"},"options":options}}}),
            )
            .unwrap();
        if rich {
            h.app
                .run(
                    "render.library.surface.bind",
                    json!({"name":"Coat","surface":{"id":"SURF-001","body_index":0,"body_name":"Subject","scale":10}}),
                )
                .unwrap();
        }
        // Activate the authored perspective shot; numerical reload deliberately
        // leaves the previous camera alone and cannot make its saved lens usable.
        activate_saved_shot(&mut h.app, "Coat".into()).unwrap();
        assert_eq!(h.app.cam, camera);
        h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
        let selection = super::super::super::object_selection(&h.app);
        super::super::super::selection_editor(&mut h.app, &selection);
        h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
        h.frames(3);
        h
    }
    fn click(h: &mut Harness, handle: &str) {
        let rect = reveal_inspector_target(h, handle);
        assert!(crate::scenario::rect_of("render:inspector").unwrap().contains(rect.center()));
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.frames(3);
    }
    fn reveal_coat(h: &mut Harness) {
        let handle = format!("dialog:section:{}", h.app.tr_by_id("render.appearance_editor.coat"));
        click(h, &handle);
        assert!(crate::scenario::rect_of("render:coat:enable").is_some());
    }
    fn scalar(h: &mut Harness, handle: &str, value: &str, mixed: bool) {
        let rect = reveal_inspector_target(h, handle);
        // mixed_slider publishes its track+numeric field union. The rightmost
        // ten points are in the actual scalar child; never send Tab from a track.
        let at = if mixed { egui::pos2(rect.right() - 10.0, rect.center().y) } else { rect.center() };
        h.step(&json!({"click":[at.x,at.y],"double":true})).unwrap();
        h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
        h.step(&json!({"text":value})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
    }
    fn authored(h: &Harness) -> CoatMaterial {
        h.app.session.doc.render.setups["Coat"].coats.iter().next().unwrap().coat
    }
    #[test]
    fn actual_cpu_and_gpu_coat_controls_save_all_numbers_reopen_hydrate_and_undo_without_paint_writes() {
        for gpu in [false, true] {
            let mut h = body_editor(gpu, false);
            let before = h.app.session.doc.clone();
            let model = h.app.session.model.state();
            let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
            let camera = h.app.cam;
            reveal_coat(&mut h);
            assert!(Arc::ptr_eq(&before, &h.app.session.doc));
            assert!(h.app.render_workspace.view.materials.bindings.is_empty());
            click(&mut h, "render:coat:enable");
            scalar(&mut h, "render:coat:weight", "0.63", true);
            scalar(&mut h, "render:coat:roughness", "0.61", true);
            scalar(&mut h, "render:coat:ior-field", "1.7", false);
            let expected = CoatMaterial { weight: 0.63, roughness: 0.61, ior: 1.7, flakes: None };
            let request = super::super::super::image_request(&h.app).unwrap();
            assert!(setups::has_runtime_inputs(&h.app), "portable coat drafts remain unsaved for review/navigation");
            assert!(!setups::requires_runtime_request(&h.app), "stable coat preview does not require ordinal override capture");
            assert_eq!(request["settings"]["coats"][0]["coat"], json!(expected));
            assert!(Arc::ptr_eq(&before, &h.app.session.doc), "all previewed coat edits are prospective");
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
            assert!(Arc::ptr_eq(&model, &h.app.session.model.state()), "prospective coat edits preserve the exact immutable CAD model state");
            click(&mut h, "render:coat:save");
            assert_eq!(authored(&h), expected);
            assert_eq!(h.app.session.undo.len(), history.1 + 1);
            assert!(Arc::ptr_eq(&model, &h.app.session.model.state()), "saving only coat intent preserves the exact immutable CAD model state");
            assert_eq!(h.app.cam, camera);
            assert_eq!(h.app.session.doc.features, before.features);
            assert_eq!(h.app.session.doc.materials, before.materials);
            let saved = h.app.session.doc.clone();
            click(&mut h, "render:coat:save");
            assert!(Arc::ptr_eq(&saved, &h.app.session.doc), "repeating the exact saved coat is a no-op");
            assert_eq!(h.app.session.undo.len(), history.1 + 1);
            let bytes = solidcraft_engine::io::write_design_container(&saved).unwrap();
            let loaded = solidcraft_engine::io::read_design(&bytes).unwrap();
            assert_eq!(loaded.render, saved.render);
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(3);
            assert_eq!(h.app.session.doc, before);
            assert!(h.app.render_workspace.view.draft.coats.is_empty());
            assert!(super::super::super::image_request(&h.app).unwrap()["settings"].get("coats").is_none());
            h.app.run("edit.redo", json!({})).unwrap();
            h.frames(3);
            assert_eq!(h.app.session.doc, saved);
            h.app.session = solidcraft_engine::Session::new(loaded);
            setups::load(&mut h.app);
            h.frames(3);
            let reopened = h.app.session.doc.clone();
            h.frames(5);
            assert!(Arc::ptr_eq(&reopened, &h.app.session.doc), "hydrating saved coat numbers never writes on paint");
            assert!(h.app.render_workspace.view.materials.bindings.is_empty());
            assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"], json!(expected));
        }
    }
    #[test]
    fn actual_flake_controls_save_their_numbers_with_the_coat_and_reopen_hydrated() {
        for gpu in [false, true] {
            let mut h = body_editor(gpu, false);
            reveal_coat(&mut h);
            click(&mut h, "render:coat:enable");
            assert!(crate::scenario::rect_of("render:flakes:enable").is_some());
            click(&mut h, "render:flakes:enable");
            scalar(&mut h, "render:flakes:coverage", "0.55", true);
            scalar(&mut h, "render:flakes:spread", "0.7", true);
            scalar(&mut h, "render:flakes:size", "0.2", false);
            let flakes = solidcraft_engine::doc::render_coat::FlakeMaterial { coverage: 0.55, spread: 0.7, size_mm: 0.2, ..Default::default() };
            let expected = CoatMaterial { flakes: Some(flakes), ..Default::default() };
            assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"], json!(expected));
            click(&mut h, "render:coat:save");
            assert_eq!(authored(&h), expected);
            let saved = h.app.session.doc.clone();
            let loaded = solidcraft_engine::io::read_design(&solidcraft_engine::io::write_design_container(&saved).unwrap()).unwrap();
            h.app.session = solidcraft_engine::Session::new(loaded);
            setups::load(&mut h.app);
            h.frames(5);
            assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"], json!(expected));
        }
    }
    #[test]
    fn actual_saved_coat_numeric_replacement_requires_consent_and_removal_confirms_with_one_undo() {
        let mut h = body_editor(false, false);
        reveal_coat(&mut h);
        click(&mut h, "render:coat:enable");
        click(&mut h, "render:coat:save");
        let saved = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        scalar(&mut h, "render:coat:ior-field", "1.8", false);
        assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"]["ior"], json!(1.8));
        click(&mut h, "render:coat:save");
        assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);
        click(&mut h, "render:coat:replace");
        click(&mut h, "render:coat:save");
        assert_eq!(authored(&h).ior, 1.8);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc, saved);
        // Undo clears model selection by contract. Explicitly reopen the same
        // body editor before exercising the real saved-coat removal controls.
        assert!(h.app.session.selection.is_empty());
        h.app.run("select.set", json!({"items":[Sel::Body { name:"Subject".into() }]})).unwrap();
        h.frames(3);
        assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        click(&mut h, "render:coat:remove");
        assert!(materials::confirmation_open(&h.app));
        assert!(h.widget(h.app.tr_by_id("render.coat_remove_title")).is_some());
        assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.frames(3);
        assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        click(&mut h, "render:coat:remove");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.render.setups["Coat"].coats.is_empty());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc, saved);
    }
    #[test]
    fn actual_coat_save_keeps_saved_maps_aging_lens_filter_output_and_unsaved_camera_exact() {
        for gpu in [false, true] {
            let mut h = body_editor(gpu, true);
            let original = h.app.session.doc.render.setups["Coat"].clone();
            assert_eq!(original.surfaces.len(), 1);
            let physical = h.app.run("component.properties", json!({})).unwrap();
            h.app.cancel_view_animation();
            h.app.cam.yaw += 0.2;
            let camera = h.app.cam;
            let model = h.app.session.model.state();
            let undo = h.app.session.undo.len();
            reveal_coat(&mut h);
            click(&mut h, "render:coat:enable");
            scalar(&mut h, "render:coat:ior-field", "1.7", false);
            click(&mut h, "render:coat:save");
            let actual = h.app.session.doc.render.setups["Coat"].clone();
            let mut expected = original;
            expected.coats = actual.coats.clone();
            assert_eq!(actual, expected, "coat authoring changes no other saved field");
            assert_eq!(authored(&h).ior, 1.7);
            assert_eq!(h.app.cam, camera);
            assert_eq!(h.app.session.undo.len(), undo + 1);
            assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
            assert_eq!(h.app.run("component.properties", json!({})).unwrap(), physical);
            let request = super::super::super::image_request(&h.app).unwrap();
            assert_eq!(request["settings"]["coats"][0]["coat"]["ior"], json!(1.7));
            assert_eq!(request["settings"]["surfaces"], json!(expected.surfaces));
        }
    }

    #[test]
    fn actual_coat_save_discard_remove_and_undo_preserve_an_independent_local_map_draft() {
        let mut h = body_editor(true, false);
        let target = materials::read_targets(&mut h.app).unwrap().into_iter().find(|target| target.name == "Subject").unwrap();
        materials::install_library_surface(&mut h.app, "SURF-001", target, "yz", 2.5, 0.0).unwrap();
        let maps = h.app.render_workspace.view.materials.bindings[0].maps.clone();
        reveal_coat(&mut h);
        click(&mut h, "render:coat:enable");
        click(&mut h, "render:coat:save");
        let saved = h.app.session.doc.clone();
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
        assert!(h.app.render_workspace.view.materials.bindings[0].maps_enabled);
        let request = super::super::super::image_request(&h.app).unwrap();
        assert_eq!(request["settings"]["coats"][0]["coat"]["ior"], json!(1.5));
        assert_eq!(request["raytrace"]["textures"][0]["base_color_srgb"], json!(maps.color));
        assert!(request["raytrace"].get("clear_coats").is_none(), "a stable coat must not be duplicated as an ordinal override");
        scalar(&mut h, "render:coat:ior-field", "1.8", false);
        click(&mut h, "render:coat:discard");
        assert!(Arc::ptr_eq(&saved, &h.app.session.doc));
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
        assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"]["ior"], json!(1.5));
        click(&mut h, "render:coat:remove");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.render.setups["Coat"].coats.is_empty());
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
        assert!(!h.app.render_workspace.view.materials.bindings[0].coat_enabled);
        assert!(super::super::super::image_request(&h.app).unwrap()["settings"].get("coats").is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc, saved);
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
        assert!(
            h.app.render_workspace.view.materials.bindings[0].coat_enabled,
            "saved Undo restores the actual stable coat without changing the map source"
        );
        assert_eq!(super::super::super::image_request(&h.app).unwrap()["settings"]["coats"][0]["coat"]["ior"], json!(1.5));
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(3);
        assert!(!h.app.render_workspace.view.materials.bindings[0].coat_enabled);
        assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
        assert!(super::super::super::image_request(&h.app).unwrap()["settings"].get("coats").is_none());
    }

    #[test]
    fn actual_coat_revalidation_tracks_the_same_stable_source_after_an_ordinal_shift_without_duplicating_maps() {
        let mut h = body_editor(true, false);
        let removed =
            materials::read_targets(&mut h.app).unwrap().into_iter().find(|target| target.name == "Subject").unwrap().stable_target.unwrap();
        h.app.run("solid.box", json!({"length":4,"width":4,"height":2,"corner":[20,0,0],"body_name":"Survivor"})).unwrap();
        let target = materials::read_targets(&mut h.app).unwrap().into_iter().find(|target| target.name == "Survivor").unwrap();
        assert_eq!(target.ordinal, 1);
        let stable = target.stable_target.clone().unwrap();
        materials::install_library_surface(&mut h.app, "SURF-001", target, "yz", 2.5, 0.0).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Survivor".into() }];
        let selection = super::super::super::object_selection(&h.app);
        super::super::super::selection_editor(&mut h.app, &selection);
        h.frames(3);
        reveal_coat(&mut h);
        click(&mut h, "render:coat:enable");
        click(&mut h, "render:coat:save");
        let maps = h.app.render_workspace.view.materials.bindings[0].maps.clone();
        h.app.run("timeline.delete", json!({"feature":removed.feature.to_string()})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Survivor".into() }];
        let selection = super::super::super::object_selection(&h.app);
        super::super::super::selection_editor(&mut h.app, &selection);
        h.frames(3);
        assert_eq!(materials::read_targets(&mut h.app).unwrap()[0].ordinal, 0);
        assert!(super::super::super::image_request(&h.app).is_err(), "a changed source is never silently revalidated on paint");
        let document = h.app.session.doc.clone();
        let model = h.app.session.model.state();
        let history = (h.app.session.revision, h.app.session.undo.len());
        click(&mut h, "render:coat:revalidate");
        let bindings = &h.app.render_workspace.view.materials.bindings;
        assert_eq!(bindings.len(), 1, "the old captured ordinal is replaced, not duplicated");
        assert_eq!(bindings[0].target.ordinal, 0);
        assert_eq!(bindings[0].target.stable_target.as_ref(), Some(&stable));
        assert_eq!(bindings[0].maps, maps);
        let request = super::super::super::image_request(&h.app).unwrap();
        assert_eq!(request["settings"]["coats"][0]["target"], json!(stable));
        assert_eq!(request["raytrace"]["textures"][0]["body_index"], json!(0));
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), history);
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()), "explicit target revalidation preserves the exact immutable CAD model state");
    }

    #[test]
    fn transient_map_origin_preserves_the_full_authored_domain_on_paint_and_unrelated_pointer_edit() {
        for origin in [[1e8, -1e8, 0.0], [-1e9, 1e9, 1e9]] {
            let mut h = body_editor(true, false);
            reveal_coat(&mut h);
            click(&mut h, "render:coat:enable");
            click(&mut h, "render:coat:save");
            let saved = h.app.session.doc.render.setups["Coat"].clone();
            assert_eq!(saved.coats.len(), 1);
            // A separate saved built-in binding is an independent preservation
            // sentinel. Runtime map drafts cannot be mixed with saved maps in
            // the active shot, so do not invent that unsupported request.
            h.app.run("render.settings.set", json!({"name":"Saved map sentinel","set":saved.clone()})).unwrap();
            h.app
                .run(
                    "render.library.surface.bind",
                    json!({"name":"Saved map sentinel",
                "surface":{"id":"SURF-001","body_index":0,"body_name":"Subject","scale":10}}),
                )
                .unwrap();
            assert_eq!(h.app.session.doc.render.setups["Saved map sentinel"].surfaces.len(), 1);
            h.app.render_workspace.view.name = "Coat".into();
            setups::load(&mut h.app);
            h.app.session.selection = vec![Sel::Body { name: "Subject".into() }];
            let selected = super::super::super::object_selection(&h.app);
            super::super::super::selection_editor(&mut h.app, &selected);
            let target = materials::read_targets(&mut h.app).unwrap().into_iter().find(|target| target.name == "Subject").unwrap();
            materials::install_library_surface(&mut h.app, "SURF-001", target, "yz", 2.5, 0.0).unwrap();
            h.app.render_workspace.view.materials.bindings[0].maps.frame.origin = origin;
            let maps = h.app.render_workspace.view.materials.bindings[0].maps.clone();
            maps.frame.validate().unwrap();
            let request = super::super::super::image_request(&h.app).unwrap();
            assert_eq!(request["raytrace"]["textures"][0]["frame"], json!(maps.frame));
            assert_eq!(request["settings"]["coats"], json!(saved.coats));
            let document = h.app.session.doc.clone();
            let model = h.app.session.model.state();
            let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
            let camera = h.app.cam;
            let selection = h.app.session.selection.clone();
            h.frames(3);
            let header = format!("dialog:section:{}", h.app.tr_by_id("render.appearance_editor.maps"));
            click(&mut h, &header);
            assert_eq!(
                h.app.render_workspace.view.materials.bindings[0].maps, maps,
                "opening the real Maps controls must not clamp a valid authored origin"
            );
            assert_eq!(super::super::super::image_request(&h.app).unwrap(), request);
            h.frames(4);
            assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, maps);
            // Edit a different, real visible control. Only that field may change
            // in the runtime request; origin and both repeat vectors stay exact.
            let label = h.app.tr_by_id("render.appearance_editor.v_up");
            let tree = h.output.accesskit_update.as_ref().unwrap();
            let node = tree
                .nodes
                .iter()
                .rev()
                .find(|(_, node)| node.role() == egui::accesskit::Role::CheckBox && node.label() == Some(label))
                .unwrap()
                .1
                .clone();
            assert!(!node.is_disabled());
            let bounds = node.bounds().unwrap();
            let flip = egui::Rect::from_min_max(egui::pos2(bounds.x0 as f32, bounds.y0 as f32), egui::pos2(bounds.x1 as f32, bounds.y1 as f32));
            assert!(crate::scenario::rect_of("render:inspector").unwrap().contains_rect(flip));
            assert!(flip.top() > super::super::super::test_panel_header(&h.app, "render-inspector").bottom());
            h.step(&json!({"click":[flip.center().x,flip.center().y]})).unwrap();
            h.frames(3);
            let mut expected_maps = maps.clone();
            expected_maps.flip_v = !maps.flip_v;
            let mut expected_request = request.clone();
            expected_request["raytrace"]["textures"][0]["flip_v"] = json!(expected_maps.flip_v);
            assert_eq!(h.app.render_workspace.view.materials.bindings[0].maps, expected_maps);
            assert_eq!(super::super::super::image_request(&h.app).unwrap(), expected_request);
            assert!(Arc::ptr_eq(&document, &h.app.session.doc));
            assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
            assert_eq!(h.app.cam, camera);
            assert_eq!(h.app.session.selection, selection);
            assert_eq!(h.app.session.doc.render.setups["Coat"], saved);
            assert!(h.app.render_workspace.view.job.is_none());
        }
    }
}

#[test]
fn gpu_check_keeps_pending_setup_distinct_from_a_failed_device_without_starting_work() {
    fn has_text(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(s) => s.galley.text().contains(text),
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, text)),
            _ => false,
        }
    }
    let mut h = fixture();
    h.app.session.set_render_job_host(Some(solidcraft_engine::render::job::CpuHost::cooperative())).unwrap();
    h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
    h.app.pending_fit = None;
    h.app.cancel_view_animation();
    h.app.run("view.render_select", json!({"kind":"check"})).unwrap();
    h.frames(3);
    let doc = h.app.session.doc.clone();
    let model = h.app.session.model.state();
    let camera = h.app.cam;
    let state = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.is_dirty());
    let request = super::super::image_request(&h.app).unwrap();
    // Keep the preparation channel alive without starting a driver or worker.
    // These are real UI renders/clicks of the three host lifecycle states.
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut receiver = Some(receiver);
    let failure = "driver setup rejected the fixture device";
    enum SetupPhase {
        NotStarted,
        Preparing,
        Failed,
    }
    for phase in [SetupPhase::NotStarted, SetupPhase::Preparing, SetupPhase::Failed] {
        let (host, label, phase) = match phase {
            SetupPhase::NotStarted => (super::super::PathHost::NotStarted, h.app.tr_by_id("render.gpu_path_not_started").to_string(), "not_started"),
            SetupPhase::Preparing => (
                super::super::PathHost::Preparing(receiver.take().unwrap(), std::time::Instant::now()),
                h.app.tr_by_id("render.gpu_path_preparing").to_string(),
                "preparing",
            ),
            SetupPhase::Failed => {
                (super::super::PathHost::Failed(failure.into()), format!("{}: {failure}", h.app.tr_by_id("render.gpu_path_failed")), "failed")
            }
        };
        h.app.render_workspace.path_host = host;
        h.frames(3);
        let lines = check_lines(&h.app);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].label, label);
        assert_eq!(lines[0].status, if phase == "failed" { ui_kit::CheckStatus::Error } else { ui_kit::CheckStatus::Warning });
        assert!(h.shapes.iter().any(|shape| has_text(&shape.shape, &label)), "the actual Check editor must show {phase}");
        let report = check_report(&h.app).unwrap();
        let marker = if phase == "failed" { "×" } else { "!" };
        assert!(report.contains(&format!("{marker} {label}")));
        assert!(!report.contains(h.app.tr_by_id("render.gpu_unavailable")), "pending/failed setup must keep its precise lifecycle reason");
        for action in ["render.preflight", "render.start"] {
            assert_eq!(super::super::ribbon::action_ready(&h.app, action).unwrap_err(), label);
            assert!(!super::super::interactive_command_info(&h.app, solidcraft_engine::find_command(action).unwrap()).enabled);
        }
        if phase != "failed" {
            assert!(crate::scenario::rect_of("render:check:go-to:0").is_none(), "waiting for setup has no corrective settings action");
        }
        let target = reveal_inspector_target(&mut h, "render:check");
        h.step(&json!({"click":[target.center().x,target.center().y]})).unwrap();
        assert!(h.app.render_workspace.view.inspector.checked.is_none(), "a disabled Check cannot manufacture a successful report");
        assert!(h.app.render_workspace.view.job.is_none());
        assert!(h.app.render_workspace.view.retained.is_empty());
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
        assert_eq!(h.app.cam, camera);
        assert_eq!(super::super::image_request(&h.app).unwrap(), request);
        assert_eq!(state, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.is_dirty()));
    }
    drop(sender);
}

#[test]
fn check_capability_notes_are_method_specific_painted_accessible_and_read_only() {
    fn painted(h: &Harness, expected: &str) -> bool {
        fn text(shape: &egui::Shape, expected: &str, clip: egui::Rect) -> bool {
            match shape {
                egui::Shape::Text(value) if value.galley.text() == expected => {
                    let rect = value.galley.rect.translate(value.pos.to_vec2());
                    rect.is_positive() && !value.galley.elided && clip.contains_rect(rect)
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| text(shape, expected, clip)),
                _ => false,
            }
        }
        h.shapes.iter().any(|shape| text(&shape.shape, expected, shape.clip_rect.intersect(h.ctx.content_rect())))
    }
    fn accessible(h: &Harness, expected: &str) -> bool {
        h.output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Label
                && node.value() == Some(expected)
                && node.bounds().is_some_and(|bounds| bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0)
        })
    }
    for method in [ImageMethod::Raster, ImageMethod::CpuRaytrace, ImageMethod::GpuRaytrace] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":3000}));
        h.app.render_workspace.view.live_paused = true;
        h.app.session.set_render_job_host(None).unwrap();
        h.app.render_workspace.view.method = method;
        h.app.pending_fit = None;
        h.app.cancel_view_animation();
        h.app.run("view.render_select", json!({"kind":"check"})).unwrap();
        h.frames(3);
        let document = h.app.session.doc.clone();
        let model = h.app.session.model.state();
        let camera = h.app.cam;
        let selection = h.app.session.selection.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let request = super::super::image_request(&h.app).unwrap();
        let raytrace = h.app.render_workspace.view.raytrace.clone();
        let under_hood = format!("dialog:section:{}", h.app.tr_by_id("render.children.under_hood"));
        reveal_inspector_target(&mut h, &under_hood);
        h.step(&json!({"click":{"handle":under_hood}})).unwrap();
        h.frames(3);
        let glass = match method {
            ImageMethod::Raster => "render.output_raytrace_only",
            ImageMethod::CpuRaytrace => "render.check_glass_cpu",
            ImageMethod::GpuRaytrace => "render.check_glass_gpu",
        };
        let mut expected = vec![glass, "render.check_media_remaining"];
        if method != ImageMethod::Raster {
            expected.push("render.check_media_scope");
        }
        for key in expected {
            reveal_inspector_target(&mut h, &format!("dialog:note:{key}"));
            let value = h.app.tr_by_id(key);
            assert!(painted(&h, value), "the visible Check panel must paint the complete {key} note");
            assert!(accessible(&h, value), "the same {key} note must be available through accessibility");
        }
        for key in ["render.transmission_scope", "render.advanced_material_scope"] {
            assert!(!accessible(&h, h.app.tr_by_id(key)), "obsolete blanket capability copy must not remain in Check");
        }
        for (key, owner) in [("render.check_glass_cpu", ImageMethod::CpuRaytrace), ("render.check_glass_gpu", ImageMethod::GpuRaytrace)] {
            if method != owner {
                assert!(!accessible(&h, h.app.tr_by_id(key)), "a method must not display the other method's Glass contract");
            }
        }
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
        assert_eq!(history, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()));
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.selection, selection);
        assert_eq!(h.app.render_workspace.view.method, method);
        assert_eq!(h.app.render_workspace.view.raytrace, raytrace);
        assert_eq!(super::super::image_request(&h.app).unwrap(), request);
        assert!(h.app.render_workspace.view.job.is_none());
    }
}

#[test]
fn gpu_environment_browser_labels_explicit_constants_including_black_without_paint_writes() {
    fn painted(shape: &egui::Shape, expected: &str, scope: egui::Rect, clip: egui::Rect) -> bool {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == expected => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                rect.is_positive() && !text.galley.elided && scope.contains_rect(rect) && clip.contains_rect(rect)
            }
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| painted(shape, expected, scope, clip)),
            _ => false,
        }
    }
    for (environment, explicit, ambient, key) in [
        (studio::Environment::None, false, [0.55; 3], "render.tree_fixed_studio"),
        (studio::Environment::None, true, [0.55; 3], "render.tree_constant"),
        (studio::Environment::None, true, [0.0; 3], "render.tree_constant"),
        (studio::Environment::Sky, true, [0.55; 3], "render.tree_sky"),
        (studio::Environment::Hdr, true, [0.55; 3], "render.tree_no_environment"),
    ] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1440,"height":1200}));
        h.app.render_workspace.view.live_paused = true;
        h.app.session.set_render_job_host(None).unwrap();
        h.app.render_workspace.view.method = ImageMethod::GpuRaytrace;
        h.app.render_workspace.view.studio.environment = environment;
        h.app.render_workspace.view.studio.lighting_enabled = explicit;
        h.app.render_workspace.view.studio.ambient = ambient;
        h.app.render_workspace.view.studio.hdr = super::super::hdr::Input::Empty;
        h.app.pending_fit = None;
        h.app.cancel_view_animation();
        h.app.run("view.render_select", json!({"kind":"environment"})).unwrap();
        h.frames(3);
        let document = h.app.session.doc.clone();
        let model = h.app.session.model.state();
        let camera = h.app.cam;
        let selection = h.app.session.selection.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let request = super::super::image_request(&h.app);
        let expected = h.app.tr_by_id(key).to_owned();
        let (actual, detail) = super::super::scene::environment(&h.app);
        assert_eq!(actual, expected);
        if environment == studio::Environment::None && explicit {
            assert!(detail.is_empty(), "constant RGB radiance has no authored scalar intensity/rotation detail");
            assert_eq!(request.as_ref().unwrap()["settings"]["job"]["options"]["lighting"]["environment"], json!(ambient));
        }
        h.frames(3);
        let row = crate::scenario::rect_of("render:tree:environment:current").unwrap();
        assert!(
            h.shapes.iter().any(|shape| painted(&shape.shape, &expected, row, shape.clip_rect.intersect(h.ctx.content_rect()))),
            "the actual Environment Browser row must paint {expected}"
        );
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
        assert_eq!(history, (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()));
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.selection, selection);
        assert_eq!(h.app.render_workspace.view.method, ImageMethod::GpuRaytrace);
        assert_eq!(h.app.render_workspace.view.studio.environment, environment);
        assert_eq!(h.app.render_workspace.view.studio.lighting_enabled, explicit);
        assert_eq!(h.app.render_workspace.view.studio.ambient, ambient);
        assert_eq!(super::super::image_request(&h.app), request);
        assert!(h.app.render_workspace.view.job.is_none());
    }
}

#[test]
fn output_children_focus_survives_clearing_an_object_pick() {
    let mut h = fixture();
    let document = h.app.session.doc.clone();
    for (kind, selection) in [
        ("sampling", super::super::RenderSelection::Sampling),
        ("effects", super::super::RenderSelection::Effects),
        ("check", super::super::RenderSelection::Check),
    ] {
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body { name: "Subject".into() }]})).unwrap();
        h.app.run("view.render_select", json!({"kind":kind})).unwrap();
        assert_eq!(h.app.render_workspace.view.selection, selection);
        assert!(h.app.session.selection.is_empty());
        assert!(Arc::ptr_eq(&document, &h.app.session.doc));
    }
}

#[test]
fn render_start_after_render_camera_set_uses_set_camera_not_fit_in_desktop_window() {
    let mut h = fixture();
    h.app.run("render.camera.fit", json!({})).unwrap();
    h.app.follow_view_request(false);

    let custom = solidcraft_viewport::Camera {
        target: cad_values::Vec3::new(2.0, -3.0, 4.0),
        yaw: 0.85,
        pitch: 0.25,
        roll: 0.0,
        distance: 55.0,
        fov: 0.55,
        up: solidcraft_viewport::UpAxis::Z,
        ..Default::default()
    };
    h.app.run("render.camera.set", json!({"camera": custom})).unwrap();
    h.app.follow_view_request(false);
    assert!(h.app.session.camera.is_none(), "follow_view_request consumes transient viewport camera");

    let got = h.app.run("render.camera.get", json!({})).unwrap();
    assert_eq!(got["explicit_view"], json!(true));
    // Test change: a reply's camera always says its frame, null for none (#6455).
    assert_eq!(got["camera"], json!(custom.captured()));

    let scratch_preflight = h.app.session.scratch().execute("render.preflight", &json!({})).unwrap();
    assert_eq!(scratch_preflight["request"]["camera"], json!(custom));

    let no_camera_settings = h.app.run("render.preflight", json!({"settings": {"width": 64, "height": 48}})).unwrap();
    assert_eq!(no_camera_settings["request"]["camera"], json!(custom));
}
