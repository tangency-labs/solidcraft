//! Classic ribbon placement and interaction for the command-search description.

use cad_geom::det::DetMath;

#[cfg(test)]
use crate::modules::command_search::command_score;
use crate::modules::command_search::{CommandSearch, SearchResults, TypedResult, edit_distance};
pub use crate::modules::command_search::{SearchMatch as Row, score, search};
use crate::ui_intent::{Act, Intent, Module, NodeId, Phase, ValueData};
use crate::ui_kit::present::command_search::CommandRow;
use crate::ui_kit::{Container, Surface};
use egui::{Pos2, Rect, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::command_specs;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use crate::{SolveApp, ui_kit};
use solidcraft_theme::Tokens;

/// How many recent commands are kept.
const RECENT: usize = 12;
pub(crate) const MAX_QUERY: usize = 4096;
pub(crate) const MAX_RESULTS: usize = 80;

#[derive(Default)]
pub struct ShortcutBox {
    /// Fallback anchor when there is no ribbon (headless tests).
    at: Option<Pos2>,
    /// The highlighted row.
    index: usize,
    /// What is typed.
    pub text: String,
    pub(crate) query_revision: u64,
    /// Ask the field for focus on the next frame. Set when the box opens, then cleared.
    /// Requesting focus on every frame restarts the text edit's held key, so a Wayland
    /// repeat never sees the release and the key keeps repeating after the app loses focus (#724).
    pub(crate) focus: bool,
    /// Most recent first.
    pub recent: Vec<String>,
    pub pinned: Vec<String>,
    design: std::cell::RefCell<Option<(u64, u64, String, Vec<DesignRow>)>>,
    /// The last ranking of the commands, reused while its query and inputs are unchanged.
    pub(crate) ranking: std::cell::RefCell<Option<crate::modules::command_search::Ranking>>,
    /// Retained paint content while closing; the public query still clears immediately.
    closing_text: String,
    /// The pointer moved while the box was open: only then does a hovered result reveal its
    /// place, not when the results appear under a resting pointer.
    moved: bool,
    /// The command whose place the ribbon shows (#7287).
    pub reveal: Option<Reveal>,
    /// The commands search leaves out (#9734), worked out at one revision of the design: whether
    /// a command opens a dialog depends on the design and the selection.
    pub(crate) hidden: Option<(u64, Arc<BTreeSet<&'static str>>)>,
}

/// A command the ribbon points out: its button pulses, or its section's drop-down opens on its
/// row with its tooltip, or (once started) its section label pulses.
#[derive(Clone, Debug)]
pub struct Reveal {
    pub id: &'static str,
    /// When it started (egui input time, seconds).
    pub since: f64,
    /// Shown while a search result is hovered; then the drop-down and tooltip stay open, and
    /// the ribbon goes back to `back` when the pointer leaves the results.
    pub preview: bool,
    /// The tab to return to after a preview.
    pub back: String,
}

/// How long a reveal pulses, in seconds: two blinks.
pub const REVEAL_PULSE: f64 = 1.2;

impl Reveal {
    /// The pulse's strength at `now`: 0 to 1 and back twice over `REVEAL_PULSE`, then 1 for a
    /// preview (it stays marked while hovered) and 0 for a started command. Without animations
    /// a preview is marked steadily and a start isn't pulsed.
    pub fn strength(&self, now: f64, animate: bool) -> f32 {
        let t = now - self.since;
        if !animate || !(0.0..REVEAL_PULSE).contains(&t) {
            return if self.preview { 1.0 } else { 0.0 };
        }
        (0.5 - 0.5 * (t / REVEAL_PULSE * 4.0 * std::f64::consts::PI).det_cos()) as f32
    }
}

/// Shows the hovered result's place in the ribbon (#7287): its tab, then its button or its
/// section drop-down row. `None` ends a preview and goes back to the tab the user was on.
pub(crate) fn preview(app: &mut SolveApp, now: f64, id: Option<&'static str>) {
    let Some(id) = id else {
        end_preview(app);
        return;
    };
    if app.sbox.reveal.as_ref().is_some_and(|r| r.preview && r.id == id) {
        return;
    }
    let back = match app.sbox.reveal.take() {
        Some(r) if r.preview => r.back,
        _ => app.ui.tab.clone(),
    };
    app.ui.tab = back.clone();
    if let Some(tab) = crate::workspace::command_tab(app, id) {
        app.ui.tab = tab.into();
    }
    app.sbox.reveal = Some(Reveal { id, since: now, preview: true, back });
}

fn end_preview(app: &mut SolveApp) {
    if let Some(r) = app.sbox.reveal.take_if(|r| r.preview) {
        app.ui.tab = r.back;
    }
}

impl ShortcutBox {
    pub(crate) fn set_query(&mut self, query: String) {
        if query != self.text {
            self.text = query;
            self.query_revision = self.query_revision.saturating_add(1);
        }
    }

    pub fn prefs(&self) -> Value {
        json!({ "recent": self.recent, "pinned": self.pinned })
    }
    pub fn load(&mut self, v: &Value) {
        let list = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().take(64).filter_map(|x| x.as_str().filter(|s| s.len() <= 256).map(str::to_string)).collect())
                .unwrap_or_default()
        };
        self.recent = list("recent");
        self.pinned = list("pinned");
    }
    /// A command was run from the box: it goes to the front of the recent list.
    pub fn used(&mut self, id: &str) {
        // Kept under the command's own id, however it was typed (`SOLID.Box`).
        let Some(id) = solidcraft_engine::find_command(id).map(|c| c.id) else {
            return;
        };
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(RECENT);
    }
    pub fn toggle_pin(&mut self, id: &str) {
        if self.pinned.iter().any(|p| p == id) {
            self.pinned.retain(|p| p != id);
        } else {
            self.pinned.push(id.to_string());
        }
    }
}

/// Whether search lists command `c` (#9734): it has a place in the ribbon, runs with no values,
/// or starting it does something of its own (a dialog, a tool, the Render workspace's settings,
/// the Drawing workspace's options panel, values `start` gives it). The rest exist for scripts and
/// agents; picking one only fails with a missing value ("`name` is required"), so search leaves
/// them out unless their exact id is typed.
pub(crate) fn listed(app: &SolveApp, c: &solidcraft_engine::CommandSpec) -> bool {
    crate::workspace::destination(c).is_some()
        || !needs_values(c.id)
        || app.starts_its_own_way(c.id)
        || crate::drawing_workspace::can_open_options(c.id)
}

/// The commands search leaves out now: the ones `listed` refuses.
pub(crate) fn hidden_now(app: &SolveApp) -> Arc<BTreeSet<&'static str>> {
    Arc::new(command_specs().into_iter().filter(|c| !listed(app, c)).map(|c| c.id).collect())
}

/// Work out again, when the design or the selection changed, which commands search leaves out.
fn refresh_hidden(app: &mut SolveApp) {
    if app.sbox.hidden.as_ref().is_none_or(|(revision, _)| *revision != app.session.revision) {
        let hidden = hidden_now(app);
        app.sbox.hidden = Some((app.session.revision, hidden));
    }
}

/// Whether command `id` refuses to run without values: its input schema requires a key. A
/// command without a schema yet (`schema/unconverted.txt`) counts as running without, so search
/// keeps listing it as before.
fn needs_values(id: &str) -> bool {
    static NEEDING: OnceLock<BTreeSet<&'static str>> = OnceLock::new();
    NEEDING
        .get_or_init(|| {
            command_specs()
                .into_iter()
                .filter(|c| {
                    c.contract
                        .and_then(|contract| serde_json::to_value(contract.input_schema()).ok())
                        .is_some_and(|schema| requires(&schema, &schema, 0))
                })
                .map(|c| c.id)
                .collect()
        })
        .contains(id)
}

/// Whether a JSON Schema requires a key: `required` names one, every `anyOf` or `oneOf` branch
/// does, or an `allOf` part does. `$ref`s into the root's `$defs` are followed, to a bounded depth.
fn requires(schema: &Value, root: &Value, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    if let Some(target) = schema.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/"))
        && root.get("$defs").and_then(|d| d.get(target)).is_some_and(|s| requires(s, root, depth + 1))
    {
        return true;
    }
    let branches = |key: &str| schema.get(key).and_then(Value::as_array).filter(|b| !b.is_empty());
    schema.get("required").and_then(Value::as_array).is_some_and(|r| !r.is_empty())
        || ["anyOf", "oneOf"].iter().any(|k| branches(k).is_some_and(|b| b.iter().all(|s| requires(s, root, depth + 1))))
        || branches("allOf").is_some_and(|b| b.iter().any(|s| requires(s, root, depth + 1)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DesignTarget {
    Feature { id: u64, placement: Option<(u64, Vec<u64>)> },
    Sketch { id: u64, placement: Option<(u64, Vec<u64>)> },
    Construction(u64),
    Body(String),
    Component { id: u64, path: Vec<u64> },
    Occurrence { component: u64, path: Vec<u64> },
    Parameter(String),
    Joint(u64),
    NamedView(String),
}

#[derive(Clone, Debug)]
pub(crate) struct DesignRow {
    pub(crate) label: String,
    pub(crate) detail: String,
    pub(crate) icon: &'static str,
    pub(crate) target: DesignTarget,
}

pub(crate) fn bounded(text: &str) -> String {
    text.chars().take(MAX_QUERY).collect()
}

pub(crate) fn design_badge_key(target: &DesignTarget) -> &'static str {
    match target {
        DesignTarget::Feature { .. } => "search.feature",
        DesignTarget::Sketch { .. } => "ui.sketch",
        DesignTarget::Construction(_) => "ui.construction",
        DesignTarget::Body(_) => "render.pick_body",
        DesignTarget::Component { .. } => "render.pick_component",
        DesignTarget::Occurrence { .. } => "ui.placement",
        DesignTarget::Parameter(_) => "search.parameter",
        DesignTarget::Joint(_) => "cmd.joint_create",
        DesignTarget::NamedView(_) => "ui.drawing_panel.saved_view",
    }
}

fn meta_u64(meta: Option<&Value>, key: &str) -> Option<u64> {
    meta.and_then(|m| m.get(key)).and_then(Value::as_u64)
}

fn meta_str<'a>(meta: Option<&'a Value>, key: &str) -> Option<&'a str> {
    meta.and_then(|m| m.get(key)).and_then(Value::as_str)
}

fn meta_u64_vec(meta: Option<&Value>, key: &str) -> Vec<u64> {
    meta.and_then(|m| m.get(key)).and_then(Value::as_array).map(|arr| arr.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

fn design_placement(meta: Option<&Value>) -> Option<(u64, Vec<u64>)> {
    let comp = meta_u64(meta, "component").filter(|&c| c != 0)?;
    let path = meta_u64_vec(meta, "occurrence_path");
    (!path.is_empty()).then_some((comp, path))
}

pub(crate) fn design_rows(app: &SolveApp, query: &str) -> Vec<DesignRow> {
    let q = query.trim();
    if q.is_empty() || crate::drawing_workspace::active(app) {
        return Vec::new();
    }
    let mut cache = app.sbox.design.borrow_mut();
    if let Some((uid, revision, cached_q, cached_rows)) = cache.as_ref()
        && (*uid, *revision) == (app.session.uid, app.session.revision)
        && cached_q == q
    {
        return cached_rows.clone();
    }

    use solidcraft_engine::search::{SearchQuery, SearchSurface, SearchViewer, global_search};

    let result = global_search(
        &app.session,
        &SearchQuery::new(q).with_surface(SearchSurface::Design).with_limit(64).with_abbreviations(),
        &SearchViewer::local_user(),
    );

    // Prefer specialized `sketch` and `construction` rows over generic `feature` rows for the
    // same feature id so the user never sees duplicate rows for one sketch or construction plane.
    let specialized_features: BTreeSet<u64> = result
        .hits
        .iter()
        .filter(|h| matches!(h.kind.as_str(), "sketch" | "construction"))
        .filter_map(|h| meta_u64(h.metadata.as_ref(), "feature_id").or_else(|| h.id.parse::<u64>().ok()))
        .collect();

    let param_icon = solidcraft_engine::find_command("parameters.change").map_or("params", |c| c.icon);
    let joint_icon = solidcraft_engine::find_command("joint.create").map_or("joint", |c| c.icon);

    let mut rows = Vec::new();
    for hit in result.hits {
        let meta = hit.metadata.as_ref();
        let (icon, target) = match hit.kind.as_str() {
            "feature" => {
                let Some(id) = meta_u64(meta, "feature_id").or_else(|| hit.id.parse::<u64>().ok()) else { continue };
                if specialized_features.contains(&id) {
                    continue;
                }
                let icon = app.session.doc.feature(id).map_or("timeline", |f| crate::timeline::icon_of(&f.kind));
                (icon, DesignTarget::Feature { id, placement: design_placement(meta) })
            }
            "sketch" => {
                let Some(id) = meta_u64(meta, "sketch_id").or_else(|| hit.id.parse::<u64>().ok()) else { continue };
                ("sketch", DesignTarget::Sketch { id, placement: design_placement(meta) })
            }
            "construction" => {
                let Some(id) = meta_u64(meta, "feature_id").or_else(|| hit.id.parse::<u64>().ok()) else { continue };
                let icon = app.session.doc.feature(id).map_or("plane", |f| crate::timeline::icon_of(&f.kind));
                (icon, DesignTarget::Construction(id))
            }
            "body" => {
                let name = meta_str(meta, "name").unwrap_or(&hit.id).to_string();
                let icon = match hit.icon.as_deref() {
                    Some("mesh_body") => "mesh_body",
                    Some("surface") => "surface",
                    _ => "body",
                };
                (icon, DesignTarget::Body(name))
            }
            "component" => {
                let Some(id) = meta_u64(meta, "component_id") else { continue };
                let path = meta_u64_vec(meta, "occurrence_path");
                ("component", DesignTarget::Component { id, path })
            }
            "occurrence" => {
                let component = meta_u64(meta, "component_id").unwrap_or(0);
                let path = meta_u64_vec(meta, "path");
                if path.is_empty() {
                    continue;
                }
                ("component", DesignTarget::Occurrence { component, path })
            }
            "parameter" => {
                let name = meta_str(meta, "name").unwrap_or(&hit.id).to_string();
                (param_icon, DesignTarget::Parameter(name))
            }
            "joint" => {
                let Some(id) = meta_u64(meta, "joint_id").or_else(|| hit.id.parse::<u64>().ok()) else { continue };
                (joint_icon, DesignTarget::Joint(id))
            }
            "named_view" => {
                let name = meta_str(meta, "name").unwrap_or(&hit.id).to_string();
                ("perspective", DesignTarget::NamedView(name))
            }
            _ => continue,
        };

        let badge = solidcraft_ui_text::tr_by_id(design_badge_key(&target));
        let detail =
            match (&hit.subtitle, &hit.detail) {
                (Some(sub), Some(det)) if !det.is_empty() && !sub.eq_ignore_ascii_case(det) && !det.starts_with(sub.as_str()) => {
                    if sub.contains('·') { format!("{sub} · {det}") } else { format!("{badge} · {det}") }
                }
                (_, Some(det)) if !det.is_empty() => format!("{badge} · {det}"),
                (Some(sub), _) if !sub.is_empty() => sub.clone(),
                _ => badge.to_string(),
            };

        rows.push(DesignRow { label: bounded(&hit.title), detail: bounded(&detail), icon, target });
        if rows.len() >= 24 {
            break;
        }
    }

    *cache = Some((app.session.uid, app.session.revision, q.to_string(), rows.clone()));
    rows
}

pub(crate) fn activate_design_target(app: &mut SolveApp, target: DesignTarget) {
    match target {
        DesignTarget::Feature { id, placement } => {
            app.edit_feature_in(id, placement.as_ref().map(|(c, p)| (*c, p.as_slice())));
        }
        DesignTarget::Sketch { id, placement } => {
            app.edit_sketch_in(id, placement.as_ref().map(|(c, p)| (*c, p.as_slice())));
        }
        DesignTarget::Construction(id) => {
            app.edit_feature(id);
        }
        DesignTarget::Body(name) => {
            let _ = app.run("select.set", json!({ "items": [solidcraft_engine::Sel::Body { name: name.clone() }] }));
            crate::browser::reveal_body(app, &name);
        }
        DesignTarget::Component { id, path } => {
            app.tree.picked_components = vec![id];
            app.tree.picked_joints.clear();
            if !path.is_empty() {
                let _ = app.run("select.set", json!({ "items": [solidcraft_engine::Sel::Occurrence { path: path.clone() }] }));
                crate::browser::reveal_occurrence(app, &path);
            }
        }
        DesignTarget::Occurrence { component, path } => {
            app.tree.picked_joints.clear();
            if !path.is_empty() {
                app.tree.picked_components = if component != 0 { vec![component] } else { Vec::new() };
                let _ = app.run("select.set", json!({ "items": [solidcraft_engine::Sel::Occurrence { path: path.clone() }] }));
                crate::browser::reveal_occurrence(app, &path);
            }
        }
        DesignTarget::Parameter(name) => {
            app.start("parameters.change");
            if let Some(dialog) = &mut app.params {
                dialog.filter = name;
            }
        }
        DesignTarget::Joint(id) => {
            crate::browser::reveal_joint(app, id);
        }
        DesignTarget::NamedView(name) => {
            let _ = app.run("view.apply", json!({ "view": name }));
        }
    }
}

/// Same split, serde parser and error messages as the original command line.
pub(crate) fn typed(line: &str) -> Option<(&str, Result<Value, String>)> {
    let line = line.trim();
    if !line.contains('{') {
        return None;
    }
    let split = line.find(|c: char| c.is_whitespace() || c == '{').unwrap_or(line.len());
    let id = line.get(..split).unwrap_or_default();
    let rest = line.get(split..).unwrap_or_default().trim();
    let result = if solidcraft_engine::find_command(id).is_none() {
        Err(tr!("shortcut.no_command", id = id))
    } else {
        serde_json::from_str::<Value>(rest).map_err(|e| tr!("shortcut.json_error", error = &e.to_string()))
    };
    Some((id, result))
}

fn closest(query: &str) -> Option<&'static str> {
    let q: Vec<_> = query.trim().to_lowercase().chars().take(128).collect();
    let limit = match q.len() {
        0..=2 => return None,
        3..=4 => 1,
        _ => 2,
    };
    command_specs()
        .into_iter()
        .map(|c| {
            let label = solidcraft_ui_text::tr_command(c.id, c.label);
            (edit_distance(&q, label), label)
        })
        .filter(|(distance, _)| *distance <= limit)
        .min()
        .map(|(_, label)| label)
}

/// Open the box at a point (the cursor), or at the middle of the window.
pub fn open(app: &mut SolveApp, at: Option<Pos2>) {
    app.ui.palette_open = true;
    app.sbox.at = at;
    app.sbox.index = 0;
    app.sbox.set_query(String::new());
    app.sbox.focus = true;
    *app.sbox.design.get_mut() = None;
    app.sbox.moved = false;
}

/// A line typed as `command.id {"param": value}`: the command runs at once with those parameters
/// (the same entry the bottom command line used to take).
pub(crate) fn run_typed(app: &mut SolveApp, line: &str) {
    if let Some((id, result)) = typed(line) {
        match result {
            Ok(params) => {
                app.sbox.used(id);
                let _ = app.run(id, params);
            }
            Err(error) => app.set_status(error, true),
        }
    }
    close(app);
}

pub(crate) fn close(app: &mut SolveApp) {
    end_preview(app);
    app.ui.palette_open = false;
    app.sbox.at = None;
    app.sbox.set_query(String::new());
}

pub(crate) fn activate_command(app: &mut SolveApp, id: &'static str) {
    app.sbox.used(id);
    close(app);
    // A File menu command that needs a path starts as the menu does, with a picker.
    if let Some(row) = crate::toolbar::file_menu_row(id) {
        crate::toolbar::run_file_row(app, row);
    } else {
        app.start(id);
    }
    // The ribbon shows where it was started from: its button or section label pulses.
    if app.preferences.ribbon_reveal {
        app.sbox.reveal = Some(Reveal { id, since: app.now, preview: false, back: String::new() });
    }
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let t = Tokens::get();
    let screen = ctx.content_rect();
    let open = app.ui.palette_open;
    // Respect egui's instant/reduced animation policy, with a 120 ms upper bound.
    let progress = ctx.animate_bool_with_time_and_easing(
        egui::Id::unique("sc_search_expansion"),
        open,
        ctx.global_style().animation_time.clamp(0.0, 0.12),
        egui::emath::easing::cubic_out,
    );
    let ribbon = ctx.data(|d| d.get_temp::<Rect>(egui::Id::unique("sc_ribbon_search")));
    if !open {
        app.sbox.focus = false;
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::unique("sc_sbox_text")));
        if progress == 0.0 {
            app.sbox.at = None;
        }
        if ribbon.is_none() && progress == 0.0 {
            return;
        }
    }
    let fallback = app.sbox.at.filter(|p| p.x.is_finite() && p.y.is_finite()).unwrap_or(screen.center());
    // Open centred over the view (#18309): the field sits at full width in the view's middle,
    // a third of the way down so the results have room under it; the ribbon slot stays empty.
    let view = app.viewport.rect.filter(|r| r.is_finite() && r.is_positive()).unwrap_or(screen);
    let centred = app.preferences.command_search_centred && (open || progress > 0.0);
    let room = if centred { view.width() } else { screen.width() };
    let width = ui_kit::CommandSearch::width().min((room - t.space_8).max(t.space_24));
    let centre =
        centred.then(|| Rect::from_min_size(pos2(view.center().x - width / 2.0, view.top() + view.height() / 3.0), vec2(width, t.control_height)));
    let closed = centre.or(ribbon).unwrap_or_else(|| {
        Rect::from_min_size(
            pos2(
                fallback.x.clamp(screen.left() + t.space_4, (screen.right() - width - t.space_4).max(screen.left() + t.space_4)),
                fallback.y.max(screen.top() + t.space_4),
            ),
            vec2(width, t.control_height),
        )
    });
    let field_size = egui::lerp(closed.size()..=vec2(width, t.control_height + t.space_12), progress);
    let pos = pos2(closed.right() - field_size.x, closed.top());
    let height = (screen.bottom() - pos.y - field_size.y - t.space_8).max(t.space_24 * 4.0);
    static SEARCH: std::sync::LazyLock<Result<CommandSearch, crate::ui_intent::IdError>> = std::sync::LazyLock::new(CommandSearch::new);
    let Ok(search) = SEARCH.as_ref() else { return };
    let sink = app.ui_runtime.post();
    let mut pending = false;
    let mut post = |node: &NodeId, act, phase| {
        pending = true;
        if let Err(error) = sink.post(Intent { node: node.clone(), instance: search.instance(), act, phase }) {
            log::warn!("Search intent for {node}: {error}");
        }
    };
    let mut query = if open {
        let ValueData::Search(query) = search.query_value(app).value else { return };
        query
    } else if progress > 0.0 {
        app.sbox.closing_text.clone()
    } else {
        String::new()
    };
    let (up, down, enter, esc, tab, keep) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::Tab),
            i.modifiers.shift,
        )
    });
    let mut open_field = false;
    let mut picked = None;
    let mut menu = None;
    // The command result under the pointer, when it has a place on the ribbon to show.
    let mut hovered = None;
    if open && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
        app.sbox.moved = true;
    }
    let mut results = SearchResults::default();
    // Closed, the field is part of the ribbon and belongs under the system windows the rest of
    // the ribbon goes under (Preferences, say); open, its sheet floats over everything. The
    // folded ribbon's panels, open over the view (#10112), keep it on top of them too.
    let floating = open || progress > 0.0 || app.ui.ribbon_open;
    let response = Container::new(ctx, Surface::Popup)
        .area(egui::Id::unique("sc_sbox"))
        .fixed_pos(pos)
        .order(if floating { egui::Order::Foreground } else { egui::Order::Background })
        .fade_in(false)
        .constrain(false)
        .show(ctx, |ui| {
            // Area rounds its origin; place the child at the exact interpolated bounds
            // so the field's right edge does not drift during expansion.
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos, vec2(field_size.x, height + field_size.y))), |ui| {
                ui.set_width(field_size.x);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui_kit::scope(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let invalid = typed(&query).is_some_and(|(_, result)| result.is_err());
                    let key = crate::keymap::display_for(app, "ui.palette");
                    let field = ui_kit::CommandSearch::field(
                        ui,
                        &mut query,
                        invalid,
                        std::mem::take(&mut app.sbox.focus),
                        open,
                        ui_kit::SearchFieldGeometry {
                            height: field_size.y,
                            progress,
                            radius: ui_kit::CommandSearch::field_radius(progress, ui_kit::Container::new(ctx, ui_kit::Surface::Chrome).floating()),
                        },
                        key.as_deref(),
                        MAX_QUERY,
                    );
                    if !open && progress == 0.0 {
                        if field.clicked()
                            || ui.interact(Rect::from_min_size(pos, field_size), ui.scope_id().with("search_open"), egui::Sense::click()).clicked()
                        {
                            open_field = true;
                            ctx.request_repaint();
                        }
                        return;
                    }
                    if field.changed() {
                        app.sbox.index = 0;
                    }
                    if !query.contains('{') {
                        refresh_hidden(app);
                    }
                    results = search.results(app, &query);
                    let SearchResults { commands: rows, design, typed: mode } = &results;
                    let enabled: Vec<_> = rows
                        .iter()
                        .map(|r| CommandRow::from_row(r).is_some_and(|r| r.enabled()))
                        .chain(design.iter().map(|_| true))
                        .take(MAX_RESULTS)
                        .collect();
                    if down || up {
                        let step = if down { 1 } else { enabled.len().saturating_sub(1) };
                        for _ in 0..enabled.len() {
                            app.sbox.index = (app.sbox.index + step) % enabled.len().max(1);
                            if enabled.get(app.sbox.index).copied().unwrap_or(false) {
                                break;
                            }
                        }
                    }
                    app.sbox.index = app.sbox.index.min(enabled.len().saturating_sub(1));
                    if !enabled.get(app.sbox.index).copied().unwrap_or(false) {
                        app.sbox.index = enabled.iter().position(|v| *v).unwrap_or(0);
                    }
                    ui.add_space(t.space_6 * progress);
                    ui.add_enabled_ui(open, |ui| {
                        ui_kit::CommandSearch::sheet(ui, field_size.x, progress, mode.is_some(), |ui| {
                            egui::ScrollArea::vertical().max_height((height - t.control_height * 4.0).max(t.control_height)).show(ui, |ui| {
                                if let Some(TypedResult { command: id, params: result, row: result_row }) = mode {
                                    let label = ui_kit::present::resolve(&result_row.label);
                                    let icon = result_row.icon.as_ref().map_or("", |i| i.0.as_str());
                                    let mut row = ui_kit::MenuItem::new("search:run", &label, icon);
                                    row.enabled = result_row.availability == crate::ui_intent::Availability::Enabled;
                                    row.highlighted = true;
                                    let badge = if result.is_ok() { tr!("search.valid") } else { tr!("search.invalid") };
                                    row.shortcut = badge;
                                    if row
                                        .search_row(
                                            ui,
                                            "",
                                            id,
                                            Some(if result.is_ok() { ui_kit::SearchBadge::Valid } else { ui_kit::SearchBadge::Invalid }),
                                        )
                                        .clicked()
                                    {
                                        picked = Some(0);
                                    }
                                    match result {
                                        Ok(params) => ui_kit::CommandSearch::detail(
                                            ui,
                                            &format!("{id}\n{}", serde_json::to_string_pretty(params).unwrap_or_default()),
                                        ),
                                        Err(error) => {
                                            ui_kit::text(ui, error, ui_kit::Text::Error("command_parameters"));
                                        }
                                    }
                                } else {
                                    let empty = query.trim().is_empty();
                                    let mut last_recent = None;
                                    let recent = |row: &CommandRow<'_>| empty && app.sbox.recent.iter().any(|id| id == row.command);
                                    for (index, row) in rows.iter().filter_map(CommandRow::from_row).enumerate() {
                                        let is_recent = recent(&row);
                                        if last_recent != Some(is_recent) {
                                            let count = rows.iter().filter_map(CommandRow::from_row).filter(|r| recent(r) == is_recent).count();
                                            ui_kit::CommandSearch::heading(ui, if is_recent { "search.recent" } else { "search.commands" }, count);
                                            last_recent = Some(is_recent);
                                        }
                                        let highlighted = index == app.sbox.index;
                                        let spec = solidcraft_engine::find_command(row.command);
                                        let dim = !row.enabled()
                                            || (crate::drawing_workspace::active(app)
                                                && spec.is_some_and(|c| !crate::render_workspace::interactive_command_info(app, c).enabled));
                                        let response = row.show(ui, &query, highlighted, dim);
                                        if highlighted && (up || down) {
                                            ui.scroll_to_rect(response.rect, None);
                                        }
                                        if response.clicked() {
                                            picked = Some(index);
                                        }
                                        if response.hovered() && row.has_ribbon_place() {
                                            hovered = Some((row.node.id.clone(), row.command.to_owned()));
                                        }
                                        if response.secondary_clicked() {
                                            menu = Some((response.rect.left_bottom(), row.command.to_owned()));
                                        }
                                    }
                                    if !design.is_empty() {
                                        ui_kit::CommandSearch::heading(ui, "search.design", design.len());
                                    }
                                    for (index, row) in design.iter().enumerate() {
                                        let handle = format!("search:design:{index}");
                                        let label = ui_kit::present::resolve(&row.label);
                                        let icon = row.icon.as_ref().map_or("", |i| i.0.as_str());
                                        let mut item = ui_kit::MenuItem::new(&handle, &label, icon);
                                        item.highlighted = app.sbox.index == rows.len() + index;
                                        let [detail, kind] = row.cells.as_slice() else { continue };
                                        let badge = ui_kit::present::resolve(kind);
                                        let detail_text = ui_kit::present::resolve(detail);
                                        item.shortcut = &badge;
                                        let subtitle = if detail_text.is_empty() {
                                            badge.clone()
                                        } else if detail_text == badge || detail_text.starts_with(&format!("{badge} ·")) {
                                            detail_text
                                        } else {
                                            format!("{badge} · {detail_text}")
                                        };
                                        let response = item.search_row(ui, &query, &subtitle, Some(ui_kit::SearchBadge::Kind));
                                        if item.highlighted && (up || down) {
                                            ui.scroll_to_rect(response.rect, None);
                                        }
                                        if response.clicked() {
                                            picked = Some(rows.len() + index);
                                        }
                                    }
                                    if rows.is_empty() && design.is_empty() {
                                        ui.add_space(t.space_16);
                                        ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                                            ui_kit::text(ui, &tr!("search.no_match", query = &query), ui_kit::Text::Heading("search_no_match"));
                                            if let Some(label) = closest(&query) {
                                                ui_kit::text(
                                                    ui,
                                                    &tr!("search.suggest", label = label),
                                                    ui_kit::Text::Report("search_suggest", false),
                                                );
                                            }
                                        });
                                        ui.add_space(t.space_8);
                                    }
                                    if empty {
                                        ui_kit::text(
                                            ui,
                                            &tr!("search.try", example = r#"solid.extrude {"distance": 20}"#),
                                            ui_kit::Text::Note("search_try"),
                                        );
                                    }
                                }
                            });
                        });
                    });
                });
            });
        });
    if !open {
        if open_field {
            post(&search.query, Act::Focus, Phase::Commit);
            app.apply_module_intents(ctx);
        }
        app.record_search(ctx, search, results, open_field);
        return;
    }
    app.sbox.closing_text = query.clone();
    let changed = query != app.sbox.text;
    if changed {
        post(&search.query, Act::Set(ValueData::Search(query.clone())), Phase::Live);
    }
    let previous = app.sbox.reveal.as_ref().filter(|r| r.preview).map(|r| r.id);
    let hovered = hovered.filter(|_| app.preferences.ribbon_reveal && app.sbox.moved && menu.is_none());
    let hover_changed = hovered.as_ref().map(|(_, id)| id.as_str()) != previous;
    if hover_changed {
        if let Some((node, _)) = hovered {
            post(&node, Act::Hover(true), Phase::Live);
        } else {
            post(search.id().as_node_id(), Act::Hover(false), Phase::Live);
        }
    }

    if app.sbox.reveal.is_some() {
        ctx.request_repaint();
    }
    if let Some((at, id)) = menu {
        if pending {
            app.apply_module_intents(ctx);
        }
        crate::context_menu::open_for(app, at, crate::context_menu::Target::ToolbarCommand { id });
        app.record_search(ctx, search, results, pending);
        return;
    }
    let SearchResults { commands: rows, design, typed: mode } = &results;
    if tab && mode.is_none() {
        let completion = rows
            .get(app.sbox.index)
            .and_then(CommandRow::from_row)
            .map(|row| row.command.to_owned())
            .or_else(|| design.get(app.sbox.index.saturating_sub(rows.len())).map(|row| ui_kit::present::resolve(&row.label)));
        if let Some(text) = completion {
            post(&search.query, Act::Set(ValueData::Search(text)), Phase::Commit);
        }
        app.sbox.focus = true;
    }
    let mut retain_line = false;
    if enter || picked.is_some() {
        if let Some(mode) = mode {
            // Invalid submissions retain the old error, while the field remains editable.
            if let Err(error) = &mode.params {
                app.set_status(error.clone(), true);
            } else if let Some(run) = mode.row.actions.first() {
                post(&run.id, Act::Activate, Phase::Commit);
                retain_line = keep;
            }
        } else {
            let index = picked.unwrap_or(app.sbox.index);
            if let Some(row) = rows.get(index).and_then(CommandRow::from_row).filter(|r| r.enabled()) {
                post(&row.node.id, Act::Activate, Phase::Commit);
            } else if let Some(run) = index.checked_sub(rows.len()).and_then(|i| design.get(i)).and_then(|row| row.actions.first()) {
                post(&run.id, Act::Activate, Phase::Commit);
            }
        }
    }
    let outside = ctx.input(|i| i.pointer.any_pressed()) && !response.response.contains_pointer();
    if esc || outside {
        post(search.id().as_node_id(), Act::Dismiss, Phase::Commit);
        retain_line = false;
    }
    if pending {
        app.apply_module_intents(ctx);
    }
    if retain_line && !app.ui.palette_open {
        app.ui.palette_open = true;
        app.sbox.at = Some(pos);
        app.sbox.set_query(query);
        app.sbox.focus = true;
    }
    app.record_search(ctx, search, results, pending);
    if app.ui.palette_open != open {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(rows: &[Row]) -> Vec<&'static str> {
        rows.iter().map(|r| r.0).collect()
    }

    /// #9734: commands for scripts and agents (no ribbon place, no dialog or tool, values needed)
    /// are not offered by name, where picking one only failed with "`name` is required". Their
    /// exact id still finds them.
    #[test]
    fn script_only_commands_are_found_by_their_exact_id_not_by_name() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for (query, id) in [
            ("rename parameter", "parameters.rename"),
            ("delete parameter", "parameters.delete"),
            ("comment parameter", "parameters.comment"),
            ("activate configuration", "config.activate"),
        ] {
            assert!(solidcraft_engine_app::find_command(id).is_some(), "{id} is a command");
            assert!(!ids(&search(&app, query)).contains(&id), "{query:?} must not offer {id}");
            assert_eq!(ids(&search(&app, id)).first(), Some(&id), "typing the id {id} finds it first");
        }
    }

    /// The rule leaves out only commands that can't run from search: every command with a ribbon
    /// place, a tool, or no required values stays listed (#9734).
    #[test]
    fn search_keeps_every_command_with_a_ribbon_place_a_tool_or_no_values() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let hidden = hidden_now(&app);
        for c in command_specs() {
            let keeps = crate::workspace::destination(c).is_some() || crate::tools::Tool::for_command(c.id).is_some() || !needs_values(c.id);
            if keeps {
                assert!(!hidden.contains(c.id), "{} has a ribbon place, a tool or needs no values, but search leaves it out", c.id);
            }
        }
        assert!(hidden.len() > 50, "search leaves out the script-only commands ({} now)", hidden.len());
        // #32368: Convert STL to STEP has no dialog and needs its two file names.
        assert!(hidden.contains("file.stl_to_step"), "search offers Convert STL to STEP, which can only fail from there");
        // The window works the set out once per revision of the design.
        refresh_hidden(&mut app);
        assert_eq!(app.sbox.hidden.as_ref().map(|(revision, h)| (*revision, h.len())), Some((app.session.revision, hidden.len())));
    }

    /// In the Drawing workspace, picking a drawing command that opens its options panel does
    /// something, so search lists it even though it needs values to run (#9734).
    #[test]
    fn search_in_the_drawing_workspace_lists_every_command_that_opens_its_options() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.ui.tab = "DRAWING LAYOUT".into();
        assert!(crate::drawing_workspace::active(&app));
        let ids: Vec<&str> = search(&app, "").into_iter().map(|(id, ..)| id).collect();
        let opening: Vec<&str> = command_specs().into_iter().map(|c| c.id).filter(|id| crate::drawing_workspace::can_open_options(id)).collect();
        assert!(!opening.is_empty());
        for id in opening {
            assert!(ids.contains(&id), "{id} opens its options in Drawing, but search leaves it out");
        }
    }

    /// Every command `SolveApp::start` handles by name does something when picked, so search
    /// lists it. A new special case in `start` for a command that needs values goes in
    /// `STARTED_WITH_VALUES` (#9734).
    #[test]
    fn start_special_cases_stay_in_command_search() {
        let source = include_str!("lib.rs");
        let body = source
            .split_once("fn start_with_variant_memory(")
            .and_then(|(_, rest)| rest.split_once("pub(crate) fn interactive("))
            .map(|(body, _)| body)
            .expect("start_with_variant_memory is followed by interactive in lib.rs");
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let hidden = hidden_now(&app);
        let mut checked = 0;
        for quoted in body.split('"').skip(1).step_by(2) {
            if let Some(c) = solidcraft_engine_app::find_command(quoted) {
                checked += 1;
                assert!(!hidden.contains(c.id), "start handles {} by name, but search leaves it out", c.id);
            }
        }
        // A group `start` handles by prefix (`if id.starts_with("settings.profile.")`).
        for prefix in body.split("if id.starts_with(\"").skip(1).filter_map(|rest| rest.split_once('"').map(|(prefix, _)| prefix)) {
            for c in command_specs().into_iter().filter(|c| c.id.starts_with(prefix)) {
                checked += 1;
                assert!(!hidden.contains(c.id), "start handles {} by its prefix {prefix}, but search leaves it out", c.id);
            }
        }
        assert!(checked > 50, "the special cases were found in start ({checked})");
    }

    /// File menu commands that need a path stay in search and start as the menu does, with a
    /// picker, instead of failing with "`path` is required" (#9734).
    #[test]
    fn export_and_save_as_stay_in_search_and_start_through_the_file_menu() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for (query, id) in [("export step", "file.export_step"), ("export stl", "file.export_stl"), ("save as", "file.save_as")] {
            assert!(ids(&search(&app, query)).contains(&id), "{query:?} still offers {id}");
            assert!(crate::toolbar::file_menu_row(id).is_some(), "{id} starts through the File menu");
        }
    }

    /// Installed Slicers only answers with what it found: picked from search, it says so in the
    /// status line instead of doing nothing visible (#29524).
    #[test]
    fn installed_slicers_picked_from_search_shows_what_it_found() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(ids(&search(&app, "installed slicers")).contains(&"file.slicers"));
        activate_command(&mut app, "file.slicers");
        let (text, _, error) = app.status.clone().expect("picking Installed Slicers shows a status line");
        assert!(!error, "{text}");
        let found = app.session.execute("file.slicers", &json!({})).expect("file.slicers runs");
        assert_eq!(text, app.slicers_found_status(&found));
        // The text for each answer, with slicers made up: the machine running the test may have none.
        assert_eq!(app.slicers_found_status(&json!({"slicers": []})), "No slicer found");
        let two =
            json!({"slicers": [{"id": "prusa", "name": "PrusaSlicer", "program": "/a"}, {"id": "orca", "name": "OrcaSlicer", "program": "/b"}]});
        assert_eq!(app.slicers_found_status(&two), "Slicers found: PrusaSlicer, OrcaSlicer");
    }

    #[test]
    fn a_schema_requires_values_when_it_names_a_required_key_on_every_branch() {
        let check = |schema: Value| requires(&schema, &schema, 0);
        assert!(check(json!({"type":"object","required":["name"]})));
        assert!(!check(json!({"type":"object","properties":{"name":{"type":"string"}}})));
        assert!(!check(json!({"type":"object","required":[]})));
        assert!(check(json!({"anyOf":[{"required":["a"]},{"required":["b"]}]})), "every way to call it needs a value");
        assert!(!check(json!({"anyOf":[{"required":["a"]},{}]})), "one way to call it needs none");
        assert!(check(json!({"allOf":[{},{"required":["a"]}]})));
        assert!(check(json!({"$ref":"#/$defs/P","$defs":{"P":{"required":["a"]}}})));
        // A `$ref` that loops ends at the depth limit instead of recursing for ever.
        assert!(!check(json!({"$ref":"#/$defs/P","$defs":{"P":{"$ref":"#/$defs/P"}}})));
    }

    #[test]
    fn fuzzy_scores_prefixes_over_words_over_letters() {
        assert!(score("ext", "Extrude") > score("ext", "Offset Text"));
        assert!(score("pres", "Press Pull") > score("ppl", "Press Pull"));
        assert!(score("ppl", "Press Pull") > 0);
        assert_eq!(score("xyz", "Extrude"), 0);
    }

    fn frame(app: &mut SolveApp, ctx: &egui::Context) {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(app, ui.ctx()));
        out.textures_delta.clear();
    }

    /// The field takes focus when the box opens and is not asked again on later frames: asking on
    /// every frame restarts the text edit's held key, which kept a Wayland key repeat running (#724).
    #[test]
    fn the_search_field_asks_for_focus_once_per_opening() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let ctx = crate::fonts::test_context();
        let field = egui::Id::unique("sc_sbox_text");
        open(&mut app, None);
        frame(&mut app, &ctx);
        frame(&mut app, &ctx);
        assert!(ctx.memory(|m| m.has_focus(field)), "the field has focus once the box opens");
        ctx.memory_mut(|m| m.surrender_focus(field));
        frame(&mut app, &ctx);
        frame(&mut app, &ctx);
        assert!(!ctx.memory(|m| m.has_focus(field)), "the field asked for focus again while open");
        app.ui.palette_open = false;
        frame(&mut app, &ctx);
        open(&mut app, None);
        frame(&mut app, &ctx);
        frame(&mut app, &ctx);
        assert!(ctx.memory(|m| m.has_focus(field)), "reopening the box focuses the field again");
    }

    #[test]
    fn a_reveal_pulses_twice_then_stays_for_a_preview_and_ends_for_a_start() {
        let preview = Reveal { id: "surface.stitch", since: 10.0, preview: true, back: "MODEL".into() };
        let start = Reveal { preview: false, ..preview.clone() };
        for r in [&preview, &start] {
            assert_eq!(r.strength(10.0, true), 0.0);
            assert!((r.strength(10.0 + REVEAL_PULSE / 4.0, true) - 1.0).abs() < 1e-6, "the first blink");
            assert!(r.strength(10.0 + REVEAL_PULSE / 2.0, true) < 1e-6, "dark between the blinks");
        }
        assert_eq!(preview.strength(12.0, true), 1.0, "a hovered result stays marked");
        assert_eq!(start.strength(12.0, true), 0.0, "a started command's pulse ends");
        // Without animations: marked steadily while hovered, no pulse after a start.
        assert_eq!(preview.strength(10.2, false), 1.0);
        assert_eq!(start.strength(10.2, false), 0.0);
    }

    /// Hovering a result shows where its command lives (#7287): the ribbon switches to its tab
    /// and marks its button with its tooltip, or opens the section drop-down that holds it on
    /// its row; leaving the results goes back to the tab the user was on. Starting a command
    /// that lives only in a drop-down marks that section's label while it runs.
    #[test]
    fn hovering_a_result_reveals_its_place_in_the_ribbon() {
        use crate::scenario::rect_of;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.ribbon_reveal = true;
        h.frames(3);
        assert_eq!(h.app.ui.tab, "MODEL");
        let away = rect_of("toolbar").unwrap().center_bottom() + vec2(0.0, 300.0);
        h.call("ui.move", json!({"x": away.x, "y": away.y}));
        h.call("ui.palette", json!({}));
        h.frames(10);
        let hover = |h: &mut crate::scenario::Harness, id: &str| {
            let row = rect_of(&format!("search:command:{id}")).unwrap_or_else(|| panic!("no result row for {id}"));
            h.call("ui.move", json!({"x": row.center().x, "y": row.center().y + 1.0}));
            h.call("ui.move", json!({"x": row.center().x, "y": row.center().y}));
            h.frames(3);
        };

        // Results appearing under a resting pointer reveal nothing: the box opens again with
        // the pointer already where the row will be.
        h.app.sbox.text = "stitch".into();
        h.frames(2);
        let row = rect_of("search:command:surface.stitch").unwrap();
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(10);
        h.call("ui.move", json!({"x": row.center().x, "y": row.center().y}));
        h.frames(2);
        h.call("ui.palette", json!({}));
        h.app.sbox.text = "stitch".into();
        h.frames(10);
        assert!(h.app.sbox.reveal.is_none() && h.app.ui.tab == "MODEL", "{:?}", h.app.sbox.reveal);

        // A visible button: its tab, the button marked, its tooltip open.
        hover(&mut h, "surface.stitch");
        assert_eq!(h.app.ui.tab, "SURFACE");
        assert_eq!(rect_of("ribbon:reveal"), rect_of("button:surface.stitch"));
        assert!(rect_of("ribbon:reveal_tooltip").is_some());
        h.call("ui.move", json!({"x": away.x, "y": away.y}));
        h.frames(2);
        assert_eq!(h.app.ui.tab, "MODEL", "leaving the results goes back");
        assert!(rect_of("ribbon:reveal").is_none());

        // Only in its section's drop-down: the drop-down opens on its row.
        h.app.sbox.text = "circular".into();
        h.frames(2);
        hover(&mut h, "solid.pattern.circular");
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(rect_of("button:solid.pattern.circular").is_none(), "the command has no button on the default ribbon");
        let row = rect_of("ribbon:reveal").expect("the revealed row");
        assert!(rect_of("toolbar_dropdown").unwrap().contains_rect(row), "{row:?}");
        assert!(rect_of("ribbon:reveal_tooltip").is_some_and(|tip| tip.left() >= row.right()), "the row's tooltip beside it");
        assert_eq!(h.ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open"))), None, "the preview doesn't open it for good");

        // Starting it from the box: the section label pulses, then stays marked while it runs.
        h.call("ui.key", json!({"key": "Enter"}));
        h.frames(2);
        assert!(!h.app.ui.palette_open);
        assert!(rect_of("toolbar_dropdown").is_none(), "the preview's drop-down closes");
        let label = rect_of("ribbon:section:MODEL:ARRANGE").unwrap();
        assert_eq!(rect_of("ribbon:reveal"), Some(label));
        assert_eq!(rect_of("ribbon:running_section:MODEL:ARRANGE"), Some(label));
        h.frames((REVEAL_PULSE * 60.0) as usize + 2);
        assert!(rect_of("ribbon:reveal").is_none(), "the pulse ends");
        assert_eq!(rect_of("ribbon:running_section:MODEL:ARRANGE"), Some(label), "marked while it runs");
    }

    /// Without the preference (the default) the ribbon stays as it was: hovering a result
    /// neither switches the tab nor opens a drop-down, and a command started from a drop-down
    /// doesn't mark its section label.
    #[test]
    fn without_the_preference_hovering_a_result_leaves_the_ribbon_alone() {
        use crate::scenario::rect_of;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        assert!(!h.app.preferences.ribbon_reveal, "off by default");
        let away = rect_of("toolbar").unwrap().center_bottom() + vec2(0.0, 300.0);
        h.call("ui.move", json!({"x": away.x, "y": away.y}));
        h.call("ui.palette", json!({}));
        h.frames(10);
        for (query, id) in [("stitch", "surface.stitch"), ("circular", "solid.pattern.circular")] {
            h.app.sbox.text = query.into();
            h.frames(2);
            let row = rect_of(&format!("search:command:{id}")).unwrap_or_else(|| panic!("no result row for {id}"));
            h.call("ui.move", json!({"x": row.center().x, "y": row.center().y + 1.0}));
            h.call("ui.move", json!({"x": row.center().x, "y": row.center().y}));
            h.frames(3);
            assert_eq!(h.app.ui.tab, "MODEL", "{id}");
            assert!(h.app.sbox.reveal.is_none(), "{id}");
            assert!(rect_of("ribbon:reveal").is_none() && rect_of("toolbar_dropdown").is_none(), "{id}");
        }
        h.call("ui.key", json!({"key": "Enter"}));
        h.frames(2);
        assert!(!h.app.ui.palette_open);
        assert!(h.app.sbox.reveal.is_none());
        assert!(rect_of("ribbon:reveal").is_none());
        assert!(rect_of("ribbon:running_section:MODEL:ARRANGE").is_none());
    }

    #[test]
    fn search_finds_by_name_id_and_panel_and_puts_recent_first() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert_eq!(search(&app, "extr").first().map(|x| x.0), Some("solid.extrude"));
        assert_eq!(search(&app, "solid.fil").first().map(|x| x.0), Some("solid.fillet"));
        assert!(search(&app, "constrain").iter().any(|x| x.0 == "sketch.constraint.parallel"), "by panel");
        for (query, id) in
            [("g1", "sketch.constraint.tangent"), ("g2", "sketch.constraint.curvature"), ("g2", "sketch.blend_curve"), ("g2", "solid.fillet")]
        {
            assert!(search(&app, query).iter().any(|x| x.0 == id), "{query:?} finds {id}");
        }
        app.sbox.used("solid.shell");
        app.sbox.used("solid.revolve");
        let all = search(&app, "");
        assert_eq!((all[0].0, all[1].0), ("solid.revolve", "solid.shell"));
        app.sbox.toggle_pin("solid.extrude");
        let mut other = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        other.sbox.load(&app.sbox.prefs());
        assert_eq!((other.sbox.pinned.clone(), other.sbox.recent.len()), (vec!["solid.extrude".to_string()], 2));
    }

    #[test]
    fn drawing_search_exposes_only_drawing_and_explicit_source_actions() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        assert!(!search(&app, "").iter().any(|row| row.0.starts_with("drawing.")));
        crate::workspace::enter(&mut app, "drawing").unwrap();
        let rows = search(&app, "");
        assert!(rows.iter().any(|row| row.0 == "drawing.view.base.planned"));
        assert!(rows.iter().any(|row| row.0 == "assembly.bom"));
        assert!(!rows.iter().any(|row| row.0 == "solid.extrude"));
        let module = CommandSearch::new().unwrap();
        let enabled = |id| {
            let results = module.results(&app, id);
            results.commands.iter().filter_map(CommandRow::from_row).find(|row| row.command == id).unwrap().enabled()
        };
        assert!(enabled("drawing.view.base.planned"), "known options are inspectable");
        assert!(!enabled("drawing.view.auxiliary.planned"), "uncertain tools cannot start");
        assert!(!solidcraft_engine_app::find_command("drawing.view.base.planned").unwrap().info(&app.session).enabled);
    }

    #[test]
    fn solve_sketch_is_not_offered_but_the_command_remains() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for q in ["solve", "sketch.solve", ""] {
            assert!(!search(&app, q).iter().any(|x| x.0 == "sketch.solve"), "{q:?}");
        }
        assert!(solidcraft_engine_app::find_command("sketch.solve").is_some(), "agents and MCP keep it");
    }

    /// The box shows each command's label and place in the current language, and finds a name
    /// typed in that language, in English, or an id (#2544).
    #[test]
    fn search_shows_and_matches_the_current_language() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let _ja = solidcraft_ui_text::scope("ja");
        let ja = solidcraft_ui_text::Locale::for_language("ja");
        let name = ja.text("cmd.sketch_rectangle_center");
        assert_ne!(name, "Center Rectangle");
        let place = Some((ja.label("SKETCH"), ja.label("CREATE")));
        for query in [name, "長方形", "center rect", "sketch.rectangle.center"] {
            let rows = search(&app, query);
            let row = rows.iter().find(|r| r.0 == "sketch.rectangle.center").unwrap_or_else(|| panic!("{query:?} doesn't find it"));
            assert_eq!((row.1, row.3), (name, place), "{query:?}");
        }
        assert_eq!(search(&app, name).first().map(|r| r.0), Some("sketch.rectangle.center"), "the exact name comes first");
        // Search shows and matches the redesigned destination, including translated panels.
        for (id, tab, panel) in
            [("solid.extrude", "MODEL", "CREATE"), ("inspect.draft", "INSPECT", "CHECK"), ("sketch.constraint.parallel", "SKETCH", "CONSTRAIN")]
        {
            let c = solidcraft_engine_app::find_command(id).unwrap();
            let label = ja.label(c.label);
            let place = Some((ja.label(tab), ja.label(panel)));
            for query in [label, c.label, id, ja.label(tab), tab, ja.label(panel), panel] {
                let rows = search(&app, query);
                let row = rows.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("{query:?} doesn't find {id}"));
                assert_eq!((row.1, row.3), (label, place), "{query:?}: {id}");
            }
        }
        // English is unchanged.
        drop(_ja);
        let row = search(&app, "center rect").into_iter().find(|r| r.0 == "sketch.rectangle.center").unwrap();
        assert_eq!((row.1, row.3), ("Center Rectangle", Some(("SKETCH", "CREATE"))));
    }

    #[test]
    fn a_line_typed_with_json_parameters_runs_the_command() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let before = app.session.doc.features.len();
        app.ui.palette_open = true;
        app.sbox.text = r#"solid.box {"length": 10, "width": 10, "height": 10}"#.into();
        let line = app.sbox.text.clone();
        run_typed(&mut app, &line);
        assert_eq!(app.session.doc.features.len(), before + 1, "{:?}", app.status);
        assert!(!app.ui.palette_open && app.sbox.text.is_empty(), "the box closes");
        assert_eq!(app.sbox.recent.first().map(String::as_str), Some("solid.box"));
        // Bad JSON and an unknown id report instead of running anything.
        run_typed(&mut app, r#"solid.box {"length": "#);
        assert!(app.status.as_ref().is_some_and(|(m, _, err)| *err && m.contains("JSON")), "{:?}", app.status);
        run_typed(&mut app, r#"not.a.command {}"#);
        assert!(app.status.as_ref().is_some_and(|(m, _, err)| *err && m.contains("no command")), "{:?}", app.status);
        assert_eq!(app.session.doc.features.len(), before + 1);
    }

    /// A command id typed in another case runs the command, and the recent list keeps it under its
    /// own id, once: an empty search lists it first, as when it was typed as it is spelled.
    #[test]
    fn a_line_typed_in_another_case_is_recent_under_the_command_id() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let before = app.session.doc.features.len();
        app.sbox.used("solid.box");
        app.sbox.used("solid.shell");
        run_typed(&mut app, r#"SOLID.Box {"length": 10, "width": 10, "height": 10}"#);
        assert_eq!(app.session.doc.features.len(), before + 1, "{:?}", app.status);
        assert_eq!(app.sbox.recent, ["solid.box", "solid.shell"]);
        assert_eq!(search(&app, "").first().map(|row| row.0), Some("solid.box"));
    }

    #[test]
    fn typing_json_in_the_open_box_and_pressing_enter_runs_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        let before = h.app.session.doc.features.len();
        h.step(&json!({"key": "S"})).unwrap();
        h.step(&json!({"text": r#"solid.box {"length": 10, "width": 10, "height": 10}"#})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), before + 1, "{:?}", h.app.status);
        assert!(!h.app.ui.palette_open);
    }
    #[test]
    fn command_mode_preserves_parser_and_keeps_invalid_input_editable() {
        solidcraft_engine_app::install();
        crate::i18n::install();
        assert!(typed("solid.box").is_none());
        assert_eq!(typed(r#"solid.box {"length":10}"#).unwrap().1.unwrap(), json!({"length":10}));
        assert!(typed("solid.box {}").unwrap().1.is_ok());
        assert!(typed("not.a.command {}").unwrap().1.unwrap_err().contains("no command"));
        let expected = serde_json::from_str::<Value>(r#"{"length": }"#).unwrap_err();
        assert_eq!(typed(r#"solid.box {"length": }"#).unwrap().1.unwrap_err(), tr!("shortcut.json_error", error = &expected.to_string()));
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.palette", json!({"text": r#"solid.box {"length": }"#}));
        h.frames(3);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.ui.palette_open);
        assert!(h.app.sbox.text.contains("length"));
        assert!(h.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.contains("JSON")));
        assert!(h.app.session.doc.features.is_empty());
    }

    #[test]
    fn shift_enter_runs_json_and_retains_the_query_and_focus() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let query = r#"solid.box {"length":10,"width":10,"height":10}"#;
        h.call("ui.palette", json!({"text":query}));
        h.frames(3);
        h.step(&json!({"key":"Enter", "shift":true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 1, "{:?}", h.app.status);
        assert!(h.app.ui.palette_open);
        assert_eq!(h.app.sbox.text, query);
        assert!(h.ctx.memory(|m| m.has_focus(egui::Id::unique("sc_sbox_text"))));
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 2);
        assert!(!h.app.ui.palette_open);
    }

    #[test]
    fn document_results_open_existing_feature_and_parameter_editors() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":6,"width":6,"height":6})).unwrap();
        h.app.run("parameters.add", json!({"name":"box_width", "expression":"6 mm"})).unwrap();
        let rows = design_rows(&h.app, "box");
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Feature { .. }) && r.detail.contains("6 mm")));
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Parameter(_)) && r.detail.contains("6 mm")));
        h.call("ui.palette", json!({"text":"box_width"}));
        h.frames(3);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!h.app.ui.palette_open);
        assert_eq!(h.app.params.as_ref().unwrap().filter, "box_width");
        h.app.params = None;
        h.call("ui.palette", json!({"text":"box"}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"menu:search:design:0"}})).unwrap();
        assert!(!h.app.ui.palette_open);
        assert!(h.app.dialog.is_some(), "a feature opens its existing edit dialog");
    }

    #[test]
    fn document_entity_search_finds_and_activates_bodies_components_sketches_construction_and_views() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;

        // Build a rich live document: parameter formula, construction plane, component + sketch + extrude body, named view.
        h.app.run("parameters.add", json!({"name": "mount_span", "expression": "40 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "mount_half", "expression": "mount_span / 2"})).unwrap();
        let datum = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 12, "name": "MountDatum"})).unwrap();
        let datum_id = datum["feature"].as_u64().unwrap();
        let comp = h.app.run("component.create", json!({"name": "MountPlate"})).unwrap();
        let comp_id = comp["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": comp_id})).unwrap();
        let sk = h.app.run("sketch.create", json!({"plane": "XY", "name": "MountOutline"})).unwrap();
        let sketch_id = sk["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 8, "name": "MountExtrude", "body_name": "MountBody"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("view.save", json!({"name": "MountIso", "camera": {"target": [0, 0, 0], "yaw": 0.6, "pitch": 0.35, "distance": 110}})).unwrap();

        // 1. All document entity kinds appear and sketches/construction are deduplicated from generic features.
        let rows = design_rows(&h.app, "Mount");
        assert!(rows.iter().any(|r| matches!(&r.target, DesignTarget::Body(n) if n == "MountBody")), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Component { id, .. } if id == comp_id)), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Occurrence { component, .. } if component == comp_id)), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Sketch { id, .. } if id == sketch_id)), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(r.target, DesignTarget::Construction(id) if id == datum_id)), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(&r.target, DesignTarget::NamedView(n) if n == "MountIso")), "{rows:?}");
        assert!(rows.iter().any(|r| matches!(&r.target, DesignTarget::Parameter(n) if n == "mount_half") && r.detail.contains("20 mm")), "{rows:?}");
        // No duplicate generic Feature row for sketch_id or datum_id.
        assert!(!rows.iter().any(|r| matches!(r.target, DesignTarget::Feature { id, .. } if id == sketch_id || id == datum_id)), "{rows:?}");

        // 2. Picking a body from Ctrl+K selects it and reveals it in the Browser.
        h.call("ui.palette", json!({"text": "MountBody"}));
        h.frames(3);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!h.app.ui.palette_open);
        assert!(h.app.ui.show_browser);
        assert!(
            h.app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Body { name } if name == "MountBody")),
            "{:?}",
            h.app.session.selection
        );

        // 3. Activating a component selects its placement and reveals it in the Browser.
        let comp_target = rows.iter().find(|r| matches!(r.target, DesignTarget::Component { id, .. } if id == comp_id)).unwrap().target.clone();
        activate_design_target(&mut h.app, comp_target);
        assert_eq!(h.app.tree.picked_components, vec![comp_id]);
        assert!(
            h.app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Occurrence { path } if !path.is_empty())),
            "{:?}",
            h.app.session.selection
        );
        assert!(h.app.tree.reveal_occurrence.is_some());

        // 4. Activating a construction plane opens its editor.
        activate_design_target(&mut h.app, DesignTarget::Construction(datum_id));
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(feature, _)| feature == datum_id)));
        crate::dialogs::cancel(&mut h.app);

        // 5. Activating a named view applies its saved camera.
        h.app.session.camera = None;
        activate_design_target(&mut h.app, DesignTarget::NamedView("MountIso".into()));
        assert!(h.app.session.camera.is_some(), "named view applies camera");

        // 6. Activating a sketch enters sketch editing mode.
        let sketch_target = rows.iter().find(|r| matches!(r.target, DesignTarget::Sketch { id, .. } if id == sketch_id)).unwrap().target.clone();
        activate_design_target(&mut h.app, sketch_target);
        assert_eq!(h.app.session.active_sketch, Some(sketch_id));
    }

    #[test]
    fn tab_fills_selected_registry_id_arrows_choose_and_escape_closes() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.start", json!({"command":"ui.palette"}));
        h.frames(3);
        h.step(&json!({"text":"solid."})).unwrap();
        let first = h.app.sbox.index;
        h.step(&json!({"key":"ArrowDown"})).unwrap();
        assert_ne!(h.app.sbox.index, first);
        h.step(&json!({"key":"ArrowUp"})).unwrap();
        assert_eq!(h.app.sbox.index, first);
        h.step(&json!({"key":"Tab"})).unwrap();
        assert_eq!(h.app.sbox.text, "solid.box");
        assert_eq!(crate::scenario::rect_of("palette:outer"), crate::scenario::rect_of("ribbon:search_popup"));
        assert_eq!(crate::scenario::rect_of("palette:search"), crate::scenario::rect_of("shortcut:search"));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.app.ui.palette_open && h.app.sbox.text.is_empty());
    }

    #[test]
    fn command_search_collection_keeps_the_ranked_commands() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let module = CommandSearch::new().unwrap();
        let mut rt = std::mem::take(&mut app.ui_runtime);
        let mut host = crate::ui_intent::TestHost::default();
        rt.visible.insert(module.id().clone());
        let results_id = NodeId::new("search/results").unwrap();
        app.sbox.used("view.grid");
        app.sbox.used("view.home");
        app.sbox.used("view.fit");
        for (query, first) in [("", "view.fit"), ("extr", "solid.extrude"), ("solid.fil", "solid.fillet"), ("parameters.rename", "parameters.rename")]
        {
            host.queue(Intent {
                node: module.query.clone(),
                instance: module.instance(),
                act: Act::Set(ValueData::Search(query.into())),
                phase: Phase::Live,
            });
            let report = rt.frame(&mut app, &mut host);
            assert_eq!(report.handled, 1, "{report:?}");
            let crate::ui_intent::NodeKind::Collection(results) = &host.find(&results_id).unwrap().kind else { panic!("results collection") };
            let commands: Vec<_> = results.window.rows.iter().map(|row| CommandRow::from_row(row).unwrap().command).collect();
            let expected: Vec<_> = search(&app, query)
                .into_iter()
                .filter(|r| !query.is_empty() || app.sbox.recent.iter().any(|id| id == r.0))
                .take(56)
                .map(|r| r.0)
                .collect();
            if query.is_empty() {
                assert_eq!(commands, ["view.fit", "view.home", "view.grid"]);
            }
            assert_eq!(commands.first(), Some(&first), "{query}");
            assert_eq!(commands, expected, "{query}");
        }
    }

    #[test]
    fn command_search_rejects_weak_matches_and_unrelated_suggestions() {
        solidcraft_engine_app::install();
        assert_eq!(command_score("fillet", "Delete Settings Profile"), 0);
        assert_eq!(command_score("mesure", "Remove Surface Binding"), 0);
        assert!(command_score("mesure", "Measure") > 0);
        assert!(command_score("ppl", "Press Pull") > 0);
        assert_eq!(closest("xyzzy nothing"), None);
        assert_eq!(closest("fliet"), Some("Fillet"));
    }

    #[test]
    fn hostile_queries_and_non_finite_anchors_are_bounded() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        open(&mut h.app, Some(pos2(f32::NAN, f32::INFINITY)));
        h.app.sbox.text = "界".repeat(MAX_QUERY * 2);
        h.frames(3);
        assert_eq!(h.app.sbox.text.chars().count(), MAX_QUERY);
        assert!(crate::scenario::rect_of("ribbon:search_popup").unwrap().is_finite());
        assert!(crate::scenario::handles("menu:").len() <= MAX_RESULTS);
        assert_eq!(closest("fliet"), Some("Fillet"));
        h.call("ui.palette", json!({"open":false}));
        assert!(!h.app.ui.palette_open);
    }
    #[test]
    fn the_closed_field_draws_under_system_windows_and_the_open_sheet_over_them() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        let order = |h: &crate::scenario::Harness| {
            h.ctx.memory(|m| m.areas().visible_layer_ids().into_iter().find(|l| l.id == egui::Id::unique("sc_sbox")).map(|l| l.order))
        };
        // Closed, the field is ribbon chrome: Preferences and the other system windows cover it.
        assert_eq!(order(&h), Some(egui::Order::Background), "the closed field belongs to the ribbon");
        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        let window = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_prefs"))).unwrap();
        let field = crate::scenario::rect_of("ribbon:search").unwrap();
        assert!(order(&h) < Some(egui::Order::Middle), "a system window draws over the closed field");
        assert!(
            !window.contains(field.center()) || h.ctx.memory(|m| m.layer_id_at(field.center())).is_some_and(|l| l.id == egui::Id::unique("sc_prefs"))
        );
        h.call("ui.prefs", json!({"button": "cancel"}));
        // Open, the sheet is a popup again and floats over every window.
        h.call("ui.palette", json!({}));
        h.frames(3);
        assert_eq!(order(&h), Some(egui::Order::Foreground), "the open sheet floats over windows");
    }

    /// With `command_search_centred` (#18309) the shortcut opens the same search centred over
    /// the view, not in the ribbon's corner; Esc or a started command closes it, and the
    /// closed field stays in the ribbon. Off (the default) it opens in place.
    #[test]
    fn the_preference_opens_the_search_centred_over_the_view() {
        use crate::scenario::rect_of;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(!h.app.preferences.command_search_centred, "off by default");
        h.frames(3);
        let closed = rect_of("ribbon:search").unwrap();
        h.call("ui.palette", json!({}));
        h.frames(10);
        assert_eq!(rect_of("ribbon:search").unwrap().right(), closed.right(), "off: it opens in the ribbon");
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(10);

        h.app.preferences.command_search_centred = true;
        h.frames(2);
        assert_eq!(rect_of("ribbon:search"), Some(closed), "closed, the field stays in the ribbon");
        h.call("ui.key", json!({"key": "S"}));
        h.frames(10);
        assert!(h.app.ui.palette_open);
        let view = h.app.viewport.rect.unwrap();
        let field = rect_of("ribbon:search").unwrap();
        assert!(view.contains_rect(field), "{field:?} in {view:?}");
        assert!((field.center().x - view.center().x).abs() < 1.0, "{field:?} centred in {view:?}");
        assert!(field.top() > closed.bottom() + 100.0, "{field:?} below the ribbon");
        assert!(view.contains_rect(rect_of("ribbon:search_popup").unwrap()), "the results under it");
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(10);
        assert!(!h.app.ui.palette_open);
        assert_eq!(rect_of("ribbon:search"), Some(closed), "Esc closes it back into the ribbon");

        // The same results and keys: a command run from it closes it.
        h.call("ui.palette", json!({}));
        h.app.sbox.text = "extrude".into();
        h.frames(3);
        h.call("ui.key", json!({"key": "Enter"}));
        h.frames(10);
        assert!(!h.app.ui.palette_open);
        assert_eq!(h.app.sbox.recent.first().map(String::as_str), Some("solid.extrude"));
        assert_eq!(rect_of("ribbon:search"), Some(closed));
    }

    #[test]
    fn ribbon_field_is_one_editor_and_interpolates_with_anchored_right_edge() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        let closed = crate::scenario::rect_of("ribbon:search").unwrap();
        // Parent bba2183a: 30 pt tab row, 4 pt inset on every side.
        let toolbar = crate::scenario::rect_of("toolbar").unwrap();
        assert_eq!(crate::toolbar::TAB_ROW_HEIGHT, 30.0);
        assert_eq!(crate::toolbar::RIBBON_HEIGHT, 117.0);
        assert_eq!(closed.size(), vec2(ui_kit::CommandSearch::closed_width(&h.ctx, Some("S")), 22.0));
        assert_eq!(closed.right(), toolbar.right() - 4.0);
        assert_eq!(closed.top(), toolbar.top() + 4.0);
        assert_eq!(closed.center().y, toolbar.top() + 15.0);
        h.call("ui.palette", json!({}));
        h.frame();
        let middle = crate::scenario::rect_of("ribbon:search").unwrap();
        assert!(middle.width() > closed.width() && middle.width() < 520.0, "{closed:?} -> {middle:?}");
        assert!(middle.height() > closed.height() && middle.height() < 40.0, "{middle:?}");
        let width_fraction = (middle.width() - closed.width()) / (520.0 - closed.width());
        let height_fraction = (middle.height() - closed.height()) / (40.0 - closed.height());
        assert!((width_fraction - height_fraction).abs() < 0.001);
        assert_eq!(middle.right(), closed.right());
        let unfolding = crate::scenario::rect_of("ribbon:search_popup").unwrap();
        assert!((unfolding.top() - middle.bottom() - egui::emath::GuiRounding::round_ui(Tokens::get().space_6 * width_fraction)).abs() < 0.001);
        h.frames(10);
        let field = crate::scenario::rect_of("ribbon:search").unwrap();
        assert_eq!(field.size(), vec2(520.0, 40.0));
        assert_eq!(field.right(), closed.right());
        assert_eq!(Some(field), crate::scenario::rect_of("shortcut:search"));
        assert_eq!(Some(field), crate::scenario::rect_of("palette:search"));
        let sheet = crate::scenario::rect_of("ribbon:search_popup").unwrap();
        assert_eq!(sheet.top(), field.bottom() + Tokens::get().space_6);
        assert_eq!(sheet.x_range(), field.x_range());
        assert!(sheet.height() > unfolding.height());
        let footer = crate::scenario::rect_of("ribbon:search_footer").unwrap();
        assert_eq!(footer, Rect::from_min_max(pos2(sheet.left(), footer.top()), sheet.right_bottom()));
        // Inspect native accessibility widgets, not just aliases or painted labels.
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        let search_edit = h.ctx.read_response(egui::Id::unique("sc_sbox_text")).unwrap().rect;
        let fields: Vec<_> = nodes
            .iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::TextInput)
            .filter(|(_, n)| {
                n.bounds().is_some_and(|b| {
                    b.y0 >= f64::from(field.top())
                        && b.y1 <= f64::from(sheet.bottom())
                        && b.x0 >= f64::from(field.left())
                        && b.x1 <= f64::from(field.right())
                })
            })
            .collect();
        assert_eq!(fields.len(), 1, "one editor in the field and sheet: {fields:?}");
        assert!(field.contains_rect(search_edit));
        let editor_id = fields[0].0;
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frame();
        let shrinking = crate::scenario::rect_of("ribbon:search").unwrap();
        assert!(shrinking.width() > closed.width() && shrinking.width() < field.width());
        assert!(shrinking.height() > closed.height() && shrinking.height() < 40.0);
        assert_eq!(shrinking.right(), closed.right());
        h.frames(10);
        assert_eq!(crate::scenario::rect_of("ribbon:search").unwrap(), closed);
        h.step(&json!({"click":{"handle":"ribbon:search"}})).unwrap();
        h.frames(10);
        assert!(h.app.ui.palette_open);
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        assert!(nodes.iter().any(|(id, n)| *id == editor_id && n.role() == egui::accesskit::Role::TextInput));
    }

    #[test]
    fn hovering_the_closed_and_open_search_field_uses_the_text_cursor() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        for open in [false, true] {
            if open {
                h.call("ui.palette", json!({}));
                h.frames(10);
            }
            let field = crate::scenario::rect_of("ribbon:search").unwrap();
            // Cover the icon, editor and keycap, including the closed click overlay.
            for x in [field.left() + 12.0, field.center().x, field.right() - 12.0] {
                h.step(&json!({"move": [x, field.center().y]})).unwrap();
                h.frames(2);
                assert_eq!(h.output.cursor_icon, egui::CursorIcon::Text, "open={open}, x={x}");
            }
        }
    }

    #[test]
    fn search_respects_instant_animation_and_click_away_reverses_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.frames(3);
        let closed = crate::scenario::rect_of("ribbon:search").unwrap();
        h.step(&json!({"click":{"handle":"ribbon:search"}})).unwrap();
        h.frames(2);
        assert!(h.app.ui.palette_open);
        let field = crate::scenario::rect_of("ribbon:search").unwrap();
        assert_eq!(field.size(), vec2(520.0, 40.0));
        assert_eq!(field.right(), closed.right());
        h.step(&json!({"click":[10,600]})).unwrap();
        h.frames(2);
        assert!(!h.app.ui.palette_open);
        assert_eq!(crate::scenario::rect_of("ribbon:search").unwrap(), closed);
    }

    #[test]
    fn saved_pins_remain_visible_without_a_query_or_recent_commands() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.sbox.load(&json!({"pinned":["solid.extrude"]}));
        h.call("ui.palette", json!({}));
        h.frames(3);
        assert!(h.app.sbox.recent.is_empty());
        assert!(crate::scenario::rect_of("menu:solid.extrude").is_some());
        assert_eq!(crate::scenario::handles("menu:").len(), 1);
    }

    #[test]
    fn palette_keeps_two_letter_abbreviations_and_opens_construction_plane_editor() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        // Two-letter and digit-bearing abbreviations (`bx` -> `Box` / `Box1`, `3pa` -> `3-Point Arc`) remain available in Ctrl+K.
        assert!(search(&h.app, "bx").iter().any(|r| r.0 == "solid.box"), "bx must still find Box");
        assert!(search(&h.app, "3pa").iter().any(|r| r.0 == "sketch.arc.three_point"), "3pa must still find 3-Point Arc");

        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box1"})).unwrap();
        assert!(
            design_rows(&h.app, "bx").iter().any(|r| matches!(&r.target, DesignTarget::Feature { .. }) && r.label.contains("Box")),
            "bx must find Box in design rows"
        );

        let reply = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 12.0, "name": "DatumOffset"})).unwrap();
        let plane_id = reply["feature"].as_u64().expect("construction plane feature id");
        let rows = design_rows(&h.app, "DatumOffset");
        let plane_row =
            rows.iter().find(|r| matches!(r.target, DesignTarget::Construction(id) if id == plane_id)).expect("construction plane in design rows");
        activate_design_target(&mut h.app, plane_row.target.clone());
        assert!(h.app.dialog.is_some(), "selecting a construction plane opens its feature editor");
    }
}
