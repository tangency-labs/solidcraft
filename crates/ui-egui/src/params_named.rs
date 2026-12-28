//! Presentation of Dimension → Named → Key. All document edits use existing commands.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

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
    pub restored: bool,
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
    prefix: String,
    /// Original key expressions while the compact editor is open.
    pub compact: Option<BTreeMap<String, String>>,
    pub(super) toast: Option<(u64, String)>,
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

pub(super) fn remember_view(ctx: &egui::Context, view: View) {
    ctx.data_mut(|m| m.insert_persisted(view_id(), view == View::Dimensions));
}

pub(super) fn named(r: &Row) -> bool {
    r.unnamed.is_none() && (r.source == "user" || !auto_name(&r.name))
}

fn auto_name(name: &str) -> bool {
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
            d.workbench.reset_document();
            d.redesign.selected.clear();
            d.redesign.anchor = None;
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
    } else if d.workbench.compact_table && d.workbench.show_comments_col {
        &[STAR, NAME, EXPRESSION, VALUE, UNIT, COMMENT, ACTIONS]
    } else if d.workbench.compact_table {
        &[STAR, NAME, EXPRESSION, VALUE, UNIT, ACTIONS]
    } else if d.workbench.wide || d.workbench.show_comments_col {
        &[STAR, NAME, EXPRESSION, VALUE, UNIT, COMMENT, USED, ACTIONS]
    } else {
        &[STAR, NAME, EXPRESSION, VALUE, UNIT, USED, ACTIONS]
    }
}

#[cfg(test)]
pub(super) fn columns(name_floor: f32, unit_width: f32, order: &[usize], tree_depth: usize) -> Vec<ui_kit::GridColumn> {
    columns_for_tree(name_floor, unit_width, order, false, tree_depth)
}

/// Column widths for Parameter Manager tables. When `tree_mode` is active (Groups view on
/// non-narrow layouts), `STAR` uses a minimal `TreeMetrics`-derived width so `NAME` begins
/// directly at depth-0 `connector_end_x` and each row computes its own per-depth `TreeRowLayout`
/// without a global max-depth dead gutter.
pub(super) fn columns_for_tree(name_floor: f32, unit_width: f32, order: &[usize], tree_mode: bool, _tree_depth: usize) -> Vec<ui_kit::GridColumn> {
    let t = solidcraft_theme::Tokens::get();
    let mut all = parameter_columns(name_floor, unit_width);
    if order.contains(&MEASURES)
        && let Some(actions) = all.get_mut(ACTIONS)
    {
        *actions =
            ui_kit::GridColumn::new("actions", "Actions", 0.0, ui_kit::CellKind::Custom).icon_only().min_content_width(t.form_label_width * 1.5);
    }
    all.push(ui_kit::GridColumn::new("used_by", tr!("parameters.redesign.used_by"), 0.5, ui_kit::CellKind::Custom));
    all.push(ui_kit::GridColumn::new("measures", tr!("parameters.redesign.measures"), 1.5, ui_kit::CellKind::ReadOnly).flex());
    if !order.contains(&MEASURES) {
        let narrow = !order.contains(&UNIT);
        let compact = !narrow && !order.contains(&USED);
        if !narrow && tree_mode {
            let m = ui_kit::TreeMetrics::from_tokens(&t);
            let tight_star = (m.origin_offset + m.connector_arm - t.space_4 - t.space_8 * 2.0).max(6.0);
            all[STAR] = all[STAR].clone().min_content_width(tight_star);
        }
        all[NAME] = ui_kit::GridColumn::new("name", "Name", 2.45, ui_kit::CellKind::Text).flex().min_content_width(name_floor);
        all[EXPRESSION] = ui_kit::GridColumn::new("expression", "Expression", 2.20, ui_kit::CellKind::Expression)
            .flex()
            .edit_on_click()
            .min_content_width(if narrow {
                72.0
            } else if compact {
                96.0
            } else {
                116.0
            });
        // Compact flex weight so calculated values fit cleanly without starving Name and Expression on wide monitors.
        all[VALUE] =
            ui_kit::GridColumn::new("value", "Value", 0.35, ui_kit::CellKind::ReadOnly).flex().min_content_width(if narrow { 92.0 } else { 76.0 });
        all[USED] = all[USED].clone().min_content_width(48.0);
    }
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

pub(super) fn name_editor(app: &SolveApp, ui: &mut egui::Ui, r: &Row, id: egui::Id, text: &mut String, sheet: &params::State) -> ui_kit::CellEditor {
    let problem = validate_name(app, &r.name, &sheet.initial_name(&r.name, text), !named(r)).err();
    if !named(r) {
        ui_kit::PopupList::prepare_input(ui, id);
    }
    let response = ui_kit::cell_editor(ui, id, text, "Name", problem.is_some());
    if !named(r) {
        let suggestions = suggestions(r);
        let kind = tr!("parameters.redesign.suggestions");
        let color = solidcraft_theme::Tokens::get().form_ink;
        let current_text = text.clone();
        let options: Vec<_> = suggestions.iter().map(|s| ui_kit::PopupOption { text: s, detail: "", kind, color }).collect();
        if let Some(index) = ui_kit::PopupList::new(id.with("suggestions"), response.rect, &current_text, &options)
            .editor_id(id)
            .hint(problem.as_deref().unwrap_or(tr!("parameters.redesign.name_hint")))
            .show(ui, &response)
            && let Some(suggestion) = suggestions.get(index)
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
    for slot in [&mut d.workbench.inspected, &mut d.workbench.focus_created, &mut d.workbench.naming_created, &mut d.workbench.scroll_to_param] {
        if let Some(old) = slot.as_deref()
            && let Some(new) = mapping.get(old)
        {
            *slot = Some((*new).to_owned());
        }
    }
    if let Some((name, ..)) = &mut d.workbench.slider
        && let Some(new) = mapping.get(name.as_str())
    {
        *name = (*new).to_owned();
    }
    rekey_map(&mut d.editing, &mapping);
    rekey_map(&mut d.comments, &mapping);
    rekey_map(&mut d.applying, &mapping);
    rekey_map(&mut d.applied, &mapping);
    if let Some(originals) = &mut d.redesign.compact {
        rekey_map(originals, &mapping);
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
    let cell_w = ui.available_width().max(24.0);
    let text_response = ui_kit::text(ui, &r.readers.len().to_string(), ui_kit::Text::Cell);
    let hit_rect = egui::Rect::from_min_size(text_response.rect.min, egui::vec2(cell_w.max(text_response.rect.width()), text_response.rect.height()));
    let response = ui.interact(hit_rect, text_response.id.with("cell_hit"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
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
            } else if app.session.doc.param(reader).is_some() || app.session.doc.text_param(reader).is_some() {
                let all_rows = d.listed.as_ref().map(|(_, rows)| rows.clone()).unwrap_or_default();
                params::actions::navigate_to_parameter(d, &all_rows, &app.session.doc.components, reader);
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
        items.push(ui_kit::Item::action("duplicate", tr!("parameters.actions.duplicate"), "copy"));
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
            "duplicate" => params::actions::duplicate_parameter(app, d, r),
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

/// Keep held edits and the current selection attached to their parameter
/// across a whole subtree rename, including a change of parent.
pub(super) fn run_group_action(app: &mut SolveApp, d: &mut ParamsDialog, all: &[Row], command: &str, params: Value) {
    if command == "__quick_add__" {
        params::actions::quick_add(app, d, params["group"].as_u64());
        return;
    }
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
        // An explicitly qualified draft can name an otherwise empty or bound namespace.
        // Its old path is still in the dialog until the next listing refresh.
        if d.adding
            && let Some((prefix, leaf)) = d.new_name.trim().rsplit_once('.')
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
    pub(super) id: Option<u64>,
    pub(super) parent: Option<u64>,
    pub(super) namespace: bool,
    pub(super) name: String,
    pub(super) focus: bool,
    pub(super) impact: Option<(usize, usize)>,
}

pub(super) fn new_group(d: &mut ParamsDialog) {
    d.error = None;
    d.group_name = Some(GroupNameDraft { id: None, name: String::new(), focus: true, parent: None, namespace: false, impact: None });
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
                if let Some((params, refs)) = draft.impact
                    && params > 0
                {
                    let p_s = params.to_string();
                    let r_s = refs.to_string();
                    let note = tr!("parameters.tree.rename_impact", params = &p_s, refs = &r_s);
                    ui_kit::text(ui, &note, ui_kit::Text::Hint("parameter_rename_impact"));
                }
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
        d.group_action = None;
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

pub(super) fn select_row(ui: &egui::Ui, d: &mut ParamsDialog, rows: &[&Row], row: usize, response: &egui::Response, defer_inspect: bool) {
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
        if d.redesign.ranges {
            d.workbench.inspected = None;
            d.workbench.pending_inspect = None;
            return;
        }
        let next_inspected = d.redesign.selected.contains(&r.name).then(|| r.name.clone());
        if defer_inspect && d.workbench.inspected.is_none() && d.workbench.inspector_enabled {
            if let Some(name) = next_inspected {
                let clicked_at = ui.ctx().input(|i| i.time);
                let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
                d.workbench.pending_inspect = Some((name, clicked_at));
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(delay + 0.01));
            } else {
                d.workbench.pending_inspect = None;
            }
        } else {
            if next_inspected != d.workbench.inspected {
                d.workbench.clear_tag_draft();
            }
            d.workbench.inspected = next_inspected;
            d.workbench.pending_inspect = None;
        }
    }
}

/// Row ranges cross section bands; only a Shift gesture needs this ordered snapshot.
fn selection_order(d: &ParamsDialog) -> Vec<String> {
    let Some((_, all)) = &d.listed else { return Vec::new() };
    let filter = d.filter.to_ascii_lowercase();
    let visible: Vec<_> = all.iter().filter(|r| params::model::matches_row(d, r)).collect();
    let mut sections = params::model::filtered_sections(&visible, d);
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

pub(super) fn name_prefix(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, selected: &[&Row]) {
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

/// True when the active filter explicitly pins an existing user group (`GroupId` / `Scope::Group`)
/// or `Ungrouped` in the Groups view without additional non-group filters, so an empty pinned
/// folder is already displayed in the table and should not also show `"No matching rows."`.
pub(super) fn has_visible_pinned_group_band(d: &ParamsDialog) -> bool {
    if d.redesign.view != View::Named || d.workbench.favorites {
        return false;
    }
    if !d.filter.trim().is_empty() || d.workbench.chip != params::model::FilterChip::All || !d.workbench.tag_filters.is_empty() {
        return false;
    }
    let only_group_pins = d.workbench.search_filters.iter().all(|f| {
        matches!(f, params::model::SearchFilter::GroupId(id) if d.group_paths.contains_key(id)) || matches!(f, params::model::SearchFilter::Ungrouped)
    });
    if !only_group_pins {
        return false;
    }
    let has_chip_pin = !d.workbench.search_filters.is_empty();
    let has_scope_pin = matches!(d.workbench.scope, params::Scope::Group(id) if d.group_paths.contains_key(&id));
    has_chip_pin || has_scope_pin
}

pub(super) fn states(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row], filtered: &[&Row]) {
    let visible = filtered.iter().any(|r| named(r) == (d.redesign.view == View::Named));
    let is_filtered = d.workbench.filtered(&d.filter);
    if !visible && !has_visible_pinned_group_band(d) {
        let key = match (d.redesign.view, !is_filtered) {
            (View::Named, true) => "parameters.redesign.empty_named",
            (View::Dimensions, true) => "parameters.redesign.empty_dimensions",
            _ => "parameters.redesign.no_matches",
        };
        ui_kit::text(ui, tr(key), ui_kit::Text::Hint("empty_parameters"));
        ui.horizontal(|ui| {
            if is_filtered {
                let clear = ui_kit::button(ui, tr!("parameters.search.clear_all"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:search:empty_clear", clear.rect);
                if clear.clicked() {
                    d.workbench.clear_filters(&mut d.filter);
                    d.workbench.scope = params::Scope::All;
                }
            }
            if d.redesign.view == View::Named {
                if !d.workbench.favorites {
                    let add = ui_kit::icon_label_button(ui, tr!("parameters.tree.add_parameter"), "plus", true, false);
                    crate::scenario::publish_target("params:search:empty_add", add.rect);
                    if add.clicked() {
                        let target = if let params::Scope::Group(id) = d.workbench.scope { Some(id) } else { None };
                        params::tree_presenter::begin_inline_add_in_group(app, d, target);
                    }
                }
                if ui_kit::button(ui, tr!("parameters.redesign.browse"), ui_kit::Button::Normal).clicked() {
                    d.redesign.view = View::Dimensions;
                }
            }
        });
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
            ui.horizontal(|ui| {
                ui_kit::text(ui, &message, ui_kit::Text::Hint("named_toast"));
                if ui_kit::button(ui, solidcraft_ui_text::tr_label("Undo"), ui_kit::Button::Normal).clicked() {
                    d.error = app.run("edit.undo", json!({})).err();
                    d.redesign.toast = None;
                }
            });
        } else {
            d.redesign.toast = None;
        }
    }
    if d.redesign.view == View::Named && (d.workbench.favorites || all.iter().any(|r| named(r) && r.favorite)) {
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
    } else {
        d.redesign.compact = None;
    }
}

/// The explicitly permitted compact-window fallback. Uses the same held/live edit path.
fn compact(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let Some(originals) = d.redesign.compact.take() else { return };
    for r in all.iter().filter(|r| named(r) && r.favorite) {
        ui.push_id(("key_field", &r.name), |ui| {
            let changed = !r.read_only && originals.get(&r.name).is_some_and(|original| d.editing.get(&r.name).unwrap_or(&r.expression) != original);
            let label = if changed { tr!("parameters.redesign.changed_key", name = &r.name) } else { r.name.clone() };
            ui_kit::text(ui, &label, ui_kit::Text::MonoCell);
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
                let extent = value.abs().max(1.0) * 2.0;
                if extent.is_finite() {
                    let response = ui_kit::slider(
                        ui,
                        value,
                        -extent..=extent,
                        ui_kit::Slider { format: |v| format!("{v:.3}"), show_value: false, ..Default::default() },
                    );
                    crate::scenario::publish_target(&format!("params:key:slider:{}", r.name), response.rect);
                    if response.changed() {
                        expression = value.to_string();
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

pub(super) fn edit_cell(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, r: &Row, salt: &str, col: usize, text: String) {
    let edit = ui_kit::Edit::Set { row: ui_kit::RowRef::Existing(r.name.clone()), col, text };
    apply_grid(app, ctx, d, &[r], salt, ui_kit::GridOutput { edits: vec![edit], ..Default::default() });
}
