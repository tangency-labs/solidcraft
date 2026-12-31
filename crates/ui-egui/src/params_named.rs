//! Presentation of Dimension → Named → Key. All document edits use existing commands.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_engine::doc::slider_range::SliderRange;

pub(super) const USED: usize = 7;
pub(super) const MEASURES: usize = 8;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum View {
    #[default]
    Named,
    Dimensions,
}

#[derive(Default)]
pub(super) struct State {
    pub view: View,
    restored: bool,
    pub narrow: bool,
    pub header_width: f32,
    pub ranges: bool,
    /// Name, star after naming, editor has started. No mutation until confirmation.
    pub naming: Option<(String, bool, bool)>,
    pub demote: Option<String>,
    pub selected: BTreeSet<String>,
    pub(super) anchor: Option<String>,
    pub selected_group: Option<String>,
    ordered_group: Option<String>,
    pub reveal_group: bool,
    /// Only the parameters nothing reads are listed (#34311).
    pub unused_only: bool,
    nudge_dismissed: bool,
    prefix: String,
    /// Original key expressions while the compact editor is open.
    pub compact: Option<BTreeMap<String, String>>,
    /// The key parameter whose slider's range is open, and what its boxes hold (#28295).
    range_open: Option<RangeBoxes>,
    toast: Option<(u64, String)>,
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}
fn view_id() -> egui::Id {
    egui::Id::unique("sc_parameters_view")
}

pub(super) fn remembered_view(ctx: &egui::Context) -> View {
    if ctx.data_mut(|m| m.get_persisted::<bool>(view_id())).unwrap_or(false) { View::Dimensions } else { View::Named }
}

pub(super) fn named(r: &Row) -> bool {
    r.unnamed.is_none() && (r.source == "user" || !auto_name(&r.name))
}

/// Naming a driving dimension keeps it in its sketch as well as in Named.
pub(super) fn in_dimensions(r: &Row) -> bool {
    r.source == "sketch" || !named(r)
}

/// A user parameter nothing reads: the "Used by" column shows 0 for it (#34311).
pub(super) fn unused(r: &Row) -> bool {
    r.source == "user" && r.unnamed.is_none() && !r.read_only && r.readers.is_empty()
}

impl ParamsDialog {
    /// Whether the row is listed: the Filter box's text matches, and with "Only unused
    /// parameters" on, nothing reads it (#34311).
    pub(super) fn lists(&self, r: &Row, filter: &str) -> bool {
        r.matches(filter) && (!self.redesign.unused_only || unused(r))
    }
}

/// Whether `name` is one the design gave (`d7`), which says nothing about what it sets.
pub(crate) fn auto_name(name: &str) -> bool {
    name.strip_prefix('d').is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

impl State {
    pub fn start_name(&mut self, row: &Row, star: bool) {
        self.naming = Some((row.name.clone(), star, false));
    }
}

/// Graph edges are [reader, read]. Deduplicate in one pass, including feature readers.
pub(super) fn readers(graph: &Value) -> BTreeMap<String, Vec<String>> {
    let mut reverse: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in graph.get("edges").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(reader), Some(read)) = (edge.get(0).and_then(Value::as_str), edge.get(1).and_then(Value::as_str)) {
            reverse.entry(read.to_owned()).or_default().insert(reader.to_owned());
        }
    }
    reverse.into_iter().map(|(name, readers)| (name, readers.into_iter().collect())).collect()
}

/// Share the model revision's evaluated rows with rendering and completed asynchronous edits.
pub(super) fn listed(app: &mut SolveApp, d: &mut ParamsDialog) -> Arc<Vec<Row>> {
    let key = (app.session.document_id.clone(), app.session.model_revision());
    if d.listed.as_ref().is_none_or(|(listed_key, _)| *listed_key != key) {
        if d.listed.as_ref().is_some_and(|((document, _), _)| *document != key.0) {
            d.bands.retain(|key, _| !key.starts_with("user-group:"));
            d.group_name = None;
            d.group_action = None;
            d.clear_add();
        }
        let (mut rows, mut groups) = read_rows(app, true);
        let tree = app.session.doc.user_parameter_groups.tree().unwrap_or_default();
        let order: BTreeMap<_, _> = tree.iter().enumerate().map(|(index, (g, ..))| (g.id, index)).collect();
        groups.sort_by_key(|g| order.get(&g.id).copied());
        d.group_paths = tree.into_iter().map(|(g, path, _)| (g.id, path)).collect();
        d.user_groups = groups;
        if d.new_group.is_some_and(|id| !d.user_groups.iter().any(|group| group.id == id)) {
            if d.adding && has_draft(d) {
                // An external delete or undo removed the destination. Keep the draft
                // detached until the user explicitly picks another Add row.
                refuse_add(app, d, tr!("parameters.hierarchy.choose_group").to_owned());
            } else {
                d.clear_add();
            }
        }
        let graph = app.session.execute("parameters.graph", &json!({})).unwrap_or_default();
        let mut readers = readers(&graph);
        let owners: BTreeMap<_, _> = rows.iter().filter(|r| !r.group.is_empty()).map(|r| (r.name.clone(), r.group.clone())).collect();
        for row in &mut rows {
            row.readers.extend(readers.remove(&row.name).unwrap_or_default());
            row.readers.sort();
            row.readers.dedup();
            row.reader_features = row
                .readers
                .iter()
                .filter_map(|reader| reader.strip_prefix("Feature:").or_else(|| owners.get(reader).map(String::as_str)))
                .collect::<BTreeSet<_>>()
                .len();
        }
        d.listed = Some((key, Arc::new(rows)));
        d.lists += 1;
    }
    let all = d.listed.as_ref().map(|(_, rows)| rows.clone()).unwrap_or_default();
    if app.computing_since().is_none() && app.deferred_queue.is_empty() {
        for name in std::mem::take(&mut d.applying).into_keys() {
            if let Some(entry) = d.applied.get_mut(&name)
                && let Some(now) = all.iter().find(|r| r.name == name)
            {
                entry.1 = now.expression.clone();
            }
        }
    }
    all
}

pub(super) fn measure(sketch: &solidcraft_engine::sketch::Sketch, kind: &solidcraft_engine::sketch::ConstraintKind) -> String {
    use solidcraft_engine::sketch::ConstraintKind as C;
    let curve = |index: usize| sketch.curves.get(index).map(|c| c.id.clone()).unwrap_or_default();
    let point = |index: usize| sketch.points.get(index).map(|p| p.id.clone()).unwrap_or_default();
    let (label, entities) = match kind {
        C::Length { l, .. } => ("parameters.redesign.length", curve(*l)),
        C::Distance { p, q, .. } => ("parameters.redesign.distance", format!("{}, {}", point(*p), point(*q))),
        C::DistanceX { p, q, .. } => ("parameters.redesign.distance_x", format!("{}, {}", point(*p), point(*q))),
        C::DistanceY { p, q, .. } => ("parameters.redesign.distance_y", format!("{}, {}", point(*p), point(*q))),
        C::Radius { c, .. } => ("parameters.redesign.radius", curve(*c)),
        C::Diameter { c, .. } => ("parameters.redesign.diameter", curve(*c)),
        C::LineAngle { l: c, .. } | C::ArcSweep { c, .. } => ("parameters.redesign.angle", curve(*c)),
        C::Angle { a, b, .. } => ("parameters.redesign.angle", format!("{}, {}", curve(*a), curve(*b))),
        C::PointLineDistance { p, l: c, .. } | C::PointCircleDistance { p, c, .. } => {
            ("parameters.redesign.distance", format!("{}, {}", point(*p), curve(*c)))
        }
        C::LineCircleDistance { l: a, c: b, .. } | C::CircleCircleDistance { a, b, .. } | C::SlotOverallLength { a, b, .. } => {
            ("parameters.redesign.distance", format!("{}, {}", curve(*a), curve(*b)))
        }
        _ => ("parameters.redesign.dimension", String::new()),
    };
    if entities.is_empty() { tr(label).to_owned() } else { tr!("parameters.redesign.measure", kind = tr(label), entities = &entities) }
}

pub(super) fn column_order(d: &ParamsDialog) -> &'static [usize] {
    if d.redesign.view == View::Dimensions {
        &[STAR, NAME, MEASURES, EXPRESSION, VALUE, ACTIONS]
    } else if d.redesign.narrow {
        &[STAR, NAME, EXPRESSION, VALUE, ACTIONS]
    } else {
        &[STAR, NAME, EXPRESSION, VALUE, UNIT, COMMENT, USED, ACTIONS]
    }
}

pub(super) fn columns(name_floor: f32, unit_width: f32, order: &[usize]) -> Vec<ui_kit::GridColumn> {
    let mut all = parameter_columns(name_floor, unit_width);
    if order.contains(&MEASURES)
        && let Some(actions) = all.get_mut(ACTIONS)
    {
        *actions = ui_kit::GridColumn::new("actions", "Actions", 0.0, ui_kit::CellKind::Custom)
            .icon_only()
            .min_content_width(solidcraft_theme::Tokens::get().form_label_width * 1.5);
    }
    all.push(ui_kit::GridColumn::new("used_by", tr!("parameters.redesign.used_by"), 0.5, ui_kit::CellKind::Custom));
    all.push(ui_kit::GridColumn::new("measures", tr!("parameters.redesign.measures"), 1.5, ui_kit::CellKind::ReadOnly).flex());
    order.iter().filter_map(|index| all.get(*index).cloned()).collect()
}

/// Keep edit processing in its original semantic columns when the view hides/reorders them.
pub(super) fn project_output(mut out: ui_kit::GridOutput, order: &[usize]) -> ui_kit::GridOutput {
    let col = |c: usize| order.get(c).copied().unwrap_or(usize::MAX);
    for edit in &mut out.edits {
        match edit {
            ui_kit::Edit::Set { col: c, .. } | ui_kit::Edit::Clear { col: c, .. } => *c = col(*c),
        }
    }
    if let Some((_, c, _)) = &mut out.editing {
        *c = col(*c);
    }
    if let Some((_, c)) = &mut out.cancelled {
        *c = col(*c);
    }
    out
}

pub(super) fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    // Prune against this revision before a header action can rename the selection.
    d.redesign.selected.retain(|name| all.iter().any(|r| r.name == *name));
    if !d.redesign.restored {
        d.redesign.view = remembered_view(ui.ctx());
        d.redesign.restored = true;
    }
    let filter = d.filter.to_ascii_lowercase();
    let counts = all.iter().filter(|r| d.lists(r, &filter)).fold([0usize; 2], |mut counts, r| {
        counts[0] += usize::from(named(r));
        counts[1] += usize::from(in_dimensions(r));
        counts
    });
    let mut selected = usize::from(d.redesign.view == View::Dimensions);
    let changed = pinned(ui, |ui| header(app, ui, d, all, &counts, &mut selected));
    if changed && finish_view_edit(app, ui.ctx(), d, all) {
        d.redesign.view = if selected == 0 { View::Named } else { View::Dimensions };
        d.reset_scroll = true;
        d.redesign.naming = None;
        d.renaming = None;
        d.redesign.selected.clear();
        d.forget_grids(ui.ctx());
    }
    if d.redesign.view == View::Named {
        let create = ui_kit::button(ui, tr!("cmd.parameters.group.create"), ui_kit::Button::Normal);
        crate::scenario::publish_handle("params:user-group:create", create.rect.center());
        if create.clicked() {
            d.error = None;
            d.group_name = Some(GroupNameDraft { id: None, name: String::new(), focus: true, parent: None, namespace: false });
        }
    }
    ui.ctx().data_mut(|m| m.insert_persisted(view_id(), d.redesign.view == View::Dimensions));
    crate::scenario::publish_count("params:named:count", counts[0] as f64);
    crate::scenario::publish_count("params:dimensions:count", counts[1] as f64);
    if d.redesign.view == View::Dimensions {
        ui_kit::text(ui, tr!("parameters.redesign.dimensions_hint"), ui_kit::Text::Hint("dimensions_hint"));
    } else if !d.redesign.nudge_dismissed {
        let candidates: Vec<_> = all.iter().filter(|r| !named(r) && r.reader_features > 1).map(|r| r.name.as_str()).take(2).collect();
        if !candidates.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let text = tr!("parameters.redesign.nudge", names = &candidates.join(", "));
                ui_kit::text(ui, &text, ui_kit::Text::Hint("naming_nudge"));
                if ui_kit::button(ui, tr!("parameters.redesign.review"), ui_kit::Button::Normal).clicked() {
                    d.redesign.view = View::Dimensions;
                }
                if ui_kit::button(ui, tr!("parameters.redesign.dismiss"), ui_kit::Button::Normal).clicked() {
                    d.redesign.nudge_dismissed = true;
                }
            });
        }
    }
}

/// Draws the dialog's bar where it belongs, or at the top of the body once that has scrolled past
/// it, and clips what follows to below the bar (#28574). A body too short for the bar and two rows
/// scrolls the bar away instead, so the rows can still be reached.
fn pinned<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let view = ui.clip_rect();
    let natural = ui.cursor().min;
    let width = ui.available_width();
    let (last, _) = ui.data(|d| d.get_temp::<(f32, f32)>(bar_id())).unwrap_or_default();
    let pin = view.height() >= last + 2.0 * ui.spacing().interact_size.y;
    let at = egui::pos2(natural.x, if pin { natural.y.max(view.top()) } else { natural.y });
    let space = egui::Rect::from_min_size(at, egui::vec2(width, ui.available_height()));
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(space));
    let result = add(&mut bar);
    let height = bar.min_rect().height();
    ui.allocate_space(egui::vec2(width, height));
    ui.data_mut(|d| d.insert_temp(bar_id(), (height, if pin { height } else { 0.0 })));
    if at.y > natural.y {
        let mut below = view;
        below.min.y = (at.y + height).min(view.max.y);
        ui.set_clip_rect(below);
    }
    result
}

/// Holds the bar's height, and how much of the top of the body it covers.
fn bar_id() -> egui::Id {
    egui::Id::unique("params_pinned_bar")
}

/// How much of the top of the body the pinned bar covers.
pub(super) fn bar_cover(ui: &egui::Ui) -> f32 {
    ui.data(|d| d.get_temp::<(f32, f32)>(bar_id())).unwrap_or_default().1
}

fn header(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row], counts: &[usize], selected: &mut usize) -> bool {
    let labels = [tr!("parameters.redesign.named"), tr!("parameters.redesign.dimensions")];
    ui.horizontal(|ui| {
        let t = solidcraft_theme::Tokens::get();
        ui.spacing_mut().item_spacing.x = t.space_6;
        let narrow = ui.available_width() < t.control_height * 20.0;
        let pages = ui_kit::PageSwitch::new("parameter_pages", &labels).counts(counts).targets(&["params:view:named", "params:view:dimensions"]);
        let actions = [
            ("parameters.redesign.export_json", "export_tray", "json"),
            ("parameters.redesign.export_csv", "export_tray", "csv"),
            ("parameters.redesign.import", "import_tray", ""),
        ];
        let search_width = if narrow { t.space_24 * 5.0 + t.space_10 } else { t.space_24 * 8.0 + t.space_8 };
        let labelled_width: f32 = actions.iter().map(|(label, icon, _)| ui_kit::icon_label_width(ui, tr(label), Some(icon), false)).sum();
        let gaps = t.space_6 * 6.0 + t.form_close_size;
        let natural_page_width = pages.width(ui);
        let header_width = natural_page_width + labelled_width + t.space_24 * 8.0 + t.space_8 + gaps;
        if d.redesign.header_width != header_width {
            d.redesign.header_width = header_width;
            ui.ctx().request_repaint();
        }
        let icons_only = narrow || natural_page_width + labelled_width + search_width + gaps > ui.available_width();
        let actions_width = if icons_only { t.control_height * actions.len() as f32 } else { labelled_width };
        let page_width = natural_page_width.min((ui.available_width() - search_width - actions_width - gaps).max(t.space_24 * 3.0));
        let changed = ui.allocate_ui(egui::vec2(page_width, t.control_height + t.space_2), |ui| pages.show(ui, selected)).inner;
        let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
        crate::scenario::publish_target("params:header:actions", more.rect);
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&more).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(
            |ui| {
                let ranges = ui_kit::checkbox(ui, tr!("parameters.redesign.cell_ranges"), &mut d.redesign.ranges);
                crate::scenario::publish_target("params:cell_ranges", ranges.rect);
                if ranges.changed() {
                    d.forget_grids(ui.ctx());
                }
                group_checkbox(app, ui);
                only_unused(app, ui, d, all);
                if d.redesign.selected.len() >= 2 {
                    ui_kit::divider(ui, "bulk_naming");
                    let selected: Vec<_> = all.iter().filter(|r| d.redesign.selected.contains(&r.name)).collect();
                    name_prefix(app, ui, d, &selected);
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.allocate_ui(egui::vec2(search_width, t.control_height), |ui| {
                let id = ui.make_persistent_id("parameter_filter");
                let response = ui_kit::search_field(ui, id, &mut d.filter, solidcraft_ui_text::tr_label("Filter"));
                crate::scenario::publish_target("dialog:Filter", response.rect);
            });
            for (label, icon, ext) in actions {
                let label = tr(label);
                let response = if icons_only {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                    ui_kit::icon_button_at(ui, rect, icon, label)
                } else {
                    ui_kit::icon_label_button(ui, label, icon, true, false)
                };
                let key = if ext.is_empty() { "params:import".to_owned() } else { format!("params:export_{ext}") };
                crate::scenario::publish_target(&key, response.rect);
                // The icon-only button brings its own tooltip: a second one would stack (#26709).
                let response = if icons_only { response } else { response.backing_on_hover_text(label) };
                if response.clicked() {
                    if ext.is_empty() {
                        app.pick_open_command("parameters.import", json!({}), IMPORT_TYPES);
                    } else {
                        app.pick_save_command(&format!("parameters.{ext}"), &[ext], "parameters.export", json!({"format":ext}));
                    }
                }
            }
        });
        changed
    })
    .inner
}

/// Switching tables blurs the previous grid. Commit live fields first; held fields stay held.
pub(super) fn finish_view_edit(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, all: &[Row]) -> bool {
    let Some((_, name, col, _)) = d.typing.clone() else { return true };
    let Some(row) = all.iter().find(|r| r.name == name) else { return true };
    if col == EXPRESSION && row.read_only {
        d.typing = None;
        return true;
    }
    let draft = match col {
        EXPRESSION => d.editing.get(&name),
        COMMENT => d.comments.get(&name),
        _ => None,
    }
    .cloned();
    let Some(text) = draft else { return true };
    if col == EXPRESSION && !super::is_text_param(row) && text.trim().is_empty() {
        // An emptied non-text expression means "not typed": keep the current expression (#28157).
        d.editing.remove(&name);
        d.error = None;
        d.typing = None;
        return true;
    }
    let unchanged = text == if col == COMMENT { &row.comment } else { &row.expression }.as_str();
    if unchanged || (col == EXPRESSION && !app.preferences.parameters_apply_live) {
        d.typing = None;
        return true;
    }
    if col == EXPRESSION
        && app.preferences.parameters_apply_live
        && let Err(error) = check_cached(app, d, &text, &row.unit)
    {
        d.error = Some(error);
        return false;
    }
    edit_cell(app, ctx, d, row, "view_switch", col, text);
    let valid = d.error.is_none();
    if valid {
        d.typing = None;
    }
    valid
}

pub(super) fn follow_selection(app: &SolveApp, d: &mut ParamsDialog, sections: &mut Sections<'_>) {
    use solidcraft_engine::Sel;
    let selected_id = crate::timeline::selected_feature_ids(app).last().copied().or_else(|| {
        app.session.selection.iter().rev().find_map(|selection| match selection {
            Sel::Profile { sketch, .. } | Sel::ExternalSketchCurve { sketch, .. } | Sel::ExternalSketchPoint { sketch, .. } => Some(*sketch),
            Sel::SketchCurve { sketch, .. } => sketch.or(app.session.active_sketch),
            Sel::SketchPoint { .. } | Sel::SketchConstraint { .. } | Sel::SketchMidpoint { .. } => app.session.active_sketch,
            _ => None,
        })
    });
    let selected = selected_id.and_then(|id| app.session.doc.feature(id)).map(|f| f.name.clone());
    if let Some(group) = &selected
        && d.redesign.selected_group.as_ref() != Some(group)
    {
        d.bands.insert(format!("model:{group}"), true);
        // The selected model band must remain reachable inside component folders.
        let mut component = selected_id.and_then(|id| app.session.doc.feature(id)).map_or(0, |f| f.component);
        for _ in 0..app.session.doc.components.len() {
            let Some(parent) = app.session.doc.components.iter().find(|c| c.id == component && c.id != 0) else { break };
            d.bands.insert(format!("component:{}", parent.id), true);
            component = parent.parent;
        }
        d.redesign.ordered_group = Some(group.clone());
        d.redesign.reveal_group = true;
    }
    d.redesign.selected_group = selected;
    if let Some(group) = &d.redesign.ordered_group
        && let Some(at) = sections.groups.iter().position(|(g, _)| *g == group)
    {
        let entry = sections.groups.remove(at);
        sections.groups.insert(0, entry);
    }
}

pub(super) fn validate_name(app: &SolveApp, old: &str, new: &str, promoting: bool) -> Result<(), String> {
    let new = new.trim();
    if app.session.doc.user_parameter_namespace(new).is_err()
        || (promoting && auto_name(new))
        || (new.contains('.') && !app.session.doc.is_groupable_parameter(old))
    {
        return Err(tr!("parameters.redesign.invalid_name").to_owned());
    }
    let taken = app.session.doc.param(new).is_some()
        || app.session.doc.text_param(new).is_some()
        || app.session.doc.is_driven_param(new)
        || app.session.doc.features.iter().any(|f| f.param_names.iter().any(|n| n == new));
    if new != old && taken {
        return Err(tr!("parameters.redesign.taken_name", name = new));
    }
    Ok(())
}

pub(super) fn suggestions(r: &Row) -> Vec<String> {
    let identifier = |text: &str| {
        let result: String = text.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        result.split('_').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("_")
    };
    let measure = identifier(&r.measures);
    let group = identifier(&r.group);
    [measure.clone(), format!("{group}_{measure}")].into_iter().filter(|s| !s.is_empty()).map(|s| s.chars().take(64).collect()).collect()
}

pub(super) fn name_editor(app: &SolveApp, ui: &mut egui::Ui, r: &Row, id: egui::Id, text: &mut String) -> ui_kit::CellEditor {
    let problem = validate_name(app, &r.name, text, !named(r)).err();
    let response = ui_kit::cell_editor(ui, id, text, "Name", problem.is_some());
    if !named(r) && response.has_focus() {
        let suggestions = suggestions(r);
        let kind = tr!("parameters.redesign.suggestions");
        let color = solidcraft_theme::Tokens::get().form_ink;
        let options: Vec<_> = suggestions.iter().map(|text| ui_kit::PopupOption { text, detail: "", kind, color }).collect();
        if let Some(index) = ui_kit::popup_list(
            ui.ctx(),
            id.with("suggestions"),
            response.rect,
            None,
            &options,
            problem.as_deref().unwrap_or(tr!("parameters.redesign.name_hint")),
        ) && let Some(suggestion) = suggestions.get(index)
        {
            *text = suggestion.clone();
            response.request_focus();
        }
    }
    ui_kit::CellEditor { response, taken: false }
}

fn rekey_map<V>(map: &mut BTreeMap<String, V>, mapping: &BTreeMap<&str, &str>) {
    if mapping.is_empty() || map.is_empty() {
        return;
    }
    let entries = std::mem::take(map);
    for (key, value) in entries {
        let next = mapping.get(key.as_str()).map_or(key, |&to| to.to_owned());
        map.insert(next, value);
    }
}

fn rewrite_draft(app: &SolveApp, name: &str, expression: &mut String, old: &str, new: &str) {
    if app.session.doc.text_param(name).is_some() {
        if solidcraft_engine::doc::text_params::is_built(expression) {
            *expression = solidcraft_engine::doc::text_params::rename_reference(expression, old, new);
        }
    } else {
        *expression = solidcraft_engine::doc::expr::rename_reference(expression, old, new);
    }
}

/// Re-key every affected draft map across `pairs` first so every draft carries its final
/// post-rename parameter identity and type before rewriting any expression references.
pub(super) fn reconcile_renamed_drafts(app: &SolveApp, d: &mut ParamsDialog, pairs: &[(String, String)], select_all: bool) {
    if pairs.is_empty() {
        return;
    }
    let mapping: BTreeMap<&str, &str> = pairs.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
    rekey_map(&mut d.editing, &mapping);
    rekey_map(&mut d.comments, &mapping);
    rekey_map(&mut d.applying, &mapping);
    rekey_map(&mut d.applied, &mapping);
    if let Some(originals) = &mut d.redesign.compact {
        rekey_map(originals, &mapping);
    }
    if let Some(RangeBoxes { name, .. }) = &mut d.redesign.range_open
        && let Some(to) = mapping.get(name.as_str())
    {
        *name = (*to).to_owned();
    }
    for (old, new) in pairs {
        if d.adding {
            if UNITS.get(d.new_unit).is_some_and(|u| solidcraft_engine::doc::text_params::is_text_unit(u)) {
                if solidcraft_engine::doc::text_params::is_built(&d.new_expr) {
                    d.new_expr = solidcraft_engine::doc::text_params::rename_reference(&d.new_expr, old, new);
                }
            } else {
                d.new_expr = solidcraft_engine::doc::expr::rename_reference(&d.new_expr, old, new);
            }
        }
        for (name, expression) in d.editing.iter_mut().chain(d.applying.iter_mut()).chain(d.redesign.compact.iter_mut().flat_map(|m| m.iter_mut())) {
            rewrite_draft(app, name, expression, old, new);
        }
        for (name, (before, after)) in &mut d.applied {
            rewrite_draft(app, name, before, old, new);
            rewrite_draft(app, name, after, old, new);
        }
    }
    if let Some(anchor) = &mut d.redesign.anchor
        && let Some(to) = mapping.get(anchor.as_str())
    {
        *anchor = (*to).to_owned();
    }
    let selected = std::mem::take(&mut d.redesign.selected);
    for name in selected {
        let next = mapping.get(name.as_str()).map_or(name, |&to| to.to_owned());
        d.redesign.selected.insert(next);
    }
    if select_all {
        for (_, new) in pairs {
            d.redesign.selected.insert(new.clone());
        }
    }
}

pub(super) fn renamed(app: &SolveApp, d: &mut ParamsDialog, old: &str, new: &str) {
    renamed_batch(app, d, &[(old.to_owned(), new.to_owned())]);
}

pub(super) fn renamed_batch(app: &SolveApp, d: &mut ParamsDialog, pairs: &[(String, String)]) {
    let Some((old, new)) = pairs.last() else { return };
    let (old, new) = (old.as_str(), new.as_str());
    reconcile_renamed_drafts(app, d, pairs, true);
    d.redesign.naming = None;
    d.redesign.view = View::Named;
    let old = if is_unnamed_key(old) { tr!("parameters.redesign.unnamed_driven") } else { old };
    d.redesign.toast = Some((app.session.revision, tr!("parameters.redesign.promoted", old = old, name = new)));
}

/// The feature a reader stands for: the feature itself (`Feature:<name>`), or the feature or sketch
/// that owns a dimension or feature-input parameter. A user parameter has none.
fn reader_feature(app: &SolveApp, reader: &str) -> Option<u64> {
    let doc = &app.session.doc;
    if let Some(name) = reader.strip_prefix("Feature:") {
        return doc.features.iter().find(|f| f.name == name).map(|f| f.id);
    }
    doc.features
        .iter()
        .find(|f| {
            f.param_names.iter().any(|n| n == reader)
                || match &f.kind {
                    solidcraft_engine::doc::FeatureKind::Sketch { sketch, .. } => {
                        sketch.constraints.iter().any(|c| c.param.as_deref() == Some(reader))
                    }
                    _ => false,
                }
        })
        .map(|f| f.id)
}

fn show_feature(app: &mut SolveApp, name: &str) {
    if let Some(id) = app.session.doc.features.iter().find(|f| f.name == name).map(|f| f.id) {
        select_features(app, &[id]);
    }
}

fn select_features(app: &mut SolveApp, ids: &[u64]) {
    let items: Vec<Value> = ids.iter().map(|id| json!({"type":"feature","id":id})).collect();
    let _ = app.run("select.set", json!({ "items": items }));
}

/// The users `parameters.users` reports that are not readers in the Used by list, and that the
/// list cannot select: a component's quantity, a joint, a configuration column, a rule, a canvas
/// or a moved occurrence (#20879), by their names in the design.
pub(super) fn other_uses(users: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for user in users.get("users").and_then(Value::as_array).into_iter().flatten() {
        let name = match user.get("type").and_then(Value::as_str) {
            Some("parameter" | "feature" | "dimension") | None => continue,
            Some("configuration") => user.get("column"),
            Some(_) => user.get("name"),
        };
        if let Some(name) = name.and_then(Value::as_str)
            && !out.iter().any(|known| known == name)
        {
            out.push(name.to_owned());
        }
    }
    out
}

/// The Used by cell and its list. Choosing a reader selects its feature or sketch, so it lights in
/// the viewport and the Browser; a reader that is a user parameter filters the window to it
/// instead, to follow a chain of parameters; Select All selects every reader's feature at once;
/// uses the list cannot select are named under Other uses (#20879).
pub(super) fn used_by(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, r: &Row) -> egui::Response {
    let response = ui_kit::text(ui, &r.readers.len().to_string(), ui_kit::Text::Cell).interact(egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tr!("parameters.redesign.used_by")));
    let key = response.id.with(("readers", app.session.revision));
    if response.clicked()
        && let Ok(users) = app.session.execute("parameters.users", &json!({"name":r.name}))
    {
        ui.ctx().data_mut(|data| data.insert_temp(key, users));
    }
    crate::scenario::publish_target(&format!("param:users:{}", r.name), response.rect);
    if !response.clicked() && !ui_kit::Menu::response_is_open(&response) {
        return response;
    }
    let users = ui.ctx().data(|data| data.get_temp::<Value>(key)).unwrap_or_default();
    let title = tr!("parameters.redesign.used_title", name = &r.name, count = &r.readers.len().to_string());
    let mut items = vec![ui_kit::Item::heading(&title)];
    for (index, reader) in r.readers.iter().enumerate() {
        let label = reader.strip_prefix("Feature:").unwrap_or(reader);
        let detail =
            users.get("users").and_then(Value::as_array).into_iter().flatten().find(|user| user.get("name").and_then(Value::as_str) == Some(label));
        let detail = detail.and_then(|user| user.get("input").or_else(|| user.get("constraint"))).and_then(Value::as_str).unwrap_or_default();
        let shown = if detail.is_empty() { label.to_owned() } else { tr!("parameters.redesign.reader_detail", name = label, detail = detail) };
        let mut item = ui_kit::Item::action(&format!("reader:{index}"), &shown, "");
        item.aliases.push(format!("param:reader:{}:{reader}", r.name));
        items.push(item);
    }
    let mut features = Vec::new();
    for id in r.readers.iter().filter_map(|reader| reader_feature(app, reader)) {
        if !features.contains(&id) {
            features.push(id);
        }
    }
    if features.len() > 1 {
        let mut item = ui_kit::Item::action("all", solidcraft_ui_text::tr_label("Select All"), "select");
        item.aliases.push(format!("param:readers:{}:all", r.name));
        items.push(item);
    }
    let others = other_uses(&users);
    if !others.is_empty() {
        items.push(ui_kit::Item::heading(tr!("parameters.redesign.other_uses")));
        items.extend(others.iter().map(|other| ui_kit::Item::heading(other)));
    }
    if r.readers.is_empty() && others.is_empty() {
        items.push(ui_kit::Item::heading(tr!("parameters.redesign.no_readers")));
    }
    let picked = {
        // User names and already resolved captions must remain literal.
        let _names = solidcraft_ui_text::resolved_labels();
        ui_kit::Menu::button_items(&response, &items)
    };
    if let Some(picked) = picked {
        if picked.id == "all" {
            select_features(app, &features);
        } else if let Some(reader) =
            picked.id.strip_prefix("reader:").and_then(|index| index.parse::<usize>().ok()).and_then(|index| r.readers.get(index))
        {
            if let Some(id) = reader_feature(app, reader) {
                select_features(app, &[id]);
            } else if app.session.doc.param(reader).is_some() {
                d.filter = reader.clone();
                d.reset_scroll = true;
            }
        }
    }
    response
}

pub(super) fn row_menu(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, r: &Row, members: &[&Row]) -> egui::Response {
    if !named(r) {
        return ui
            .horizontal(|ui| {
                let response = ui_kit::button(ui, tr!("parameters.redesign.name_it"), ui_kit::Button::Normal);
                crate::scenario::publish_handle(&format!("param:name_it:{}", r.name), response.rect.center());
                if response.clicked() {
                    d.redesign.start_name(r, false);
                }
                if ui_kit::icon_label_button(ui, "", "select", true, false).backing_on_hover_text(tr!("parameters.redesign.show_model")).clicked() {
                    show_feature(app, &r.group);
                }
                response
            })
            .inner;
    }
    let response = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
    crate::scenario::publish_handle(&format!("param:menu:{}", r.name), response.rect.center());
    let mut items = Vec::new();
    if !r.group.is_empty() {
        items.push(ui_kit::Item::action("show_model", tr!("parameters.redesign.show_model"), "select"));
    }
    if r.source != "user" {
        items.push(ui_kit::Item::action("demote", tr!("parameters.redesign.demote"), "rename"));
    } else {
        items.push(ui_kit::Item::action("delete", solidcraft_ui_text::tr_label("Delete"), "delete"));
        if !d.redesign.narrow && !d.user_groups.is_empty() && (response.clicked() || ui_kit::Menu::response_is_open(&response)) {
            items.push(group_destinations(d, r));
        }
        let users = members.iter().copied().filter(|row| row.source == "user" && !is_text_param(row)).collect::<Vec<_>>();
        if let Some(index) = users.iter().position(|row| row.name == r.name) {
            for (label, side, neighbour) in
                [("Move up", "before", index.checked_sub(1).and_then(|i| users.get(i))), ("Move down", "after", users.get(index + 1))]
            {
                let mut item = ui_kit::Item::action(side, solidcraft_ui_text::tr_label(label), "reorder")
                    .on_if(d.sort == ui_kit::Sort::Listed && neighbour.is_some());
                item.aliases.push(format!("param:{side}:{}", r.name));
                if let Some(neighbour) = neighbour {
                    item.params = Some(json!({"name":r.name,side:neighbour.name}));
                }
                items.push(item);
            }
        }
    }
    let mut picked = None;
    if !d.redesign.narrow {
        picked = {
            // User group names and already resolved captions must remain literal.
            let _names = solidcraft_ui_text::resolved_labels();
            ui_kit::Menu::button_items(&response, &items)
        };
    } else {
        // This host also contains real unit/comment editors; its action rows use the shared menu.
        let menu =
            ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        menu.show(|ui| {
            if r.source == "user" && !d.user_groups.is_empty() {
                items.push(group_destinations(d, r));
            }
            let output = {
                // User group names and already resolved captions must remain literal.
                let _names = solidcraft_ui_text::resolved_labels();
                ui_kit::Menu::items(ui, response.id.with("actions"), &items, response.clicked())
            };
            picked = output.picked;
            if output.close {
                ui.close();
            }
            if d.redesign.narrow {
                let _ = used_by(app, ui, d, r);
                if r.source == "user" {
                    // A combo popup replaces the parent popup in egui's memory. Use the kit's
                    // nested menu so the row remains available while choosing a unit.
                    let response = ui_kit::text_button(ui, unit_label(&r.unit), true);
                    let units = UNITS
                        .iter()
                        .map(|unit| {
                            let mut item = ui_kit::Item::action(unit, unit_label(unit), "");
                            item.checked = Some(*unit == r.unit);
                            item.radio = true;
                            item
                        })
                        .collect::<Vec<_>>();
                    if let Some(picked) = ui_kit::Menu::button_items(&response, &units) {
                        edit_cell(app, ui.ctx(), d, r, "user", UNIT, picked.id);
                    }
                }
                let mut comment = d.comments.get(&r.name).cloned().unwrap_or_else(|| r.comment.clone());
                let id = ui.make_persistent_id("menu_comment");
                let response = ui_kit::cell_editor(ui, id, &mut comment, solidcraft_ui_text::tr_label("Comment"), false);
                if response.changed() {
                    d.comments.insert(r.name.clone(), comment.clone());
                }
                if response.lost_focus() {
                    d.error = app.run("parameters.comment", json!({"name":r.name,"comment":comment})).err();
                }
            }
        });
    }
    if let Some(picked) = picked {
        match picked.id.as_str() {
            "show_model" => show_feature(app, &r.group),
            "demote" => d.redesign.demote = Some(r.name.clone()),
            "delete" => d.error = app.run("parameters.delete", json!({"name":r.name})).err(),
            "before" | "after" => {
                if let Some(params) = picked.params {
                    d.error = app.run("parameters.move", params).err();
                }
            }
            id if id == "assign-group" || id.starts_with("assign-group:") => {
                if let Some(params) = picked.params {
                    let command = if params.get("new_name").is_some() { "parameters.rename" } else { "parameters.group.assign" };
                    d.group_action = Some((command, params));
                }
            }
            _ => {}
        }
    }
    response
}

fn group_destinations(d: &ParamsDialog, row: &Row) -> ui_kit::Item {
    let mut groups = Vec::new();
    let qualified = row.name.rsplit_once('.');
    let leaf = qualified.map_or(row.name.as_str(), |(_, leaf)| leaf);
    if row.user_group.is_some() {
        let (mut item, params) = if qualified.is_some() {
            let label = tr!("parameters.hierarchy.to_named", name = leaf);
            (ui_kit::Item::action("assign-group", &label, "rename"), json!({"name":row.name,"new_name":leaf}))
        } else {
            (ui_kit::Item::action("assign-group", tr!("parameters.groups.unassign"), ""), json!({"name": row.name, "group": null}))
        };
        item.params = Some(params);
        groups.push(item);
    }
    for group in &d.user_groups {
        let Some(path) = d.group_paths.get(&group.id) else { continue };
        let id = format!("assign-group:{}", group.id);
        let item = if group.namespace {
            let new = format!("{path}.{leaf}");
            let mut item = ui_kit::Item::action(&id, &new, "rename");
            item.params = Some(json!({"name":row.name, "new_name":new}));
            item
        } else {
            // Leaving a namespace first requires an explicit move to the root.
            if qualified.is_some() {
                continue;
            }
            let mut item = ui_kit::Item::action(&id, path, "folder");
            item.params = Some(json!({"name":row.name, "group":group.id}));
            item
        };
        groups.push(item.on_if(row.user_group != Some(group.id)));
    }
    ui_kit::Item::submenu("parameter-groups", tr!("cmd.parameters.group.assign"), "folder", groups)
}

pub(super) fn group_menu(d: &mut ParamsDialog, response: &egui::Response, id: u64) {
    if !ui_kit::Menu::context_active(response) {
        return;
    }
    let Some(current) = d.user_groups.iter().find(|g| g.id == id) else { return };
    let mut excluded = BTreeSet::from([id]);
    let destination = |parent: Option<u64>, label: &str| {
        let mut item = ui_kit::Item::action(&format!("parent:{}", parent.unwrap_or_default()), label, "folder");
        item.params = Some(json!({"group":id, "name":current.name, "parent":parent}));
        item.on_if(parent != current.parent)
    };
    let mut places = vec![destination(None, tr!("parameters.hierarchy.root"))];
    for group in &d.user_groups {
        if group.parent.is_some_and(|p| excluded.contains(&p)) {
            excluded.insert(group.id);
        } else if group.namespace == current.namespace
            && group.id != id
            && let Some(path) = d.group_paths.get(&group.id)
        {
            places.push(destination(Some(group.id), path));
        }
    }
    let items = [
        ui_kit::Item::action("child", tr!("parameters.hierarchy.child"), "folder"),
        ui_kit::Item::action("rename", tr!("cmd.parameters.group.rename"), "rename"),
        ui_kit::Item::submenu("parent", tr!("parameters.hierarchy.move"), "folder", places),
        ui_kit::Item::action("delete", tr!("cmd.parameters.group.delete"), "delete"),
    ];
    let picked = {
        // User group names and already resolved captions must remain literal.
        let _names = solidcraft_ui_text::resolved_labels();
        ui_kit::Menu::context_items(response, &items)
    };
    if let Some(picked) = picked {
        match picked.id.as_str() {
            "rename" | "child" => {
                d.error = None;
                let child = picked.id == "child";
                d.group_name = Some(GroupNameDraft {
                    id: (!child).then_some(id),
                    name: if child { String::new() } else { current.name.clone() },
                    parent: if child { Some(id) } else { current.parent },
                    namespace: current.namespace,
                    focus: true,
                });
            }
            "delete" => d.group_action = Some(("parameters.group.delete", json!({"group": id}))),
            key if key.starts_with("parent:") => {
                if let Some(params) = picked.params {
                    d.group_action = Some(("parameters.group.rename", params));
                }
            }
            _ => {}
        }
    }
}

/// Keep held edits and the current selection attached to their parameter
/// across a whole subtree rename, including a change of parent.
pub(super) fn run_group_action(app: &mut SolveApp, d: &mut ParamsDialog, all: &[Row], command: &str, params: Value) {
    if command == "parameters.group.delete" && d.adding && d.new_group.is_some() && params["group"].as_u64() == d.new_group && has_draft(d) {
        refuse_add(app, d, tr!("parameters.hierarchy.finish_draft").to_owned());
        return;
    }
    let result = match app.run(command, params) {
        Ok(result) => result,
        Err(error) => {
            d.error = Some(error);
            return;
        }
    };
    d.error = None;
    if command == "parameters.rename" {
        if let (Some(old), Some(new)) = (result["from"].as_str(), result["to"].as_str()) {
            renamed(app, d, old, new);
        }
        return;
    }
    if !matches!(command, "parameters.group.create" | "parameters.group.rename") {
        return;
    }
    d.group_name = None;
    if let Some(parent) = result["group"]["parent"].as_u64() {
        d.bands.insert(format!("user-group:{parent}"), true);
    }
    if command == "parameters.group.rename"
        && result["group"]["namespace"] == true
        && let Ok(tree) = app.session.doc.user_parameter_groups.tree()
    {
        let paths: BTreeMap<_, _> = tree.into_iter().map(|(g, path, _)| (g.id, path)).collect();
        // An explicitly qualified draft can name an otherwise empty namespace.
        // Its old path is still in the dialog until the next listing refresh.
        if d.adding
            && d.new_group.is_none()
            && let Some((prefix, leaf)) = d.new_name.rsplit_once('.')
            && let Some((id, _)) = d.group_paths.iter().find(|(_, path)| path.as_str() == prefix)
            && let Some(path) = paths.get(id)
            && path != prefix
        {
            d.new_name = format!("{path}.{leaf}");
        }
        let mut pairs = Vec::new();
        for row in all {
            let Some((prefix, leaf)) = row.name.rsplit_once('.') else { continue };
            if let Some(path) = row.user_group.and_then(|id| paths.get(&id))
                && path != prefix
            {
                pairs.push((row.name.clone(), format!("{path}.{leaf}")));
            }
        }
        reconcile_renamed_drafts(app, d, &pairs, false);
    }
}

pub(super) struct GroupNameDraft {
    id: Option<u64>,
    parent: Option<u64>,
    namespace: bool,
    name: String,
    focus: bool,
}

pub(super) fn edit_group_name(ctx: &egui::Context, d: &mut ParamsDialog) {
    let Some(draft) = d.group_name.as_mut() else { return };
    let group = draft.id;
    let title = if group.is_some() { tr!("cmd.parameters.group.rename") } else { tr!("cmd.parameters.group.create") };
    let submit = if group.is_some() { tr!("ui.save") } else { tr!("ui.create") };
    let id = egui::Id::unique("sc_user_parameter_group_name");
    let (closed, action) =
        ui_kit::Confirm::new(id, "rename", title).actions(submit, tr!("ui.cancel"), None).show(ctx, !draft.name.trim().is_empty(), |ui| {
            let response = ui_kit::cell_editor(ui, id.with("name"), &mut draft.name, tr!("parameters.groups.name"), false);
            if std::mem::take(&mut draft.focus) {
                response.request_focus();
            }
            crate::scenario::publish_handle("params:user-group:name", response.rect.center());
            if draft.id.is_none() && draft.parent.is_none() {
                let toggle = ui_kit::checkbox(ui, tr!("parameters.hierarchy.namespace"), &mut draft.namespace);
                crate::scenario::publish_handle("params:user-group:namespace", toggle.rect.center());
            }
            if draft.namespace {
                let parent = draft.parent.and_then(|p| d.group_paths.get(&p)).map(|p| format!("{p}.")).unwrap_or_default();
                let name = if draft.name.trim().is_empty() { "servo" } else { draft.name.trim() };
                let example = format!("{parent}{name}.width");
                ui_kit::text(ui, &example, ui_kit::Text::Hint("parameter_path"));
            }
            if let Some(error) = &d.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("parameter_group_error"));
            }
        });
    if action == ui_kit::Action::Ok {
        d.group_action = Some(if let Some(group) = group {
            ("parameters.group.rename", json!({"group": group, "name": draft.name}))
        } else {
            ("parameters.group.create", json!({"name": draft.name, "parent":draft.parent, "namespace":draft.namespace}))
        });
    } else if closed || action == ui_kit::Action::Cancel {
        d.group_name = None;
        d.error = None;
    }
}

fn free_dimension(all: &[Row]) -> Option<String> {
    let taken: BTreeSet<_> = all.iter().map(|r| r.name.as_str()).collect();
    (1..=all.len().saturating_add(1)).map(|n| format!("d{n}")).find(|n| !taken.contains(n.as_str()))
}

pub(super) fn demote(app: &mut SolveApp, d: &mut ParamsDialog, r: &Row, all: &[Row]) -> Result<(), String> {
    if r.source == "user" {
        return Err(tr!("parameters.redesign.user_demote").to_owned());
    }
    let new = free_dimension(all).ok_or_else(|| tr!("parameters.redesign.invalid_name").to_owned())?;
    app.run_as_one(&[
        ("parameters.favorite", json!({"name":r.name,"favorite":false})),
        ("parameters.rename", json!({"name":r.name,"new_name":new})),
    ])?;
    renamed(app, d, &r.name, &new);
    d.redesign.toast = None;
    d.redesign.view = View::Dimensions;
    d.bands.insert(format!("model:{}", r.group), true);
    Ok(())
}

pub(super) fn confirm_demote(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, all: &[Row]) {
    let Some(name) = d.redesign.demote.clone() else { return };
    let Some(r) = all.iter().find(|r| r.name == name) else {
        d.redesign.demote = None;
        return;
    };
    let title = tr!("parameters.redesign.demote");
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_parameter_demote"), "rename", title)
        .actions(title, tr!("parameters.redesign.keep_name"), None)
        .show(ctx, true, |ui| {
            let text = tr!("parameters.redesign.demote_detail", name = &name, readers = &r.readers.join(", "));
            ui_kit::text(ui, &text, ui_kit::Text::Hint("demote_readers"));
        });
    if action == ui_kit::Action::Ok {
        d.error = demote(app, d, r, all).err();
    }
    if closed || action != ui_kit::Action::None {
        d.redesign.demote = None;
    }
}

pub(super) fn select_row(ui: &egui::Ui, d: &mut ParamsDialog, rows: &[&Row], row: usize, response: &egui::Response) {
    let Some(r) = rows.get(row) else { return };
    if response.clicked() {
        let modifiers = ui.input(|i| i.modifiers);
        if modifiers.shift {
            let names = selection_order(d);
            let anchor = d.redesign.anchor.as_ref().and_then(|name| names.iter().position(|n| n == name));
            let end = names.iter().position(|name| *name == r.name);
            if let (Some(anchor), Some(end)) = (anchor, end) {
                d.redesign.selected.extend(names.into_iter().take(anchor.max(end) + 1).skip(anchor.min(end)));
            } else {
                d.redesign.selected.insert(r.name.clone());
                d.redesign.anchor = Some(r.name.clone());
            }
        } else {
            if !modifiers.command {
                d.redesign.selected.clear();
            }
            if !d.redesign.selected.remove(&r.name) {
                d.redesign.selected.insert(r.name.clone());
            }
            d.redesign.anchor = Some(r.name.clone());
        }
    }
}

/// Row ranges cross section bands; only a Shift gesture needs this ordered snapshot.
fn selection_order(d: &ParamsDialog) -> Vec<String> {
    let Some((_, all)) = &d.listed else { return Vec::new() };
    let filter = d.filter.to_ascii_lowercase();
    let visible: Vec<_> = all.iter().filter(|r| d.lists(r, &filter)).collect();
    let mut sections = sections(&visible, d.sort);
    if d.redesign.view == View::Named {
        return visible_bands(d, &sections)
            .into_iter()
            .filter(|band| d.bands.get(&band.key).copied().unwrap_or(true))
            .flat_map(|band| band.rows.into_iter().map(|r| r.name.clone()))
            .collect();
    }
    if let Some(group) = &d.redesign.ordered_group
        && let Some(index) = sections.groups.iter().position(|(name, _)| *name == group)
    {
        let group = sections.groups.remove(index);
        sections.groups.insert(0, group);
    }
    sections
        .groups
        .into_iter()
        .filter(|(group, _)| d.bands.get(&format!("model:{group}")).copied().unwrap_or(!filter.is_empty()))
        .flat_map(|(_, rows)| rows.into_iter().map(|r| r.name.clone()))
        .collect()
}

pub(super) fn bulk(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    if d.redesign.selected.len() < 2 {
        return;
    }
    let selected: Vec<_> = all.iter().filter(|r| d.redesign.selected.contains(&r.name)).collect();
    if selected.len() < 2 {
        return;
    }
    let label = tr!("parameters.redesign.selected_count", count = &selected.len().to_string());
    let named = selected.iter().all(|r| named(r));
    let bar = ui_kit::SelectionBar { id: "params:bulk", label: &label, clear_label: tr!("parameters.redesign.clear_selection") }.show(
        ui,
        &[
            ui_kit::SelectionAction { label: tr!("parameters.redesign.pin"), icon: "star", enabled: named },
            ui_kit::SelectionAction { label: tr!("parameters.redesign.unpin"), icon: "star", enabled: named },
            ui_kit::SelectionAction { label: tr!("parameters.redesign.copy"), icon: "copy", enabled: true },
            ui_kit::SelectionAction {
                label: solidcraft_ui_text::tr_label("Delete"),
                icon: "delete",
                enabled: selected.iter().all(|r| r.source == "user"),
            },
        ],
    );
    for (index, favorite) in [(0, true), (1, false)] {
        if bar.actions.get(index).is_some_and(|r| r.clicked()) {
            let steps: Vec<_> = selected.iter().map(|r| ("parameters.favorite", json!({"name":r.name,"favorite":favorite}))).collect();
            d.error = app.run_as_one(&steps).err();
        }
    }
    if bar.actions.get(2).is_some_and(|r| r.clicked()) {
        let rows: Vec<_> = selected.iter().map(|r| vec![r.name.clone(), r.expression.clone(), r.unit.clone(), r.comment.clone()]).collect();
        ui.ctx().copy_text(ui_kit::write_tsv(&rows));
    }
    if bar.actions.get(3).is_some_and(|r| r.clicked()) {
        let steps: Vec<_> = selected.iter().rev().map(|r| ("parameters.delete", json!({"name":r.name}))).collect();
        d.error = app.run_as_one(&steps).err();
    }
    if bar.clear.clicked() {
        d.redesign.selected.clear();
    }
}

/// "Only unused parameters" and, while it is on, the step that deletes the rows it lists as one
/// undo step (#34311). A parameter another one reads is never listed, so a chain of unused
/// parameters goes one link at a time.
fn only_unused(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let only = ui_kit::checkbox(ui, tr!("parameters.redesign.only_unused"), &mut d.redesign.unused_only);
    crate::scenario::publish_target("params:only_unused", only.rect);
    if only.changed() {
        d.redesign.selected.clear();
        d.forget_grids(ui.ctx());
    }
    if !d.redesign.unused_only {
        return;
    }
    let filter = d.filter.to_ascii_lowercase();
    let listed: Vec<_> = all.iter().filter(|r| d.lists(r, &filter)).collect();
    let label = tr!("parameters.redesign.delete_unused", count = &listed.len().to_string());
    let delete = ui_kit::button(ui, &label, ui_kit::Button::Enabled(!listed.is_empty()));
    crate::scenario::publish_target("params:delete_unused", delete.rect);
    if delete.clicked() {
        let steps: Vec<_> = listed.iter().rev().map(|r| ("parameters.delete", json!({"name":r.name}))).collect();
        d.error = app.run_as_one(&steps).err();
        if d.error.is_none() {
            d.redesign.selected.clear();
            ui.close();
        }
    }
}

fn name_prefix(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, selected: &[&Row]) {
    let id = ui.make_persistent_id("name_prefix");
    let field = ui_kit::cell_editor(ui, id, &mut d.redesign.prefix, tr!("parameters.redesign.prefix"), false);
    crate::scenario::publish_target("params:name_prefix", field.rect);
    let apply = ui_kit::button(ui, tr!("parameters.redesign.prefix"), ui_kit::Button::Enabled(!d.redesign.prefix.is_empty()));
    crate::scenario::publish_target("params:apply_prefix", apply.rect);
    if apply.clicked() {
        if d.redesign.prefix.len() > 64 {
            d.error = Some(tr!("parameters.redesign.invalid_name").to_owned());
            return;
        }
        let targets: Vec<_> = selected
            .iter()
            .filter(|r| r.unnamed.is_none())
            .map(|r| {
                let prefix = &d.redesign.prefix;
                let name = match r.name.rsplit_once('.') {
                    Some((path, leaf)) => format!("{path}.{prefix}{leaf}"),
                    None => format!("{prefix}{}", r.name),
                };
                (r.name.clone(), name)
            })
            .collect();
        let validation = targets.iter().try_for_each(|(old, new)| validate_name(app, old, new, false));
        d.error = validation.err();
        if d.error.is_none() {
            let steps: Vec<_> = targets.iter().map(|(old, new)| ("parameters.rename", json!({"name":old,"new_name":new}))).collect();
            d.error = app.run_as_one(&steps).err();
            if d.error.is_none() {
                renamed_batch(app, d, &targets);
                ui.close();
            }
        }
    }
}

pub(super) fn states(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row], filtered: &[&Row]) {
    let visible = filtered.iter().any(|r| match d.redesign.view {
        View::Named => named(r),
        View::Dimensions => in_dimensions(r),
    });
    if !visible {
        let key = match (d.redesign.view, d.filter.is_empty() && !d.redesign.unused_only) {
            (View::Named, true) => "parameters.redesign.empty_named",
            (View::Dimensions, true) => "parameters.redesign.empty_dimensions",
            _ => "parameters.redesign.no_matches",
        };
        ui_kit::text(ui, tr(key), ui_kit::Text::Hint("empty_parameters"));
        if d.redesign.view == View::Named && ui_kit::button(ui, tr!("parameters.redesign.browse"), ui_kit::Button::Normal).clicked() {
            d.redesign.view = View::Dimensions;
        }
    }
    for r in all.iter().filter(|r| r.error.is_some()) {
        let message = tr!("parameters.redesign.row_error", name = &r.name, error = r.error.as_deref().unwrap_or_default());
        ui_kit::text(ui, &message, ui_kit::Text::Error(&r.name));
    }
    // Stored errors disable OK. A held batch must still be able to repair a cycle together.
    if all.iter().any(|r| r.error.is_some())
        && !app.preferences.parameters_apply_live
        && !held(d, all).is_empty()
        && ui_kit::button(ui, solidcraft_ui_text::tr_label("Apply"), ui_kit::Button::Normal).clicked()
    {
        apply_held(app, d, all);
    }
    if let Some((revision, message)) = d.redesign.toast.clone() {
        if revision == app.session.revision {
            // Undo first, on the right; the words wrap in the room left, so the line never
            // widens the window (#42085). The row gets a height of its own: placed straight in
            // the body it would take all the height left and centre its content in it.
            let room = egui::vec2(ui.available_width(), 0.0);
            ui.allocate_ui_with_layout(room, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let undo = ui_kit::button(ui, solidcraft_ui_text::tr_label("Undo"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:named_toast:undo", undo.rect);
                if undo.clicked() {
                    d.error = app.run("edit.undo", json!({})).err();
                    d.redesign.toast = None;
                }
                ui_kit::text(ui, &message, ui_kit::Text::Hint("named_toast"));
            });
        } else {
            d.redesign.toast = None;
        }
    }
    if d.redesign.view == View::Named {
        let toggle = ui_kit::button(ui, tr!("parameters.redesign.compact"), ui_kit::Button::Normal);
        crate::scenario::publish_target("params:key:toggle", toggle.rect);
        if toggle.clicked() {
            d.redesign.compact = if d.redesign.compact.is_some() {
                None
            } else {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
                Some(all.iter().filter(|r| named(r) && r.favorite && !r.read_only).map(|r| (r.name.clone(), r.expression.clone())).collect())
            };
        }
        compact(app, ui, d, all);
    }
}

/// The range set for `r`'s slider, in the unit its row shows.
fn slider_range(app: &SolveApp, r: &Row) -> Option<SliderRange> {
    app.session.doc.slider_ranges.get(&r.name)?.in_unit(&r.unit)
}

/// The ends of the slider of a parameter that is at `value`. An end its range leaves out is twice
/// the value away from zero, as for a slider without a range, and always past the other end. The
/// slider counts its steps from its low end; its high end is the last step within the range.
pub(super) fn slider_ends(value: f64, range: Option<&SliderRange>) -> (f64, f64) {
    let extent = value.abs().max(1.0) * 2.0;
    let Some(range) = range else { return (-extent, extent) };
    let whole = |v: f64| range.step.map_or(v, |step| (v / step).ceil() * step);
    let (low, high) = match (range.min, range.max) {
        (Some(min), Some(max)) => (min, max),
        (Some(min), None) => (min, if extent > min { min + whole(extent - min) } else { min + whole(extent) }),
        (None, Some(max)) => (if -extent < max { -whole(extent) } else { max - whole(extent) }, max),
        (None, None) => (-whole(extent), whole(extent)),
    };
    // A last step that ends on the maximum but for rounding counts.
    (low, range.step.map_or(high, |step| (low + ((high - low) / step + 1e-9).floor() * step).min(high)))
}

/// `v` without the digits that changing units, or adding steps to `from`, leaves behind
/// (0.30000000000000004, or 5.5e-17 where steps from -0.3 meet at zero). What rounding leaves is as
/// small as the larger of the two numbers allows, so a small number beside a small `from` stays.
pub(super) fn without_dust(v: f64, from: f64) -> f64 {
    let scale = v.abs().max(from.abs());
    if scale == 0.0 || !scale.is_finite() {
        return v;
    }
    let decimals = (13.0 - cad_geom::det::log10(scale).floor()).clamp(0.0, 340.0) as usize;
    // Adding zero makes a negative zero an ordinary one.
    format!("{v:.decimals$}").parse().map_or(v, |clean: f64| clean + 0.0)
}

/// The open boxes for the range of a slider.
#[derive(Clone, Debug, Default, PartialEq)]
struct RangeBoxes {
    /// The parameter's name.
    name: String,
    texts: [String; 3],
    /// What the boxes hold for the saved range: a box that holds something else was typed in.
    saved: [String; 3],
    /// The … was clicked: they close once what was typed is saved, and these open instead.
    closing: Option<Option<Box<RangeBoxes>>>,
}

/// What the three range boxes hold for `range`: its smallest value, its largest and its step.
fn range_texts(range: Option<&SliderRange>) -> [String; 3] {
    let text = |v: Option<f64>| v.map(|v| without_dust(v, 0.0).to_string()).unwrap_or_default();
    range.map_or_else(Default::default, |range| [text(range.min), text(range.max), text(range.step)])
}

/// Opens and closes the boxes for the range of `r`'s slider.
fn range_button(app: &SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, r: &Row) {
    let open = d.redesign.range_open.as_ref().is_some_and(|boxes| boxes.name == r.name);
    let button = ui_kit::compact_button(ui, "…", tr!("parameters.slider_range"), true, open);
    crate::scenario::publish_target(&format!("params:key:range:{}", r.name), button.rect);
    if button.clicked() {
        let texts = range_texts(slider_range(app, r).as_ref());
        let next = (!open).then(|| RangeBoxes { name: r.name.clone(), saved: texts.clone(), texts, closing: None });
        // The click takes the keyboard from a box in this same frame: its text is saved first.
        match &mut d.redesign.range_open {
            Some(boxes) => boxes.closing = Some(next.map(Box::new)),
            None => d.redesign.range_open = next,
        }
    }
}

/// The boxes for the smallest value, the largest and the step of `r`'s slider, while they are open.
/// Leaving a box, or Enter, sets them; three empty boxes take the range off.
fn range_fields(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, r: &Row) {
    let Some(mut boxes) = d.redesign.range_open.take_if(|boxes| boxes.name == r.name) else { return };
    // A range set elsewhere since shows in the boxes nobody typed in.
    let show_saved = |boxes: &mut RangeBoxes, now: [String; 3]| {
        for ((text, saved), now) in boxes.texts.iter_mut().zip(&boxes.saved).zip(&now) {
            if text == saved {
                text.clone_from(now);
            }
        }
        boxes.saved = now;
    };
    let range = slider_range(app, r);
    show_saved(&mut boxes, range_texts(range.as_ref()));
    let mut commit = boxes.closing.is_some();
    for (text, label) in boxes.texts.iter_mut().zip(["Minimum", "Maximum", "Step"]) {
        ui_kit::row(ui, solidcraft_ui_text::tr_label(label), |ui| {
            let id = ui.make_persistent_id(("slider_range", label));
            let response = ui_kit::cell_editor(ui, id, text, tr!("parameters.slider_no_limit"), false);
            crate::scenario::publish_target(&format!("params:key:range:{label}:{}", r.name), response.rect);
            commit |= response.lost_focus() || enter_for(ui, response.has_focus());
        });
    }
    let mut refused = false;
    if commit && boxes.texts != boxes.saved {
        // A box nobody typed in keeps its exact number, not the one its text shows.
        let kept = range.map_or([None; 3], |range| [range.min, range.max, range.step]);
        let number = |at: usize| -> Option<Option<f64>> {
            let (text, saved) = (boxes.texts.get(at)?, boxes.saved.get(at)?);
            if text == saved {
                return kept.get(at).copied();
            }
            let text = text.trim().strip_suffix(&r.unit).unwrap_or(text.trim()).trim();
            if text.is_empty() { Some(None) } else { text.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some) }
        };
        d.error = match (number(0), number(1), number(2)) {
            (Some(min), Some(max), Some(step)) => {
                let set = [min, max, step].iter().any(Option::is_some);
                let slider = if set { json!({"min": min, "max": max, "step": step, "unit": r.unit}) } else { json!(null) };
                app.run("parameters.favorite", json!({"name": r.name, "favorite": r.favorite, "slider": slider})).err()
            }
            _ => Some(tr!("parameters.slider_range_numbers").to_owned()),
        };
        refused = d.error.is_some();
        if !refused {
            boxes.saved = range_texts(slider_range(app, r).as_ref());
            boxes.texts.clone_from(&boxes.saved);
        }
    }
    // Text that was refused stays in its box, with the reason.
    d.redesign.range_open = match boxes.closing.take() {
        Some(next) if !refused => next.map(|next| *next),
        _ => Some(boxes),
    };
}

/// The explicitly permitted compact-window fallback. Uses the same held/live edit path.
fn compact(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let Some(originals) = d.redesign.compact.take() else { return };
    let rows = || all.iter().filter(|r| named(r) && r.favorite);
    d.redesign.range_open.take_if(|boxes| !rows().any(|r| r.name == boxes.name));
    for r in all.iter().filter(|r| named(r) && r.favorite) {
        ui.push_id(("key_field", &r.name), |ui| {
            let changed = !r.read_only && originals.get(&r.name).is_some_and(|original| d.editing.get(&r.name).unwrap_or(&r.expression) != original);
            let label = if changed { tr!("parameters.redesign.changed_key", name = &r.name) } else { r.name.clone() };
            let has_slider = !r.read_only && r.text.is_none();
            // The name takes the width it is given, so the button at the right end goes first.
            let line = egui::vec2(ui.available_width(), solidcraft_theme::Tokens::get().form_close_size);
            ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if has_slider {
                    range_button(app, ui, d, r);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui_kit::text(ui, &label, ui_kit::Text::MonoCell);
                });
            });
            ui_kit::text(ui, &r.comment, ui_kit::Text::Hint("key_comment"));
            if r.read_only {
                let shown = show_value(r);
                let tip = if r.expression.is_empty() || r.expression == shown { shown.clone() } else { format!("{shown}\n{}", r.expression) };
                let response = ui_kit::value_cell_with_tooltip(ui, &shown, &format!("key_value:{}", r.name), r.error.is_some(), &tip);
                crate::scenario::publish_target(&format!("params:key:{}", r.name), response.rect);
                return;
            }
            let id = ui.make_persistent_id("expression");
            let mut expression = d.editing.get(&r.name).cloned().unwrap_or_else(|| r.expression.clone());
            let response = ui_kit::cell_editor(ui, id, &mut expression, "Expression", false);
            crate::scenario::publish_target(&format!("params:key:{}", r.name), response.rect);
            let completed = complete(ui, &response, &mut expression);
            let mut commit = !completed && (enter_for(ui, response.has_focus() || response.lost_focus()) || response.lost_focus());
            let numeric_text = expression.trim().strip_suffix(&r.unit).unwrap_or(expression.trim()).trim();
            let mut numeric = numeric_text.parse::<f64>().ok().filter(|v| v.is_finite());
            if let Some(value) = numeric.as_mut() {
                let range = slider_range(app, r);
                // A slider with a range of its own keeps its ends while it is dragged (#28295).
                let held = ui.make_persistent_id("slider_held");
                if !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
                    ui.data_mut(|m| m.insert_temp(held, *value));
                }
                let from = if range.is_some() { ui.data(|m| m.get_temp(held)).unwrap_or(*value) } else { *value };
                let (low, high) = slider_ends(from, range.as_ref());
                if low.is_finite() && high.is_finite() {
                    let step = range.as_ref().and_then(|range| range.step);
                    let options = ui_kit::Slider { format: |v| format!("{v:.3}"), show_value: false, step, ..Default::default() };
                    let response = if range.is_some() {
                        // A value typed past the range stays until the slider is moved.
                        ui_kit::slider_preserving(ui, value, low..=high, options)
                    } else {
                        ui_kit::slider(ui, value, low..=high, options)
                    };
                    crate::scenario::publish_target(&format!("params:key:slider:{}", r.name), response.rect);
                    if response.changed() {
                        let shown = if step.is_some() { without_dust(*value, low) } else { *value };
                        expression = shown.to_string();
                    }
                    commit |= response.drag_stopped() || response.clicked() || (response.changed() && !ui.input(|i| i.pointer.any_down()));
                }
            }
            if expression != r.expression {
                d.editing.insert(r.name.clone(), expression.clone());
            }
            if commit {
                edit_cell(app, ui.ctx(), d, r, "fav", EXPRESSION, expression);
            }
            if has_slider {
                range_fields(app, ui, d, r);
            }
        });
    }
    let reset = ui_kit::button(ui, solidcraft_ui_text::tr_label("Reset"), ui_kit::Button::Normal);
    crate::scenario::publish_target("params:key:reset", reset.rect);
    if reset.clicked() {
        let edits: Vec<_> = all
            .iter()
            .filter(|r| !r.read_only)
            .filter_map(|r| {
                let original = originals.get(&r.name)?;
                (d.editing.get(&r.name).unwrap_or(&r.expression) != original).then(|| ui_kit::Edit::Set {
                    row: ui_kit::RowRef::Existing(r.name.clone()),
                    col: EXPRESSION,
                    text: original.clone(),
                })
            })
            .collect();
        let rows: Vec<_> = all.iter().collect();
        apply_grid(app, ui.ctx(), d, &rows, "fav", ui_kit::GridOutput { edits, ..Default::default() });
    }
    d.redesign.compact = Some(originals);
}

fn edit_cell(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, r: &Row, salt: &str, col: usize, text: String) {
    let edit = ui_kit::Edit::Set { row: ui_kit::RowRef::Existing(r.name.clone()), col, text };
    apply_grid(app, ctx, d, &[r], salt, ui_kit::GridOutput { edits: vec![edit], ..Default::default() });
}
