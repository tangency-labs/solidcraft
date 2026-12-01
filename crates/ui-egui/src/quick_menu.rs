//! The quick menu (#5501): a list at the cursor of the commands that take the selection, or,
//! with nothing they take selected, the tools of the part of the application in use (a sketch's,
//! a Solid tab's…: the mouse-gesture ring's tools for that studio).
//!
//! [`KEY`] opens it at the cursor. With the preference `quick_menu_after_selection` (off by
//! default) it also opens by itself shortly after a click in the viewport selects something a
//! command takes, and only then. It is a context menu ([`Target::Quick`]): Esc, a click elsewhere
//! or a pick closes it, and so does the pointer moving [`LEAVE`] points away from it or the
//! selection changing.
//!
//! What fits comes from the commands themselves (`CommandSpec::for_selection`): a constraint
//! runs with the parameters the selection gives; any other command starts as a toolbar click
//! would, and its dialog takes the selection.

use egui::{Pos2, Rect};
use solidcraft_engine::Sel;

use crate::SolveApp;
use crate::context_menu::Target;
use crate::ui_kit::Item;

/// Opens the quick menu at the cursor, while no command is bound to it (a binding the person made
/// wins).
pub const KEY: &str = "Shift+S";
/// How far the pointer may move away from the open menu before it closes, in points.
pub(crate) const LEAVE: f32 = 60.0;
/// How long after a selecting click the menu waits before it opens by itself, in seconds.
const DELAY: f64 = 0.3;
/// How far a click may move and still count as a click (not a box selection), in points.
const CLICK: f32 = 6.0;

/// What the quick menu keeps between frames.
#[derive(Default)]
pub struct Watch {
    /// The selection last seen: a different one is a change.
    seen: Vec<Sel>,
    /// Where the primary button went down, while it was down.
    press: Option<Pos2>,
    /// Whether that press began over the 3D viewport rather than a side panel.
    press_in_view: bool,
    /// The last click that did not move (where and when it was let go).
    click: Option<(Pos2, f64)>,
    /// Whether the last click began in the viewport.
    click_in_view: bool,
    /// A selection made by a click: the menu opens at this point at this time.
    due: Option<(Pos2, f64)>,
    /// True while the automatic selection toolbar, rather than the full quick menu, is open.
    pub(crate) compact: bool,
}

impl Watch {
    /// A breadcrumb click changes selection intentionally; do not treat it as a fresh viewport pick.
    pub(crate) fn remember_selection(&mut self, selection: &[Sel]) {
        self.seen = selection.to_vec();
        self.click = None;
        self.due = None;
    }
}

/// Breadcrumbs follow the actual placement, including when several copies share a part.
pub(crate) fn breadcrumbs(app: &SolveApp) -> Vec<(String, Sel)> {
    let [picked] = app.session.selection.as_slice() else { return Vec::new() };
    let body = match picked {
        Sel::Body { name } => Some(name),
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => Some(body),
        _ => None,
    };
    let path = match picked {
        Sel::Occurrence { path } => path.clone(),
        _ => body.and_then(|name| crate::browser::placed_body_path(app, name)).unwrap_or_default(),
    };
    let mut crumbs = Vec::new();
    for count in 1..=path.len() {
        let prefix = &path[..count];
        if let Ok(placement) = app.session.occurrence_placement(prefix) {
            crumbs.push((placement.name, Sel::Occurrence { path: prefix.to_vec() }));
        }
    }
    if let Some(name) = body {
        crumbs.push((name.clone(), Sel::Body { name: name.clone() }));
        let kind = match picked {
            Sel::Face { .. } => "ui.selection_crumb_face",
            Sel::Edge { .. } => "ui.selection_crumb_edge",
            Sel::Vertex { .. } => "ui.selection_crumb_vertex",
            _ => return crumbs,
        };
        crumbs.push((app.tr(kind).into(), picked.clone()));
    }
    crumbs
}

/// The selection toolbar is intentionally limited to the SolidWorks navigation preset.
pub(crate) fn supports_selection_toolbar(app: &SolveApp) -> bool {
    app.preferences.nav == crate::mouse_gesture::MOUSE_MODE
        && app.session.active_sketch.is_none()
        && !crate::render_workspace::active(app)
        && !crate::drawing_workspace::active(app)
}

/// Open a placed part at the selected assembly transform. Native linked parts use the
/// existing Edit in Place workflow; internal/STEP-backed placements use an embedded view.
pub(crate) fn open_part_in_position(app: &mut SolveApp, path: Vec<u64>) -> Result<(), String> {
    let placement = app.session.occurrence_placement(&path).map_err(|e| e.to_string())?;
    match app.session.doc.links.get(&placement.component) {
        Some(link) if link.step_names.is_none() => {
            crate::edit_in_place::open_in_position(app, placement.component, path);
            Ok(())
        }
        _ => crate::documents::open_embedded_part(app, &path),
    }
}

/// Optional commands a user can pin beside the breadcrumb and suggested-command row.
pub(crate) const EXTRA: &[(&str, &str)] = &[
    ("ui.isolateOccurrence", "Isolate"),
    ("ui.zoomTo", "Zoom to Selection"),
    ("ui.moveOccurrence", "Move/Copy"),
    ("ui.properties", "Properties"),
    ("ui.export", "Export…"),
    ("ui.viewOccurrenceMates", "View Mates"),
    ("ui.openPartInPosition", "Open Part in Position"),
];

/// The commands that take the session's selection, in toolbar order: constraints with the
/// parameters it gives them, other commands to start as from the toolbar.
pub(crate) fn fitting(app: &SolveApp) -> Vec<Item> {
    if !app.session.has_selection() {
        return Vec::new();
    }
    let mut items: Vec<_> = solidcraft_engine::command_specs()
        .into_iter()
        .filter(|spec| !spec.tab.is_empty() && spec.planned.is_none())
        .filter_map(|spec| {
            let params = spec.for_selection(&app.session)?;
            let item = crate::context_menu::cmd(app, spec.id, spec.label);
            Some(if spec.panel == "CONSTRAINTS" { item.with(params) } else { item })
        })
        .collect();
    if app.session.active_sketch.is_none()
        && crate::dialogs_constrain::selection_fits(app)
        && !items.iter().any(|item| item.id == "assembly.constraint.create")
    {
        items.push(crate::context_menu::cmd(app, "assembly.constraint.create", "Constrain"));
    }
    items
}

/// The menu's rows: the commands that take the selection, else the studio's tools.
pub(crate) fn items(app: &SolveApp) -> Vec<Item> {
    let fit = fitting(app);
    if !fit.is_empty() {
        return fit;
    }
    crate::mouse_gesture::items(app, crate::mouse_gesture::Studio::of(app))
}

/// Opens the quick menu at `at`.
pub fn open(app: &mut SolveApp, at: Pos2) {
    app.menu.quick.compact = false;
    crate::context_menu::open_for(app, at, Target::Quick);
}

/// Whether the pointer has left the open quick menu `rect` far enough to close it.
pub(crate) fn left(rect: Rect, pointer: Option<Pos2>) -> bool {
    pointer.is_some_and(|p| !rect.expand(LEAVE).contains(p))
}

/// One frame: follows clicks in the viewport and the selection, opens the menu after a
/// selecting click (with the preference on) and closes it when the selection changes.
pub(crate) fn watch(app: &mut SolveApp, ctx: &egui::Context) {
    let (pressed, released, pos, now) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.latest_pos(), i.time));
    if pressed {
        app.menu.quick.press = pos;
        app.menu.quick.press_in_view = app.viewport.mouse.is_some();
    }
    if released
        && let (Some(p0), Some(p)) = (app.menu.quick.press.take(), pos)
        && p0.distance(p) <= CLICK
    {
        app.menu.quick.click = Some((p, now));
        app.menu.quick.click_in_view = app.menu.quick.press_in_view;
    }
    if app.session.selection != app.menu.quick.seen {
        app.menu.quick.seen = app.session.selection.clone();
        app.menu.quick.due = None;
        if app.viewport.context_menu.is_some() && app.menu.target == Target::Quick {
            crate::context_menu::close(app);
        }
        // Only a click's own selection: not a box selection, a browser pick or a script's.
        // An occurrence row is also accepted when the selection toolbar is enabled.
        if let Some((p, t)) = app.menu.quick.click.take()
            && (app.menu.quick.click_in_view
                || (supports_selection_toolbar(app) && matches!(app.session.selection.as_slice(), [Sel::Occurrence { .. }])))
            && now - t < 0.5
            && after_selection_ready(app)
        {
            app.menu.quick.due = Some((p, now + DELAY));
        }
    }
    let Some((p, t)) = app.menu.quick.due else { return };
    if !after_selection_ready(app) || pos.is_some_and(|q| q.distance(p) > CLICK) {
        app.menu.quick.due = None;
    } else if now >= t {
        app.menu.quick.due = None;
        crate::browser::prepare_body_paths_with(app, Some(ctx));
        let crumbs = breadcrumbs(app);
        let compact = supports_selection_toolbar(app)
            && app.preferences.selection_breadcrumbs
            && app.preferences.selection_breadcrumbs_at_pointer
            && !crumbs.is_empty();
        if !fitting(app).is_empty() || compact {
            open(app, p);
            app.menu.quick.compact = compact;
        }
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((t - now).max(0.01)));
    }
}

/// The preference is on and nothing else has the pointer: no menu, tool or dialog.
fn after_selection_ready(app: &SolveApp) -> bool {
    (app.preferences.quick_menu_after_selection
        || (supports_selection_toolbar(app) && app.preferences.selection_breadcrumbs && app.preferences.selection_breadcrumbs_at_pointer))
        && app.viewport.context_menu.is_none()
        && app.tool.is_none()
        && app.dialog.is_none()
}

#[cfg(test)]
#[path = "quick_menu_tests.rs"]
mod tests;
