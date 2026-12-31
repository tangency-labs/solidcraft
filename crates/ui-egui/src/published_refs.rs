//! Published references (#44937) in the window: the list of what a component publishes, with
//! Publish, Rename, Remap and Delete, the choice of one in the Joint and Constrain dialogs, and
//! Replace Component, which shows what a replacement does to the joints before it is made.
//!
//! The dialogs' choice holds published items only: what a component keeps to itself is not in it.
//! A picked item lights the geometry it comes from, on the placement it was picked on.

use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::joints::published::PublishedKind;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::Field;

use crate::selection::SelInput;
use crate::viewport::Proj;
use crate::{SolveApp, ui_kit};

/// How many entries a dialog's choice lists at most.
const MAX_CHOICES: usize = 2000;
/// Rows of a report before it scrolls.
const LIST_ROWS: f32 = 9.0;

const KINDS: [PublishedKind; 4] = [PublishedKind::Frame, PublishedKind::Plane, PublishedKind::Axis, PublishedKind::Diameter];

/// The Published References window.
#[derive(Clone, Debug)]
pub struct PublishedRefs {
    component: u64,
    /// The placement it was opened on: the list shows the references where they are there.
    path: Vec<u64>,
    /// The reference picked in the list.
    picked: Option<u64>,
    name: String,
    kind: usize,
    /// What Publish and Remap take: 0 the selection in the view, else a reference of a component
    /// placed directly in this one.
    from: usize,
    error: Option<String>,
}

/// The Replace Component window.
#[derive(Clone, Debug)]
pub struct ReplaceComponent {
    occurrence: u64,
    path: Vec<u64>,
    with: Option<u64>,
    /// By reference of the old component: the one that takes its place, and whether it may point
    /// the other way.
    map: std::collections::BTreeMap<u64, (u64, bool)>,
    /// The check the window shows, and the design and choices it was made for.
    checked: Option<(u64, Value, Result<Value, String>)>,
}

/// Opens Published References on `component`, or on the placement `path` of it.
pub fn open(app: &mut SolveApp, component: u64, path: Vec<u64>) {
    app.published_refs = Some(PublishedRefs { component, path, picked: None, name: String::new(), kind: 0, from: 0, error: None });
}

/// Opens Published References on the picked placement, else on the active component.
pub fn open_on_selection(app: &mut SolveApp) {
    match picked_placement(app) {
        Some((component, path)) => open(app, component, path),
        None => {
            let path = app.session.active_occurrence_path.clone().unwrap_or_default();
            open(app, app.session.active_component, path);
        }
    }
}

/// Opens Replace Component on the placement `path`.
pub fn open_replace(app: &mut SolveApp, path: Vec<u64>) {
    let Some(occurrence) = path.last().copied() else { return };
    app.replace_component = Some(ReplaceComponent { occurrence, path, with: None, map: Default::default(), checked: None });
}

/// Opens Replace Component on the picked placement, or says to pick one.
pub fn open_replace_on_selection(app: &mut SolveApp) {
    match picked_placement(app) {
        Some((_, path)) => open_replace(app, path),
        None => app.set_status(tr!("published.pick_component").to_owned(), true),
    }
}

fn picked_placement(app: &SolveApp) -> Option<(u64, Vec<u64>)> {
    let path = match app.session.selection.first()? {
        Sel::Occurrence { path } | Sel::Published { path, .. } => path.clone(),
        other => crate::dialogs_assembly::placement_of_body(&app.session, crate::dialogs_assembly::body_of(other)?)?,
    };
    let component = app.session.occurrence_placement(&path).ok()?.component;
    Some((component, path))
}

fn kind_label(kind: PublishedKind) -> &'static str {
    match kind {
        PublishedKind::Frame => tr!("published.frame"),
        PublishedKind::Plane => tr!("published.plane"),
        PublishedKind::Axis => tr!("published.axis"),
        PublishedKind::Diameter => tr!("published.diameter"),
    }
}

fn component_label(s: &Session, component: u64) -> String {
    s.doc.components.iter().find(|c| c.id == component).map_or_else(|| s.doc.name.clone(), |c| c.name.clone())
}

fn placement_label(s: &Session, path: &[u64]) -> String {
    let name = |id: &u64| s.doc.occurrences.iter().find(|o| o.id == *id).map_or_else(|| id.to_string(), |o| o.name.clone());
    path.iter().map(name).collect::<Vec<_>>().join(" / ")
}

/// A published pick in a dialog's row or a list: its name, and the placement it is on.
pub(crate) fn label(s: &Session, path: &[u64], id: u64) -> String {
    let name = s.doc.assembly.published_ref(id).map_or_else(|_| id.to_string(), |r| r.name.clone());
    if path.is_empty() { name } else { format!("{name} ({})", placement_label(s, path)) }
}

/// Where a published pick comes from: every placement down to the part, and the name there.
fn source_line(s: &Session, path: &[u64], id: u64) -> Option<String> {
    let item = s.doc.assembly.published_ref(id).ok()?;
    match s.doc.published_trace(item.component, id) {
        Ok(trace) => {
            let mut down = path.to_vec();
            down.extend(&trace.path);
            down.dedup();
            let on = placement_label(s, &down);
            Some(if on.is_empty() { trace.source.name.clone() } else { format!("{on} / {}", trace.source.name) })
        }
        Err(e) => Some(e.to_string()),
    }
}

/// The published items a joint or a constraint can take, each on one placement.
fn choices(s: &Session) -> Vec<(Vec<u64>, u64)> {
    let published = &s.doc.assembly.published;
    if published.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let own = std::iter::once((0, Vec::new()));
    for (component, path) in own.chain(s.doc.placements_as_designed().into_iter().map(|(component, path, _)| (component, path))) {
        for r in published.iter().filter(|r| r.component == component && r.kind != PublishedKind::Diameter) {
            if out.len() >= MAX_CHOICES {
                return out;
            }
            out.push((path.clone(), r.id));
        }
    }
    out
}

/// The Published reference row of the Joint and Constrain dialogs, for the active one of their
/// first inputs `sides`: choosing an item picks it there. Nothing when the design publishes none.
pub(crate) fn picker(
    app: &SolveApp,
    host: &mut impl crate::dialogs::tool_body::ToolBody,
    inputs: &mut [SelInput],
    active: &mut usize,
    sides: &[usize],
) {
    let choices = choices(&app.session);
    if choices.is_empty() {
        return;
    }
    let Some(row) = sides.iter().copied().find(|row| row == active).or_else(|| sides.last().copied()) else { return };
    let Some(input) = inputs.get_mut(row) else { return };
    let picked = match input.items.first() {
        Some(Sel::Published { path, id }) => Some((path.clone(), *id)),
        _ => None,
    };
    let labels: Vec<String> = choices
        .iter()
        .map(|(path, id)| {
            let kind = app.session.doc.assembly.published_ref(*id).map_or("", |r| kind_label(r.kind));
            format!("{} · {kind}", label(&app.session, path, *id))
        })
        .collect();
    let names: Vec<&str> = std::iter::once(tr!("published.pick_in_view")).chain(labels.iter().map(String::as_str)).collect();
    let was = picked.as_ref().and_then(|p| choices.iter().position(|c| c == p)).map_or(0, |i| i + 1);
    let mut selected = was;
    host.show([Field::choice("published", tr!("published.reference"), &mut selected, &names)]);
    if selected != was {
        input.items = match selected.checked_sub(1).and_then(|i| choices.get(i)) {
            Some((path, id)) => vec![Sel::Published { path: path.clone(), id: *id }],
            None => Vec::new(),
        };
        // On to the next side that is still empty.
        if selected > 0
            && let Some(next) = sides.iter().copied().find(|row| inputs.get(*row).is_some_and(|i| i.items.is_empty()))
        {
            *active = next;
        }
    }
    // Where each picked one comes from, also while the other side is being picked.
    for row in sides {
        if let Some(Sel::Published { path, id }) = inputs.get(*row).and_then(|i| i.items.first())
            && let Some(line) = source_line(&app.session, path, *id)
        {
            host.show([Field::hint(&format!("published_source_{row}"), &tr!("published.source_line", source = &line))]);
        }
    }
}

/// Whether [`lit`] can have something without an open dialog: a reference is selected, or picked
/// in the Published References window.
pub(crate) fn lights(app: &SolveApp) -> bool {
    app.published_refs.as_ref().is_some_and(|w| w.picked.is_some()) || app.session.selection.iter().any(|s| matches!(s, Sel::Published { .. }))
}

/// The geometry the view lights for the published picks: those of the open dialog, those
/// selected, and the one picked in the Published References window.
pub(crate) fn lit(app: &SolveApp) -> Vec<Sel> {
    if app.session.doc.assembly.published.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut add = |path: &[u64], id: u64| {
        if let Ok((items, _)) = app.session.published_source(path, id) {
            out.extend(items);
        }
    };
    let picks = app.dialog.iter().flat_map(|d| &d.inputs).flat_map(|i| &i.items).chain(&app.session.selection);
    for pick in picks {
        if let Sel::Published { path, id } = pick {
            add(path, *id);
        }
    }
    if let Some(w) = &app.published_refs
        && let Some(id) = w.picked
    {
        add(&w.path, id);
    }
    out
}

/// The frames of the published picks as triads, and in Replace Component the old frame (dimmed)
/// and the new one of every reference that something uses.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let t = Tokens::get();
    let picks = app.dialog.iter().flat_map(|d| &d.inputs).flat_map(|i| &i.items).chain(&app.session.selection);
    let mut frames = Vec::new();
    for pick in picks {
        if let Sel::Published { path, id } = pick {
            frames.extend(app.session.published_frame(path, *id).ok().map(|m| (m, false)));
        }
    }
    if let Some(w) = &app.published_refs
        && let Some(id) = w.picked
    {
        frames.extend(app.session.published_frame(&w.path, id).ok().map(|m| (m, false)));
    }
    if let Some(w) = &app.replace_component
        && let Some((_, _, Ok(report))) = &w.checked
        && let Some((_, world)) = app.session.doc.path_placement(&w.path)
    {
        for r in report["references"].as_array().into_iter().flatten().filter(|r| r["used"] == true) {
            for (key, old) in [("old_frame", true), ("new_frame", false)] {
                frames.extend(frame_of(&r[key]).map(|m| (solidcraft_engine::doc::mat_mul(&world, &m), old)));
            }
        }
    }
    let len = app.cam.half_height() * 2.0 * 0.06;
    for (m, old) in frames {
        let at = solidcraft_engine::doc::apply_point(&m, cad_values::Vec3::ZERO);
        let Some(c) = proj.to_screen(at) else { continue };
        for (axis, col) in [(cad_values::Vec3::X, t.axis_x), (cad_values::Vec3::Y, t.axis_y), (cad_values::Vec3::Z, t.axis_z)] {
            if let Some(tip) = proj.to_screen(at + solidcraft_engine::doc::apply_vector(&m, axis) * len) {
                painter.line_segment([c, tip], if old { Stroke::new(1.0, t.text_dim) } else { Stroke::new(2.0, col) });
            }
        }
        painter.circle(c, 4.0, t.panel, Stroke::new(1.5, if old { t.text_dim } else { t.sel_edge }));
    }
}

/// A frame of a reply (`{origin, z, x}`) as a placement.
fn frame_of(v: &Value) -> Option<solidcraft_engine::doc::Mat> {
    let read = |key: &str| serde_json::from_value::<[f64; 3]>(v[key].clone()).ok().map(|[x, y, z]| cad_values::Vec3::new(x, y, z));
    solidcraft_engine::doc::joints::frame_of(read("origin")?, read("z")?, Some(read("x")?))
}

fn length(app: &SolveApp, mm: f64) -> String {
    crate::length_input::model(&app.session.doc, mm)
}

/// Both windows, once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_list(app, ctx);
    show_replace(app, ctx);
}

/// What Publish and Remap can forward: the references of the components placed directly in
/// `component`, by the placement and the reference.
fn forwardable(s: &Session, component: u64) -> Vec<(u64, u64)> {
    let placed = s.doc.occurrences.iter().filter(|o| o.parent == component);
    placed.flat_map(|o| s.doc.assembly.published.iter().filter(|r| r.component == o.component).map(|r| (o.id, r.id))).take(MAX_CHOICES).collect()
}

fn show_list(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.published_refs.take() else { return };
    let listed = if w.path.is_empty() { json!({"component": w.component}) } else { json!({"occurrence": w.path.last(), "path": w.path}) };
    let rows = match app.session.execute("published.list", &listed) {
        Ok(mut reply) => match reply["published"].take() {
            Value::Array(rows) => rows,
            _ => Vec::new(),
        },
        // The component is gone, or this placement of it.
        Err(_) => return,
    };
    if !rows.iter().any(|r| r["id"].as_u64() == w.picked) {
        w.picked = None;
    }
    let sources = forwardable(&app.session, w.component);
    let mut run: Option<(&str, Value)> = None;
    let title = tr!("published.title", component = &component_label(&app.session, w.component));
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_published_refs"), "joint_origin", &title)
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            if rows.is_empty() {
                ui_kit::text(ui, tr!("published.none"), ui_kit::Text::Hint("published_none"));
            } else {
                let labels: Vec<String> = rows.iter().map(|r| row_label(app, r)).collect();
                let names: Vec<&str> = std::iter::once("–").chain(labels.iter().map(String::as_str)).collect();
                let was = rows.iter().position(|r| r["id"].as_u64() == w.picked).map_or(0, |i| i + 1);
                let mut selected = was;
                ui_kit::choice_row(ui, tr!("published.reference"), "published_refs", &mut selected, &names);
                if selected != was {
                    let row = selected.checked_sub(1).and_then(|i| rows.get(i));
                    w.picked = row.and_then(|r| r["id"].as_u64());
                    w.name = row.and_then(|r| r["name"].as_str()).unwrap_or_default().to_string();
                    w.error = None;
                }
                if let Some(row) = rows.iter().find(|r| w.picked.is_some() && r["id"].as_u64() == w.picked) {
                    details(ui, &app.session, &w.path, row);
                }
            }
            let kinds = KINDS.map(kind_label);
            // A forwarded reference is of the kind it has there.
            if w.picked.is_none() && w.from == 0 {
                ui_kit::choice_row(ui, tr!("published.kind"), "published_kind", &mut w.kind, &kinds);
            }
            ui_kit::text_row(ui, solidcraft_ui_text::tr_label("Name"), &mut w.name, "");
            let mut from: Vec<String> = vec![tr!("published.selection").to_string()];
            from.extend(sources.iter().map(|(o, id)| label(&app.session, &[*o], *id)));
            let from: Vec<&str> = from.iter().map(String::as_str).collect();
            w.from = w.from.min(from.len() - 1);
            ui_kit::choice_row(ui, tr!("published.from"), "published_from", &mut w.from, &from);
            let button = |ui: &mut egui::Ui, key: &str, text: &str, icon: &str, danger: bool| {
                let r = ui_kit::icon_label_button(ui, text, icon, true, danger);
                crate::scenario::publish_handle(&format!("published:{key}"), r.rect.center());
                r.clicked()
            };
            match w.picked {
                None => {
                    if button(ui, "publish", tr!("published.publish"), "joint_origin", false) {
                        match source_params(&app.session, w.from, &sources) {
                            Ok((key, source)) => {
                                let mut p = json!({"component": w.component, "name": w.name.trim(), key: source});
                                if key == "origin" {
                                    p["kind"] = json!(KINDS.get(w.kind).copied().unwrap_or(PublishedKind::Frame).word());
                                }
                                run = Some(("published.create", p));
                            }
                            Err(why) => w.error = Some(why),
                        }
                    }
                }
                Some(id) => {
                    if button(ui, "rename", solidcraft_ui_text::tr_label("Rename"), "rename", false) {
                        run = Some(("published.rename", json!({"published": id, "name": w.name.trim()})));
                    }
                    if button(ui, "remap", tr!("published.remap"), "update", false) {
                        match source_params(&app.session, w.from, &sources) {
                            Ok((key, source)) => run = Some(("published.remap", json!({"published": id, key: source}))),
                            Err(why) => w.error = Some(why),
                        }
                    }
                    if button(ui, "delete", solidcraft_ui_text::tr_label("Delete"), "delete", true) {
                        run = Some(("published.delete", json!({ "published": id })));
                    }
                }
            }
            if let Some(why) = &w.error {
                ui_kit::text(ui, why, ui_kit::Text::Error("published_error"));
            }
        });
    if let Some((command, params)) = run {
        w.error = app.run(command, params).err().map(|e| e.to_string());
        if w.error.is_none() {
            w.name.clear();
            w.picked = None;
        }
    }
    if !closed && action == ui_kit::Action::None {
        app.published_refs = Some(w);
    }
}

/// A reference in the list: its name, its kind, and a diameter's size.
fn row_label(app: &SolveApp, row: &Value) -> String {
    let kind = row["kind"].as_str().and_then(PublishedKind::parse).map_or("", kind_label);
    let size = row["value"].as_f64().map(|v| format!(" ⌀{}", length(app, v))).unwrap_or_default();
    format!("{} · {kind}{size}", row["name"].as_str().unwrap_or_default())
}

fn details(ui: &mut egui::Ui, s: &Session, path: &[u64], row: &Value) {
    let line = |ui: &mut egui::Ui, label: &str, text: &str| {
        ui_kit::row(ui, label, |ui| ui_kit::text(ui, text, ui_kit::Text::Cell));
    };
    if let Some(why) = row["error"].as_str() {
        ui_kit::text(ui, why, ui_kit::Text::Error("published_lost"));
    } else if let Some(source) = row["id"].as_u64().and_then(|id| source_line(s, path, id)) {
        line(ui, tr!("published.source"), &source);
    }
    let used: Vec<&str> = row["used_by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !used.is_empty() {
        line(ui, tr!("published.used_by"), &used.join(", "));
    }
}

/// `origin` or `from` of `published.create` and `published.remap`, for the entry `from`.
fn source_params(s: &Session, from: usize, sources: &[(u64, u64)]) -> Result<(&'static str, Value), String> {
    if let Some((occurrence, id)) = from.checked_sub(1).and_then(|i| sources.get(i)) {
        return Ok(("from", json!({"occurrence": occurrence, "published": id})));
    }
    let nothing = || tr!("published.select_first").to_string();
    let pick = s.selection.first().ok_or_else(nothing)?;
    match pick {
        Sel::JointOrigin { name } => Ok(("origin", json!(name))),
        pick => Ok(("origin", crate::dialogs_assembly::snap_of(s, pick).ok_or_else(nothing)?.param)),
    }
}

fn replace_params(w: &ReplaceComponent) -> Option<Value> {
    let map: Vec<Value> = w.map.iter().map(|(from, (to, accept))| json!({"from": from, "to": to, "accept_reversed": accept})).collect();
    Some(json!({"occurrence": w.occurrence, "with": w.with?, "map": map}))
}

fn show_replace(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.replace_component.take() else { return };
    let Some(occurrence) = app.session.doc.occurrences.iter().find(|o| o.id == w.occurrence).cloned() else { return };
    let mut components: Vec<(u64, String)> = app
        .session
        .doc
        .components
        .iter()
        .filter(|c| c.id != occurrence.component && !app.session.doc.inside_component(occurrence.parent, c.id))
        .map(|c| (c.id, c.name.clone()))
        .collect();
    components.sort_by(|a, b| a.1.cmp(&b.1));
    // Checked again only when the design or a choice changed.
    let params = replace_params(&w);
    match &params {
        Some(p) if w.checked.as_ref().is_none_or(|(revision, for_, _)| *revision != app.session.revision || for_ != p) => {
            let checked = app.session.execute("occurrence.replace_check", p).map_err(|e| e.to_string());
            w.checked = Some((app.session.revision, p.clone(), checked));
            ctx.request_repaint();
        }
        None => w.checked = None,
        _ => {}
    }
    let report = w.checked.as_ref().and_then(|(_, _, r)| r.as_ref().ok()).cloned();
    let ready = report.as_ref().is_some_and(|r| r["problems"].as_array().is_some_and(Vec::is_empty));
    let title = tr!("published.replace_title", component = &occurrence.name);
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_replace_component"), "component", &title)
        .fields()
        .cards(2.0)
        .actions(tr!("published.replace"), solidcraft_ui_text::tr_label("Cancel"), None)
        .show(ctx, ready, |ui| {
            let names: Vec<&str> = std::iter::once("–").chain(components.iter().map(|(_, name)| name.as_str())).collect();
            let was = components.iter().position(|(id, _)| Some(*id) == w.with).map_or(0, |i| i + 1);
            let mut selected = was;
            ui_kit::choice_row(ui, tr!("published.replace_with"), "replace_with", &mut selected, &names);
            if selected != was {
                w.with = selected.checked_sub(1).and_then(|i| components.get(i)).map(|(id, _)| *id);
                w.map.clear();
            }
            if let Some((_, _, Err(why))) = &w.checked {
                ui_kit::text(ui, why, ui_kit::Text::Error("replace_error"));
            }
            let Some(report) = &report else { return };
            egui::ScrollArea::vertical().max_height(ui_kit::row_height() * LIST_ROWS * 2.0).show(ui, |ui| {
                mapping_rows(ui, app, &mut w.map, report);
                let consumers: Vec<&str> = report["consumers"].as_array().into_iter().flatten().filter_map(|c| c["label"].as_str()).collect();
                if !consumers.is_empty() {
                    ui_kit::row(ui, tr!("published.used_by"), |ui| ui_kit::text(ui, &consumers.join(", "), ui_kit::Text::Cell));
                }
                for (i, problem) in report["problems"].as_array().into_iter().flatten().enumerate() {
                    if let Some(why) = problem["message"].as_str() {
                        ui_kit::text(ui, why, ui_kit::Text::Error(&format!("replace_problem_{i}")));
                    }
                }
                if report["removes_component"] == true {
                    let old = component_label(&app.session, occurrence.component);
                    ui_kit::text(ui, &tr!("published.removes", component = &old), ui_kit::Text::Hint("replace_removes"));
                    for (i, part) in report["removes_parts"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
                        ui_kit::text(ui, &tr!("published.removes", component = part), ui_kit::Text::Hint(&format!("replace_removes_{i}")));
                    }
                }
            });
        });
    if action == ui_kit::Action::Ok {
        if let Some(p) = params {
            match app.run("occurrence.replace", p) {
                Ok(_) => return,
                Err(e) => app.set_status(e.to_string(), true),
            }
        }
    } else if closed || action != ui_kit::Action::None {
        return;
    }
    app.replace_component = Some(w);
}

/// Per reference of the old component: the choice of the one that takes its place, how far the
/// frame moves and turns, and a diameter's sizes.
fn mapping_rows(ui: &mut egui::Ui, app: &SolveApp, map: &mut std::collections::BTreeMap<u64, (u64, bool)>, report: &Value) {
    let reversed =
        |id: u64| report["problems"].as_array().into_iter().flatten().any(|p| p["kind"] == "reversed" && p["reference"].as_u64() == Some(id));
    for r in report["references"].as_array().into_iter().flatten() {
        let Some(id) = r["from"].as_u64() else { continue };
        let kind = r["kind"].as_str().and_then(PublishedKind::parse).map_or("", kind_label);
        let label = format!("{} · {kind}", r["name"].as_str().unwrap_or_default());
        let candidates: Vec<(u64, String)> =
            r["candidates"].as_array().into_iter().flatten().filter_map(|c| Some((c["id"].as_u64()?, c["name"].as_str()?.to_string()))).collect();
        // Nothing is chosen for the person, not even the one candidate with the same name.
        let choose = if r["used"] == true { tr!("published.choose") } else { "–" };
        let names: Vec<&str> = std::iter::once(choose).chain(candidates.iter().map(|(_, name)| name.as_str())).collect();
        let was = map.get(&id).and_then(|(to, _)| candidates.iter().position(|c| c.0 == *to)).map_or(0, |i| i + 1);
        let mut selected = was;
        ui_kit::choice_row(ui, &label, &format!("replace_ref_{id}"), &mut selected, &names);
        if selected != was {
            match selected.checked_sub(1).and_then(|i| candidates.get(i)) {
                Some((to, _)) => map.insert(id, (*to, false)),
                None => map.remove(&id),
            };
        }
        if let (Some(shift), Some(turn)) = (r["shift_mm"].as_f64(), r["z_turn_deg"].as_f64()) {
            let turn = format!("{:.2}°", turn.max(r["x_turn_deg"].as_f64().unwrap_or(0.0)));
            let mut line = tr!("published.moves", distance = &length(app, shift), angle = &turn).to_string();
            if let (Some(old), Some(new)) = (r["old_value_mm"].as_f64(), r["new_value_mm"].as_f64()) {
                line = format!("⌀{} → ⌀{}", length(app, old), length(app, new));
            }
            ui_kit::text(ui, &line, ui_kit::Text::Hint(&format!("replace_change_{id}")));
        }
        if let Some((_, accept)) = map.get_mut(&id)
            && (*accept || reversed(id))
        {
            ui_kit::checkbox(ui, tr!("published.accept_reversed"), accept);
        }
    }
}

#[cfg(test)]
#[path = "published_refs_tests.rs"]
mod tests;
