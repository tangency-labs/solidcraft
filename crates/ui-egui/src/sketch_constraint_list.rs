//! The Constraints section of the Sketch Palette (#26053): every constraint of the sketch being
//! edited as a row, with a toggle that suppresses it (keeps it in the design, leaves it out of
//! every solve). Rows are read from the sketch and its solve report; every change is a command
//! (`select.set`, `sketch.suppress`), so the panel never edits the sketch itself.

use egui::{Align, Color32, FontId, Sense, vec2};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::SolvedSketch;
use solidcraft_engine::sketch::{Constraint, ConstraintKind, Sketch};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::BackingTooltipExt as _;

/// What a row says about its constraint, in the order the solver's report decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Suppressed,
    Held,
    Failing,
    Redundant,
    Driven,
    Ok,
}

/// Why a constraint cannot be suppressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Held,
    Driven,
    Pattern,
    Offset,
    FollowsOffset,
}

/// One constraint as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    pub kind: &'static str,
    pub dimension: bool,
    /// Millimetres, or degrees for an angle.
    pub value: Option<f64>,
    pub unit: Option<&'static str>,
    pub param: Option<String>,
    pub suppressed: bool,
    pub status: Status,
    /// The curves and points it names, in the inspector's short names.
    pub entities: Vec<String>,
    pub refusal: Option<Refusal>,
}

/// The curves and points the list is narrowed to (empty: every constraint).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub curves: Vec<String>,
    pub points: Vec<String>,
}

/// What a click in the panel asks for; [`apply`] runs it as commands.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Select { items: Vec<Sel>, add: bool },
    Suppress { id: String, suppressed: bool },
    Menu { id: String, at: egui::Pos2 },
}

/// Why `c` cannot be suppressed, as `sketch.suppress` would refuse it.
fn refusal(sk: &Sketch, c: &Constraint) -> Option<Refusal> {
    use ConstraintKind::*;
    if sk.is_held(&c.id) {
        return Some(Refusal::Held);
    }
    if c.driven {
        return Some(Refusal::Driven);
    }
    match c.kind {
        PatternPoint { .. } | PatternRadius { .. } => Some(Refusal::Pattern),
        OffsetDistance { .. } => Some(Refusal::Offset),
        Parallel { a, b } => {
            let (x, y) = (sk.curves.get(a)?, sk.curves.get(b)?);
            sk.offsets
                .iter()
                .any(|o| {
                    (o.sources.iter().any(|(s, _)| *s == x.id) && o.owns_output(&y.id))
                        || (o.sources.iter().any(|(s, _)| *s == y.id) && o.owns_output(&x.id))
                })
                .then_some(Refusal::FollowsOffset)
        }
        _ => None,
    }
}

/// The rows of a solved sketch, narrowed to `filter`: the constraints on a filtered curve, on a
/// point of one, or on a filtered point (what `sketch.constraint_list` lists for them).
pub(crate) fn rows(ss: &SolvedSketch, filter: &Filter) -> Vec<Row> {
    let sk = &ss.sketch;
    let want_curves: Vec<usize> = filter.curves.iter().filter_map(|c| sk.curve_index(c)).collect();
    let want_points: Vec<usize> = filter.points.iter().filter_map(|p| sk.resolve_point(p)).collect();
    let filtered = !filter.curves.is_empty() || !filter.points.is_empty();
    sk.constraints
        .iter()
        .filter_map(|c| {
            let (ps, cs) = c.kind.indices();
            if filtered {
                let on_curve = cs.iter().any(|k| want_curves.contains(k))
                    || ps.iter().any(|q| want_curves.iter().any(|k| sk.curves.get(*k).is_some_and(|cu| cu.kind.uses(*q))));
                if !on_curve && !ps.iter().any(|q| want_points.contains(q)) {
                    return None;
                }
            }
            let status = if c.suppressed {
                Status::Suppressed
            } else if sk.is_held(&c.id) {
                Status::Held
            } else if ss.report.failing.contains(&c.id) {
                Status::Failing
            } else if ss.report.redundant.contains(&c.id) {
                Status::Redundant
            } else if c.driven {
                Status::Driven
            } else {
                Status::Ok
            };
            let dimension = c.kind.is_dimension();
            let angle = c.kind.is_angle();
            let mut entities: Vec<String> =
                cs.iter().filter_map(|k| sk.curves.get(*k)).map(|cu| crate::select_other::curve_label(sk, &cu.id)).collect();
            if entities.is_empty() {
                entities = ps.iter().filter_map(|q| sk.points.get(*q)).map(|p| crate::select_other::point_label(sk, &p.id)).collect();
            }
            Some(Row {
                id: c.id.clone(),
                kind: c.kind.name(),
                dimension,
                value: c.kind.value().map(|v| if angle { v.to_degrees() } else { v }),
                unit: dimension.then_some(if angle { "°" } else { "mm" }),
                param: c.param.clone().or_else(|| c.driven_param.clone()),
                suppressed: c.suppressed,
                status,
                entities,
                refusal: refusal(sk, c),
            })
        })
        .collect()
}

/// The filter after the selection changes: the selection's curves and points, kept as they were
/// while the selection holds only constraints; nothing selected lists everything.
pub(crate) fn next_filter(previous: &Filter, selection: &[Sel]) -> Filter {
    if !selection.is_empty() && selection.iter().all(|s| matches!(s, Sel::SketchConstraint { .. })) {
        return previous.clone();
    }
    let mut out = Filter::default();
    for s in selection {
        match s {
            Sel::SketchCurve { id, .. } | Sel::SketchMidpoint { id } if !out.curves.contains(id) => out.curves.push(id.clone()),
            Sel::SketchPoint { id } if !out.points.contains(id) => out.points.push(id.clone()),
            _ => {}
        }
    }
    out
}

/// The section's remembered choices.
#[derive(Clone, Default)]
struct State {
    only: bool,
    filter: Filter,
    /// The row a Shift-click range starts from.
    anchor: Option<String>,
    /// The first selected row last scrolled to, so it scrolls once per selection change.
    scrolled: Option<String>,
}

fn format_number(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn kind_label(kind: &str) -> String {
    match kind {
        "Pattern" => tr!("sketch.constraint_list.kind.Pattern").to_string(),
        "Coincident" => tr!("sketch.constraint_list.kind.Coincident").to_string(),
        "PointAlong" => tr!("sketch.constraint_list.kind.PointAlong").to_string(),
        "Horizontal" => tr!("sketch.constraint_list.kind.Horizontal").to_string(),
        "Vertical" => tr!("sketch.constraint_list.kind.Vertical").to_string(),
        "Parallel" => tr!("sketch.constraint_list.kind.Parallel").to_string(),
        "Perpendicular" => tr!("sketch.constraint_list.kind.Perpendicular").to_string(),
        "Collinear" => tr!("sketch.constraint_list.kind.Collinear").to_string(),
        "Tangent" => tr!("sketch.constraint_list.kind.Tangent").to_string(),
        "Equal" => tr!("sketch.constraint_list.kind.Equal").to_string(),
        "Concentric" => tr!("sketch.constraint_list.kind.Concentric").to_string(),
        "MidPoint" => tr!("sketch.constraint_list.kind.MidPoint").to_string(),
        "Symmetry" => tr!("sketch.constraint_list.kind.Symmetry").to_string(),
        "Fix" => tr!("sketch.constraint_list.kind.Fix").to_string(),
        "Pierce" => tr!("sketch.constraint_list.kind.Pierce").to_string(),
        "LinearDimension" => tr!("sketch.constraint_list.kind.LinearDimension").to_string(),
        "RadialDimension" => tr!("sketch.constraint_list.kind.RadialDimension").to_string(),
        "DiameterDimension" => tr!("sketch.constraint_list.kind.DiameterDimension").to_string(),
        "AngularDimension" => tr!("sketch.constraint_list.kind.AngularDimension").to_string(),
        "Smooth" => tr!("sketch.constraint_list.kind.Smooth").to_string(),
        "ArcLengthDimension" => tr!("sketch.constraint_list.kind.ArcLengthDimension").to_string(),
        "LinearDiameterDimension" => tr!("sketch.constraint_list.kind.LinearDiameterDimension").to_string(),
        "OffsetDimension" => tr!("sketch.constraint_list.kind.OffsetDimension").to_string(),
        other => other.to_owned(),
    }
}

fn refusal_text(r: Refusal) -> String {
    match r {
        Refusal::Held => tr!("sketch.constraint_list.refused_held").to_string(),
        Refusal::Driven => tr!("sketch.constraint_list.refused_driven").to_string(),
        Refusal::Pattern => tr!("sketch.constraint_list.refused_pattern").to_string(),
        Refusal::Offset => tr!("sketch.constraint_list.refused_offset").to_string(),
        Refusal::FollowsOffset => tr!("sketch.constraint_list.refused_follows_offset").to_string(),
    }
}

fn status_text(s: Status) -> Option<String> {
    match s {
        Status::Suppressed => Some(tr!("sketch.constraint_list.status_suppressed").to_string()),
        Status::Held => Some(tr!("sketch.constraint_list.status_held").to_string()),
        Status::Failing => Some(tr!("sketch.constraint_list.status_failing").to_string()),
        Status::Redundant => Some(tr!("sketch.constraint_list.status_redundant").to_string()),
        Status::Driven => Some(tr!("sketch.constraint_list.status_driven").to_string()),
        Status::Ok => None,
    }
}

/// What one drawn row reports.
struct RowOut {
    clicked: bool,
    secondary: Option<egui::Pos2>,
    toggled: bool,
    rect: egui::Rect,
}

fn draw_row(ui: &mut egui::Ui, app: &SolveApp, row: &Row, selected: bool) -> RowOut {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height), Sense::click());
    let fade = if row.suppressed { crate::sketch_group_canvas::HELD_FADE } else { 1.0 };
    if selected {
        ui.painter().rect_filled(rect, t.control_radius, t.accent.gamma_multiply(0.3));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    crate::scenario::publish_target(&format!("sketch_constraint_list:row:{}", row.id), rect);
    let centre_y = rect.center().y;
    if selected {
        crate::scenario::publish_handle(&format!("sketch_constraint_list:selected:{}", row.id), rect.center());
    }
    if row.suppressed {
        crate::scenario::publish_handle(&format!("sketch_constraint_list:greyed:{}", row.id), rect.center());
    }

    // The toggle sits at the right edge, outside the row's own click.
    let toggle = egui::Rect::from_min_size(egui::pos2(rect.right() - t.control_height, rect.top()), vec2(t.control_height, t.control_height));
    let tip = if row.suppressed {
        tr!("sketch.constraint_list.unsuppress_tip").to_string()
    } else {
        tr!("sketch.constraint_list.suppress_tip").to_string()
    };
    let blocked = if row.suppressed { None } else { row.refusal.map(refusal_text) };
    let mut toggled = false;
    ui.push_id(("constraint_toggle", &row.id), |ui| match &blocked {
        None => {
            crate::scenario::publish_target(&format!("sketch_constraint_list:suppress:{}", row.id), toggle);
            toggled = crate::ui_kit::icon_button_at(ui, toggle, "suppress", &tip).clicked();
        }
        Some(reason) => {
            crate::scenario::publish_target(&format!("sketch_constraint_list:suppress:{}", row.id), toggle);
            crate::scenario::publish_handle(&format!("sketch_constraint_list:suppress_disabled:{}", row.id), toggle.center());
            ui.add_enabled_ui(false, |ui| crate::ui_kit::icon_button_at(ui, toggle, "suppress", reason))
                .inner
                .backing_on_disabled_hover_text(reason.clone());
        }
    });

    // Status and value, right to left.
    let small = FontId::proportional(t.font_small);
    let mut right = toggle.left() - t.space_4;
    let mut put_right = |ui: &egui::Ui, text: &str, ink: Color32| {
        let galley = ui.painter().layout_no_wrap(text.to_owned(), small.clone(), ink);
        let w = galley.size().x;
        ui.painter().galley(egui::pos2(right - w, centre_y - galley.size().y / 2.0), galley, ink);
        right -= w + t.space_6;
    };
    let status_ink = match row.status {
        Status::Failing => crate::viewport::Conflict::glyph_colour(app, &t),
        Status::Redundant | Status::Driven | Status::Held | Status::Suppressed => t.form_dim,
        Status::Ok => t.form_dim,
    };
    if let Some(text) = status_text(row.status) {
        put_right(ui, &text, status_ink);
    }
    if let Some(value) = row.value {
        let mut text = format_number(value);
        if let Some(unit) = row.unit {
            text.push(' ');
            text.push_str(unit);
        }
        if let Some(param) = &row.param {
            text.push_str(" = ");
            text.push_str(param);
        }
        let ink = if row.status == Status::Driven { crate::prefs::dimension_colour(&app.preferences, true) } else { t.form_ink };
        put_right(ui, &text, ink.gamma_multiply(fade));
    }

    // The kind's glyph and name, then what it constrains.
    let icon = crate::icons::markers::glyph_icon(row.kind).unwrap_or("dimension");
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_6 + 8.0, centre_y), vec2(16.0, 16.0));
    crate::icons::paint_icon(ui.painter(), icon_rect, icon, fade);
    let text_rect = egui::Rect::from_min_max(egui::pos2(icon_rect.right() + t.space_6, rect.top()), egui::pos2(right, rect.bottom()));
    let mut label = kind_label(row.kind);
    if !row.entities.is_empty() {
        label.push_str("  ");
        label.push_str(&row.entities.join(", "));
    }
    crate::ui_kit::paint_text(ui, text_rect, &label, small, t.form_ink.gamma_multiply(fade), false);

    RowOut {
        clicked: response.clicked() && !toggled,
        secondary: response.secondary_clicked().then(|| response.interact_pointer_pos()).flatten(),
        toggled,
        rect,
    }
}

/// The section's body.
pub(crate) fn section(ui: &mut egui::Ui, app: &SolveApp) -> Option<Action> {
    let sketch_id = app.session.active_sketch?;
    let world = crate::open_meshing::session_world(&app.session);
    let ss = world.sketch(sketch_id)?;
    let ctx = ui.ctx().clone();
    let key = ui.make_persistent_id(("sketch_constraint_list", sketch_id));
    let mut st: State = ctx.data_mut(|d| d.get_temp(key)).unwrap_or_default();
    st.filter = next_filter(&st.filter, &app.session.selection);

    let total = ss.sketch.constraints.len();
    // A sketch with no constraints has nothing to list; the section stays out of the palette
    // (and out of its height) until the first one is made.
    if total == 0 {
        return None;
    }
    let hidden = ss.sketch.constraints.iter().filter(|c| c.suppressed).count();
    let count = match (total, hidden) {
        (1, 0) => tr!("sketch.constraint_list.count_one").to_string(),
        (1, _) => tr!("sketch.constraint_list.count_one_suppressed").to_string(),
        (n, 0) => tr!("sketch.constraint_list.count", count = &n.to_string()).to_string(),
        (n, h) => tr!("sketch.constraint_list.count_suppressed", count = &n.to_string(), suppressed = &h.to_string()).to_string(),
    };
    let mut action = None;
    crate::ui_kit::section_count(ui, "constraints", tr!("sketch.constraint_list.title"), false, Some(total), |ui| {
        // The header badge is only the number, so the title stays whole at the palette's default
        // width; the wording ("6 constraints, 1 suppressed") sits on its own line below it.
        ui.label(egui::RichText::new(count.as_str()).color(Tokens::get().form_dim));
        if crate::ui_kit::checkbox_row(ui, "constraint_list_selected_only", tr!("sketch.constraint_list.selected_only"), st.only) {
            st.only = !st.only;
        }
        let none = Filter::default();
        let list = rows(ss, if st.only { &st.filter } else { &none });
        crate::scenario::publish_count("sketch_constraint_list:rows", list.len() as f64);
        crate::scenario::publish_count("sketch_constraint_list:suppressed", list.iter().filter(|r| r.suppressed).count() as f64);
        if list.is_empty() {
            let text =
                if st.only { tr!("sketch.constraint_list.empty_selected").to_string() } else { tr!("sketch.constraint_list.empty").to_string() };
            ui.label(egui::RichText::new(text).color(Tokens::get().form_dim));
            return;
        }
        let selected: Vec<&str> = app
            .session
            .selection
            .iter()
            .filter_map(|s| match s {
                Sel::SketchConstraint { id } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let first = list.iter().find(|r| selected.contains(&r.id.as_str())).map(|r| r.id.clone());
        let scroll_now = first != st.scrolled;
        let modifiers = ui.input(|i| i.modifiers);
        let (ctrl, shift) = (modifiers.command || modifiers.ctrl, modifiers.shift);
        egui::ScrollArea::vertical()
            .id_salt("sketch_constraint_list")
            .max_height(Tokens::get().control_height * 10.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for row in &list {
                    let on = selected.contains(&row.id.as_str());
                    let out = draw_row(ui, app, row, on);
                    if scroll_now && first.as_deref() == Some(row.id.as_str()) {
                        ui.scroll_to_rect(out.rect, Some(Align::Center));
                    }
                    if out.toggled {
                        action = Some(Action::Suppress { id: row.id.clone(), suppressed: !row.suppressed });
                    } else if out.clicked {
                        let me = Sel::SketchConstraint { id: row.id.clone() };
                        action = Some(if shift && let Some(from) = st.anchor.as_ref().and_then(|a| list.iter().position(|r| r.id == *a)) {
                            let to = list.iter().position(|r| r.id == row.id).unwrap_or(from);
                            let (lo, hi) = (from.min(to), from.max(to));
                            let items = list[lo..=hi].iter().map(|r| Sel::SketchConstraint { id: r.id.clone() }).collect();
                            Action::Select { items, add: ctrl }
                        } else if ctrl {
                            st.anchor = Some(row.id.clone());
                            if on {
                                let rest = app.session.selection.iter().filter(|s| **s != me).cloned().collect();
                                Action::Select { items: rest, add: false }
                            } else {
                                Action::Select { items: vec![me], add: true }
                            }
                        } else {
                            st.anchor = Some(row.id.clone());
                            Action::Select { items: vec![me], add: false }
                        });
                    } else if let Some(at) = out.secondary {
                        action = Some(Action::Menu { id: row.id.clone(), at });
                    }
                }
            });
        st.scrolled = first;
    });
    ctx.data_mut(|d| d.insert_temp(key, st));
    action
}

/// Run what a click asked for: always a command.
pub(crate) fn apply(app: &mut SolveApp, action: Action) {
    let result = match action {
        Action::Select { items, add } => app.run("select.set", json!({ "items": items, "add": add })),
        Action::Suppress { id, suppressed } => app.run("sketch.suppress", json!({ "constraints": [id], "suppressed": suppressed })),
        Action::Menu { id, at } => {
            let me = Sel::SketchConstraint { id };
            if !app.session.selection.contains(&me) {
                let _ = app.run("select.set", json!({ "items": [me], "add": false }));
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::Viewport);
            app.menu.radial = false;
            return;
        }
    };
    if let Err(error) = result {
        app.set_status(error, true);
    }
}

#[cfg(test)]
#[path = "sketch_constraint_list_tests.rs"]
mod tests;
