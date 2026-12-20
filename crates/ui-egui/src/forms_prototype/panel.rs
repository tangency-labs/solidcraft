//! The Forms feature panel shares the application's normal panel and form controls.
use super::*;
use crate::ui_kit::{self, Container, Edge, Surface};
use solidcraft_ui_kit::BackingTooltipExt as _;

const PRIMITIVES: [(&str, &str); 8] = [
    ("box", "forms.prototype.box"),
    ("cylinder", "forms.prototype.cylinder"),
    ("quadball", "forms.prototype.quadball"),
    ("sphere", "forms.prototype.sphere"),
    ("pipe", "forms.prototype.pipe"),
    ("face", "forms.prototype.plane"),
    ("torus", "forms.prototype.torus"),
    ("tube", "forms.prototype.tube"),
];
pub(super) fn sync(app: &mut SolveApp) {
    if let Some(form) = &app.session.forms_prototype {
        let kind = if form.parameters.kind == "plane" { "face" } else { &form.parameters.kind };
        app.forms_prototype.primitive = PRIMITIVES.iter().position(|(primitive, _)| *primitive == kind).unwrap_or(0);
    }
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let frame = ui_kit::Panel::feature_frame(ui.ctx(), app.ui.layout, crate::frame::Side::Right).inner_margin(t.space_12);
    Container::new(ui.ctx(), Surface::Feature)
        .edge("solidcraft_forms_panel", Edge::Right)
        .default_size(t.form_card_width + t.space_24)
        .size_range(t.form_card_width..=t.form_card_width * 1.5)
        .resizable(true)
        .frame(frame)
        .show(ui, |ui| {
            // The resizable panel allocates this width. Keep any child's
            // oversized minimum rectangle from moving the viewport boundary.
            let rect = ui.available_rect_before_wrap();
            ui.take_available_space();
            let mut content = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            content.set_clip_rect(ui.clip_rect().intersect(rect));
            ui_kit::scope(&mut content, |ui| {
                let profile = app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some());
                let pipe = app.session.forms_prototype.as_ref().is_some_and(|f| f.pipe.is_some());
                let generator = generator(app);
                let imported = app.session.forms_prototype.as_ref().is_some_and(|f| f.imported.is_some());
                ui.heading(app.tr(if profile {
                    msg!("forms.prototype.surface_edit_title")
                } else if generator == Some(tool_panel::Mode::Extrude) {
                    msg!("forms.extrude.edit_title")
                } else if generator == Some(tool_panel::Mode::Revolve) {
                    msg!("forms.revolve.edit_title")
                } else if generator == Some(tool_panel::Mode::Loft) {
                    msg!("forms.loft.edit_title")
                } else if generator == Some(tool_panel::Mode::Sweep) {
                    msg!("forms.sweep.edit_title")
                } else if pipe {
                    msg!("forms.prototype.pipe_edit_title")
                } else if imported {
                    msg!("forms.prototype.imported_title")
                } else {
                    msg!("forms.prototype.edit_title")
                }));
                header_actions(app, ui);
                if app.session.forms_prototype.is_none() {
                    return;
                }
                let compact = app.preferences.forms_compact_editor;
                let modal = tool_panel::active(app);
                diagnostics::prepare(app, ui.ctx());
                diagnostics::tick(app);
                let busy = app.forms_prototype.pending.is_some()
                    || app.forms_prototype.interchange.is_some()
                    || extrusion::active(app)
                    || transform_job::active(app);
                if !modal && app.session.forms_prototype.as_ref().is_none_or(|form| form.repair.is_none()) {
                    // Keep picking and sculpting modes above asynchronous
                    // status rows and outside scrolling tool settings.
                    ui.add_enabled_ui(!busy, |ui| {
                        selection(app, ui);
                        controls::transform_mode(app, ui);
                        if let Some(form) = app.session.forms_prototype.as_ref()
                            && (form.isolated || !app.session.model.state().bodies.is_empty() || !form.parts.is_empty())
                        {
                            let mut isolated = form.isolated;
                            let r = ui_kit::checkbox(ui, tr!(app, "forms.prototype.isolate"), &mut isolated);
                            crate::scenario::publish_handle("forms_isolate", r.rect.center());
                            if r.changed() {
                                run(app, "form.prototype.isolate", json!({"isolated":isolated}));
                            }
                        }
                        if compact && !profile {
                            tools::show_switches(app, ui, true);
                        }
                    });
                }
                header_status(app, ui);
                if !modal {
                    diagnostics::show_status(app, ui);
                }
                if !compact && !modal {
                    diagnostics::show_legacy_details(app, ui);
                }
                ui.separator();
                ui.add_enabled_ui(!busy, |ui| {
                    if modal {
                        tool_panel::show(app, ui);
                        return;
                    }
                    let scroll = if compact { "forms_compact_panel_scroll" } else { "forms_panel_scroll" };
                    egui::ScrollArea::vertical().id_salt(scroll).auto_shrink([false, false]).show(ui, |ui| {
                        if app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some()) {
                            repair_settings(app, ui);
                            return;
                        }
                        if compact && !profile {
                            tools::show_options(app, ui, true);
                            if tools::active(app) {
                                return;
                            }
                            ui.separator();
                        }
                        if profile {
                            surface_settings(app, ui);
                        } else if pipe {
                            pipe_settings(app, ui);
                        } else if imported {
                            if let Some(source) = app.session.forms_prototype.as_ref().and_then(|f| f.imported.as_ref()) {
                                ui.strong(&source.object);
                            }
                        } else if !compact {
                            section(app, ui, "forms.prototype.primitive_section", true, primitive);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            let has_edges = app.forms_prototype.elements.iter().any(|e| matches!(e, Element::Edge(_)));
                            let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.edge_loop"), crate::ui_kit::Button::Enabled(has_edges));
                            crate::scenario::publish_handle("forms_select_loop", r.rect.center());
                            if r.clicked() {
                                selection::expand(app, false);
                            }
                            let r = crate::ui_kit::button(
                                ui,
                                tr!(app, "forms.prototype.connected"),
                                crate::ui_kit::Button::Enabled(!app.forms_prototype.elements.is_empty()),
                            );
                            crate::scenario::publish_handle("forms_select_connected", r.rect.center());
                            if r.clicked() {
                                selection::expand(app, true);
                            }
                        });
                        freeze(app, ui);
                        ui.separator();
                        soft_selection::show(app, ui);
                        controls::transform_frame(app, ui);
                        translation_snap::show(app, ui);
                        ui.horizontal(|ui| {
                            if crate::ui_kit::button(ui, tr!(app, "forms.prototype.fit"), crate::ui_kit::Button::Normal).clicked() {
                                fit(app);
                            }
                            if crate::ui_kit::button(ui, tr!(app, "forms.prototype.select_all"), crate::ui_kit::Button::Normal).clicked() {
                                select_all(app);
                            }
                            let (undo, redo) = app.session.forms_prototype.as_ref().map(|f| f.history_available()).unwrap_or_default();
                            let undo = undo || can_undo_insert_point(app);
                            if crate::ui_kit::button(ui, tr!(app, "forms.prototype.undo"), crate::ui_kit::Button::Enabled(undo)).clicked()
                                && !undo_insert_point(app)
                            {
                                run(app, "form.prototype.undo", json!({}));
                            }
                            if crate::ui_kit::button(ui, tr!(app, "forms.prototype.redo"), crate::ui_kit::Button::Enabled(redo)).clicked() {
                                run(app, "form.prototype.redo", json!({}));
                            }
                        });
                        ui.separator();
                        if !compact && !profile {
                            ui.strong(tr!(app, "forms.prototype.local_refinement"));
                            tools::show_switches(app, ui, false);
                            tools::show_options(app, ui, false);
                            if !pipe && !imported {
                                section(app, ui, "forms.prototype.parameters", false, controls::parameters);
                            }
                        }
                        section(app, ui, "forms.prototype.numeric_section", false, controls::numeric);
                        if !profile {
                            section(app, ui, "forms.prototype.topology_section", false, controls::topology);
                        }
                        section(app, ui, "forms.prototype.align_section", false, controls::project);
                        if !profile {
                            section(app, ui, "forms.prototype.symmetry_pivot", false, controls::symmetry);
                        }
                        if compact && !profile && !pipe && !imported {
                            // Keep the legacy disclosure open by default when switching layouts.
                            ui.push_id("forms_compact_primitive", |ui| {
                                section(app, ui, "forms.prototype.primitive_section", false, primitive);
                            });
                            section(app, ui, "forms.prototype.parameters", false, controls::parameters);
                        }
                        section(app, ui, "forms.prototype.cad_section", false, controls::output);
                        if compact {
                            section(app, ui, "forms.diagnostics.details", false, diagnostics::show_check);
                        }
                        section(app, ui, "forms.prototype.display_section", false, display);
                        section(app, ui, "forms.prototype.interchange", false, interchange::show);
                        ui.separator();
                        ui.add(
                            egui::Label::new(if profile {
                                tr!(app, "forms.prototype.surface_short_help")
                            } else {
                                tr!(app, "forms.prototype.short_help")
                            })
                            .wrap(),
                        );
                        if app.forms_prototype.setting_pivot {
                            ui.colored_label(t.accent, tr!(app, "forms.prototype.pivot_help"));
                        }
                    });
                });
            });
        });
}
fn repair_settings(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui.add(egui::Label::new(tr!(app, "forms.repair.retained")).wrap());
    if let Some(error) = app.session.forms_prototype.as_ref().and_then(|form| form.repair.as_ref()) {
        ui.add(egui::Label::new(egui::RichText::new(error).color(Tokens::get().error)).wrap());
    }
    let mode =
        if app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some()) { tool_panel::Mode::Surface } else { tool_panel::Mode::Match };
    let response = ui_kit::button(ui, tr!(app, "forms.repair.reattach"), ui_kit::Button::Primary);
    crate::scenario::publish_handle("forms_repair_reattach", response.rect.center());
    if response.clicked() {
        tool_panel::start(app, mode);
    }
    ui.horizontal(|ui| {
        let (undo, redo) = app.session.forms_prototype.as_ref().map(|f| f.history_available()).unwrap_or_default();
        if ui_kit::button(ui, tr!(app, "forms.prototype.undo"), ui_kit::Button::Enabled(undo)).clicked() {
            run(app, "form.prototype.undo", json!({}));
        }
        if ui_kit::button(ui, tr!(app, "forms.prototype.redo"), ui_kit::Button::Enabled(redo)).clicked() {
            run(app, "form.prototype.redo", json!({}));
        }
    });
}

fn header_actions(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        // The same Finish and Cancel as the FORM tab's, as the sketch panel repeats SKETCH's.
        let busy = finish_waits(app);
        let r = ui.add_enabled_ui(!busy, |ui| ui_kit::button(ui, tr!(app, "forms.prototype.finish"), ui_kit::Button::Primary)).inner;
        crate::scenario::publish_handle("forms_finish", r.rect.center());
        if r.clicked() {
            finish::start(app, ui.ctx());
        }
        let r = crate::ui_kit::button(ui, tr!(app, "cmd.form.prototype.close"), crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_cancel", r.rect.center());
        if r.clicked() {
            cancel_form(app);
        }
    });
}
fn header_status(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.forms_prototype.pending.is_some() || extrusion::active(app) || transform_job::waiting(app) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(app.tr_by_id(finish::pending_label(app)));
        });
    }
    if app.forms_prototype.interchange.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!(app, "forms.prototype.interchanging"));
        });
    }
    curves::show_status(app, ui);
    selection::show_region_status(app, ui);
    if tool_panel::active(app) {
        return;
    }
    if let Some(form) = &app.session.forms_prototype
        && !form.parts.is_empty()
    {
        ui.label(tr!("forms.prototype.parts_count", count = &form.parts.len().to_string()));
    }
    ui.horizontal(|ui| {
        let response = ui.label(selection_summary(app));
        crate::scenario::publish_target("forms_selection_summary", response.rect);
        if live_cad::busy(app) || context::busy(app) || combine_preview::busy(app) {
            ui.spinner().backing_on_hover_text(tr!(app, "forms.prototype.fitting"));
        }
    });
}
/// Count selected entities, independently of the filter used for the next pick.
pub(super) fn selection_summary(app: &SolveApp) -> String {
    let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let mut counts = [0_usize; 4];
    for element in &app.forms_prototype.elements {
        let index = match element {
            Element::Vertex(_) => 0,
            Element::Edge(_) => 1,
            Element::Face(_) => 2,
            Element::Surface => 3,
        };
        counts[index] += 1;
    }
    let messages = [
        ("forms.selection.point_one", "forms.selection.points"),
        ("forms.selection.edge_one", "forms.selection.edges"),
        ("forms.selection.face_one", "forms.selection.faces"),
        ("forms.selection.surface_one", "forms.selection.surfaces"),
    ];
    let mut parts: Vec<_> = counts
        .into_iter()
        .zip(messages)
        .filter(|(count, _)| *count > 0)
        .map(|(count, (one, many))| locale.format(if count == 1 { one } else { many }, &[("count", &count.to_string())]))
        .collect();
    let frozen =
        app.session.forms_prototype.as_ref().map_or(0, |form| app.forms_prototype.selected.iter().filter(|id| form.frozen.contains(id)).count());
    if frozen > 0 {
        parts.push(locale.format("forms.selection.frozen", &[("count", &frozen.to_string())]));
    }
    if parts.is_empty() {
        locale.text("forms.selection.none").to_owned()
    } else {
        tr!(locale, "forms.selection.summary", items = &parts.join(locale.text("forms.selection.separator")))
    }
}
fn section(app: &mut SolveApp, ui: &mut egui::Ui, key: &'static str, open: bool, content: fn(&mut SolveApp, &mut egui::Ui)) {
    let title = app.tr_by_id(key).to_owned();
    ui_kit::editor_section(ui, key, &title, open, |ui| content(app, ui));
    if let Some(at) = crate::scenario::handle_at(&format!("dialog:section:{title}")) {
        crate::scenario::publish_handle(key, at);
    }
}
fn selection(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui.label(tr!(app, "forms.prototype.selection_filter")).backing_on_hover_text(tr!(app, "forms.prototype.region_help"));
    ui.horizontal(|ui| {
        for (mode, key, handle) in [
            (Pick::All, "forms.prototype.all", "forms_pick_all"),
            (Pick::Vertex, "forms.prototype.vertices", "forms_pick_vertex"),
            (Pick::Edge, "forms.prototype.edges", "forms_pick_edge"),
            (Pick::Face, "forms.prototype.faces", "forms_pick_face"),
        ] {
            let r = crate::ui_kit::button(
                ui,
                app.tr_by_id(key),
                if app.forms_prototype.pick == mode { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
            );
            crate::scenario::publish_target(handle, r.rect);
            if r.clicked() {
                let changed = app.forms_prototype.pick != mode;
                app.forms_prototype.pick = mode;
                if changed || !app.preferences.forms_preserve_selection {
                    // Fence old region results and discard range/press anchors;
                    // the filter describes future picks, not the current set.
                    selection::cancel_region_work(app);
                    app.forms_prototype.selection = Default::default();
                }
                if !app.preferences.forms_preserve_selection {
                    app.forms_prototype.selected.clear();
                    app.forms_prototype.elements.clear();
                    app.forms_prototype.pivot = None;
                }
            }
        }
    });
}
/// Freeze and Unfreeze the selected points, or Unfreeze all.
fn freeze(app: &mut SolveApp, ui: &mut egui::Ui) {
    let picked = !app.forms_prototype.selected.is_empty();
    let frozen = app.session.forms_prototype.as_ref().map(|form| &form.frozen);
    let picked_frozen = frozen.is_some_and(|frozen| app.forms_prototype.selected.iter().any(|id| frozen.contains(id)));
    let frozen = frozen.is_some_and(|frozen| !frozen.is_empty());
    let mut request = None;
    ui.horizontal_wrapped(|ui| {
        for (key, handle, enabled, freeze, all) in [
            ("forms.freeze.freeze", "forms_freeze", picked, true, false),
            ("forms.freeze.unfreeze", "forms_unfreeze", picked_frozen, false, false),
            ("forms.freeze.unfreeze_all", "forms_unfreeze_all", frozen, false, true),
        ] {
            let r =
                crate::ui_kit::button(ui, app.tr_by_id(key), crate::ui_kit::Button::Enabled(enabled)).on_hover_text(tr!(app, "forms.freeze.help"));
            crate::scenario::publish_handle(handle, r.rect.center());
            if r.clicked() {
                request = Some((freeze, all));
            }
        }
    });
    if let Some((freeze, all)) = request {
        let params = if all {
            json!({"all":true,"freeze":false})
        } else {
            json!({"vertices":app.forms_prototype.selected.iter().collect::<Vec<_>>(),"freeze":freeze})
        };
        run(app, "form.prototype.freeze", params);
    }
}
fn primitive(app: &mut SolveApp, ui: &mut egui::Ui) {
    let options: Vec<_> = PRIMITIVES.iter().map(|(_, key)| app.tr_by_id(key).to_owned()).collect();
    let label = tr!(app, "forms.prototype.primitive_label").to_owned();
    let r = ui_kit::choice_row(
        ui,
        &label,
        "forms_primitive_kind",
        &mut app.forms_prototype.primitive,
        &options.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    crate::scenario::publish_handle("forms_primitive", r.rect.center());
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.create_primitive"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_primitive", r.rect.center());
    if r.clicked() {
        let kind = PRIMITIVES.get(app.forms_prototype.primitive).map_or("box", |p| p.0);
        if run(app, "form.prototype.create", json!({"primitive":kind})) {
            opened(app);
        }
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.surface_create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_surface", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Surface);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.pipe_create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_pipe", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Pipe);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.extrude.create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_extrude", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Extrude);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_loft", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Loft);
    }
}
/// The tool that made the open Form of its source when that is no pipe along it: Form Extrude,
/// Form Revolve, Form Loft or Form Sweep.
fn generator(app: &SolveApp) -> Option<tool_panel::Mode> {
    use solidcraft_engine::doc::forms::Generator;
    match app.session.forms_prototype.as_ref()?.pipe.as_ref()?.generator.as_ref()? {
        Generator::Extrude(_) => Some(tool_panel::Mode::Extrude),
        Generator::Revolve(_) => Some(tool_panel::Mode::Revolve),
        Generator::Loft(_) => Some(tool_panel::Mode::Loft),
        Generator::Sweep(_) => Some(tool_panel::Mode::Sweep),
    }
}
fn pipe_settings(app: &mut SolveApp, ui: &mut egui::Ui) {
    let generator = generator(app);
    let is = |mode: tool_panel::Mode| generator == Some(mode);
    let (extrude, revolve, loft, sweep) =
        (is(tool_panel::Mode::Extrude), is(tool_panel::Mode::Revolve), is(tool_panel::Mode::Loft), is(tool_panel::Mode::Sweep));
    if let Some(pipe) = app.session.forms_prototype.as_ref().and_then(|f| f.pipe.as_ref()) {
        let named = |source: &solidcraft_engine::doc::forms::PipeSource| match source {
            solidcraft_engine::doc::forms::PipeSource::Sketch { sketch, .. } => app
                .session
                .doc
                .feature(sketch.0)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| tr!(app, "forms.prototype.pipe_source_required").to_owned()),
            solidcraft_engine::doc::forms::PipeSource::Edges { body, .. } => body.0.clone(),
        };
        let source = named(&pipe.source);
        let sections = pipe.sources().count();
        ui.label(if extrude {
            tr!("forms.extrude.summary", source = &source)
        } else if loft {
            tr!("forms.loft.summary", source = &source, count = &sections.to_string())
        } else if revolve {
            tr!("forms.revolve.summary", source = &source)
        } else if let Some(path) = pipe.path() {
            tr!("forms.sweep.summary", source = &source, path = &named(path))
        } else {
            tr!("forms.prototype.pipe_summary", source = &source)
        });
        let status = match (pipe.follow_path, generator) {
            (true, Some(tool_panel::Mode::Extrude)) => tr!(app, "forms.extrude.parametric"),
            (true, Some(tool_panel::Mode::Revolve)) => tr!(app, "forms.revolve.parametric"),
            (true, Some(tool_panel::Mode::Loft)) => tr!(app, "forms.loft.parametric"),
            (true, Some(tool_panel::Mode::Sweep)) => tr!(app, "forms.sweep.parametric"),
            (true, _) => tr!(app, "forms.prototype.pipe_parametric"),
            (false, Some(tool_panel::Mode::Extrude)) => tr!(app, "forms.extrude.sculpted"),
            (false, Some(tool_panel::Mode::Revolve)) => tr!(app, "forms.revolve.sculpted"),
            (false, Some(tool_panel::Mode::Loft)) => tr!(app, "forms.loft.sculpted"),
            (false, Some(tool_panel::Mode::Sweep)) => tr!(app, "forms.sweep.sculpted"),
            (false, _) => tr!(app, "forms.prototype.pipe_sculpted"),
        };
        ui.add(egui::Label::new(status).wrap());
    }
    let label = if extrude {
        tr!(app, "forms.extrude.settings")
    } else if revolve {
        tr!(app, "forms.revolve.settings")
    } else if loft {
        tr!(app, "forms.loft.settings")
    } else if sweep {
        tr!(app, "forms.sweep.settings")
    } else {
        tr!(app, "forms.prototype.pipe_settings")
    };
    let r = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_pipe_settings", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, generator.unwrap_or(tool_panel::Mode::Pipe));
    }
}
fn surface_settings(app: &mut SolveApp, ui: &mut egui::Ui) {
    if let Some(profile) = app.session.forms_prototype.as_ref().and_then(|f| f.profile.as_ref()) {
        ui.label(tr!(
            "forms.prototype.surface_summary",
            body = profile.source.body().as_ref(),
            u = &profile.segments[0].to_string(),
            v = &profile.segments[1].to_string()
        ));
    }
    ui.add(egui::Label::new(tr!(app, "forms.prototype.surface_fixed_grid")).wrap());
    if app.session.forms_prototype.as_ref().is_some_and(|form| form.profile.as_ref().is_some_and(|p| p.partition) && form.cage.faces.len() > 1)
        && live_cad::report(app).is_some_and(|report| report.patches == 1)
    {
        ui.add(egui::Label::new(tr!(app, "forms.prototype.surface_single_face")).wrap());
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.surface_settings"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_surface_settings", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Surface);
    }
    let detach = ui_kit::button(ui, tr!(app, "forms.prototype.detach_surface"), ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_detach_surface", detach.rect.center());
    ui.add(egui::Label::new(tr!(app, "forms.prototype.detach_surface_help")).wrap());
    if detach.clicked() {
        run(app, "form.prototype.detach_surface", json!({}));
    }
}
fn display(app: &mut SolveApp, ui: &mut egui::Ui) {
    for (key, value) in [
        ("forms.prototype.show_points", &mut app.forms_prototype.points),
        ("forms.prototype.cage", &mut app.forms_prototype.cage),
        ("forms.prototype.wire", &mut app.forms_prototype.wire),
    ] {
        let label = solidcraft_ui_text::tr_by_id(key);
        crate::ui_kit::checkbox(ui, label, value);
    }
    let mut level = app.session.forms_prototype.as_ref().map_or(3, |f| f.levels);
    let old = level;
    let label = tr!(app, "forms.prototype.smoothness").to_owned();
    ui_kit::choice_row(ui, &label, "forms_preview_detail", &mut level, &["0", "1", "2", "3", "4"]);
    if level != old {
        run(app, "form.prototype.quality", json!({"levels":level}));
    }
}
