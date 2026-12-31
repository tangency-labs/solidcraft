//! Form mode's card: the shared options card (`sketch_palette`) Sketch and Assemble mode use,
//! with the Form's rows in it.
use super::*;
use crate::i18n::LocaleNames as _;
use crate::ui_kit;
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
/// The card's title, as Sketch's card is titled with the sketch: the Form feature being edited,
/// or what kind of Form a new one is.
pub(super) fn title(app: &SolveApp) -> String {
    let Some(form) = app.session.forms_prototype.as_ref() else { return String::new() };
    if let Some(feature) = form.editing_feature.and_then(|id| app.session.doc.feature(id))
        && !feature.name.trim().is_empty()
        && feature.name.len() <= 256
    {
        return solidcraft_ui_text::Locale::for_language(&app.preferences.language).given_name(&feature.name);
    }
    let generator = generator(app);
    app.tr(if form.profile.is_some() {
        msg!("forms.prototype.surface_edit_title")
    } else if generator == Some(tool_panel::Mode::Extrude) {
        msg!("forms.extrude.edit_title")
    } else if generator == Some(tool_panel::Mode::Revolve) {
        msg!("forms.revolve.edit_title")
    } else if generator == Some(tool_panel::Mode::Loft) {
        msg!("forms.loft.edit_title")
    } else if generator == Some(tool_panel::Mode::Sweep) {
        msg!("forms.sweep.edit_title")
    } else if form.pipe.is_some() {
        msg!("forms.prototype.pipe_edit_title")
    } else if form.imported.is_some() {
        msg!("forms.prototype.imported_title")
    } else {
        msg!("forms.prototype.edit_title")
    })
    .to_owned()
}
/// The body of Form mode's card: the shared options card Sketch and Assemble mode use
/// (`sketch_palette`), titled with the Form. The selection filter, Move or Scale, the insertion
/// tools and the active tool's options; everything else under More, folded; Cancel and Finish
/// pinned at the bottom.
/// The rows of Form mode's card, between its header and Cancel and Finish
/// (`environment::show_card` draws the card around them).
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.session.forms_prototype.is_some() {
        ui_kit::scope(ui, |ui| body(app, ui));
    }
}
fn body(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let profile = app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some());
    let pipe = app.session.forms_prototype.as_ref().is_some_and(|f| f.pipe.is_some());
    let imported = app.session.forms_prototype.as_ref().is_some_and(|f| f.imported.is_some());
    let modal = tool_panel::active(app);
    diagnostics::prepare(app, ui.ctx());
    diagnostics::tick(app);
    let busy =
        app.forms_prototype.pending.is_some() || app.forms_prototype.interchange.is_some() || extrusion::active(app) || transform_job::active(app);
    if !modal && app.session.forms_prototype.as_ref().is_none_or(|form| form.repair.is_none()) {
        // Keep picking and sculpting modes above asynchronous status rows.
        ui.add_enabled_ui(!busy, |ui| {
            selection(app, ui);
            edited_points(app, ui);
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
            if !profile {
                tools::show_switches(app, ui, true);
                // While Insert Edge or Insert Points is on, the card is that tool's: its options
                // stay where they were, in view, and Result comes back when it ends. It comes
                // after the switches, so they never move as it does. Edit Face makes an Edit
                // Face feature, never a Form, so it has no Result to choose.
                if !tools::active(app) && !combine_preview::edit_face(app) {
                    controls::result(app, ui);
                }
            }
        });
    }
    // An insertion tool's own options, under its switches and above the status rows, so they stay in
    // view and don't move as the status changes; refining faces waits under More.
    let inserting = !modal && !profile && tools::active(app) && app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_none());
    if inserting {
        ui.add_enabled_ui(!busy, |ui| tools::show_options(app, ui, true));
    }
    header_status(app, ui);
    if !modal {
        diagnostics::show_status(app, ui);
    }
    ui.add_enabled_ui(!busy, |ui| {
        if tool_panel::active(app) {
            tool_panel::show(app, ui);
            return;
        }
        if app.session.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some()) {
            repair_settings(app, ui);
            return;
        }
        if inserting {
            return;
        }
        if profile {
            surface_settings(app, ui);
        } else if pipe {
            pipe_settings(app, ui);
        } else if imported && let Some(source) = app.session.forms_prototype.as_ref().and_then(|f| f.imported.as_ref()) {
            ui.strong(&source.object);
        }
        let more = tr!("ui.palette_more");
        let open = app.forms_prototype.more_open_by_default;
        ui_kit::section(ui, "forms_more", more, open, |ui| more_options(app, ui, profile, pipe, imported));
        if let Some(at) = crate::scenario::handle_at(&format!("dialog:section:{more}")) {
            crate::scenario::publish_handle("forms_card:more", at);
        }
        if app.forms_prototype.setting_pivot {
            ui.colored_label(t.accent, tr!(app, "forms.prototype.pivot_help"));
        }
    });
}
/// Edit Face's points lie on a net: the picked ones grow to their whole rows or columns, or to the
/// block of the net between them.
pub(super) fn net_lines(app: &mut SolveApp, ui: &mut egui::Ui) {
    let picked = app.forms_prototype.selected.len();
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(app, "forms.edit_face.grow"));
        for (name, label, help, least, grow) in [
            ("forms_select_row", msg!("forms.edit_face.row"), msg!("forms.edit_face.row_help"), 1, selection::NetGrowth::Rows),
            ("forms_select_column", msg!("forms.edit_face.column"), msg!("forms.edit_face.column_help"), 1, selection::NetGrowth::Columns),
            ("forms_select_region", msg!("forms.edit_face.region"), msg!("forms.edit_face.region_help"), 2, selection::NetGrowth::Region),
        ] {
            let r = crate::ui_kit::button(ui, app.tr(label), crate::ui_kit::Button::Enabled(picked >= least));
            crate::scenario::publish_handle(name, r.rect.center());
            if r.backing_on_hover_text(app.tr(help)).clicked() {
                selection::grow_on_net(app, grow);
            }
        }
    });
}
/// The steps that change the selection from what is picked, but for Select edge loop and Select
/// connected, which are in the row above. Folded like the groups below it: open, the buttons take
/// three rows, which push the rest of the card down.
fn selection_steps(app: &mut SolveApp, ui: &mut egui::Ui) {
    use selection::Step;
    ui.horizontal_wrapped(|ui| step_buttons(app, ui, &[Step::Ring, Step::Next, Step::Grow, Step::Shrink, Step::Invert]));
}
fn step_buttons(app: &mut SolveApp, ui: &mut egui::Ui, steps: &[selection::Step]) {
    let has_edges = app.forms_prototype.elements.iter().any(|e| matches!(e, Element::Edge(_)));
    let any = !app.forms_prototype.elements.is_empty();
    let last = selection::active(app).is_some();
    use selection::Step;
    let mut clicked = None;
    for &step in steps {
        let (label, help, handle, enabled) = match step {
            Step::Loop => (tr!(app, "forms.prototype.edge_loop"), None, "forms_select_loop", has_edges),
            Step::Ring => (tr!(app, "forms.prototype.edge_ring"), Some(tr!(app, "forms.prototype.edge_ring_help")), "forms_select_ring", has_edges),
            Step::Next => (tr!(app, "forms.prototype.select_next"), Some(tr!(app, "forms.prototype.select_next_help")), "forms_select_next", last),
            Step::Connected => (tr!(app, "forms.prototype.connected"), None, "forms_select_connected", any),
            Step::Grow => (tr!(app, "forms.prototype.grow"), Some(tr!(app, "forms.prototype.grow_help")), "forms_select_grow", any),
            Step::Shrink => (tr!(app, "forms.prototype.shrink"), Some(tr!(app, "forms.prototype.shrink_help")), "forms_select_shrink", any),
            Step::Invert => (tr!(app, "forms.prototype.invert"), Some(tr!(app, "forms.prototype.invert_help")), "forms_select_invert", any),
        };
        // As in the topology row: a plain button inside `add_enabled` takes part in the wrap.
        let mut r = ui.add_enabled(enabled, |ui: &mut egui::Ui| crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal));
        if let Some(help) = help {
            r = r.backing_on_hover_text(help).backing_on_disabled_hover_text(help);
        }
        crate::scenario::publish_handle(handle, r.rect.center());
        if r.clicked() {
            clicked = Some(step);
        }
    }
    if let Some(step) = clicked {
        selection::apply(app, step);
    }
}
/// Everything that isn't the selection or the active tool: under More, as on Sketch's card.
fn more_options(app: &mut SolveApp, ui: &mut egui::Ui, profile: bool, pipe: bool, imported: bool) {
    if !profile {
        tools::show_options(app, ui, true);
    }
    ui.horizontal(|ui| step_buttons(app, ui, &[selection::Step::Loop, selection::Step::Connected]));
    section(app, ui, "forms.prototype.selection", false, selection_steps);
    if combine_preview::edit_face(app) {
        net_lines(app, ui);
    }
    freeze(app, ui);
    soft_selection::show(app, ui);
    controls::transform_frame(app, ui);
    translation_snap::show(app, ui);
    point_snap::show(app, ui);
    translation_snap::show_scale(app, ui);
    ui.horizontal(|ui| {
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.fit"), crate::ui_kit::Button::Normal).clicked() {
            fit(app);
        }
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.select_all"), crate::ui_kit::Button::Normal).clicked() {
            select_all(app);
        }
        let (undo, redo) = app.session.forms_prototype.as_ref().map(|f| f.history_available()).unwrap_or_default();
        let undo = undo || can_undo_insert_point(app);
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.undo"), crate::ui_kit::Button::Enabled(undo)).clicked() && !undo_insert_point(app) {
            run(app, "form.prototype.undo", json!({}));
        }
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.redo"), crate::ui_kit::Button::Enabled(redo)).clicked() {
            run(app, "form.prototype.redo", json!({}));
        }
    });
    section(app, ui, "forms.prototype.numeric_section", false, controls::numeric);
    if !profile {
        section(app, ui, "forms.prototype.topology_section", false, controls::topology);
    }
    section(app, ui, "forms.prototype.align_section", false, controls::project);
    if !profile {
        section(app, ui, "forms.prototype.symmetry_pivot", false, controls::symmetry);
    }
    // Edit Face keeps the face's net: no primitive to pick.
    let edit_face = app.session.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some());
    if !profile && !pipe && !imported && !edit_face {
        section(app, ui, "forms.prototype.primitive_section", false, primitive);
        section(app, ui, "forms.prototype.parameters", false, controls::parameters);
    }
    section(app, ui, "forms.prototype.cad_section", false, controls::output);
    section(app, ui, "forms.diagnostics.details", false, diagnostics::show_check);
    section(app, ui, "forms.prototype.display_section", false, display);
    section(app, ui, "forms.prototype.interchange", false, interchange::show);
    let help = if profile { tr!(app, "forms.prototype.surface_short_help") } else { tr!(app, "forms.prototype.short_help") };
    let help = crate::tool_modifiers::mac_key_names(ui.ctx(), help).into_owned();
    ui.add(egui::Label::new(help).wrap());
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
    let region_help = crate::tool_modifiers::mac_key_names(ui.ctx(), tr!(app, "forms.prototype.region_help")).into_owned();
    ui.label(tr!(app, "forms.prototype.selection_filter")).backing_on_hover_text(region_help);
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
/// Whether Create primitive may replace the Form: only before its first edit, and never on a saved
/// Form reopened for editing. After Apply the panel could move the button under the pointer, and a
/// second click replaced a sculpted Form with a new box.
pub(super) fn primitive_replaceable(app: &SolveApp) -> bool {
    app.session.forms_prototype.as_ref().is_none_or(|form| form.editing_feature.is_none() && !form.history_available().0)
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
    let replaceable = primitive_replaceable(app);
    let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.create_primitive"), crate::ui_kit::Button::Enabled(replaceable))
        .backing_on_disabled_hover_text(tr!(app, "forms.prototype.create_primitive_locked"));
    crate::scenario::publish_handle("forms_create_primitive", r.rect.center());
    if r.clicked() && replaceable {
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
    let r = crate::ui_kit::button(ui, tr!(app, "forms.revolve.create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_revolve", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Revolve);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_loft", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Loft);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.sweep.create"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_create_sweep", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::Sweep);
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
/// Surface or Cage: which points are drawn, picked and moved. Cage greys out, with the reason on
/// hover, on a Form without a cage to edit.
fn edited_points(app: &mut SolveApp, ui: &mut egui::Ui) {
    let reason = app.session.forms_prototype.as_ref().and_then(|form| cage::unavailable(form)).map(|key| app.tr(key).to_owned());
    let label = tr!(app, "forms.cage.edit").to_owned();
    let options = [msg!("forms.cage.surface"), msg!("forms.cage.cage")].map(|key| app.tr(key).to_owned());
    let mut selected = usize::from(cage::on(app));
    let changed = ui_kit::row(ui, &label, |ui| {
        let segments = ui_kit::Segments {
            disabled_reasons: &[None, reason.as_deref()],
            targets: &["forms_edit_surface", "forms_edit_cage"],
            compact: true,
            ..Default::default()
        };
        ui_kit::segmented(ui, &mut selected, &[&options[0], &options[1]], segments)
    });
    if changed {
        app.ui.forms_cage = selected == 1;
    }
}
pub(super) fn display(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "forms.prototype.cage_only").to_owned();
    let (help, needs_cage) = (tr!(app, "forms.prototype.cage_only_help").to_owned(), tr!(app, "forms.prototype.cage_only_needs_cage").to_owned());
    let r = ui.add_enabled_ui(cage::on(app), |ui| ui_kit::checkbox(ui, &label, &mut app.ui.forms_cage_only).backing_on_hover_text(help)).inner;
    crate::scenario::publish_handle("forms_cage_only", r.backing_on_disabled_hover_text(needs_cage).rect.center());
    // The cage always shows its points.
    let surface = !cage::on(app);
    ui.add_enabled_ui(surface, |ui| ui_kit::checkbox(ui, tr!("forms.prototype.show_points"), &mut app.forms_prototype.points));
    ui_kit::checkbox(ui, tr!("forms.prototype.wire"), &mut app.forms_prototype.wire);
    let mut level = app.session.forms_prototype.as_ref().map_or(3, |f| f.levels);
    let old = level;
    let label = tr!(app, "forms.prototype.smoothness").to_owned();
    ui_kit::choice_row(ui, &label, "forms_preview_detail", &mut level, &["0", "1", "2", "3", "4"]);
    if level != old {
        run(app, "form.prototype.quality", json!({"levels":level}));
    }
}
