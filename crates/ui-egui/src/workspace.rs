//! Ribbon structure is UI data; command registrations retain their original placements.
//! Explicit ids override the old placement table and can also share a command across sections.

use solidcraft_engine::CommandSpec;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_theme::{AccentRamp, TabAccent, TabStyle, TabTable, Tokens};

#[cfg(test)]
#[path = "workspace_active_body_tests.rs"]
mod active_body_tests;

pub const RENDER_TABS: &[&str] = &["RENDER"];

pub fn render_tab(tab: &str) -> bool {
    RENDER_TABS.contains(&tab)
}

/// A tab's registry name in normal word casing: "SHEET METAL" → "Sheet Metal".
pub fn word_cased(name: &str) -> String {
    name.split_whitespace()
        .map(|word| {
            let lower = word.to_lowercase();
            let mut chars = lower.chars();
            chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A ribbon tab's name as the ribbon shows it, in the current language: "SHEET METAL" reads
/// "Sheet Metal", or "Blech" in German. A partial catalog may translate only the word-cased name.
pub fn tab_name(tab: &str) -> String {
    let cased = word_cased(solidcraft_ui_text::tr_label(tab_label(tab)));
    solidcraft_ui_text::tr_label(&cased).to_string()
}

pub const TABS: &[&str] = &["MODEL", "SURFACE", "ASSEMBLE", "INSERT", "INSPECT", "ANNOTATE", "MANAGE", "VIEW"];

/// The contextual tab Assemble mode opens while it runs, as a sketch opens SKETCH
/// ([`crate::environment::Assemble`]).
pub const ASSEMBLE_MODE_TAB: &str = "ASSEMBLE MODE";

pub const DRAWING_TABS: &[&str] = &["DRAWING LAYOUT", "DRAWING ANNOTATE", "DRAWING PARTS", "DRAWING REVIEW"];

pub fn drawing_tab(tab: &str) -> bool {
    DRAWING_TABS.contains(&tab)
}

/// Unique saved tab keys keep Drawing customisations separate from Design.
pub fn tab_label(tab: &str) -> &str {
    match tab {
        "DRAWING LAYOUT" => "Layout",
        "DRAWING ANNOTATE" => "Annotate",
        "DRAWING PARTS" => "Parts & Tables",
        "DRAWING REVIEW" => "Review",
        _ => tab.strip_prefix("RENDER ").unwrap_or(tab),
    }
}

/// Workspace switching has one lifecycle for menus and automation.
pub fn enter(app: &mut crate::SolveApp, workspace: &str) -> Result<(), String> {
    if workspace.starts_with("plugin:") {
        return crate::plugin_workspaces::enter(app, workspace);
    }
    if !matches!(workspace, "design" | "render" | "drawing") {
        return Err(tr!(app, "ui.plugin_workspace.unknown").to_owned());
    }
    // Leaving is best effort: a plugin workspace that cannot restore its layout must never trap
    // the user away from the built-in workspaces.
    if let Some(reason) = crate::plugin_workspaces::leave_best_effort(app) {
        app.messages.push(&reason, true, crate::now_ms());
    }
    if app.preferences.workspace_follows_view {
        return focus_workspace(app, workspace);
    }
    enter_legacy(app, workspace)
}

/// The workspace shown, as [`enter`] takes it: `design`, `drawing`, `render`, or a plugin
/// workspace's namespaced id.
pub fn current_workspace(app: &crate::SolveApp) -> &str {
    if let Some(id) = crate::plugin_workspaces::active_id(app) {
        id
    } else if crate::drawing_workspace::active(app) {
        "drawing"
    } else if crate::render_workspace::active(app) {
        "render"
    } else {
        "design"
    }
}

/// Where the user is now, most specific first, for a device that shows a screen for each place
/// (a device app on the navigation bridge): `SKETCH` while a sketch is being edited, then the
/// ribbon tab shown (in a plugin workspace, the tab of its own ribbon), then the tab a contextual
/// tab such as SKETCH goes back to, then the workspace ([`current_workspace`]). Each name once,
/// as the app keeps it: ribbon tabs by their registry names ("SHEET METAL"). A sketch suspended
/// because another view has the focus (the workspace follows the view) is not where the user is:
/// [`focused_sketch`] decides, as it does for the ribbon.
pub fn where_now(app: &crate::SolveApp) -> Vec<&str> {
    let sketching = (app.session.active_sketch.is_some() || app.session.sheet_sketching()) && focused_sketch(app).is_some();
    let tab = crate::plugin_workspaces::ribbon_tab(app).unwrap_or(&app.ui.tab);
    let places = [sketching.then_some("SKETCH"), Some(tab), app.ui.mode_return_tab.as_deref(), Some(current_workspace(app))];
    let mut names: Vec<&str> = Vec::new();
    for name in places.into_iter().flatten() {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn enter_legacy(app: &mut crate::SolveApp, workspace: &str) -> Result<(), String> {
    match workspace {
        "drawing" => {
            if crate::render_workspace::active(app) {
                crate::render_workspace::enter(app, false)?;
            }
            crate::drawing_workspace::enter(app, true)
        }
        "design" if crate::drawing_workspace::active(app) => crate::drawing_workspace::enter(app, false),
        "design" | "render" => {
            crate::drawing_workspace::enter(app, false)?;
            crate::render_workspace::enter(app, workspace == "render")
        }
        _ => Err("workspace must be design, render or drawing".into()),
    }
}

/// Window-local ribbon state survives focus changes without becoming document data.
pub(crate) type ViewRibbon = (String, Option<String>, Option<String>);

pub(crate) fn focused_sketch(app: &crate::SolveApp) -> Option<u64> {
    app.session
        .active_sketch
        .or_else(|| app.session.active_sheet_sketch.as_ref().map(|entry| entry.sketch))
        .filter(|_| !app.preferences.workspace_follows_view || app.session.editing_view() == Some(app.docs.views.active().id))
}

pub(crate) fn sheet_scope(app: &crate::SolveApp) -> bool {
    app.docs.views.active().kind == solidcraft_views::ViewKind::Sheet
}

pub(crate) fn sync_history(app: &mut crate::SolveApp) {
    if sheet_scope(app) {
        app.session.model_focus = false;
    } else {
        crate::drawing_workspace::sync_history(app);
    }
}

/// Canonical tool state stays alive while its sketch owner is unfocused.
pub(crate) fn tool_receives_input(app: &crate::SolveApp) -> bool {
    !app.preferences.workspace_follows_view
        || (app.session.active_sketch.is_none() && app.session.active_sheet_sketch.is_none())
        || focused_sketch(app).is_some()
}

pub(crate) fn remember_view(app: &mut crate::SolveApp, view: u64) {
    if app.preferences.workspace_follows_view {
        app.view_ribbons.insert((app.session.uid, view), (app.ui.tab.clone(), app.ui.ribbon_context.clone(), app.ui.mode_return_tab.clone()));
    }
}

/// Project committed local focus. This is presentation and receiver state, never an edit.
/// It deliberately leaves the current sketch/tool and every view camera untouched.
pub(crate) fn apply_focused_view(app: &mut crate::SolveApp, view: &solidcraft_views::DesignView) -> Result<(), String> {
    use solidcraft_views::ViewKind;
    if !app.preferences.workspace_follows_view {
        return Ok(());
    }
    if view.kind == ViewKind::Sheet {
        crate::sheet_views::focus(app, view)?;
    } else if view.kind == ViewKind::Render {
        crate::render_workspace::focus_view_framing(app, view.id);
    }
    let home = crate::documents::view_workspace(view.kind);
    let current_workspace = if drawing_tab(&app.ui.tab) {
        "DRAWING LAYOUT"
    } else if render_tab(&app.ui.tab) {
        "RENDER"
    } else {
        "MODEL"
    };
    let remembered = app.view_ribbons.get(&(app.session.uid, view.id)).cloned();
    if let Some((tab, context, back)) = remembered.filter(|(tab, _, _)| match view.kind {
        ViewKind::Sheet => drawing_tab(tab),
        ViewKind::Render => render_tab(tab),
        _ => !drawing_tab(tab) && !render_tab(tab),
    }) {
        app.ui.tab = tab;
        app.ui.ribbon_context = context;
        app.ui.mode_return_tab = back;
    } else if current_workspace != home {
        app.ui.tab = home.into();
        app.ui.ribbon_context = None;
        app.ui.mode_return_tab = None;
    }
    crate::drawing_workspace::swap_selection(app);
    sync_history(app);
    sync_context(app);
    Ok(())
}

/// Commands use committed focus even while the main window paints a different ribbon.
/// Camera/display commands keep the temporary canvas receiver borrowed by navigation.
pub(crate) fn command_receiver(app: &mut crate::SolveApp, id: &str, params: &serde_json::Value) -> Result<(), String> {
    use solidcraft_engine::cmd::Part;
    use solidcraft_views::ViewKind;
    let authoring = solidcraft_engine::find_command(id).is_some_and(|command| {
        command.undoable || app.session.command_starts_edit(command, params) || matches!(command.part, Part::Drawing | Part::Sketch)
    });
    if !app.preferences.workspace_follows_view || !(authoring || id.starts_with("edit.") || id.starts_with("select.")) {
        crate::drawing_workspace::sync_history(app);
        return Ok(());
    }
    let explicit = matches!(id, "sketch.create" | "sketch.create3d" | "sketch.edit" | "drawing.sketch.create" | "drawing.sketch.edit")
        .then(|| params.get("view").and_then(serde_json::Value::as_u64))
        .flatten();
    let target = explicit.unwrap_or_else(|| crate::view_windows::command_view(app));
    let view = crate::view_windows::layout_views(app).into_iter().find(|(_, view)| view.id == target).map(|(_, view)| view.clone());
    let Some(view) = view else { return Err("no_such_view".into()) };
    let legacy_page = view.kind == ViewKind::Model
        && crate::drawing_workspace::active(app)
        && !crate::view_windows::layout_views(app).iter().any(|(_, view)| view.kind == ViewKind::Sheet);
    if view.kind == ViewKind::Sheet {
        if let Err(error) = crate::sheet_views::focus(app, &view) {
            // Undo must still be able to bring back the sheet this view was showing.
            let drawing = matches!(id, "edit.undo" | "edit.redo")
                .then(|| {
                    view.subject
                        .as_deref()
                        .and_then(|subject| subject.split_once('/'))
                        .and_then(|(drawing, _)| solidcraft_engine::doc::ids::decode(drawing))
                })
                .flatten()
                .filter(|drawing| app.session.doc.drawing(*drawing).is_some());
            let Some(drawing) = drawing else { return Err(error) };
            app.session.open_drawing = Some(drawing);
        }
        crate::drawing_workspace::select_receiver(app, true);
        crate::drawing_workspace::sync_history_for(app, true);
    } else if legacy_page {
        crate::drawing_workspace::select_receiver(app, true);
        crate::drawing_workspace::sync_history_for(app, true);
    } else {
        crate::drawing_workspace::select_receiver(app, false);
        crate::drawing_workspace::sync_history_for(app, false);
    }
    Ok(())
}

pub(crate) fn switcher_available(app: &crate::SolveApp) -> bool {
    app.applying.is_none()
        && app.pending_feature_edit.is_none()
        && app.editing_state.is_none()
        && (app.dialog.is_none() || app.session.active_sketch.is_some())
        && !app.file_load_holds()
}

/// The workspace switcher's right-click menu: the panel layouts of the workspace shown, then the
/// ribbon's own options, then Preferences › Layout. Every row is a command or opens a page.
pub(crate) fn options_items(app: &crate::SolveApp) -> Vec<crate::ui_kit::Item> {
    use crate::context_menu::{act, cmd};
    use crate::ui_kit::Item;
    use serde_json::json;
    let mut items = Vec::new();
    if let Ok(view) = crate::panel_runtime::layout_preferences_view(app) {
        let current = json!(view.entries.iter().find(|entry| entry.selected).map(|entry| &entry.name));
        let layouts: Vec<Item> = view
            .entries
            .iter()
            .map(|entry| {
                // A built-in layout reads as its workspace; one the user saved, as its name.
                let label = (!entry.user)
                    .then(|| view.workspaces.iter().find(|workspace| workspace.id == entry.layout.workspace))
                    .flatten()
                    .map_or(entry.name.as_str(), |workspace| app.tr_by_id(&workspace.title_key));
                let item = cmd(app, "layout.apply", label).with(json!({ "name": entry.name })).key("");
                crate::context_menu::checked_choice(app, item, &current)
            })
            .collect();
        let mut group =
            act("ui.group.workspace_layouts", tr!(app, "ui.workspace_options.panel_layout"), "display").on(layouts.iter().any(|item| item.enabled));
        group.children = layouts;
        items.push(group);
        items.push(act("ui.workspaceSaveLayout", tr!(app, "ui.workspace_options.save_layout"), "save"));
        // Off while the panels already sit as the workspace's default has them, unless that is
        // the fallback shown for a saved layout that could not be restored (#32618).
        items.push(cmd(app, "layout.reset", tr!(app, "cmd.layout.reset")).with(json!({})).on(!view.default_matches || view.restore_pending));
        items.push(Item::sep());
    }
    // The ribbon's own options, as its right-click offers them.
    items.extend(
        crate::toolbar_custom::toolbar_items(app)
            .into_iter()
            .filter(|item| matches!(item.id.as_str(), "view.ribbon_tabs_only" | "ui.toolbarCustomize")),
    );
    if !items.last().is_some_and(Item::is_sep) {
        items.push(Item::sep());
    }
    items.push(act("ui.workspaceLayoutPreferences", tr!(app, "ui.workspace_options.preferences"), "settings"));
    items
}

/// Run a row of [`options_items`]: a layout is applied or reset with its outcome on the status
/// bar, as Preferences › Layout reports it.
pub(crate) fn run_option(app: &mut crate::SolveApp, id: &str, params: serde_json::Value) {
    match id {
        "ui.workspaceSaveLayout" => crate::prefs::open_save_layout(app),
        "ui.workspaceLayoutPreferences" => crate::prefs::open_at(app, crate::prefs::PAGE_LAYOUT),
        "layout.apply" | "layout.reset" => {
            let workspace = crate::panel_runtime::layout_preferences_view(app)
                .ok()
                .and_then(|view| view.workspaces.into_iter().find(|workspace| workspace.id == view.selected_workspace))
                .map(|workspace| app.tr_by_id(&workspace.title_key).to_owned())
                .unwrap_or_default();
            let name = params.get("name").and_then(serde_json::Value::as_str).map(str::to_owned);
            match app.run(id, params) {
                Ok(_) => {
                    let message = match name {
                        Some(name) => tr!("ui.panel_layout.applied", name = &name, workspace = &workspace),
                        None => tr!("ui.workspace_options.reset_done", workspace = &workspace),
                    };
                    app.set_status(message, false);
                }
                Err(reason) => app.set_status(reason, true),
            }
        }
        _ => {}
    }
}

fn focus_workspace(app: &mut crate::SolveApp, workspace: &str) -> Result<(), String> {
    use solidcraft_views::ViewKind;
    if !switcher_available(app) {
        return Err(tr!("workspace_focus.finish_operation").into());
    }
    let kind = match workspace {
        "design" => ViewKind::Model,
        "render" => ViewKind::Render,
        "drawing" => ViewKind::Sheet,
        _ => return Err("workspace must be design, render or drawing".into()),
    };
    crate::sketch_view::sync(app)?;
    let origin = app.view_windows.current_window();
    let open = app.session.view_context.descriptors();
    let recent = app.session.view_context.recent();
    let eligible = |view: &&solidcraft_engine::ViewDescriptor| {
        view.kind == kind && (kind != ViewKind::Sheet || crate::sheet_views::resolve(app, view.subject.as_deref()).is_ok())
    };
    let candidate = recent
        .iter()
        .filter_map(|id| open.iter().find(|view| view.id == *id))
        .filter(eligible)
        .find(|view| view.window == u64::from(origin))
        .or_else(|| open.iter().filter(eligible).find(|view| view.window == u64::from(origin)))
        .or_else(|| recent.iter().filter_map(|id| open.iter().find(|view| view.id == *id)).find(eligible))
        .or_else(|| open.iter().find(eligible))
        .map(|view| (view.id, view.window));
    if let Some((id, window)) = candidate {
        crate::view_windows::focus_view(app, id, u32::try_from(window).ok())?;
        if window == u64::from(origin) && app.docs.views.active().id == id {
            let view = app.docs.views.active().clone();
            let matches = match kind {
                ViewKind::Sheet => drawing_tab(&app.ui.tab),
                ViewKind::Render => render_tab(&app.ui.tab),
                _ => !drawing_tab(&app.ui.tab) && !render_tab(&app.ui.tab),
            };
            if !matches {
                apply_focused_view(app, &view)?;
            }
        }
        return Ok(());
    }
    let subject = if kind == ViewKind::Sheet {
        let Some((drawing, sheet)) = app.session.doc.drawings.iter().find_map(|drawing| drawing.sheets.first().map(|sheet| (drawing.id, sheet.id)))
        else {
            // The existing empty Drawing page offers New Sheet; no fake Sheet receiver is made.
            return crate::drawing_workspace::enter(app, true);
        };
        Some(crate::sheet_views::subject(drawing, sheet))
    } else {
        None
    };
    // Normal view commands retain admission, limits and automation visibility.
    let previous = app.docs.views.active().id;
    // Opening makes the new view active before it has a cell, so is_tiled() is
    // temporarily false even while the original layout still exists.
    let was_tiled = app.docs.views.is_tiled();
    let reply = app.run("tab.view.open", serde_json::json!({"kind":kind.key(), "subject":subject, "reuse":false, "window":origin}))?;
    let id = reply.get("id").and_then(serde_json::Value::as_u64).unwrap_or_else(|| app.docs.views.active().id);
    if !app.docs.views.get(id).is_some_and(|view| view.kind == kind) {
        return Err(tr!("workspace_focus.view_unavailable").into());
    }
    if was_tiled && !app.docs.views.tiles().is_some_and(|tiles| tiles.contains(id)) {
        crate::documents::change_views(app, |views| {
            views.activate(previous);
            if !views.fill_empty(0, id) {
                views.show_beside(id, solidcraft_views::Edge::Right);
            }
            views.activate(id);
        });
    }
    crate::view_windows::focus_view(app, id, Some(origin))
}

/// Every tab's exact registry name with its accent: the contextual and specialty tabs, and the
/// legacy Render sub-tabs that still share the Render accent. Theme files key their per-tab
/// tables by these names; an unknown name must never silently become Model on import. Model
/// and the utility tabs keep the main accent.
pub const TAB_ACCENTS: TabTable = TabTable::new(&[
    tab_style("MODEL", AccentRamp::Main, None),
    tab_style("SKETCH", AccentRamp::Sketch, Some("sketch")),
    tab_style("SURFACE", AccentRamp::Surface, Some("surface")),
    tab_style("MESH", AccentRamp::Mesh, Some("mesh")),
    tab_style("FORM", AccentRamp::Form, Some("form")),
    tab_style("SHEET METAL", AccentRamp::Sheet, None),
    tab_style("WELDMENTS", AccentRamp::Main, None),
    tab_style("ASSEMBLE", AccentRamp::Main, None),
    tab_style(ASSEMBLE_MODE_TAB, AccentRamp::Main, None),
    tab_style("INSERT", AccentRamp::Main, None),
    tab_style("INSPECT", AccentRamp::Main, None),
    tab_style("ANNOTATE", AccentRamp::Main, None),
    tab_style("MANAGE", AccentRamp::Main, None),
    tab_style("VIEW", AccentRamp::Main, None),
    tab_style("RENDER", AccentRamp::Render, None),
    tab_style("RENDER APPEARANCE", AccentRamp::Render, None),
    tab_style("RENDER SCENE", AccentRamp::Render, None),
    tab_style("RENDER CAMERA", AccentRamp::Render, None),
]);

const fn tab_style(name: &'static str, ramp: AccentRamp, icon_accent: Option<&'static str>) -> TabStyle {
    TabStyle { name, ramp, icon_accent }
}

/// Install [`TAB_ACCENTS`] as the theme's tab table (theme files key their per-tab tables by
/// these names): at startup, before any theme file is read, and in every test context. Calling
/// it again does nothing.
pub fn install_tabs() {
    solidcraft_theme::install_tabs(TAB_ACCENTS);
}

/// The selection colours of `tab` in `t` ([`TAB_ACCENTS`]).
pub fn tab_accent(t: &Tokens, tab: &str) -> TabAccent {
    TAB_ACCENTS.accent(t, tab)
}

/// The ribbon tab whose [`tab_accent`] a design view kind ("Model", "Sheet", "Render",
/// "Animation") borrows for its sub-tab fill, ink and tint. A sheet reads as Sheet Metal; an
/// animation has no ribbon tab of its own and keeps the main accent.
pub fn view_accent_tab(kind: &str) -> &'static str {
    match kind {
        "Sheet" => "SHEET METAL",
        "Render" => "RENDER",
        _ => "MODEL",
    }
}

/// The stroke colour of a design view kind's icon in the Tabs board: its fill in the light theme
/// and a brighter step of it in the dark one. Model and Render follow their accents;
/// Sheet is teal and Animation amber, as drawn. The board shows no dark Animation stroke, so it
/// reuses the dark Surface ink. Unknown kinds take Model's.
pub fn view_icon_colour(kind: &str, dark: bool) -> egui::Color32 {
    let hex: u32 = match (kind, dark) {
        ("Sheet", false) => 0x0f7b72,
        ("Sheet", true) => 0x3dbfb1,
        ("Render", false) => 0xa8326e,
        ("Render", true) => 0xe57ba8,
        ("Animation", false) => 0x9a5a00,
        ("Animation", true) => 0xe0914a,
        (_, false) => 0x236ead,
        (_, true) => 0x5aa6f5,
    };
    egui::Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The icon accent of a history step: the accent of the tab its feature kind belongs to.
/// Surface aliases also cover Patch/Stitch/Thicken and other surface features without a
/// Surface-prefixed kind.
pub fn feature_icon_accent(kind: &str, icon: &str) -> Option<&'static str> {
    let tab = if kind.starts_with("Sketch") {
        "SKETCH"
    } else if kind.starts_with("Surface") || icon.starts_with("surface_") || icon == "continuity" {
        "SURFACE"
    } else if kind.starts_with("Mesh") {
        "MESH"
    } else if kind.starts_with("Form") {
        "FORM"
    } else {
        "MODEL"
    };
    TAB_ACCENTS.icon_accent(tab)
}

/// Reading order of the compact, three-column constraint gallery. Icons come from each spec.
pub const CONSTRAINT_GALLERY: &[&str] = &[
    "sketch.constraint.horizontal_vertical",
    "sketch.constraint.coincident",
    "sketch.constraint.tangent",
    "sketch.constraint.equal",
    "sketch.constraint.parallel",
    "sketch.constraint.perpendicular",
];

/// Whether a Constrain-panel command is drawn as a small grid cell: the default gallery and any
/// other constraint the user pins, since every constraint has a small `c_` icon in the same style.
pub fn constraint_cell(id: &str) -> bool {
    CONSTRAINT_GALLERY.contains(&id)
        || (id.starts_with("sketch.constraint.") && solidcraft_engine::find_command(id).is_some_and(|c| c.icon.starts_with("c_")))
}

/// The small-icon ribbon (a Layout preference): panels add these commands as small icon cells
/// after their large buttons, three rows high and up to [`GRID_COLUMNS`] wide, filled column by
/// column so every command keeps its place. Icons come from each spec; the full names are in the
/// tooltips.
pub struct Grid {
    pub tab: &'static str,
    pub panel: &'static str,
    pub ids: &'static [&'static str],
}

pub const GRID_COLUMNS: usize = 4;

pub const GRIDS: &[Grid] = &[
    Grid {
        tab: "SKETCH",
        panel: "CREATE",
        ids: &[
            "sketch.slot.center_to_center",
            "sketch.polygon.inscribed",
            "sketch.spline.fit_point",
            "sketch.ellipse",
            "sketch.conic",
            "sketch.point",
            "sketch.centerline",
            "sketch.infinite",
            "sketch.text",
            "sketch.rectangle.center",
            "sketch.circle.three_point",
            "sketch.arc.tangent",
        ],
    },
    Grid {
        tab: "SKETCH",
        panel: "MODIFY",
        ids: &[
            "sketch.extend",
            "sketch.break",
            "sketch.blend_curve",
            "sketch.chamfer.equal_distance",
            "sketch.chamfer.two_distance",
            "sketch.chamfer.distance_angle",
            "sketch.move",
            "sketch.scale",
            "sketch.copy",
            "sketch.cut",
            "sketch.paste",
        ],
    },
    Grid {
        tab: "SKETCH",
        panel: "CONSTRAIN",
        ids: &[
            "sketch.constraint.horizontal_vertical",
            "sketch.constraint.coincident",
            "sketch.constraint.tangent",
            "sketch.constraint.equal",
            "sketch.constraint.parallel",
            "sketch.constraint.perpendicular",
            "sketch.constraint.concentric",
            "sketch.constraint.collinear",
            "sketch.constraint.midpoint",
            "sketch.constraint.symmetry",
            "sketch.constraint.fix",
            "sketch.constraint.curvature",
        ],
    },
    Grid {
        tab: "SKETCH",
        panel: "REFERENCE",
        ids: &[
            "sketch.intersect",
            "sketch.include_3d",
            "sketch.project_to_surface",
            "sketch.intersection_curve",
            "sketch.spun_profile",
            "sketch.isoparametric_curve",
            "sketch.fit_curves_to_section",
            "sketch.insert_dxf",
            "sketch.insert_svg",
            "canvas.insert",
        ],
    },
];

/// A panel's small icon cells by default, in their fixed order (empty for panels without a
/// grid): the small-icon ribbon's, or the constraint gallery.
pub fn grid(tab: &str, panel: &str, small_icons: bool) -> &'static [&'static str] {
    if small_icons {
        return GRIDS.iter().find(|g| g.tab == tab && g.panel == panel).map_or(&[], |g| g.ids);
    }
    if (tab, panel) == ("SKETCH", "CONSTRAIN") { CONSTRAINT_GALLERY } else { &[] }
}

/// Where a command sits in its panel's default grid.
pub fn grid_index(tab: &str, panel: &str, id: &str, small_icons: bool) -> Option<usize> {
    grid(tab, panel, small_icons).iter().position(|g| *g == id)
}

pub struct CommandGroup {
    pub label: &'static str,
    pub ids: &'static [&'static str],
}

/// Optional headings for section lists. Unlisted commands retain their order at the end.
pub fn groups(tab: &str, panel: &str) -> &'static [CommandGroup] {
    match (tab, panel) {
        ("MODEL", "CONSTRUCT") => &[
            CommandGroup {
                label: "ui.construct_planes",
                // Plane, Axis and Point (method from the picks) lead their own heading.
                ids: &[
                    "construct.plane",
                    "construct.plane.offset",
                    "construct.plane.at_angle",
                    "construct.plane.midplane",
                    "construct.plane.two_edges",
                    "construct.plane.axis_point",
                    "construct.plane.three_points",
                    "construct.plane.tangent",
                    "construct.plane.along_path",
                    "construct.plane.perpendicular",
                    "construct.plane.square_to_line",
                ],
            },
            CommandGroup {
                label: "ui.construct_axes",
                ids: &[
                    "construct.axis",
                    "construct.axis.through_cylinder",
                    "construct.axis.normal_to_face",
                    "construct.axis.two_planes",
                    "construct.axis.two_points",
                    "construct.axis.edge",
                ],
            },
            CommandGroup {
                label: "ui.construct_points",
                ids: &[
                    "construct.point",
                    "construct.point.vertex",
                    "construct.point.two_edges",
                    "construct.point.three_planes",
                    "construct.point.center",
                    "construct.point.edge_plane",
                    "construct.point.along_path",
                    "construct.point.average",
                ],
            },
        ],
        ("MODEL", "MODIFY") => &[
            CommandGroup { label: "Edges", ids: &["solid.fillet", "solid.chamfer", "solid.vertex_chamfer"] },
            CommandGroup {
                label: "Faces",
                ids: &[
                    "solid.press_pull",
                    "solid.draft",
                    "solid.offset_face",
                    "solid.transform_face",
                    "solid.replace_face",
                    "solid.split_face",
                    "face.delete",
                ],
            },
            CommandGroup {
                label: "Bodies",
                ids: &[
                    "solid.shell",
                    "solid.combine",
                    "solid.finger_joint",
                    "solid.split_body",
                    "solid.parting_draft",
                    "solid.scale",
                    "solid.remove",
                ],
            },
            CommandGroup { label: "Specialise", ids: &["sheet.convert", "solid.dogbone", "solid.tab_slot"] },
        ],
        _ => &[],
    }
}

/// Menu order is independent of the ribbon's promoted-button order.
pub fn grouped_commands<'a>(tab: &str, panel: &str, commands: &[&'a CommandSpec]) -> Vec<(Option<&'static str>, &'a CommandSpec)> {
    let groups = groups(tab, panel);
    let mut out = Vec::new();
    for group in groups {
        let mut heading = Some(group.label);
        for id in group.ids {
            if let Some(command) = commands.iter().find(|c| c.id == *id) {
                out.push((heading.take(), *command));
            }
        }
    }
    out.extend(commands.iter().filter(|c| !groups.iter().any(|g| g.ids.contains(&c.id))).map(|c| (None, *c)));
    out
}

/// The ids of a panel's commands that are in none of its groups: [`grouped_commands`] puts them
/// last, without a heading.
pub fn ungrouped(tab: &str, panel: &str, commands: &[&CommandSpec]) -> Vec<&'static str> {
    let groups = groups(tab, panel);
    commands.iter().map(|c| c.id).filter(|id| !groups.iter().any(|g| g.ids.contains(id))).collect()
}

pub struct Section {
    pub tab: &'static str,
    pub panel: &'static str,
    pub promoted: usize,
    pub ids: &'static [&'static str],
}

/// Parameters and Configurations stay on every design tab they were on before the ribbon
/// redesign (MODEL and SHEET METAL), on SKETCH while editing a sketch, on WELDMENTS, and in
/// MANAGE, their canonical home.
const CONFIGURE: &[&str] = &["parameters.change", "config.table", "config.configure"];

/// Commands that stay for agents, MCP and scripts but are not offered to people: the sketch solves
/// itself after every edit, so a Solve button (and the search hit for it) only confuses; drawn 3D
/// points are moved with the triad that appears when one is clicked, not a Move button. People
/// reset every toolbar tab from Customize Toolbar, which asks first; the command never asks.
/// The bulk fit and explicit-knot spline commands need data the Sketch tools cannot collect.
/// [`destination`] gives none of these a place.
pub const AGENT_ONLY: &[&str] =
    &["sketch.solve", "sketch.move3d", "sketch.spline.control_knots", "sketch.spline.fit_tolerance", "view.toolbar_reset_all"];

pub const SECTIONS: &[Section] = &[
    Section {
        tab: "DRAWING LAYOUT",
        panel: "VIEWS",
        promoted: 4,
        ids: &[
            "drawing.view.base.planned",
            "drawing.view.section.planned",
            "drawing.view.detail.planned",
            "drawing.view.break",
            "drawing.view.auxiliary.planned",
            "drawing.view.pictorial",
            "drawing.view.draft",
            "drawing.view.flat_pattern",
        ],
    },
    Section {
        tab: "DRAWING LAYOUT",
        panel: "ARRANGE",
        promoted: 1,
        ids: &["drawing.views.align", "drawing.view.move_to_sheet.planned", "drawing.view.copy_to_sheet.planned"],
    },
    Section { tab: "DRAWING LAYOUT", panel: "INSERT", promoted: 3, ids: &["drawing.image", "drawing.sheet_sketch", "drawing.hatch"] },
    Section {
        tab: "DRAWING ANNOTATE",
        panel: "MEASURE",
        promoted: 3,
        ids: &[
            "drawing.dimension",
            "drawing.dimension.from_model.planned",
            "drawing.hole_callout.planned",
            "drawing.dimension.chain",
            "drawing.dimension.suggest",
        ],
    },
    // GD&T sits next to the dimensions (#26059); it may become its own tab once it has five tools.
    Section { tab: "DRAWING ANNOTATE", panel: "GD&T", promoted: 2, ids: &["drawing.gdt", "drawing.datum"] },
    Section { tab: "DRAWING ANNOTATE", panel: "NOTES", promoted: 2, ids: &["drawing.note", "drawing.leader", "drawing.note.chamfer"] },
    Section {
        tab: "DRAWING ANNOTATE",
        panel: "SYMBOLS",
        promoted: 4,
        ids: &["drawing.centre_mark", "drawing.centre_line", "drawing.surface_texture", "drawing.weld"],
    },
    Section {
        tab: "DRAWING ANNOTATE",
        panel: "ARRANGE",
        promoted: 3,
        ids: &["drawing.dimension.tidy", "drawing.annotations.align", "drawing.annotations.space"],
    },
    Section {
        tab: "DRAWING PARTS",
        panel: "ASSEMBLY",
        promoted: 3,
        ids: &["drawing.parts_list", "drawing.balloon", "drawing.balloon.auto", "assembly.bom", "drawing.parts_list.renumber"],
    },
    Section { tab: "DRAWING PARTS", panel: "TABLES", promoted: 2, ids: &["drawing.revision_table", "drawing.table.edit.planned"] },
    Section {
        tab: "DRAWING REVIEW",
        panel: "CHANGES",
        promoted: 3,
        ids: &["drawing.update.planned", "drawing.check.planned", "drawing.replace_model"],
    },
    Section {
        tab: "DRAWING REVIEW",
        panel: "REVISION",
        promoted: 3,
        ids: &["drawing.revision", "drawing.revise.planned", "drawing.revision.tag.add.planned"],
    },
    Section { tab: "DRAWING REVIEW", panel: "OUTPUT", promoted: 2, ids: &["drawing.export", "drawing.print"] },
    Section {
        tab: "MODEL",
        panel: "SKETCH",
        promoted: 1,
        ids: &[
            "sketch.create",
            "sketch.create3d",
            "sketch.edit",
            "sketch.line3d",
            "sketch.arc3d",
            "sketch.spline3d",
            "sketch.spline3d.control_point",
            "sketch.blend_curve3d",
            "sketch.point3d",
        ],
    },
    // Cell Grid cuts a sketch's area into a part, as Hole and Emboss do: it follows Hole in the menu.
    Section {
        tab: "MODEL",
        panel: "CREATE",
        promoted: 3,
        ids: &["solid.extrude", "solid.revolve", "solid.hole", "solid.cell_grid", "solid.living_hinge", "form.prototype.create"],
    },
    Section {
        tab: "MODEL",
        panel: "MODIFY",
        promoted: 4,
        ids: &["solid.fillet", "solid.chamfer", "solid.shell", "solid.press_pull", "sheet.convert", "solid.tab_slot"],
    },
    Section {
        tab: "MODEL",
        panel: "ARRANGE",
        promoted: 3,
        ids: &[
            "solid.move",
            "solid.mirror",
            "solid.pattern.rectangular",
            "solid.align",
            "scan.align",
            "solid.pattern.circular",
            "solid.pattern.path",
        ],
    },
    Section { tab: "MODEL", panel: "CONFIGURE", promoted: 2, ids: CONFIGURE },
    // Plane, Axis and Point work out the method from the picks; the methods follow in the menu.
    Section {
        tab: "MODEL",
        panel: "CONSTRUCT",
        promoted: 3,
        ids: &["construct.plane", "construct.axis", "construct.point", "construct.plane.offset"],
    },
    // Only while a component other than the design is active (`toolbar::panel_shown`), pinned at
    // the right as FINISH SKETCH is. The next group comes after it when both show.
    Section { tab: "MODEL", panel: "ACTIVE COMPONENT", promoted: 1, ids: &["component.activate.parent"] },
    // Only while a linked design is edited in place, pinned at the right as FINISH SKETCH is.
    Section { tab: "MODEL", panel: "FINISH EDITING", promoted: 1, ids: &["component.finish_edit"] },
    // Sketches drive surfaces too: New Sketch leads the tab, as on MODEL and SHEET METAL.
    Section { tab: "SURFACE", panel: "SKETCH", promoted: 1, ids: &["sketch.create"] },
    Section {
        tab: "SURFACE",
        panel: "FORMS",
        promoted: 3,
        ids: &[
            "form.prototype.create",
            "form.pipe",
            "form.surface",
            "form.extrude",
            "form.edit_face",
            "form.refined_weld",
            "form.blend.import",
            "form.blend.export",
        ],
    },
    Section {
        tab: "SURFACE",
        panel: "CREATE",
        promoted: 4,
        ids: &["surface.extrude", "surface.revolve", "surface.sweep", "surface.loft", "surface.thicken"],
    },
    Section {
        tab: "SURFACE",
        panel: "EDIT",
        promoted: 4,
        ids: &["surface.trim", "surface.untrim", "surface.extend", "surface.stitch", "solid.split_body"],
    },
    Section {
        tab: "SURFACE",
        panel: "MESH",
        promoted: 2,
        ids: &["mesh.reduce", "mesh.convert", "mesh.section_stack", "file.insert_mesh", "file.save_mesh"],
    },
    // Assemble mode (#28099): Start opens its own tab, as Create Sketch opens SKETCH.
    Section { tab: "ASSEMBLE", panel: "ASSEMBLE MODE", promoted: 1, ids: &["assemble.begin"] },
    Section {
        tab: "ASSEMBLE",
        panel: "COMPONENTS",
        promoted: 4,
        ids: &["component.create", "component.from_bodies", "component.insert_design", "parts.library"],
    },
    Section {
        tab: "ASSEMBLE",
        panel: "JOINTS",
        promoted: 4,
        ids: &[
            "joint.create",
            "joint.as_built",
            "joint.origin",
            "joint.rigid_group",
            "assembly.constraint.create",
            "joint.limits",
            "joint.gear",
            "joint.rack_pinion",
            "joint.screw",
            "joint.cam",
            "joint.reach",
        ],
    },
    Section {
        tab: "ASSEMBLE",
        panel: "POSITION",
        promoted: 4,
        ids: &["occurrence.move", "occurrence.ground", "component.capture_position", "component.revert_position"],
    },
    Section {
        tab: "ASSEMBLE",
        panel: "MOTION",
        promoted: 4,
        ids: &["joint.drive", "joint.motion_link", "motion.study", "motion.trace", "explode.create"],
    },
    Section {
        tab: "ASSEMBLE",
        panel: "CONTACT",
        promoted: 2,
        ids: &["contact.enable_sets", "contact.check", "contact.enable_all", "contact.disable_all", "contact.create", "contact.edit", "contact.list"],
    },
    // The tab Assemble mode opens while it runs, as SKETCH opens for a sketch: the tools that
    // put parts together, and Finish and Cancel pinned at the right as on SKETCH. After the
    // ASSEMBLE sections, so every command keeps its home there.
    Section {
        tab: ASSEMBLE_MODE_TAB,
        panel: "JOINTS",
        promoted: 3,
        ids: &["joint.create", "joint.rigid_group", "joint.as_built", "assembly.constraint.create"],
    },
    Section { tab: ASSEMBLE_MODE_TAB, panel: "POSITION", promoted: 3, ids: &["occurrence.align", "occurrence.ground", "occurrence.move"] },
    Section { tab: ASSEMBLE_MODE_TAB, panel: "MOTION", promoted: 2, ids: &["explode.create", "joint.drive"] },
    // What a drag on a part moves (`drag_scope`), as the Navigation Bar's Drag menu: one button
    // opening the four choices, its icon the one chosen.
    Section { tab: ASSEMBLE_MODE_TAB, panel: "DRAG", promoted: 1, ids: &["assembly.drag_scope"] },
    Section { tab: ASSEMBLE_MODE_TAB, panel: "FINISH ASSEMBLE", promoted: 2, ids: &["assemble.finish", "assemble.cancel"] },
    // The tab a Form opens while it is edited (`environment::Form`): the cage tools, and Finish
    // and Cancel pinned at the right as on SKETCH. The buttons start the Form panel's own tools
    // (`forms_prototype::start_from_header`).
    // The ways to start a Form's shape from the design, as Form tools.
    Section { tab: crate::environment::FORM_TAB, panel: "CREATE", promoted: 3, ids: &["form.surface", "form.pipe", "form.extrude"] },
    Section {
        tab: crate::environment::FORM_TAB,
        panel: "EDIT",
        promoted: 4,
        ids: &["form.prototype.insert_edge", "form.prototype.insert_points", "form.prototype.weld", "form.prototype.unweld"],
    },
    Section { tab: crate::environment::FORM_TAB, panel: "SYMMETRY", promoted: 1, ids: &["form.prototype.make_symmetric"] },
    Section { tab: crate::environment::FORM_TAB, panel: "INSPECT", promoted: 1, ids: &["form.prototype.validate"] },
    Section { tab: crate::environment::FORM_TAB, panel: "FINISH FORM", promoted: 2, ids: &["form.prototype.commit", "form.prototype.close"] },
    Section {
        tab: "INSERT",
        panel: "FILES",
        promoted: 3,
        ids: &[
            "file.insert_step",
            "file.insert_mesh",
            "pointcloud.insert",
            "component.insert_design",
            "file.save_mesh",
            "file.send_to_slicer",
            "file.send_to_app",
        ],
    },
    Section { tab: "INSERT", panel: "IMAGES", promoted: 3, ids: &["canvas.insert", "canvas.decal", "canvas.edit"] },
    Section { tab: "INSERT", panel: "2D", promoted: 2, ids: &["sketch.insert_dxf", "sketch.insert_svg", "sketch.insert_airfoil"] },
    Section {
        tab: "INSERT",
        panel: "LIBRARY",
        promoted: 3,
        ids: &["parts.fastener", "parts.library", "parts.resize", "gear.insert", "parts.insert", "gear.edit", "pulley.insert", "generator.insert"],
    },
    Section { tab: "INSERT", panel: "LINKS", promoted: 2, ids: &["component.update_links", "component.break_link"] },
    // Notes (#1631) sit with Measure: both mark up the model where you point, for review.
    Section {
        tab: "INSPECT",
        panel: "MEASURE",
        promoted: 4,
        ids: &["inspect.measure", "note.add", "inspect.center_of_mass", "component.properties"],
    },
    Section { tab: "INSPECT", panel: "SECTION", promoted: 1, ids: &["inspect.section"] },
    Section {
        tab: "INSPECT",
        panel: "CHECK",
        promoted: 4,
        ids: &[
            "inspect.interference",
            "inspect.draft",
            "inspect.accessibility",
            "contact.check",
            "inspect.overhang",
            "inspect.compare",
            "inspect.socket_reach",
            "inspect.thickness",
        ],
    },
    Section {
        tab: "INSPECT",
        panel: "SURFACE QUALITY",
        promoted: 4,
        ids: &[
            "inspect.zebra",
            "inspect.curvature_map",
            "inspect.curvature_comb",
            "inspect.isocurve",
            "inspect.control_net",
            "inspect.minimum_radius",
            "inspect.environment_map",
            "inspect.continuity",
        ],
    },
    Section { tab: "INSPECT", panel: "HISTORY", promoted: 3, ids: &["timeline.play", "timeline.dependents", "document.inspect"] },
    // Annotations on the model (RFC 0025): the drawing's Annotate tab, in its order, with the model's
    // planes. Any tool here enters Annotate mode, which Finish or Cancel leaves, as a sketch does.
    // The sheet is a drawing's one plane; the model's are made and chosen first, as a sketch's is.
    Section { tab: "ANNOTATE", panel: "PLANE", promoted: 1, ids: &["annotation.plane.add"] },
    Section { tab: "ANNOTATE", panel: "MEASURE", promoted: 1, ids: &["sketch.dimension"] },
    Section { tab: "ANNOTATE", panel: "GD&T", promoted: 2, ids: &["annotation.frame.add", "annotation.datum.add"] },
    Section { tab: "ANNOTATE", panel: "NOTES", promoted: 1, ids: &["note.add"] },
    // Freehand marks on the model (owner 2026-12-07: the 3D Brush moves here from the sketch tabs).
    Section { tab: "ANNOTATE", panel: "MARKUP", promoted: 1, ids: &["sketch.brush_3d"] },
    Section { tab: "ANNOTATE", panel: "FINISH ANNOTATE", promoted: 2, ids: &["annotation.finish", "annotation.cancel"] },
    Section {
        tab: "MANAGE",
        panel: "PARAMETERS",
        promoted: 2,
        ids: &["parameters.change", "parameters.graph", "parameters.move", "parameters.import", "parameters.export"],
    },
    Section { tab: "MANAGE", panel: "CONFIGURATIONS", promoted: 2, ids: &["config.table", "config.configure", "config.rules", "config.preview"] },
    Section {
        tab: "MANAGE",
        panel: "MATERIALS",
        promoted: 2,
        ids: &["material.assign", "appearance.assign", "material.properties.validate", "library.inspect", "library.export", "library.apply"],
    },
    Section { tab: "MANAGE", panel: "RULES", promoted: 3, ids: &["sheet.manage_rules", "plastic.manage_rules", "plastic.assign_rule"] },
    Section {
        tab: "MANAGE",
        panel: "DESIGN",
        promoted: 2,
        ids: &["document.units", "timeline.compute_all", "edit.checkpoint", "edit.restore_checkpoint"],
    },
    Section {
        tab: "VIEW",
        panel: "VIEWS",
        promoted: 2,
        ids: &[
            "view.apply",
            "view.save",
            "view.rename",
            "view.delete",
            "view.list",
            "view.navigate",
            "view.fit",
            "view.home",
            "view.tool",
            "view.spin",
            "view.visual_style",
            "view.grid",
            "view.ground_shadow",
            "view.navigation_bar",
            "view.browser",
            "view.timeline",
            "view.ribbon_tabs_only",
        ],
    },
    Section { tab: "VIEW", panel: "SELECT", promoted: 0, ids: &[] },
    Section {
        tab: "SKETCH",
        panel: "CREATE",
        promoted: 5,
        ids: &[
            "sketch.line",
            "sketch.rectangle.two_point",
            "sketch.circle.center",
            "sketch.arc.three_point",
            "sketch.construction_line",
            "sketch.infinite",
        ],
    },
    Section {
        tab: "SKETCH",
        panel: "MODIFY",
        promoted: 3,
        ids: &["sketch.trim", "sketch.offset", "sketch.fillet", "sketch.transform", "sketch.copy", "sketch.cut", "sketch.paste", "sketch.group.make"],
    },
    Section { tab: "SKETCH", panel: "PATTERN", promoted: 3, ids: &["sketch.mirror", "sketch.pattern.circular", "sketch.pattern.rectangular"] },
    Section {
        tab: "SKETCH",
        panel: "CONSTRAIN",
        promoted: 7,
        ids: &[
            "sketch.dimension",
            "sketch.constraint.horizontal_vertical",
            "sketch.constraint.coincident",
            "sketch.constraint.tangent",
            "sketch.constraint.equal",
            "sketch.constraint.parallel",
            "sketch.constraint.perpendicular",
            // Horizontal or Vertical alone, whichever way the line runs now: in the drop-down.
            "sketch.constraint.horizontal",
            "sketch.constraint.vertical",
            "sketch.construction",
            "sketch.constrainer",
            "sketch.group.make",
        ],
    },
    Section {
        tab: "SKETCH",
        panel: "REFERENCE",
        promoted: 1,
        ids: &[
            "sketch.project",
            "sketch.intersect",
            "sketch.include_3d",
            "sketch.project_to_surface",
            "sketch.intersection_curve",
            "sketch.spun_profile",
            "sketch.isoparametric_curve",
            "sketch.fit_curves_to_section",
            "sketch.insert_dxf",
            "sketch.insert_svg",
            "sketch.insert_airfoil",
            "canvas.insert",
        ],
    },
    // Sketch dimensions are driven by parameters, so they are one click away while sketching.
    Section { tab: "SKETCH", panel: "INSPECT", promoted: 1, ids: &["sketch.inspect"] },
    Section { tab: "SKETCH", panel: "CONFIGURE", promoted: 2, ids: CONFIGURE },
    Section { tab: "SKETCH", panel: "FINISH SKETCH", promoted: 2, ids: &["sketch.finish", "sketch.cancel"] },
    // New Sketch leads the tab, as on MODEL: a sheet part starts from a sketch (#3250).
    Section { tab: "SHEET METAL", panel: "SKETCH", promoted: 1, ids: &["sketch.create"] },
    Section {
        tab: "SHEET METAL",
        panel: "CREATE",
        promoted: 4,
        ids: &[
            "sheet.flange",
            "sheet.path_flange",
            "sheet.hem",
            "sheet.fold",
            "sheet.tab",
            "sheet.perforate",
            "sheet.hardware",
            "sheet.jog",
            "sheet.convert",
            "sheet.recognize",
        ],
    },
    Section { tab: "SHEET METAL", panel: "FLAT", promoted: 3, ids: &["sheet.unfold", "sheet.refold", "sheet.flat_pattern"] },
    Section { tab: "SHEET METAL", panel: "OUTPUT", promoted: 2, ids: &["sheet.export_dxf", "sheet.export_bend_table"] },
    Section { tab: "SHEET METAL", panel: "RULES", promoted: 1, ids: &["sheet.manage_rules"] },
    Section { tab: "SHEET METAL", panel: "CONFIGURE", promoted: 2, ids: CONFIGURE },
    // A frame starts from a sketch of its lines; its profile sizes are often parameters.
    Section { tab: "WELDMENTS", panel: "SKETCH", promoted: 1, ids: &["sketch.create"] },
    Section {
        tab: "WELDMENTS",
        panel: "CREATE",
        promoted: 4,
        ids: &["frame.member", "weld.create", "frame.end_cap", "frame.plate", "frame.end_plate", "frame.gusset", "frame.joint_plate"],
    },
    Section { tab: "WELDMENTS", panel: "MODIFY", promoted: 1, ids: &["frame.rotate_member", "frame.trim"] },
    Section { tab: "WELDMENTS", panel: "CONFIGURE", promoted: 2, ids: CONFIGURE },
];

const LEGACY_SURFACE_CREATE: Section =
    Section { tab: "SURFACE", panel: "CREATE", promoted: 4, ids: &["surface.extrude", "surface.revolve", "surface.sweep", "surface.loft"] };
const LEGACY_SURFACE_CONVERT: Section =
    Section { tab: "SURFACE", panel: "CONVERT", promoted: 2, ids: &["surface.thicken", "mesh.convert", "mesh.reduce", "mesh.section_stack"] };

// Migration data only: Render commands remain registered, but have no live ribbon sections.
const LEGACY_RENDER_SECTIONS: &[Section] = &[
    Section {
        tab: "RENDER APPEARANCE",
        panel: "APPEARANCE",
        promoted: 3,
        ids: &[
            "render.library.appearance.apply",
            "render.library.surface.bind",
            "render.aging.describe",
            "render.library.surface.prepare",
            "render.library.surface.unbind",
            "render.library.physical.prepare",
        ],
    },
    Section {
        tab: "RENDER SCENE",
        panel: "STUDIO",
        promoted: 3,
        ids: &[
            "render.preset.resolve",
            "render.library.studio.prepare",
            "render.library.studio.apply",
            "render.preset.apply",
            "render.library.environment.apply",
        ],
    },
    Section { tab: "RENDER SCENE", panel: "LIGHTS", promoted: 1, ids: &["render.lights.solo"] },
    Section {
        tab: "RENDER SCENE",
        panel: "STAGE",
        promoted: 2,
        ids: &["render.stage.ground", "render.stage.backdrop", "render.stage.clear", "render.hdr.inspect", "render.settings.capture_hdr"],
    },
    Section {
        tab: "RENDER CAMERA",
        panel: "SHOTS",
        promoted: 3,
        ids: &["render.settings.get", "render.settings.set", "render.shot.duplicate", "render.shot.rename", "render.shot.remove"],
    },
    Section { tab: "RENDER CAMERA", panel: "VIEW", promoted: 2, ids: &["render.settings.apply", "render.scene"] },
    Section { tab: "RENDER CAMERA", panel: "LENS", promoted: 1, ids: &["render.camera.get", "render.camera.set"] },
    Section { tab: "RENDER CAMERA", panel: "FRAME", promoted: 1, ids: &["render.camera.fit"] },
    Section { tab: "RENDER", panel: "IMAGE", promoted: 2, ids: &["render.quality.prepare", "render.effects.describe"] },
    Section { tab: "RENDER", panel: "RENDER", promoted: 2, ids: &["render.start", "render.preflight", "render.cancel"] },
    Section {
        tab: "RENDER",
        panel: "RESULT",
        promoted: 2,
        ids: &["render.export", "render.result.regrade", "render.compare", "render.status", "render.backends"],
    },
    Section { tab: "RENDER", panel: "BATCH", promoted: 1, ids: &["render.batch"] },
];

/// Compact source labels for painted big buttons only. Menus, search and tooltips
/// retain the engine label. Route these through `tr_label`, like other UI labels.
pub const RIBBON_LABELS: &[(&str, &str)] = &[
    ("render.batch", "All Shots"),
    ("render.cancel", "Cancel"),
    ("render.export", "Export Image"),
    ("render.result.regrade", "Regrade"),
    ("render.quality.prepare", "Quality"),
    ("render.settings.set", "Save Shot"),
    ("render.aging.describe", "Aging"),
    ("render.effects.describe", "Effects"),
    ("render.camera.fit", "Frame"),
    ("render.camera.get", "Camera"),
    ("render.preset.resolve", "Studios"),
    ("render.settings.get", "Shots"),
    ("render.library.appearance.apply", "Materials"),
    ("render.library.surface.bind", "Surface Maps"),
    ("render.library.studio.prepare", "Light Rigs"),
    ("render.library.studio.apply", "Edit Lights"),
    ("render.library.environment.apply", "HDR Library"),
    ("render.stage.backdrop", "Backgrounds"),
    ("render.stage.ground", "Ground"),
    ("render.settings.apply", "Saved Camera"),
    ("render.preflight", "Check"),
    ("annotation.cancel", "Cancel"),
    ("annotation.datum.add", "Datum"),
    ("annotation.finish", "Finish"),
    ("annotation.frame.add", "GD&T"),
    ("annotation.plane.add", "Plane"),
    ("appearance.assign", "Appearance"),
    ("assemble.begin", "Start"),
    ("assemble.cancel", "Cancel"),
    ("assemble.finish", "Finish"),
    ("assembly.drag_scope", "Drag"),
    ("component.activate.parent", "Parent"),
    ("component.capture_position", "Capture Pos."),
    ("component.create", "New Comp."),
    ("component.from_bodies", "From Bodies"),
    ("component.insert_design", "Insert"),
    ("component.properties", "Properties"),
    ("component.revert_position", "Revert Pos."),
    ("config.table", "Config Table"),
    ("contact.check", "Contact"),
    ("contact.enable_sets", "Contact Sets"),
    ("document.inspect", "Inspect"),
    ("drawing.annotations.align", "Align"),
    ("drawing.annotations.space", "Space"),
    ("drawing.check.planned", "Check Drawing"),
    ("drawing.datum", "Datum"),
    ("drawing.dimension", "Dimension"),
    ("drawing.dimension.from_model.planned", "Model Dims."),
    ("drawing.export", "Export"),
    ("drawing.gdt", "GD&T"),
    ("drawing.hole_callout.planned", "Hole Callout"),
    ("drawing.image", "Image"),
    ("drawing.leader", "Leader Note"),
    ("drawing.note", "Note"),
    ("drawing.replace_model", "Replace"),
    ("drawing.print", "Print"),
    ("drawing.revise.planned", "Issue Rev."),
    ("drawing.revision", "Add Revision"),
    ("drawing.revision_table", "Revision Tbl."),
    ("drawing.surface_texture", "Surface Text."),
    ("drawing.table.edit.planned", "Edit Table"),
    ("drawing.update.planned", "Update"),
    ("drawing.view.flat_pattern", "Flat Pattern"),
    ("drawing.view.section.planned", "Section View"),
    ("document.units", "Units"),
    ("explode.create", "Explode"),
    ("form.prototype.insert_edge", "Insert Edge"),
    ("form.prototype.insert_points", "Insert Point"),
    ("form.prototype.make_symmetric", "Symmetric"),
    ("form.prototype.validate", "Check"),
    ("frame.rotate_member", "Rotate"),
    ("frame.trim", "Trim"),
    ("generator.insert", "Ordering Code"),
    ("inspect.accessibility", "Access"),
    ("inspect.center_of_mass", "Mass Center"),
    ("inspect.curvature_comb", "Curv. Comb"),
    ("inspect.curvature_map", "Curvature"),
    ("inspect.draft", "Draft"),
    ("inspect.interference", "Interference"),
    ("inspect.isocurve", "Isocurve"),
    ("inspect.overhang", "Overhang"),
    ("inspect.section", "Section"),
    ("inspect.socket_reach", "Socket Reach"),
    ("inspect.zebra", "Zebra"),
    ("joint.as_built", "As-Built"),
    ("material.assign", "Material"),
    // The drawing's Annotate tab says Note; the model's says the same.
    ("note.add", "Note"),
    ("occurrence.align", "Align"),
    ("occurrence.move", "Move"),
    ("parameters.change", "Parameters"),
    ("parameters.graph", "Param. Graph"),
    ("parts.fastener", "Fastener"),
    ("parts.library", "Parts"),
    ("parts.resize", "Resize Part"),
    ("pulley.insert", "Pulley"),
    ("plastic.assign_rule", "Assign Rule"),
    ("plastic.manage_rules", "Plastic Rules"),
    ("pointcloud.insert", "Point Clouds"),
    ("render.scene", "Scene"),
    ("sheet.export_bend_table", "Bend Table"),
    ("sheet.export_dxf", "Export DXF"),
    ("sheet.flat_pattern", "Flat Pattern"),
    ("sheet.manage_rules", "Sheet Rules"),
    ("sheet.path_flange", "Path"),
    ("frame.plate", "Plate"),
    ("sketch.cancel", "Cancel"),
    ("sketch.circle.center", "Circle"),
    ("sketch.constraint.coincident", "Coincident"),
    ("sketch.constraint.horizontal_vertical", "Horiz./Vert."),
    ("sketch.construction_line", "X-Lines"),
    ("sketch.create", "New Sketch"),
    ("sketch.dimension", "Dimension"),
    ("sketch.finish", "Finish Sketch"),
    ("sketch.brush_3d", "3D Brush"),
    ("sketch.inspect", "Sketch Report"),
    ("sketch.pattern.circular", "Circular"),
    ("sketch.pattern.rectangular", "Rectangular"),
    ("sketch.rectangle.two_point", "Rectangle"),
    ("solid.move", "Move / Copy"),
    ("solid.pattern.rectangular", "Pattern"),
    ("surface.extrude", "Extrude"),
    ("surface.revolve", "Revolve"),
    ("surface.sweep", "Sweep"),
    ("surface.loft", "Loft"),
    ("timeline.dependents", "Dependents"),
    ("view.apply", "Restore View"),
    ("view.save", "Save View"),
];

pub fn ribbon_button_label(command: &CommandSpec) -> &str {
    RIBBON_LABELS.iter().find(|(id, _)| *id == command.id).map_or(command.label, |(_, label)| *label)
}

/// Families keep their full menu title while using the first command's compact ribbon name.
pub fn ribbon_family_label(family: &crate::sketch_families::Family) -> &'static str {
    family.commands.first().and_then(|first| RIBBON_LABELS.iter().find(|(id, _)| id == first)).map_or(family.label, |(_, label)| *label)
}

/// Registry placement → default ribbon destination, after explicit id overrides.
pub const PLACEMENTS: &[(&str, &str, &str, &str)] = &[
    ("SOLID", "CREATE", "MODEL", "CREATE"),
    ("SOLID", "MODIFY", "MODEL", "MODIFY"),
    ("SOLID", "CONSTRUCT", "MODEL", "CONSTRUCT"),
    ("SOLID", "ASSEMBLE", "ASSEMBLE", "JOINTS"),
    ("SOLID", "POSITION", "ASSEMBLE", "POSITION"),
    ("SOLID", "CONFIGURE", "MANAGE", "CONFIGURATIONS"),
    ("SOLID", "INSPECT", "INSPECT", "CHECK"),
    ("SOLID", "INSERT", "INSERT", "FILES"),
    ("SURFACE", "CREATE", "SURFACE", "CREATE"),
    ("SURFACE", "MODIFY", "SURFACE", "EDIT"),
    ("SURFACE", "INSPECT", "INSPECT", "SURFACE QUALITY"),
    ("SKETCH", "CREATE", "SKETCH", "CREATE"),
    ("SKETCH", "MODIFY", "SKETCH", "MODIFY"),
    ("SKETCH", "PATTERN", "SKETCH", "PATTERN"),
    ("SKETCH", "CONSTRAINTS", "SKETCH", "CONSTRAIN"),
    ("SKETCH", "INSERT", "INSERT", "IMAGES"),
    ("SKETCH", "INSPECT", "INSPECT", "SURFACE QUALITY"),
    ("SKETCH", "FINISH SKETCH", "SKETCH", "FINISH SKETCH"),
    ("SHEET METAL", "CREATE", "SHEET METAL", "CREATE"),
    ("SHEET METAL", "MODIFY", "SHEET METAL", "FLAT"),
    ("WELDMENTS", "CREATE", "WELDMENTS", "CREATE"),
    ("WELDMENTS", "MODIFY", "WELDMENTS", "MODIFY"),
    ("PLASTIC", "CREATE", "MODEL", "CREATE"),
    ("PLASTIC", "SETUP", "MANAGE", "RULES"),
    ("MESH", "MODIFY", "INSERT", "FILES"),
    ("RENDER", "SCENE", "RENDER CAMERA", "SHOTS"),
    ("RENDER", "IMAGE", "RENDER", "RENDER"),
];

pub fn panels(tab: &str) -> Vec<&'static str> {
    SECTIONS.iter().filter(|s| s.tab == tab).map(|s| s.panel).collect()
}

pub fn destination(c: &CommandSpec) -> Option<(&'static str, &'static str)> {
    if c.id.starts_with("render.") || c.tab.starts_with("RENDER") || c.id == "view.shots_strip" || AGENT_ONLY.contains(&c.id) {
        return None;
    }
    legacy_render_destination(c).filter(|(tab, _)| !tab.starts_with("RENDER"))
}

pub(crate) fn legacy_render_destination(c: &CommandSpec) -> Option<(&'static str, &'static str)> {
    // A few shared commands have a canonical home that differs from their first occurrence.
    let primary = match c.id {
        "assembly.bom" => Some(("INSPECT", "CHECK")),
        "sheet.flat_pattern" => Some(("SHEET METAL", "FLAT")),
        "sheet.manage_rules" => Some(("MANAGE", "RULES")),
        "sheet.convert" | "solid.split_body" => Some(("MODEL", "MODIFY")),
        // Create Form is on the Model tab too, where it starts a solid Form.
        "form.prototype.create" => Some(("SURFACE", "FORMS")),
        "parameters.change" => Some(("MANAGE", "PARAMETERS")),
        "file.insert_mesh" | "file.save_mesh" => Some(("INSERT", "FILES")),
        "config.table" | "config.configure" => Some(("MANAGE", "CONFIGURATIONS")),
        _ => None,
    };
    primary
        .or_else(|| SECTIONS.iter().chain(LEGACY_RENDER_SECTIONS).find(|s| s.ids.contains(&c.id)).map(|s| (s.tab, s.panel)))
        .or_else(|| PLACEMENTS.iter().find(|(t, p, ..)| *t == c.tab && *p == c.panel).map(|(_, _, t, p)| (*t, *p)))
}

/// Ordered menu commands, with the promoted commands first. Empty sections are omitted by
/// panel_lists, except the selection filter, which has its own existing controls.
pub fn layout<'a>(tab: &str, panel: &str, specs: &[&'a CommandSpec]) -> Option<(Vec<&'a CommandSpec>, usize)> {
    layout_for(tab, panel, specs, false)
}

pub(crate) fn layout_for<'a>(tab: &str, panel: &str, specs: &[&'a CommandSpec], legacy_surface: bool) -> Option<(Vec<&'a CommandSpec>, usize)> {
    let section = if legacy_surface && tab == "SURFACE" {
        match panel {
            "CREATE" => &LEGACY_SURFACE_CREATE,
            "CONVERT" => &LEGACY_SURFACE_CONVERT,
            "MESH" => return None,
            _ => SECTIONS.iter().find(|s| s.tab == tab && s.panel == panel)?,
        }
    } else {
        SECTIONS.iter().find(|s| s.tab == tab && s.panel == panel)?
    };
    let mut out: Vec<_> = section.ids.iter().filter_map(|id| specs.iter().find(|c| c.id == *id).copied()).collect();
    for c in specs.iter().filter(|c| {
        destination(c) == Some((section.tab, section.panel))
            && !(legacy_surface && tab == "SURFACE" && panel == "CREATE" && c.id == "surface.thicken")
    }) {
        if !out.iter().any(|o| o.id == c.id) {
            out.push(*c);
        }
    }
    Some((out, section.promoted))
}

/// Old keys may be split across sections. Resolve each saved button by the same command map;
/// unknown command ids follow the old panel's default destination.
pub fn legacy_destination(tab: &str, panel: &str, id: &str) -> Option<(&'static str, &'static str)> {
    legacy_panel(tab, panel)?;
    solidcraft_engine::find_command(id).and_then(destination).or_else(|| legacy_panel(tab, panel))
}

pub fn legacy_panel(tab: &str, panel: &str) -> Option<(&'static str, &'static str)> {
    if panel == "SELECT" && matches!(tab, "SOLID" | "SURFACE" | "MESH" | "SHEET METAL" | "PLASTIC" | "UTILITIES" | "SKETCH") {
        return Some(("VIEW", "SELECT"));
    }
    PLACEMENTS.iter().find(|(t, p, ..)| *t == tab && *p == panel).map(|(_, _, t, p)| (*t, *p)).or(match (tab, panel) {
        ("PLASTIC" | "SHEET METAL", "MODIFY") => Some(("MODEL", "MODIFY")),
        ("PLASTIC" | "SHEET METAL" | "SURFACE" | "MESH", "ASSEMBLE") => Some(("ASSEMBLE", "JOINTS")),
        ("PLASTIC" | "SHEET METAL" | "SURFACE" | "MESH", "CONSTRUCT") => Some(("MODEL", "CONSTRUCT")),
        ("PLASTIC" | "SHEET METAL" | "SURFACE" | "MESH", "INSPECT") => Some(("INSPECT", "CHECK")),
        ("PLASTIC" | "SHEET METAL" | "SURFACE" | "MESH", "INSERT") => Some(("INSERT", "FILES")),
        ("MESH", "CREATE" | "PREPARE") => Some(("SURFACE", "MESH")),
        ("UTILITIES", "MAKE" | "ADD-INS" | "UTILITY") => Some(("MANAGE", "DESIGN")),
        ("UTILITIES", "INSPECT") => Some(("INSPECT", "CHECK")),
        _ => None,
    })
}

/// Timeline and browser icon of the sheet metal and plastic features (`None`: not one of them).
pub fn feature_icon(k: &FeatureKind) -> Option<&'static str> {
    Some(match k {
        FeatureKind::SheetBase { .. } | FeatureKind::SheetContour { .. } | FeatureKind::SheetFlange { .. } => "flange",
        FeatureKind::SheetCornerJoin { .. } => "corner_join",
        FeatureKind::SheetHem { .. } => "hem",
        FeatureKind::SheetFold { .. } => "fold",
        FeatureKind::SheetPath { .. } => "path_flange",
        FeatureKind::SheetJog { .. } => "jog",
        FeatureKind::SheetTab { .. } => "sheet_tab",
        FeatureKind::SheetBead { .. } => "rib",
        FeatureKind::SheetUnfold { refold: false, .. } => "unfold",
        FeatureKind::SheetUnfold { .. } => "refold",
        FeatureKind::SheetConvert { .. } | FeatureKind::SheetSurfaceConvert { .. } | FeatureKind::SheetRecognize { .. } => "convert_sheet",
        FeatureKind::Boss { .. } => "boss",
        FeatureKind::Lip { .. } => "lip",
        FeatureKind::SnapFit { .. } => "snap_fit",
        FeatureKind::Rest { .. } => "rest",
        FeatureKind::Rib { web: true, .. } => "web",
        FeatureKind::Rib { .. } => "rib",
        _ => return None,
    })
}

/// Selected geometry identifies the active body; without a body selection use the last body
/// of the active component, matching feature dialogs.
fn active_body<'a>(app: &'a crate::SolveApp, state: &'a solidcraft_engine::doc::ModelState) -> Option<&'a str> {
    use solidcraft_engine::Sel;
    let selected = app.session.selection.iter().find_map(|s| match s {
        Sel::Body { name } => Some(name.as_str()),
        Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.as_str()),
        _ => None,
    });
    selected.or_else(|| {
        let doc = &app.session.doc;
        // The search below goes from the last body back, so when the last body is the active
        // component's, as it is after modelling there, it is the answer: its own owner settles
        // it, without indexing the whole timeline for every body. The ribbon asks this several
        // times a frame. `model_body_components` gives each body its `model_body_component`
        // (a feature id the timeline repeats: its first feature, in both).
        let last = state.bodies.last()?;
        #[cfg(test)]
        active_body_tests::count_owners(1, 0);
        if doc.model_body_component(last) == app.session.active_component {
            return Some(last.name.as_str());
        }
        // The owners in one pass: asked body by body, each one searched the timeline.
        #[cfg(test)]
        active_body_tests::count_owners(state.bodies.len(), doc.features.len());
        let owners = doc.model_body_components(state);
        state.bodies.iter().zip(owners).rev().find(|(_, c)| *c == app.session.active_component).map(|(b, _)| b.name.as_str())
    })
}

/// The active body when it is sheet metal. Rules on unrelated bodies do not count.
pub fn sheet_body(app: &crate::SolveApp) -> Option<String> {
    let state = app.session.model.state();
    let body = active_body(app, &state)?;
    state.surface_sheets.iter().any(|s| s.body == body).then(|| body.to_string())
}

/// The active body when a Frame Member feature made it.
pub fn frame_body(app: &crate::SolveApp) -> Option<String> {
    let state = app.session.model.state();
    let name = active_body(app, &state)?;
    let body = state.bodies.iter().find(|b| b.name == name)?;
    let made_by = app.session.doc.feature(body.feature)?;
    matches!(
        made_by.kind,
        FeatureKind::FrameMember { .. }
            | FeatureKind::FrameEndCap { .. }
            | FeatureKind::FramePlate { .. }
            | FeatureKind::FrameEndPlate { .. }
            | FeatureKind::FrameGusset { .. }
            | FeatureKind::FrameJointPlate { .. }
    )
    .then(|| body.name.clone())
}

/// The design tabs following the general-purpose tabs in the ribbon.
pub struct SpecialtyTab {
    pub tab: &'static str,
    pub icon: &'static str,
}

pub const SPECIALTY_TABS: &[SpecialtyTab] =
    &[SpecialtyTab { tab: "SHEET METAL", icon: "sheet" }, SpecialtyTab { tab: "WELDMENTS", icon: "frame_member" }];

/// A tab's row in the toolbar menu: the icon of the command that leads the tab (Model › Create ›
/// Extrude, Inspect › Measure, View › Views and so on).
pub fn tab_icon(tab: &str) -> &'static str {
    match tab {
        "MODEL" => "extrude",
        "SURFACE" => "surface_extrude",
        "ASSEMBLE" => "joint",
        "INSERT" => "import",
        "INSPECT" => "measure",
        "ANNOTATE" => "drawing_gdt",
        "MANAGE" => "params",
        "VIEW" => "camera",
        _ => SPECIALTY_TABS.iter().find(|o| o.tab == tab).map_or("", |o| o.icon),
    }
}

/// Tabs shown by default, in row order. Sketch has its own visibility preference and the Render
/// workspace owns its controls, so neither is on this list.
pub fn choosable_tabs() -> impl Iterator<Item = &'static str> {
    TABS.iter().copied().chain(SPECIALTY_TABS.iter().map(|o| o.tab))
}

/// Every ribbon tab SolidCraft itself has, the ones a sketch, Assemble mode or a form opens and the
/// drawing and render tabs included; not a plugin workspace's own. Besides the workspaces, these
/// are the places [`where_now`] can name.
pub fn builtin_tabs() -> impl Iterator<Item = &'static str> {
    choosable_tabs()
        .chain(DRAWING_TABS.iter().copied())
        .chain(RENDER_TABS.iter().copied())
        .chain(crate::environment::ENVIRONMENTS.iter().map(|environment| environment.tab()))
}

/// The person's choice. Every tab is on until explicitly hidden.
pub fn tab_turned_on(app: &crate::SolveApp, tab: &str) -> bool {
    choosable_tabs().any(|t| t == tab) && !app.preferences.hidden_toolbar_tabs.iter().any(|t| t == tab)
}

/// Show or hide a tab (kept with the preferences); names not on the list are left alone.
pub fn set_tab_shown(app: &mut crate::SolveApp, tab: &str, shown: bool) {
    if !choosable_tabs().any(|t| t == tab) {
        return;
    }
    app.preferences.hidden_toolbar_tabs.retain(|t| t != tab);
    if !shown {
        app.preferences.hidden_toolbar_tabs.push(tab.to_string());
    }
}

/// Every design tab stays hidden until the person chooses to show it again.
pub fn visible_tabs(app: &crate::SolveApp) -> Vec<&'static str> {
    if crate::drawing_workspace::active(app) || sheet_scope(app) {
        let mut tabs = DRAWING_TABS.to_vec();
        if app.session.active_sheet_sketch.as_ref().is_some_and(|entry| entry.view == Some(app.docs.views.active().id)) {
            tabs.push("SKETCH");
        }
        return tabs;
    }
    if crate::render_workspace::active(app) {
        return Vec::new();
    }
    if !app.toolbar_custom.tab_order.is_empty() {
        return ordered_tabs(app, &app.toolbar_custom.tab_order);
    }
    let mut tabs: Vec<_> = TABS.iter().copied().filter(|tab| tab_turned_on(app, tab)).collect();
    // SKETCH kept shown goes right after MODEL, whether a sketch is open or not (#7904); an
    // open environment's tab goes at the end.
    crate::environment::push_tabs(app, &mut tabs);
    tabs.extend(SPECIALTY_TABS.iter().map(|o| o.tab).filter(|tab| tab_turned_on(app, tab)));
    tabs
}

/// [`visible_tabs`] in the person's order (`toolbar.tab_order`): the tabs it lists first, in its
/// order, then the others in their usual order. SKETCH, kept shown, stays right after MODEL (the
/// first tab while MODEL is hidden); opened by a sketch, it comes after the others, and so does
/// Assemble mode's tab. Hidden tabs stay hidden; a listed tab this version lacks is passed over.
fn ordered_tabs(app: &crate::SolveApp, order: &[String]) -> Vec<&'static str> {
    let rank = |tab: &str| order.iter().position(|t| t == tab).unwrap_or(order.len());
    let mut tabs: Vec<&'static str> = choosable_tabs().filter(|tab| tab_turned_on(app, tab)).collect();
    // A stable sort: tabs the order leaves out keep their usual order after the listed ones.
    tabs.sort_by_key(|tab| rank(tab));
    crate::environment::push_tabs(app, &mut tabs);
    tabs
}

/// Where the ribbon goes when the selected tab is not in the row: Model, or the first tab shown
/// while Model is hidden; none when every tab is hidden.
fn home_tab(app: &crate::SolveApp) -> &'static str {
    let tabs = visible_tabs(app);
    if tabs.contains(&"MODEL") { "MODEL" } else { tabs.first().copied().unwrap_or_default() }
}

/// With the SKETCH tab kept shown (#7904) and no sketch open: whether `id` is one of the tools in
/// its CREATE or REFERENCE sections, which then start a sketch first (Create Sketch, then the
/// tool). Tools that work on a sketch's geometry (modify, pattern, constrain) wait for one.
pub fn starts_a_sketch(app: &crate::SolveApp, id: &str) -> bool {
    app.preferences.sketch_tab_always
        && focused_sketch(app).is_none()
        && solidcraft_engine::find_command(id)
            .and_then(destination)
            .is_some_and(|(tab, panel)| tab == "SKETCH" && matches!(panel, "CREATE" | "REFERENCE"))
}

/// Select contextual tabs on entry (or a different sheet body or frame member), allowing the
/// other tabs to remain usable for the rest of that context. Sketch takes precedence over sheet
/// metal, and sheet metal over weldments.
pub fn sync_context(app: &mut crate::SolveApp) {
    // A plugin workspace owns the ribbon while it is shown.
    if crate::plugin_workspaces::active_id(app).is_some() {
        return;
    }
    if sheet_scope(app) {
        let context = app
            .session
            .active_sheet_sketch
            .as_ref()
            .filter(|entry| entry.view == Some(app.docs.views.active().id))
            .map(|entry| format!("sheet_sketch:{}:{}", entry.drawing, entry.sketch));
        if let Some(context) = context {
            if app.ui.ribbon_context.as_deref() != Some(context.as_str()) {
                app.ui.mode_return_tab = Some(if drawing_tab(&app.ui.tab) { app.ui.tab.clone() } else { "DRAWING LAYOUT".into() });
                app.ui.tab = "SKETCH".into();
                app.ui.ribbon_context = Some(context);
            }
        } else if app.ui.ribbon_context.as_deref().is_some_and(|context| context.starts_with("sheet_sketch:")) {
            app.ui.tab = app.ui.mode_return_tab.take().filter(|tab| drawing_tab(tab)).unwrap_or_else(|| "DRAWING LAYOUT".into());
            app.ui.ribbon_context = None;
        }
        sync_history(app);
        return;
    }
    if crate::render_workspace::active(app) || crate::drawing_workspace::active(app) {
        return;
    }
    let context = crate::environment::open(app)
        .and_then(|env| env.context(app))
        .or_else(|| sheet_body(app).map(|body| format!("sheet:{body}")))
        .or_else(|| frame_body(app).map(|body| format!("frame:{body}")));
    if app.ui.ribbon_context != context {
        // Each contextual environment (a sketch, Assemble mode) opens its own tab, and leaving
        // goes back to the tab it was started from (#3250). One follows another without changing it.
        let mode = |c: Option<&str>| c.and_then(crate::environment::of_context).is_some();
        let was_mode = mode(app.ui.ribbon_context.as_deref());
        let back = if mode(context.as_deref()) {
            if !was_mode && !crate::environment::is_tab(&app.ui.tab) {
                app.ui.mode_return_tab = Some(app.ui.tab.clone());
            }
            None
        } else if was_mode {
            app.ui.mode_return_tab.take()
        } else {
            None
        };
        app.ui.tab = if let Some(env) = context.as_deref().and_then(crate::environment::of_context) {
            env.entry_tab(app)
        } else if let Some(back) = back.as_deref().filter(|t| !crate::environment::is_tab(t) && visible_tabs(app).contains(t)) {
            // Finishing a sketch goes back to the tab it came from (#3250).
            visible_tabs(app).into_iter().find(|t| t == &back).unwrap_or_else(|| home_tab(app))
        } else if context.as_deref().is_some_and(|c| c.starts_with("frame:")) {
            "WELDMENTS"
        } else if context.is_some() {
            "SHEET METAL"
        } else {
            home_tab(app)
        }
        .into();
        app.ui.ribbon_context = context;
    }
    if !visible_tabs(app).contains(&app.ui.tab.as_str()) {
        app.ui.tab = home_tab(app).into();
    }
}

/// The 3D Brush draws in the ink sketch it started, from the Annotate tab.
pub(crate) fn brush_on_annotate(app: &crate::SolveApp) -> bool {
    focused_sketch(app).is_some_and(|sketch| app.ink_sketches.get(&app.session.uid) == Some(&sketch)) && visible_tabs(app).contains(&"ANNOTATE")
}

pub fn select_command_tab(app: &mut crate::SolveApp, id: &str) {
    sync_context(app);
    if let Some(tab) = command_tab(app, id) {
        app.ui.tab = tab.into();
    }
}

/// The tab to switch to so the ribbon shows command `id`, or `None` to stay: the current tab
/// already lists it, or its home tab can't be shown.
pub fn command_tab(app: &crate::SolveApp, id: &str) -> Option<&'static str> {
    let c = solidcraft_engine::find_command(id)?;
    // Keep the tab a toolbar click came from when it already lists this shared command.
    if crate::toolbar_custom::panel_lists_for(app, &app.ui.tab).iter().any(|(_, cmds, _)| cmds.iter().any(|c| c.id == id)) {
        return None;
    }
    let (tab, _) = destination(c)?;
    // The Render workspace owns its entry/exit lifecycle.
    let render_closed = render_tab(tab) && !crate::render_workspace::active(app);
    (!render_closed && visible_tabs(app).contains(&tab)).then_some(tab)
}

/// Defaults from the previous ribbon, used only to carry removals into the new layout.
pub fn legacy_buttons(tab: &str, panel: &str) -> Vec<&'static str> {
    let (ids, n, source): (&[&str], usize, &str) = match (tab, panel) {
        ("SKETCH", "CREATE") => (
            &[
                "sketch.line",
                "sketch.rectangle.two_point",
                "sketch.circle.center",
                "sketch.arc.three_point",
                "sketch.slot.center_to_center",
                "sketch.polygon.inscribed",
                "sketch.spline.fit_point",
                "sketch.point",
            ],
            8,
            tab,
        ),
        ("SKETCH", "PATTERN") => (&["sketch.mirror", "sketch.pattern.rectangular", "sketch.pattern.circular"], 3, tab),
        ("SKETCH", "CONSTRAINTS") => (&[], 6, tab),
        ("SOLID", "CONFIGURE") => (&["parameters.change", "config.table"], 2, tab),
        ("SOLID" | "SHEET METAL" | "PLASTIC", "ASSEMBLE") => (&["component.create", "joint.create", "joint.as_built"], 3, tab),
        ("SHEET METAL", "CREATE") => (&["sketch.create", "sheet.flange", "sheet.flat_pattern"], 3, tab),
        ("SHEET METAL", "MODIFY") => (&["sheet.manage_rules", "sheet.unfold"], 2, tab),
        ("PLASTIC", "SETUP") => (&["plastic.manage_rules", "plastic.assign_rule"], 2, tab),
        ("PLASTIC", "CREATE") => (&["sketch.create", "plastic.boss", "plastic.snap_fit", "plastic.lip", "plastic.rest"], 5, tab),
        ("SOLID" | "PLASTIC", "MODIFY") => (&[], 4, "SOLID"),
        ("SOLID", "CREATE") => (&[], 4, tab),
        ("SHEET METAL" | "PLASTIC", "CONSTRUCT" | "INSPECT" | "INSERT") => (&[], 2, "SOLID"),
        (_, "FINISH SKETCH") => (&[], 1, tab),
        _ => (&[], 2, tab),
    };
    let mut out = ids.to_vec();
    for c in solidcraft_engine::command_specs().into_iter().filter(|c| c.tab == source && c.panel == panel) {
        if !out.contains(&c.id) {
            out.push(c.id);
        }
    }
    out.truncate(n);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn workspace_plugin() -> crate::plugins::Plugin {
        let manifest = solidcraft_engine::plugin::parse_manifest(
            &serde_json::to_vec(&json!({
                "id":"manufacture", "name":"Manufacture", "version":"1",
                "capabilities":["commands@0.2", "ui@0.1"],
                "runtime":{"module":"cam.wasm", "commands":[], "entries":[
                    {"name":"pocket", "effect":"edit"}, {"name":"enter", "effect":"read"}, {"name":"exit", "effect":"read"}
                ], "ui":{"ui_version":1, "panels":[{
                    "id":"operations", "title":"Operations", "zones":["left", "right", "bottom"],
                    "layout":{"root":0, "nodes":[{"widget":{"text":"Ready"}}]}
                }], "workspaces":[{
                    "id":"cam", "name":"Machining", "icon":"ws_design", "applies_to":["part"],
                    "ribbon":[{"name":"Machining", "groups":[{"name":"Operations", "entries":["pocket"]}]}],
                    "panels":[["right", ["operations"]]], "builtin_panels":["browser"],
                    "on_enter":"enter", "on_exit":"exit"
                }]}}
            }))
            .unwrap(),
            "manufacture",
        )
        .unwrap();
        let runtime = manifest.runtime.unwrap();
        crate::plugins::Plugin {
            id: manifest.id,
            name: manifest.name,
            version: manifest.version,
            description: manifest.description,
            path: String::new(),
            approval: "reviewed-cam".into(),
            disabled: false,
            groups: Default::default(),
            entries: runtime.entries,
            panel_entries: Default::default(),
            ribbon_groups: Vec::new(),
            images: Default::default(),
            declarations: runtime.ui.unwrap(),
            swatches: Default::default(),
            shaders: Vec::new(),
            tints: Vec::new(),
            panels: Vec::new(),
            shader_settings: Default::default(),
            pictures: Vec::new(),
            updates: None,
            themes: Vec::new(),
            screen: None,
            screen_shader: None,
            screen_frames: false,
        }
    }

    /// Where the user is, most specific first: an open sketch, the tab it was opened from, the
    /// workspace; in a plugin workspace, its ribbon's tab and its id.
    #[test]
    fn where_now_names_the_sketch_the_tab_and_the_workspace() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(where_now(&h.app), ["MODEL", "design"]);
        h.app.ui.tab = "SHEET METAL".into();
        assert_eq!(where_now(&h.app), ["SHEET METAL", "design"]);
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert_eq!(where_now(&h.app), ["SKETCH", "SHEET METAL", "design"]);
        h.app.session.active_sketch = None;
        h.app.ui.tab = "INSPECT".into();
        h.app.ui.mode_return_tab = None;
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        assert_eq!(current_workspace(&h.app), "plugin:manufacture/cam");
        assert_eq!(where_now(&h.app), ["Machining", "plugin:manufacture/cam"]);
    }

    /// With the workspace following the view, a sketch suspended in another view is not where the
    /// user is: the focused view's place is; back in the sketch's own view, the sketch is again.
    /// Without that preference the sketch stays where the user is in every view.
    #[test]
    fn where_now_names_a_sketch_only_in_the_view_that_edits_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(h.app.preferences.workspace_follows_view);
        let owner = h.app.docs.views.active().id;
        let other = crate::documents::view_duplicate(&mut h.app, owner).unwrap();
        crate::documents::focus_view(&mut h.app, owner);
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert_eq!(where_now(&h.app).first(), Some(&"SKETCH"));
        crate::documents::focus_view(&mut h.app, other);
        assert!(h.app.session.active_sketch.is_some(), "the sketch is suspended, not finished");
        assert!(!where_now(&h.app).contains(&"SKETCH"), "{:?}", where_now(&h.app));
        crate::documents::focus_view(&mut h.app, owner);
        assert_eq!(where_now(&h.app).first(), Some(&"SKETCH"));
        h.app.preferences.workspace_follows_view = false;
        crate::documents::focus_view(&mut h.app, other);
        assert_eq!(where_now(&h.app).first(), Some(&"SKETCH"), "without the preference the sketch is global");
    }

    #[test]
    fn plugin_workspace_switcher_entry_uses_the_shared_command_and_live_enablement() {
        let mut h = crate::scenario::Harness::new();
        let plugin = workspace_plugin();
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Workspace);
        let item = items.iter().find(|item| item.params.as_ref().is_some_and(|params| params["workspace"] == "plugin:manufacture/cam")).unwrap();
        assert_eq!(item.label, "Machining");
        assert!(item.enabled);
        assert!(items.iter().any(|item| item.id == "ui.workspace.design"));
        assert!(items.iter().any(|item| item.id == "ui.workspace.render"));
        h.app.preferences.disabled_plugins.insert("manufacture".into());
        assert!(crate::plugin_workspaces::switcher_items(&h.app).is_empty());
        assert!(enter(&mut h.app, "plugin:manufacture/cam").is_err());
        assert_eq!(h.app.ui.tab, "MODEL");
    }

    #[test]
    fn plugin_workspace_enter_and_leave_restore_layout_and_queue_read_hooks() {
        use solidcraft_engine::panels::*;
        let mut h = crate::scenario::Harness::new();
        crate::panel_runtime::ensure_production(&mut h.app).unwrap();
        let original = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout().clone();
        let document = h.app.session.doc.clone();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        assert_eq!(crate::plugin_workspaces::active_id(&h.app), Some("plugin:manufacture/cam"));
        assert_eq!(crate::plugin_workspaces::pending_hooks(&h.app), [("plugin:manufacture/cam".into(), true)]);
        // Selecting the current workspace is observational and does not re-run its hook.
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let instance = crate::plugin_workspaces::panel_instance(&workspace_plugin(), "operations").unwrap();
        let layout = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        assert_eq!(layout.workspace.0, "plugin:manufacture/cam");
        let section = layout.containing(&instance).unwrap().id.clone();
        assert_eq!(layout.containing(&instance).unwrap().location.zone(), Zone::Right);
        h.app
            .dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::Collapse { section, collapsed: true }] })
            .unwrap();
        enter(&mut h.app, "design").unwrap();
        assert_eq!(h.app.ui.tab, "MODEL");
        assert_eq!(h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout(), &original);
        assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!(
            crate::plugin_workspaces::pending_hooks(&h.app),
            [("plugin:manufacture/cam".into(), true), ("plugin:manufacture/cam".into(), false)]
        );
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        assert!(h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout().containing(&instance).unwrap().collapsed);
    }

    #[test]
    fn entering_a_plugin_workspace_skips_a_builtin_panel_the_layout_does_not_have() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        plugin.declarations.workspaces[0].builtin_panels = vec!["browser".into(), "no-such-panel".into()];
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        assert_eq!(crate::plugin_workspaces::active_id(&h.app), Some("plugin:manufacture/cam"));
        let layout = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        assert!(layout.instances.iter().any(|instance| instance.id.0 == "browser"));
        assert!(!layout.instances.iter().any(|instance| instance.id.0 == "no-such-panel"));
    }

    #[test]
    fn a_plugin_workspace_that_cannot_restore_its_layout_never_traps_the_user() {
        let mut h = crate::scenario::Harness::new();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        crate::plugin_workspaces::lose_return_layout(&mut h.app);
        assert!(crate::plugin_workspaces::leave(&mut h.app).is_err());
        enter(&mut h.app, "design").unwrap();
        assert!(crate::plugin_workspaces::active_id(&h.app).is_none());
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(h.app.messages.iter().any(|message| message.error), "the reason is kept in Messages");
    }

    #[test]
    fn plugin_workspace_saved_layout_reopens_after_host_startup() {
        let mut h = crate::scenario::Harness::new();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let key = crate::plugin_workspaces::panel_instance(&workspace_plugin(), "operations").unwrap().0;
        let section = solidcraft_engine::panels::SectionId::new(&key).unwrap();
        h.app
            .dispatch_panel_layout(solidcraft_engine::panels::LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![solidcraft_engine::panels::Mutation::Collapse { section, collapsed: true }],
            })
            .unwrap();
        let saved = crate::panel_runtime::persistent_preferences_value(&h.app).unwrap().unwrap();
        assert_eq!(saved["selected"], "solidcraft.classic");
        let mut reopened = crate::scenario::Harness::new();
        // The persisted preference record restores the host workspace before discovery.
        reopened.app.disable_panel_runtime().unwrap();
        crate::panel_runtime::load_preferences(&mut reopened.app, &json!({"panel_layout":saved}));
        crate::panel_runtime::ensure_production(&mut reopened.app).unwrap();
        reopened.frames(2);
        crate::plugin_workspaces::discovered(&mut reopened.app, &[workspace_plugin()]);
        enter(&mut reopened.app, "plugin:manufacture/cam").unwrap();
        let key = crate::plugin_workspaces::panel_instance(&workspace_plugin(), "operations").unwrap().0;
        let layout = reopened.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        assert!(layout.instances.iter().any(|instance| instance.id.0 == key));
        assert!(layout.containing(&solidcraft_engine::panels::InstanceId::new(&key).unwrap()).unwrap().collapsed);
    }

    #[test]
    fn a_plugin_workspace_side_panel_that_declares_its_height_asks_the_column_for_it() {
        // #27008: two panels in one side column shared it evenly, whatever height they declared.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        let mut plugin = workspace_plugin();
        let mut help = plugin.declarations.panels[0].clone();
        help.id = "help".into();
        help.title = "Help".into();
        let mut notes = plugin.declarations.panels[0].clone();
        notes.id = "notes".into();
        notes.title = "Notes".into();
        notes.initially_visible = false;
        notes.default_height = Some(200.0);
        plugin.declarations.panels[0].default_height = Some(160.0);
        plugin.declarations.panels.push(help);
        plugin.declarations.panels.push(notes);
        plugin.declarations.workspaces[0].panels =
            [(solidcraft_engine::plugin::ui::DockZone::Right, vec!["operations".into(), "help".into(), "notes".into()])].into();
        h.app.plugin_menu.loaded = true;
        let mut package = solidcraft_engine::plugin::PanelPackage {
            name: plugin.name.clone(),
            approval: plugin.approval.clone(),
            declarations: plugin.declarations.clone(),
            data: Default::default(),
            visible: Default::default(),
            visibility_revision: Default::default(),
        };
        package.visible.insert("notes".into(), false);
        h.app.session.plugin_state.panels.insert(plugin.id.clone(), package);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin.clone()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        h.frames(3);
        let layout = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        let extent = |id: &str| layout.containing(&crate::plugin_workspaces::panel_instance(&plugin, id).unwrap()).unwrap().preferred_extent;
        assert_eq!(extent("operations"), Some(160.0), "the declared height is the section's preferred height");
        assert_eq!(extent("help"), None, "a panel without the key keeps sharing the column");
        let notes = crate::plugin_workspaces::panel_instance(&plugin, "notes").unwrap();
        let remembered = layout.instances.iter().find(|instance| instance.id == notes).unwrap();
        assert_eq!(remembered.memory.preferred_extent, None, "a hidden panel claims its height when it opens, not before");
        // show-panel(true): the panel opens and claims its declared height.
        let package = h.app.session.plugin_state.panels.get_mut(&plugin.id).unwrap();
        package.visible.insert("notes".into(), true);
        package.visibility_revision.insert("notes".into(), 1);
        h.frames(3);
        let layout = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        let section = layout.containing(&notes).unwrap();
        assert_eq!(section.preferred_extent, Some(200.0), "the opened panel asks for its declared height");
        assert!(section.extent_priority > 0, "its claim outranks the column's even share");
    }

    #[test]
    fn a_plugin_workspace_keeps_a_panel_declared_hidden_closed_until_the_plugin_shows_it() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        plugin.declarations.panels[0].initially_visible = false;
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin.clone()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let key = crate::plugin_workspaces::panel_instance(&plugin, "operations").unwrap();
        let open = |h: &crate::scenario::Harness| {
            h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout().instance(&key).map(|instance| instance.requested_open)
        };
        assert_eq!(open(&h), Ok(false), "the workspace remembers the panel, closed");
        let layout = h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout();
        assert!(layout.containing(&key).is_err(), "no section holds it");
        // show-panel(true) reopens it where its memory says: the dock the workspace places it in.
        assert_eq!(
            layout.instance(&key).unwrap().memory.location,
            solidcraft_engine::panels::SectionLocation::Dock { zone: solidcraft_engine::panels::Zone::Right }
        );
    }

    #[test]
    fn a_plugin_workspace_panel_declared_hidden_opens_with_its_content_on_show_panel() {
        // #26931: show-panel(true) on a panel the plugin's workspace keeps closed.
        use solidcraft_engine::plugin::PanelPackage;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.plugin_menu.loaded = true;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        let mut plugin = workspace_plugin();
        plugin.declarations.panels[0].initially_visible = false;
        let mut package = PanelPackage {
            name: plugin.name.clone(),
            approval: plugin.approval.clone(),
            declarations: plugin.declarations.clone(),
            data: Default::default(),
            visible: Default::default(),
            visibility_revision: Default::default(),
        };
        package.visible.insert("operations".into(), false);
        h.app.session.plugin_state.panels.insert(plugin.id.clone(), package);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin.clone()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        h.frames(3);
        let key = crate::plugin_workspaces::panel_instance(&plugin, "operations").unwrap();
        assert!(!h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout().instance(&key).unwrap().requested_open);
        let package = h.app.session.plugin_state.panels.get_mut("manufacture").unwrap();
        package.visible.insert("operations".into(), true);
        package.visibility_revision.insert("operations".into(), 1);
        h.frames(3);
        let integration = h.app.panel_runtime.as_ref().unwrap();
        let layout = integration.runtime().layout().layout();
        assert!(layout.instance(&key).unwrap().requested_open, "show-panel(true) opens it");
        let section = layout.containing(&key).unwrap();
        assert!(!section.collapsed, "it opens expanded");
        assert_eq!(section.location.zone(), solidcraft_engine::panels::Zone::Right);
        let frame = integration.host().unwrap().frame().unwrap();
        let card = frame.layout.sections.iter().find(|card| card.instance == key).expect("the panel is presented");
        let body = card.outer.size.height - card.header.size.height;
        assert!(body >= 160.0, "the shown panel has room for its content, got a {body} px body");
    }

    #[test]
    fn plugin_workspaces_keep_builtin_panels_when_switching_between_plugins() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        let mut second = plugin.declarations.workspaces[0].clone();
        second.id = "review".into();
        second.name = "Review".into();
        plugin.declarations.workspaces[0].builtin_panels.clear();
        plugin.declarations.workspaces.push(second);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        enter(&mut h.app, "plugin:manufacture/review").unwrap();
        assert!(h.app.panel_runtime.as_ref().unwrap().runtime().layout().layout().instances.iter().any(|instance| instance.id.0 == "browser"));
        enter(&mut h.app, "design").unwrap();
        assert!(crate::plugin_workspaces::active_id(&h.app).is_none());
    }

    fn plugin_workspace_enabled(app: &crate::SolveApp, id: &str) -> bool {
        crate::plugin_workspaces::switcher_items(app)
            .iter()
            .any(|item| item.enabled && item.params.as_ref().is_some_and(|params| params["workspace"] == id))
    }

    #[test]
    fn plugin_workspace_eligibility_follows_live_design_kind_and_document() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        let mut assembly = plugin.declarations.workspaces[0].clone();
        assembly.id = "assembly".into();
        assembly.applies_to = vec![solidcraft_engine::plugin::ui::DesignKind::Assembly];
        plugin.declarations.workspaces.push(assembly);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        assert!(plugin_workspace_enabled(&h.app, "plugin:manufacture/cam"));
        assert!(!plugin_workspace_enabled(&h.app, "plugin:manufacture/assembly"));

        let uid = h.app.session.uid;
        h.app.session.execute("component.create", &json!({"name":"Sub", "activate":false})).unwrap();
        assert_eq!(h.app.session.uid, uid);
        assert!(!h.app.session.doc.occurrences.is_empty());
        assert!(!plugin_workspace_enabled(&h.app, "plugin:manufacture/cam"));
        assert!(plugin_workspace_enabled(&h.app, "plugin:manufacture/assembly"));

        h.app.session = solidcraft_engine_app::session();
        assert_ne!(h.app.session.uid, uid);
        assert!(plugin_workspace_enabled(&h.app, "plugin:manufacture/cam"));
        assert!(!plugin_workspace_enabled(&h.app, "plugin:manufacture/assembly"));
    }

    #[test]
    fn plugin_workspace_drawing_context_is_kept_only_for_its_document() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        let mut drawing = plugin.declarations.workspaces[0].clone();
        drawing.id = "drawing".into();
        drawing.applies_to = vec![solidcraft_engine::plugin::ui::DesignKind::Drawing];
        plugin.declarations.workspaces.push(drawing);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "drawing").unwrap();
        enter(&mut h.app, "plugin:manufacture/drawing").unwrap();
        assert_eq!(h.app.ui.tab, "PLUGIN");
        assert!(plugin_workspace_enabled(&h.app, "plugin:manufacture/drawing"));
        assert!(!plugin_workspace_enabled(&h.app, "plugin:manufacture/cam"));

        h.app.session = solidcraft_engine_app::session();
        assert!(!plugin_workspace_enabled(&h.app, "plugin:manufacture/drawing"));
        assert!(plugin_workspace_enabled(&h.app, "plugin:manufacture/cam"));
    }

    #[test]
    fn plugin_ribbon_clicks_report_whether_the_tab_was_already_selected() {
        fn frame(h: &mut crate::scenario::Harness, events: Vec<egui::Event>, folded: bool) -> (Option<bool>, egui::FullOutput) {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 160.0));
            let mut clicked = None;
            let mut output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events, focused: true, ..Default::default() }, |ui| {
                clicked = crate::plugin_workspaces::ribbon(&mut h.app, ui, rect, folded);
            });
            output.textures_delta.clear();
            (clicked, output)
        }
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        let mut second_tab = plugin.declarations.workspaces[0].ribbon[0].clone();
        second_tab.name = "Review".into();
        plugin.declarations.workspaces[0].ribbon.push(second_tab);
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let (_, output) = frame(&mut h, Vec::new(), false);
        let title = crate::test_support::text_shapes(&output).find(|shape| shape.galley.text() == "Review").unwrap();
        let point = title.pos + title.galley.size() * 0.5;
        for (folded, already_selected) in [(true, false), (false, true)] {
            let button =
                |pressed| egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let _ = frame(&mut h, vec![egui::Event::PointerMoved(point), button(true)], folded);
            let (clicked, _) = frame(&mut h, vec![button(false)], folded);
            assert_eq!(clicked, Some(already_selected), "folded ribbon closing uses the previous selection");
        }
    }

    #[test]
    fn plugin_workspace_ribbon_entries_are_the_model_tabs_ribbon_buttons_with_title_and_icon() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1280.0,"height":800.0}));
        h.app.home.open = false;
        let mut plugin = workspace_plugin();
        plugin.entries[0].slots.push(solidcraft_engine::plugin::UiSlot::Menu { name: "Pocket Milling".into(), label: None });
        plugin.entries[0].input_schema = json!({"type":"object","title":"Usinage"});
        h.app.plugin_menu.listed = vec![plugin.clone()];
        h.app.plugin_menu.loaded = true;
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        h.frames(3);
        assert!(
            crate::scenario::handle_at("button:plugin_entry:manufacture:pocket").is_some(),
            "the entry is the shared ribbon button, the same id the Model tab's Plugins group gives it"
        );
        let mut output = h.ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() },
            |ui| {
                let rect = ui.max_rect();
                let _ = crate::plugin_workspaces::ribbon(&mut h.app, ui, rect, false);
            },
        );
        output.textures_delta.clear();
        let shown: Vec<String> = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect();
        assert!(shown.iter().any(|text| text.contains("Usinage")), "the schema title takes precedence over the slot name: {shown:?}");
        assert!(!shown.iter().any(|text| text == "pocket" || text.contains("Pocket")), "{shown:?}");
        let point = crate::scenario::handle_at("button:plugin_entry:manufacture:pocket").unwrap();
        let frame = |h: &mut crate::scenario::Harness, events: Vec<egui::Event>| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
            let mut output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events, focused: true, ..Default::default() }, |ui| {
                let _ = crate::plugin_workspaces::ribbon(&mut h.app, ui, rect, false);
            });
            output.textures_delta.clear();
        };
        let button =
            |pressed| egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut h, vec![egui::Event::PointerMoved(point)]);
        frame(&mut h, vec![button(true)]);
        frame(&mut h, vec![button(false)]);
        assert_eq!(
            crate::plugin_workspaces::queued_commands(&h.app),
            [("manufacture".to_owned(), "pocket".to_owned())],
            "a click queues the entry for the Model tab's plugin button path"
        );
    }

    #[test]
    fn a_failing_active_workspace_hook_reports_to_the_status_line_and_messages_not_the_ribbon() {
        let mut h = crate::scenario::Harness::new();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let reply = crate::plugin_workspaces::hook_reply_channel(&mut h.app, "plugin:manufacture/cam");
        reply.send(Err("enter hook failed".into())).unwrap();
        crate::plugin_workspaces::poll_hook(&mut h.app);
        assert_eq!(crate::plugin_workspaces::active_id(&h.app), Some("plugin:manufacture/cam"), "a failing hook never cancels the switch");
        let status = h.app.status.clone().unwrap();
        assert!(status.2 && status.0.contains("enter hook failed"));
        let message = h.app.messages.iter().next_back().unwrap();
        assert!(message.error && message.text.contains("enter hook failed"));
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = ui.max_rect();
            let _ = crate::plugin_workspaces::ribbon(&mut h.app, ui, rect, false);
        });
        output.textures_delta.clear();
        assert!(!crate::test_support::text_shapes(&output).any(|shape| shape.galley.text().contains("enter hook failed")));
    }

    #[test]
    fn queued_workspace_hooks_are_dropped_when_their_document_changes() {
        for replace_session in [false, true] {
            let mut h = crate::scenario::Harness::new();
            crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
            enter(&mut h.app, "plugin:manufacture/cam").unwrap();
            assert_eq!(crate::plugin_workspaces::pending_hooks(&h.app).len(), 1);
            enter(&mut h.app, "design").unwrap();
            assert_eq!(crate::plugin_workspaces::pending_hooks(&h.app).len(), 2, "both enter and exit hooks belong to the old design");
            if replace_session {
                h.app.session = solidcraft_engine_app::session();
            } else {
                h.app.session.document_id.push_str("-replacement");
            }
            crate::plugin_workspaces::tick(&mut h.app, &h.ctx);
            assert!(crate::plugin_workspaces::pending_hooks(&h.app).is_empty());
            assert!(!crate::plugin_workspaces::hook_running(&h.app), "a stale hook must never start on the replacement design");
        }
    }

    #[test]
    fn workspace_exit_hook_failures_remain_visible_after_leaving() {
        let mut h = crate::scenario::Harness::new();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let reply = crate::plugin_workspaces::hook_reply_channel(&mut h.app, "plugin:manufacture/cam");
        enter(&mut h.app, "design").unwrap();
        h.app.set_status("After leaving", false);
        let status = h.app.status.clone();
        reply.send(Err("exit hook failed".into())).unwrap();
        crate::plugin_workspaces::poll_hook(&mut h.app);
        assert!(crate::plugin_workspaces::active_id(&h.app).is_none());
        assert_eq!(h.app.ui.tab, "MODEL");
        assert_eq!(h.app.status, status, "an inactive workspace reports to Messages without replacing the current status");
        let message = h.app.messages.iter().next_back().unwrap();
        assert!(message.error && message.text.contains("plugin:manufacture/cam") && message.text.contains("exit hook failed"));
    }

    #[test]
    fn running_workspace_hook_errors_do_not_overwrite_a_replacement_design() {
        let mut h = crate::scenario::Harness::new();
        crate::plugin_workspaces::discovered(&mut h.app, &[workspace_plugin()]);
        enter(&mut h.app, "plugin:manufacture/cam").unwrap();
        let reply = crate::plugin_workspaces::hook_reply_channel(&mut h.app, "plugin:manufacture/cam");
        h.app.session = solidcraft_engine_app::session();
        h.app.set_status("Replacement design", false);
        let status = h.app.status.clone();
        reply.send(Err("previous design hook failed".into())).unwrap();
        crate::plugin_workspaces::poll_hook(&mut h.app);
        assert_eq!(h.app.status, status);
        assert!(h.app.messages.iter().any(|message| message.error && message.text.contains("previous design hook failed")));
        // The same workspace id in another design must not inherit the old design's ribbon error.
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = ui.max_rect();
            let _ = crate::plugin_workspaces::ribbon(&mut h.app, ui, rect, false);
        });
        output.textures_delta.clear();
        assert!(!crate::test_support::text_shapes(&output).any(|shape| shape.galley.text().contains("previous design hook failed")));
    }

    #[test]
    fn plugins_without_workspace_capability_keep_the_builtin_switcher_and_layout() {
        let mut h = crate::scenario::Harness::new();
        let mut plugin = workspace_plugin();
        plugin.declarations = Default::default();
        crate::plugin_workspaces::discovered(&mut h.app, &[plugin]);
        assert!(crate::plugin_workspaces::switcher_items(&h.app).is_empty());
        assert!(enter(&mut h.app, "plugin:manufacture/cam").is_err());
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(crate::plugin_workspaces::active_id(&h.app).is_none());
    }

    /// Every Construct command appears once, under its entity heading, including filtered menus.
    #[test]
    fn construct_groups_keep_every_command_in_planes_axes_points_order() {
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = layout("MODEL", "CONSTRUCT", &specs).unwrap();
        let grouped = grouped_commands("MODEL", "CONSTRUCT", &commands);
        assert_eq!(grouped.iter().filter_map(|(h, _)| *h).collect::<Vec<_>>(), ["ui.construct_planes", "ui.construct_axes", "ui.construct_points"]);
        assert_eq!(grouped.len(), commands.len());
        let mut seen = std::collections::BTreeSet::new();
        let mut previous = 0;
        for (_, c) in &grouped {
            assert!(seen.insert(c.id), "duplicate {}", c.id);
            // The tool that picks its method from the selection leads its entity's heading.
            let entity = |e: &str| c.id == format!("construct.{e}") || c.id.starts_with(&format!("construct.{e}."));
            let rank = if entity("plane") {
                0
            } else if entity("axis") {
                1
            } else if entity("point") {
                2
            } else {
                panic!("ungrouped {}", c.id)
            };
            assert!(rank >= previous, "out of order: {}", c.id);
            previous = rank;
        }
        assert_eq!(grouped[0].1.id, "construct.plane");
        assert_eq!(grouped[1].1.id, "construct.plane.offset");
        assert_eq!(grouped[2].1.id, "construct.plane.at_angle");
        assert!(ungrouped("MODEL", "CONSTRUCT", &commands).is_empty());
        // Removing pinned tools must not leave an empty heading or lose other commands.
        let without_planes: Vec<_> =
            commands.iter().copied().filter(|c| c.id != "construct.plane" && !c.id.starts_with("construct.plane.")).collect();
        let grouped = grouped_commands("MODEL", "CONSTRUCT", &without_planes);
        assert_eq!(grouped.iter().filter_map(|(h, _)| *h).collect::<Vec<_>>(), ["ui.construct_axes", "ui.construct_points"]);
        assert_eq!(grouped.len(), without_planes.len());
    }

    #[test]
    fn every_tab_keeps_its_accent_ramp_and_icon_accent_and_unknown_tabs_take_model() {
        type Slots = fn(&Tokens) -> [egui::Color32; 3];
        let main: Slots = |t| [t.accent, t.selected_ink, t.accent_soft];
        let render: Slots = |t| [t.render_fill, t.render_ink, t.render_soft];
        let tabs: [(&str, Slots, Option<&str>); 18] = [
            ("MODEL", main, None),
            ("SKETCH", |t| [t.sketch_accent, t.sketch_ink, t.sketch_soft], Some("sketch")),
            ("SURFACE", |t| [t.surface_fill, t.surface_ink, t.surface_soft], Some("surface")),
            ("MESH", |t| [t.mesh_fill, t.mesh_ink, t.mesh_soft], Some("mesh")),
            ("FORM", |t| [t.form_fill, t.form_tab_ink, t.form_soft], Some("form")),
            ("SHEET METAL", |t| [t.sheet_fill, t.sheet_ink, t.sheet_soft], None),
            ("WELDMENTS", main, None),
            ("ASSEMBLE", main, None),
            (ASSEMBLE_MODE_TAB, main, None),
            ("INSERT", main, None),
            ("INSPECT", main, None),
            ("ANNOTATE", main, None),
            ("MANAGE", main, None),
            ("VIEW", main, None),
            ("RENDER", render, None),
            ("RENDER APPEARANCE", render, None),
            ("RENDER SCENE", render, None),
            ("RENDER CAMERA", render, None),
        ];
        assert_eq!(TAB_ACCENTS.names().collect::<Vec<_>>(), tabs.iter().map(|(tab, _, _)| *tab).collect::<Vec<_>>());
        for t in [Tokens::light(), Tokens::dark()] {
            for (tab, slots, icon) in tabs {
                let [color, _, soft] = slots(&t);
                let accent = tab_accent(&t, tab);
                assert_eq!((accent.color, accent.soft), (color, soft), "{tab}");
                assert_eq!(TAB_ACCENTS.icon_accent(tab), icon, "{tab}");
            }
            for unknown in ["SOLID", "unknown", ""] {
                assert_eq!(tab_accent(&t, unknown), tab_accent(&t, "MODEL"), "{unknown}");
                assert_eq!(TAB_ACCENTS.icon_accent(unknown), None);
            }
        }
    }

    fn drawing_inspector_visible(h: &crate::scenario::Harness) -> bool {
        h.app.universal_panel_frame().is_some_and(|frame| frame.layout.sections.iter().any(|section| section.instance.0 == "drawing-inspector"))
    }

    #[test]
    fn drawing_uses_the_ribbon_without_changing_the_source_design() {
        let mut h = crate::scenario::Harness::new();
        // The classic switcher, which this test covers: since #19655 the default lets the focused
        // view choose the workspace (`workspace_follows_view`), so Back returns to the view's own tab.
        h.app.preferences.workspace_follows_view = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.ui.tab = "SURFACE".into();
        let before = h.app.session.doc.clone();
        let revision = h.app.session.revision;
        h.call("ui.workspace", json!({"workspace":"drawing"}));
        h.frames(4);
        assert_eq!(visible_tabs(&h.app), DRAWING_TABS);
        for tab in DRAWING_TABS {
            assert!(crate::scenario::handle_at(&format!("tab:{tab}")).is_some(), "{tab}");
        }
        h.step(&json!({"click":{"handle":"button:drawing.view.base.planned"}})).unwrap();
        h.frames(3);
        assert!(drawing_inspector_visible(&h), "known options open from the shared ribbon");
        assert!(h.widget("Finish").is_some());
        assert!(h.app.run("drawing.view.base.planned", json!({})).is_err(), "the preview never enables engine execution");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"tab:DRAWING PARTS"}})).unwrap();
        assert!(crate::scenario::handle_at("button:assembly.bom").is_none(), "BOM stays in the Assembly list");
        assert!(
            layout("DRAWING PARTS", "ASSEMBLY", &solidcraft_engine_app::command_specs())
                .is_some_and(|(commands, _)| commands.iter().any(|command| command.id == "assembly.bom"))
        );
        assert_eq!(h.app.ui.tab, "DRAWING PARTS");
        assert_eq!(h.app.session.doc, before);
        assert_eq!(h.app.session.revision, revision);
        h.call("ui.workspace", json!({"workspace":"design"}));
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SURFACE", "return restores the source workspace context");
    }

    #[test]
    fn drawing_ribbon_has_the_designed_views_and_planned_commands_do_not_run() {
        let mut h = crate::scenario::Harness::new();
        let specs = solidcraft_engine_app::command_specs();
        let (views, count) = layout("DRAWING LAYOUT", "VIEWS", &specs).unwrap();
        let buttons = crate::toolbar_custom::buttons(&h.app, "DRAWING LAYOUT", "VIEWS", &views, count);
        assert_eq!(
            buttons.iter().map(|command| command.id).collect::<Vec<_>>(),
            ["drawing.view.base.planned", "drawing.view.section.planned", "drawing.view.detail.planned", "drawing.view.break"]
        );
        assert!(views.iter().any(|command| command.id == "drawing.view.flat_pattern"));
        assert!(!views.iter().any(|command| command.id == "drawing.view.projected.planned"));
        assert_eq!(panels("DRAWING LAYOUT"), ["VIEWS", "ARRANGE", "INSERT"]);
        assert_eq!(panels("DRAWING ANNOTATE"), ["MEASURE", "GD&T", "NOTES", "SYMBOLS", "ARRANGE"]);
        assert_eq!(panels("DRAWING PARTS"), ["ASSEMBLY", "TABLES"]);
        assert_eq!(panels("DRAWING REVIEW"), ["CHANGES", "REVISION", "OUTPUT"]);
        let (tables, _) = layout("DRAWING PARTS", "TABLES", &specs).unwrap();
        assert_eq!(tables.iter().map(|command| command.id).collect::<Vec<_>>(), ["drawing.revision_table", "drawing.table.edit.planned"]);
        // Revision Table works; Edit Table is still to come.
        assert!(tables.iter().skip(1).all(|command| command.planned.is_some() && !command.info(&h.app.session).enabled));
        assert!(tables.first().is_some_and(|command| command.planned.is_none()));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"name":"Sheet", "body_name":"Sheet"})).unwrap();
        let buttons = crate::toolbar_custom::buttons(&h.app, "DRAWING LAYOUT", "VIEWS", &views, count);
        assert_eq!(
            buttons.iter().map(|command| command.id).collect::<Vec<_>>(),
            ["drawing.view.base.planned", "drawing.view.section.planned", "drawing.view.detail.planned", "drawing.view.flat_pattern"]
        );
    }

    /// The model's Annotate tab mirrors the drawing's (its GD&T group, then Notes) and ends with
    /// Finish and Cancel; Inspect has no Annotate group. A tool on the tab enters Annotate mode on
    /// the plane the view faces, and Finish leaves it with what it did as one undo step.
    #[test]
    fn the_annotate_tab_mirrors_the_drawings_and_its_tools_enter_annotate_mode() {
        assert_eq!(panels("ANNOTATE"), ["PLANE", "MEASURE", "GD&T", "NOTES", "MARKUP", "FINISH ANNOTATE"]);
        // The 3D Brush is on the Annotate tab only, out of the sketch tabs.
        let brush: Vec<_> = SECTIONS.iter().filter(|s| s.ids.contains(&"sketch.brush_3d")).map(|s| (s.tab, s.panel)).collect();
        assert_eq!(brush, [("ANNOTATE", "MARKUP")]);
        assert!(!panels("INSPECT").contains(&"ANNOTATE"), "Inspect › Annotate is gone");
        let drawing = SECTIONS.iter().find(|s| s.tab == "DRAWING ANNOTATE" && s.panel == "GD&T").map(|s| s.ids.len());
        let model = SECTIONS.iter().find(|s| s.tab == "ANNOTATE" && s.panel == "GD&T").map(|s| s.ids.len());
        assert_eq!(drawing, model, "the same GD&T tools, in the same order");
        let labels: Vec<_> =
            ["annotation.frame.add", "annotation.datum.add"].iter().map(|id| RIBBON_LABELS.iter().find(|(c, _)| c == id).map(|(_, l)| *l)).collect();
        assert_eq!(labels, [Some("GD&T"), Some("Datum")], "the drawing's names");
        let note = |id: &str| RIBBON_LABELS.iter().find(|(c, _)| *c == id).map(|(_, l)| *l);
        assert_eq!(note("note.add"), note("drawing.note"), "Note, as the drawing says it");
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64();
        let steps = h.app.session.undo.len();
        assert!(visible_tabs(&h.app).contains(&"ANNOTATE"));
        h.app.ui.tab = "ANNOTATE".into();
        h.app.start("annotation.datum.add");
        assert!(h.app.session.annotating(), "a tool on the tab enters the mode");
        assert_eq!(h.app.session.annotation_plane_active(), plane, "on the plane the front view faces");
        crate::dialogs::cancel(&mut h.app);
        h.app.dialog = None;
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [0, -10]})).unwrap();
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [0, 20, 15]}, "at": [20, -10]})).unwrap();
        h.app.start("annotation.finish");
        assert!(!h.app.session.annotating());
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        assert_eq!(h.app.ui.tab, "ANNOTATE", "the tab stays");
        // The 3D Brush draws in its own ink sketch, outside the mode, and the Annotate tab stays.
        h.app.start("sketch.brush_3d");
        h.frames(3);
        assert!(focused_sketch(&h.app).is_some() && !h.app.session.annotating());
        assert_eq!(h.app.ui.tab, "ANNOTATE", "no Sketch tab for the brush");
    }

    #[test]
    fn drawing_search_and_panels_work_from_the_keyboard() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        h.call("ui.workspace", json!({"workspace":"drawing"}));
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.sheet.add", json!({"name":"Second sheet"})).unwrap();
        h.frames(3);
        let before = h.app.session.doc.clone();
        let revision = h.app.session.revision;
        for query in ["Base View", "Projected View"] {
            h.step(&json!({"key":"S"})).unwrap();
            assert!(h.app.ui.palette_open, "S opens the shared Drawing command search");
            h.step(&json!({"text":query})).unwrap();
            h.step(&json!({"key":"Enter"})).unwrap();
            h.frames(2);
            assert!(!h.app.ui.palette_open);
            assert!(drawing_inspector_visible(&h), "search opens known options for {query}");
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(2);
            assert!(!drawing_inspector_visible(&h), "Escape closes options for {query}");
        }
        // The Sheets panel has no settings button since it moved into the shared panels (#18238):
        // Sheet Settings opens from the same search.
        h.step(&json!({"key":"S"})).unwrap();
        h.step(&json!({"text":"Sheet Settings"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!(drawing_inspector_visible(&h));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!drawing_inspector_visible(&h), "Escape closes Sheet Settings");
        assert_eq!(h.app.session.doc, before);
        assert_eq!(h.app.session.revision, revision);
    }

    /// Ctrl+Z and Ctrl+Y (Cmd on macOS) undo and redo the open drawing's steps and leave the
    /// model's steps alone; a focused text field keeps the keys for itself. With no drawing open
    /// they do nothing, so the design behind the empty Drawing page never changes.
    #[test]
    fn drawing_undo_and_redo_keys_act_on_the_open_drawing_only() {
        fn sheets(h: &mut crate::scenario::Harness) -> usize {
            h.app.run("drawing.inspect", json!({})).unwrap()["sheets"].as_array().map_or(0, Vec::len)
        }
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        h.call("ui.workspace", json!({"workspace":"drawing"}));
        h.frames(3);
        let model = h.app.session.doc.clone();
        let steps = h.app.session.undo.len();
        // One key at a time: Ctrl+Y after a wrong Ctrl+Z would put the design back.
        for (key, shift) in [("Z", false), ("Y", false), ("Z", true)] {
            h.step(&json!({"key":key,"cmd":true,"shift":shift})).unwrap();
            h.frames(2);
            assert_eq!(h.app.session.doc, model, "Ctrl+{key} on the empty Drawing page leaves the design alone");
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), (steps, 0), "Ctrl+{key}");
        }

        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.sheet.add", json!({"name":"Second sheet"})).unwrap();
        h.frames(3);
        let added = sheets(&mut h);
        h.step(&json!({"key":"S"})).unwrap();
        h.step(&json!({"text":"x"})).unwrap();
        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        h.frames(2);
        assert_eq!(sheets(&mut h), added, "Ctrl+Z in the search field stays the field's");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.ui.palette_open);

        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        h.frames(2);
        assert_eq!(sheets(&mut h), added - 1, "Ctrl+Z undoes the drawing's last step");
        h.step(&json!({"key":"Y","cmd":true})).unwrap();
        h.frames(2);
        assert_eq!(sheets(&mut h), added, "Ctrl+Y redoes it");
        // Ctrl+Shift+Z redoes too (#12902), in a drawing as in Design.
        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Z","cmd":true,"shift":true})).unwrap();
        h.frames(2);
        assert_eq!(sheets(&mut h), added, "Ctrl+Shift+Z redoes it");
        for _ in 0..2 {
            h.step(&json!({"key":"Z","cmd":true})).unwrap();
            h.frames(2);
        }
        assert_eq!(sheets(&mut h), added - 1, "the drawing has no older step");
        assert_eq!(h.app.session.undo.len(), steps + 1, "the model's steps stay, New Drawing's too");
        assert!(h.app.session.open_drawing.is_some());
    }

    #[test]
    fn modify_groups_order_commands_and_keep_unlisted_commands_at_the_end() {
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = layout("MODEL", "MODIFY", &specs).unwrap();
        let grouped = grouped_commands("MODEL", "MODIFY", &commands);
        assert_eq!(grouped.iter().filter_map(|(h, _)| *h).collect::<Vec<_>>(), ["Edges", "Faces", "Bodies", "Specialise"]);
        assert_eq!(grouped.len(), commands.len());
        assert_eq!(
            grouped.iter().map(|(_, c)| c.id).collect::<Vec<_>>(),
            [
                "solid.fillet",
                "solid.chamfer",
                "solid.vertex_chamfer",
                "solid.press_pull",
                "solid.draft",
                "solid.offset_face",
                "solid.transform_face",
                "solid.replace_face",
                "solid.split_face",
                "face.delete",
                "solid.shell",
                "solid.combine",
                "solid.finger_joint",
                "solid.split_body",
                "solid.parting_draft",
                "solid.scale",
                "solid.remove",
                "sheet.convert",
                "solid.dogbone",
                "solid.tab_slot",
                "timeline.delete",
            ]
        );
        let plain = grouped_commands("SURFACE", "CREATE", &commands);
        assert!(plain.iter().all(|(h, _)| h.is_none()));
        assert_eq!(plain.iter().map(|(_, c)| c.id).collect::<Vec<_>>(), commands.iter().map(|c| c.id).collect::<Vec<_>>());
    }

    /// The Joints section's buttons stay as they were when Constrain joined it (#6061): Constrain
    /// is in the section's menu, after the four promoted commands, so no one's default ribbon changes.
    #[test]
    fn constrain_joins_the_joints_menu_without_changing_its_buttons() {
        let specs = solidcraft_engine_app::command_specs();
        let (commands, count) = layout("ASSEMBLE", "JOINTS", &specs).unwrap();
        let ids: Vec<&str> = commands.iter().map(|c| c.id).collect();
        assert_eq!(ids.get(..count), Some(&["joint.create", "joint.as_built", "joint.origin", "joint.rigid_group"][..]), "{ids:?}");
        assert!(ids.iter().skip(count).any(|id| *id == "assembly.constraint.create"), "{ids:?}");
    }

    #[test]
    fn promoted_long_labels_have_compact_ribbon_names() {
        let specs = solidcraft_engine_app::command_specs();
        let english: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/locales/en.json"))).unwrap();
        for section in SECTIONS {
            let (commands, count) = layout(section.tab, section.panel, &specs).unwrap();
            for command in commands.iter().take(count) {
                // Gallery cells are icon-only; they retain full names in their tooltips.
                if section.tab == "SKETCH" && section.panel == "CONSTRAIN" && CONSTRAINT_GALLERY.contains(&command.id) {
                    continue;
                }
                if command.label.chars().count() > 12 || command.label.split_whitespace().any(|word| word.chars().count() > 9) {
                    assert!(RIBBON_LABELS.iter().any(|(id, _)| *id == command.id), "missing compact label for {}", command.id);
                }
            }
        }
        for (id, label) in RIBBON_LABELS {
            assert!(solidcraft_engine_app::find_command(id).is_some(), "unknown command {id}");
            assert!(label.chars().count() <= 13, "{id}: {label}");
            assert!(english.values().any(|value| value == label), "untranslated ribbon label {label}");
        }
        assert_eq!(ribbon_button_label(solidcraft_engine_app::find_command("sketch.create").unwrap()), "New Sketch");
        assert_eq!(solidcraft_engine_app::find_command("sketch.create").unwrap().label, "Create Sketch");
        let construction = crate::sketch_families::family("sketch.construction_line").unwrap();
        assert_eq!(ribbon_family_label(construction), "X-Lines");
        assert_eq!(construction.label, "Construction Line");
    }

    #[test]
    fn surface_loft_has_compact_ribbon_label() {
        let command = solidcraft_engine_app::find_command("surface.loft").unwrap();
        assert_eq!(ribbon_button_label(command), "Loft");
        assert_eq!(command.label, "Surface Loft");
    }

    /// Make Group sits in Sketch › Modify and in Sketch › Constrain (#4069).
    #[test]
    fn make_group_is_in_sketch_modify_and_constrain() {
        let specs = solidcraft_engine_app::command_specs();
        for panel in ["MODIFY", "CONSTRAIN"] {
            let (commands, _) = layout("SKETCH", panel, &specs).unwrap();
            assert!(commands.iter().any(|c| c.id == "sketch.group.make"), "SKETCH/{panel}");
        }
    }

    #[test]
    fn small_icon_grids_fit_their_cells_and_name_known_commands_once() {
        for g in GRIDS {
            assert!(SECTIONS.iter().any(|s| s.tab == g.tab && s.panel == g.panel), "{}/{}", g.tab, g.panel);
            let cells = solidcraft_ui_kit::ribbon::SMALL_ICON_ROWS * GRID_COLUMNS;
            assert!(g.ids.len() <= cells, "{}/{} has {} cells", g.tab, g.panel, g.ids.len());
            let unique: std::collections::BTreeSet<_> = g.ids.iter().collect();
            assert_eq!(unique.len(), g.ids.len());
            for id in g.ids {
                assert!(solidcraft_engine_app::find_command(id).is_some(), "unknown grid id {id}");
            }
        }
        // The small-icon grid keeps the gallery's commands first, in its order.
        assert!(grid("SKETCH", "CONSTRAIN", true).starts_with(CONSTRAINT_GALLERY));
    }

    #[test]
    fn every_placed_command_is_reachable_and_every_layout_id_exists() {
        let specs = solidcraft_engine_app::command_specs();
        let lists: Vec<_> = SECTIONS.iter().map(|s| (s, layout(s.tab, s.panel, &specs).unwrap())).collect();
        // Agent-only commands keep their placement but no ribbon place (`agent_only_commands_are_on_no_ribbon_panel`).
        for c in specs.iter().filter(|c| !c.tab.is_empty() && !c.tab.starts_with("RENDER") && !AGENT_ONLY.contains(&c.id)) {
            assert!(lists.iter().any(|(_, (cmds, _))| cmds.iter().any(|x| x.id == c.id)), "lost toolbar command {} ({}/{})", c.id, c.tab, c.panel);
        }
        for (s, (cmds, n)) in lists {
            assert!(
                n <= 4 || (s.tab == "SKETCH" && ((s.panel == "CONSTRAIN" && n == 7) || (s.panel == "CREATE" && n == 5))),
                "{}/{} promotes {n} commands",
                s.tab,
                s.panel
            );
            for id in s.ids {
                assert!(specs.iter().any(|c| c.id == *id), "unknown layout id {id}");
            }
            let unique: std::collections::BTreeSet<_> = cmds.iter().map(|c| c.id).collect();
            assert_eq!(unique.len(), cmds.len());
        }
    }

    #[test]
    fn model_defaults_and_shared_commands_follow_the_map() {
        let specs = solidcraft_engine_app::command_specs();
        for (panel, expected) in [
            ("SKETCH", vec!["sketch.create"]),
            ("CREATE", vec!["solid.extrude", "solid.revolve", "solid.hole"]),
            ("MODIFY", vec!["solid.fillet", "solid.chamfer", "solid.shell", "solid.press_pull"]),
            ("ARRANGE", vec!["solid.move", "solid.mirror", "solid.pattern.rectangular"]),
            ("CONSTRUCT", vec!["construct.plane", "construct.axis", "construct.point"]),
        ] {
            let (cmds, n) = layout("MODEL", panel, &specs).unwrap();
            assert_eq!(cmds.iter().take(n).map(|c| c.id).collect::<Vec<_>>(), expected);
        }
        for (tab, panel, id) in [
            ("MODEL", "CREATE", "plastic.boss"),
            ("INSERT", "FILES", "component.insert_design"),
            ("ASSEMBLE", "COMPONENTS", "component.insert_design"),
            ("SHEET METAL", "CREATE", "sheet.convert"),
            ("SHEET METAL", "SKETCH", "sketch.create"),
            ("SURFACE", "SKETCH", "sketch.create"),
            ("MODEL", "SKETCH", "sketch.create3d"),
            ("SKETCH", "REFERENCE", "canvas.insert"),
            ("MODEL", "MODIFY", "solid.split_body"),
            ("SURFACE", "EDIT", "solid.split_body"),
        ] {
            assert!(layout(tab, panel, &specs).unwrap().0.iter().any(|c| c.id == id));
        }
    }

    /// The ribbon redesign (#2176) removed the MESH and UTILITIES tabs. A command that still
    /// declares one is advertised at a place the ribbon cannot show, because the generated command
    /// inventory prints the placement a spec declares (#133).
    #[test]
    fn no_command_is_advertised_at_a_tab_the_ribbon_removed() {
        for c in solidcraft_engine_app::command_specs() {
            assert!(!matches!(c.tab, "MESH" | "UTILITIES"), "{} declares the removed {} tab", c.id, c.tab);
        }
        let spec = solidcraft_engine_app::find_command("file.save_mesh").expect("file.save_mesh is registered");
        assert_eq!((spec.tab, spec.panel), ("INSERT", "FILES"), "Save As Mesh declares the panel that shows it");
        assert_eq!(destination(spec), Some(("INSERT", "FILES")));
    }

    /// Without a body picked, the active body is the last one the active component owns, whatever
    /// the other components hold after it.
    #[test]
    fn without_a_selection_the_active_body_is_the_active_components_last() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"body_name":"Top1", "operation":"new", "length":10, "width":10, "height":10})).unwrap();
        let sub = h.app.run("component.create", json!({"name":"Sub"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":sub})).unwrap();
        h.app.run("solid.box", json!({"body_name":"Sub1", "operation":"new", "length":5, "width":5, "height":5})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("solid.box", json!({"body_name":"Top2", "operation":"new", "length":4, "width":4, "height":4})).unwrap();
        h.app.run("component.activate", json!({"component":sub})).unwrap();
        h.app.run("solid.box", json!({"body_name":"Sub2", "operation":"new", "length":3, "width":3, "height":3})).unwrap();
        h.app.run("select.set", json!({"items":[]})).unwrap();
        let active = |h: &crate::scenario::Harness| active_body(&h.app, &h.app.session.model.state()).map(str::to_owned);
        assert_eq!(active(&h).as_deref(), Some("Sub2"));
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("select.set", json!({"items":[]})).unwrap();
        assert_eq!(active(&h).as_deref(), Some("Top2"), "the top level's last body, not a later one in Sub");
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Sub1"}]})).unwrap();
        assert_eq!(active(&h).as_deref(), Some("Sub1"), "a picked body wins");
    }

    #[test]
    fn contextual_tabs_follow_the_active_body_and_allow_other_tabs() {
        let mut h = crate::scenario::Harness::new();
        let mut fresh = TABS.to_vec();
        fresh.extend(["SHEET METAL", "WELDMENTS"]);
        assert_eq!(visible_tabs(&h.app), fresh, "SHEET METAL and WELDMENTS are reachable before any sheet body or member exists");
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        assert_eq!(h.app.ui.tab, "SKETCH");
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"name":"Sheet", "body_name":"Sheet"})).unwrap();
        assert_eq!(h.app.ui.tab, "SHEET METAL");
        assert!(visible_tabs(&h.app).contains(&"SHEET METAL"));
        let path = h.dir.join("sheet.solidcraft");
        h.app.run("file.save", json!({"path":path})).unwrap();
        h.app.ui.tab = "INSPECT".into();
        h.app.run("doc.open", json!({"path":path})).unwrap();
        assert_eq!(h.app.ui.tab, "SHEET METAL", "opening a document re-enters its sheet context");

        h.app.ui.tab = "INSPECT".into();
        sync_context(&mut h.app);
        assert_eq!(h.app.ui.tab, "INSPECT");
        h.app.run("solid.box", json!({"body_name":"Solid", "operation":"new", "length":10, "width":10, "height":10})).unwrap();
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Solid"}]})).unwrap();
        sync_context(&mut h.app);
        assert!(visible_tabs(&h.app).contains(&"SHEET METAL"), "the tab stays reachable off a sheet body by default");
        assert!(sheet_body(&h.app).is_none());
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Sheet"}]})).unwrap();
        sync_context(&mut h.app);
        assert_eq!(h.app.ui.tab, "SHEET METAL");
    }

    /// Rotate Member sits in Weldments' MODIFY panel, after CREATE, as a button of its own.
    #[test]
    fn weldments_modify_panel_lists_rotate_member() {
        let specs = solidcraft_engine_app::command_specs();
        let (modify, n) = layout("WELDMENTS", "MODIFY", &specs).unwrap();
        assert_eq!(modify.iter().take(n).map(|c| c.id).collect::<Vec<_>>(), ["frame.rotate_member"]);
        let at = |p: &str| panels("WELDMENTS").iter().position(|q| *q == p);
        assert_eq!(at("MODIFY"), at("CREATE").map(|i| i + 1));
    }

    /// Weldments is there in a fresh document (a frame starts from a sketch of its lines), holds
    /// Frame Member, and selects itself while a member is the active body, as Sheet Metal does for
    /// a sheet body, but keeps the ordinary tab look.
    #[test]
    fn weldments_tab_holds_frame_member_and_follows_a_member_body() {
        let specs = solidcraft_engine_app::command_specs();
        assert_eq!(panels("WELDMENTS"), ["SKETCH", "CREATE", "MODIFY", "CONFIGURE"]);
        let (create, n) = layout("WELDMENTS", "CREATE", &specs).unwrap();
        assert_eq!(create.iter().take(n).map(|c| c.id).collect::<Vec<_>>(), ["frame.member", "weld.create", "frame.end_cap", "frame.plate"]);
        assert!(!panel_ids("MODEL", &specs).contains(&"frame.member"), "Frame Member's home is Weldments");

        let mut h = crate::scenario::Harness::new();
        h.step(&json!({"click":{"handle":"tab:WELDMENTS"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "WELDMENTS");
        for id in ["sketch.create", "frame.member", "weld.create", "frame.end_cap", "frame.plate", "parameters.change"] {
            assert!(crate::scenario::handle_at(&format!("button:{id}")).is_some(), "{id} is a button on the Weldments tab");
        }
        h.step(&json!({"click":{"handle":"button:frame.member"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Frame(_))));
        assert_eq!(h.app.ui.tab, "WELDMENTS", "Frame Member opens from the tab without leaving it");
        h.step(&json!({"key":"Escape"})).unwrap();

        h.app.run("sketch.create", json!({"plane":"XZ", "name":"Frame"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[600,400]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.box", json!({"body_name":"Plate", "operation":"new", "length":100, "width":100, "height":10})).unwrap();
        assert!(frame_body(&h.app).is_none(), "a plain solid is not a member");
        h.app.ui.tab = "INSPECT".into();
        let tube = json!({"kind":"rect_tube", "width":40, "height":40, "wall":3});
        h.app.run("frame.member", json!({"sketch":"Frame", "profile":tube, "body_name":"Rail"})).unwrap();
        assert_eq!(frame_body(&h.app).as_deref(), Some("Rail (4)"));
        assert_eq!(h.app.ui.tab, "WELDMENTS", "a new member selects the tab");
        assert!(!crate::toolbar::contextual_tab(&h.app, "WELDMENTS"), "selected on a member, it keeps the ordinary tab look");

        h.app.run("select.set", json!({"items":[{"type":"body","name":"Plate"}]})).unwrap();
        sync_context(&mut h.app);
        assert!(frame_body(&h.app).is_none());
        assert!(visible_tabs(&h.app).contains(&"WELDMENTS"), "the tab stays reachable off a member");
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Rail (2)"}]})).unwrap();
        sync_context(&mut h.app);
        assert_eq!(h.app.ui.tab, "WELDMENTS");
    }

    /// Joint Plate follows Gusset in Weldments › Create, and a joint plate, like a gusset, selects
    /// the Weldments tab and shows its own icon in the timeline (#21885).
    #[test]
    fn joint_plate_follows_gusset_and_its_plate_selects_weldments() {
        let specs = solidcraft_engine::command_specs();
        let (create, promoted) = layout("WELDMENTS", "CREATE", &specs).unwrap();
        let ids: Vec<_> = create.iter().map(|c| c.id).collect();
        assert_eq!(&ids[ids.len() - 2..], ["frame.gusset", "frame.joint_plate"], "Joint Plate follows Gusset");
        assert!(!ids[..promoted.min(ids.len())].contains(&"frame.joint_plate"), "Joint Plate isn't promoted");
        assert_eq!(specs.iter().find(|c| c.id == "frame.joint_plate").map(|c| c.icon), Some("joint_plate"));

        // The K joint of the engine's joint plate tests: a chord and two braces meeting at the origin.
        let mut h = crate::scenario::Harness::new();
        let mut members = Vec::new();
        for (sketch, lines) in [("Chord", vec![[[-500, 0], [500, 0]]]), ("Braces", vec![[[0, 0], [300, 300]], [[0, 0], [-300, 300]]])] {
            h.app.run("sketch.create", json!({"plane":"XY", "name":sketch})).unwrap();
            for points in lines {
                h.app.run("sketch.line", json!({ "points": points })).unwrap();
            }
            h.app.run("sketch.finish", json!({})).unwrap();
            let r = h.app.run("frame.member", json!({"sketch":sketch, "profile":{"size":"SHS 100x100x5"}, "corner":"auto"})).unwrap();
            members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
        }
        let index = {
            use solidcraft_engine::geom::PlaneGeom as _;
            let st = h.app.session.model.state();
            let chord = st.body(&members[0]).unwrap();
            (0..chord.body.face_count())
                .find(|i| chord.body.planar_face(*i).is_some_and(|pl| pl.normal().z > 0.999 && (pl.origin.z - 50.0).abs() < 1e-6))
                .unwrap()
        };
        let face = json!({"body": members[0], "index": index, "face": [-400, 0, 50]});
        let joint = json!({"face": face, "members": members.iter().map(|b| json!({ "body": b })).collect::<Vec<_>>()});
        let r = h.app.run("frame.joint_plate", json!({"joints": [joint], "reach": 260, "thickness": 10})).unwrap();
        let feature = h.app.session.doc.feature(r["feature"].as_u64().unwrap()).unwrap();
        assert_eq!(crate::timeline::icon_of(&feature.kind), "joint_plate");

        h.app.run("select.set", json!({"items":[{"type":"body","name":members[0]}]})).unwrap();
        sync_context(&mut h.app);
        h.app.ui.tab = "INSPECT".into();
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Joint plate"}]})).unwrap();
        sync_context(&mut h.app);
        assert_eq!(frame_body(&h.app).as_deref(), Some("Joint plate"));
        assert_eq!(h.app.ui.tab, "WELDMENTS", "a joint plate selects the Weldments tab");
    }

    /// Tabs show until the person hides them, from the same menu and Settings, down
    /// to no tab at all; the plus stays, so they can come back (#5717).
    #[test]
    fn standard_tabs_show_until_hidden_and_every_tab_can_be_hidden() {
        let mut h = crate::scenario::Harness::new();
        h.frames(2);
        assert!(h.app.preferences.hidden_toolbar_tabs.is_empty());
        assert_eq!(h.app.ui.tab, "MODEL");

        // Hide the selected tab from its own menu: it leaves the row and the next tab is selected.
        h.step(&json!({"click":{"handle":"tab:MODEL"},"button":"right"})).unwrap();
        h.call("ui.menuPick", json!({"item":"Model"}));
        h.frames(2);
        assert_eq!(h.app.preferences.hidden_toolbar_tabs, ["MODEL"]);
        assert!(crate::scenario::handle_at("tab:MODEL").is_none());
        assert_eq!(h.app.ui.tab, "SURFACE", "the first tab still shown is selected");

        // Settings › Layout lists the standard tabs too.
        h.call("ui.prefs", json!({"open":"Layout"}));
        crate::prefs::reveal_preference(&mut h, "prefs:toolbar_tab:MODEL");
        h.step(&json!({"click":{"handle":"prefs:toolbar_tab:MODEL"}})).unwrap();
        assert!(h.app.preferences.hidden_toolbar_tabs.is_empty());
        crate::prefs::reveal_preference(&mut h, "prefs:toolbar_tab:VIEW");
        h.step(&json!({"click":{"handle":"prefs:toolbar_tab:VIEW"}})).unwrap();
        assert_eq!(h.app.preferences.hidden_toolbar_tabs, ["VIEW"]);
        h.call("ui.prefs", json!({"button":"defaults"}));
        assert!(h.app.preferences.hidden_toolbar_tabs.is_empty(), "the Interface page's defaults show every standard tab");
        h.call("ui.prefs", json!({"button":"ok"}));

        // The control channel checks the list, and it is kept with the preferences.
        assert!(h.call("ui.prefs", json!({"hidden_toolbar_tabs": ["SKETCH"]}))["error"].is_string(), "only choosable tabs");
        assert!(h.call("ui.prefs", json!({"hidden_toolbar_tabs": ["VIEW", "VIEW"]}))["error"].is_string(), "each once");
        assert!(h.call("ui.prefs", json!({"hidden_toolbar_tabs": choosable_tabs().collect::<Vec<_>>()}))["error"].is_null());
        let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        other.load_prefs(&h.app.prefs());
        assert!(visible_tabs(&other).is_empty());

        // Every tab hidden: only the plus is left in the row, the ribbon says how to bring the
        // tabs back, and the menu has no tab to customise.
        h.frames(2);
        assert!(visible_tabs(&h.app).is_empty());
        assert_eq!(h.app.ui.tab, "");
        assert!(choosable_tabs().all(|tab| crate::scenario::handle_at(&format!("tab:{tab}")).is_none()));
        assert!(crate::scenario::handle_at("ribbon:tabs_hidden").is_some());
        let items = crate::toolbar_custom::toolbar_items(&h.app);
        assert!(!items.iter().any(|i| matches!(i.id.as_str(), "ui.toolbarCustomize" | "ui.toolbarReset")));
        // A sketch still brings its tab, and finishing it leaves the row empty again.
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(2);
        assert_eq!(visible_tabs(&h.app), ["SKETCH"]);
        assert_eq!(h.app.ui.tab, "SKETCH");
        h.app.finish_sketch();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "");
        // The plus brings a tab back.
        h.step(&json!({"click":{"handle":"ribbon:add_tab"}})).unwrap();
        h.call("ui.menuPick", json!({"item":"Inspect"}));
        h.frames(2);
        assert_eq!(visible_tabs(&h.app), ["INSPECT"]);
        assert_eq!(h.app.ui.tab, "INSPECT");
        assert!(crate::scenario::handle_at("ribbon:tabs_hidden").is_none());
        // A hidden tab's commands are still found by command search, and start from there.
        let found = crate::shortcut_box::search(&h.app, "Change Parameters");
        assert_eq!(found.first().map(|row| row.0), Some("parameters.change"), "Parameters is on the hidden Model and Manage tabs");
        h.step(&json!({"start":"parameters.change"})).unwrap();
        assert!(h.app.params.is_some());
        assert_eq!(h.app.ui.tab, "INSPECT", "its tabs stay hidden");
        h.call("ui.prefs", json!({"hidden_toolbar_tabs": []}));
    }

    /// Inspect on the ribbon (#20662) opens a window with the design's summary; it used to run
    /// `document.inspect` for nobody to see.
    #[test]
    fn the_inspect_button_opens_a_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.ui.tab = "INSPECT".into();
        h.frames(3);
        let at = crate::scenario::handle_at("toolbar:document.inspect").expect("Inspect is on the ribbon");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        let windows = h.call("ui.inspect", json!({}))["result"]["windows"].clone();
        assert!(windows.as_array().is_some_and(|w| w.iter().any(|x| x == "document.inspect")), "{windows}");
    }

    #[test]
    fn specialty_tabs_show_by_default_and_stay_hidden_for_features() {
        let mut h = crate::scenario::Harness::new();
        h.frames(2);
        assert_eq!(visible_tabs(&h.app), choosable_tabs().collect::<Vec<_>>());
        h.step(&json!({"click":{"handle":"ribbon:add_tab"}})).unwrap();
        let rows: Vec<_> = crate::toolbar_custom::toolbar_items(&h.app).into_iter().filter(|i| i.id == "ui.toolbarTab").collect();
        assert_eq!(
            rows.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Model", "Surface", "Assemble", "Insert", "Inspect", "Annotate", "Manage", "View", "Sheet Metal", "Weldments"]
        );
        assert!(rows.iter().all(|i| i.shortcut == "current"), "all existing tabs stay on by default");
        h.step(&json!({"click":{"handle":"ribbon:add_tab"}})).unwrap();
        assert!(h.app.viewport.context_menu.is_none(), "a second click closes the menu");
        h.step(&json!({"key":"S"})).unwrap();
        assert!(h.app.ui.palette_open, "the plus leaves single-key shortcuts available");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"ribbon:add_tab"}})).unwrap();
        h.call("ui.menuPick", json!({"item":"Sheet Metal"}));
        h.frames(2);
        assert_eq!(h.app.preferences.hidden_toolbar_tabs, ["SHEET METAL"]);
        assert!(crate::scenario::handle_at("tab:SHEET METAL").is_none());
        assert!(visible_tabs(&h.app).contains(&"WELDMENTS"));
        let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        other.load_prefs(&h.app.prefs());
        assert!(!visible_tabs(&other).contains(&"SHEET METAL"));

        h.app.run("sketch.create", json!({"plane":"XY", "name":"Tab path"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"name":"Sheet", "body_name":"Sheet"})).unwrap();
        sync_context(&mut h.app);
        h.frames(2);
        assert_eq!(h.app.ui.tab, "MODEL", "a sheet context cannot select its hidden tab");
        assert!(!visible_tabs(&h.app).contains(&"SHEET METAL"));
        assert!(crate::scenario::handle_at("tab:SHEET METAL").is_none());
        assert_eq!(h.app.preferences.hidden_toolbar_tabs, ["SHEET METAL"], "features do not change the saved choice");
        let path = h.dir.join("hidden-sheet.solidcraft");
        h.app.run("file.save", json!({"path":path})).unwrap();
        other.run("doc.open", json!({"path":path})).unwrap();
        assert!(!visible_tabs(&other).contains(&"SHEET METAL"), "opening a sheet design respects the saved hiding choice");
        sync_context(&mut other);
        assert_eq!(other.ui.tab, "MODEL");
        h.app.run("edit.undo", json!({})).unwrap();
        sync_context(&mut h.app);
        assert!(!visible_tabs(&h.app).contains(&"SHEET METAL"));

        h.call("ui.prefs", json!({"hidden_toolbar_tabs": ["SHEET METAL", "WELDMENTS"]}));
        h.app.run("frame.member", json!({"sketch":"Tab path", "profile":{"kind":"rect_tube","width":10,"height":10,"wall":1}})).unwrap();
        sync_context(&mut h.app);
        h.frames(2);
        assert_eq!(h.app.ui.tab, "MODEL", "a frame context cannot select its hidden tab");
        assert!(!visible_tabs(&h.app).contains(&"WELDMENTS"));
        assert!(crate::scenario::handle_at("tab:WELDMENTS").is_none());
        h.app.run("file.save", json!({"path":path})).unwrap();
        set_tab_shown(&mut other, "WELDMENTS", false);
        other.run("doc.open", json!({"path":path})).unwrap();
        assert!(!visible_tabs(&other).contains(&"WELDMENTS"), "opening a frame design respects the saved hiding choice");
        sync_context(&mut other);
        assert_eq!(other.ui.tab, "MODEL");
        h.call("ui.prefs", json!({"hidden_toolbar_tabs":choosable_tabs().collect::<Vec<_>>()}));
        h.frames(2);
        assert!(visible_tabs(&h.app).is_empty(), "a design with a frame member can still hide every tab");
        assert_eq!(h.app.ui.tab, "");
        h.app.run("edit.undo", json!({})).unwrap();
        sync_context(&mut h.app);
        assert!(!visible_tabs(&h.app).contains(&"WELDMENTS"));

        // The Sketch visibility setting still works when every other tab is hidden.
        h.call("ui.prefs", json!({"hidden_toolbar_tabs":choosable_tabs().collect::<Vec<_>>(), "sketch_tab_always":true}));
        h.frames(2);
        assert_eq!(visible_tabs(&h.app), ["SKETCH"]);
        assert_eq!(h.app.ui.tab, "SKETCH");

        h.call("ui.prefs", json!({"open":"Layout"}));
        h.call("ui.prefs", json!({"button":"defaults"}));
        h.call("ui.prefs", json!({"button":"ok"}));
        assert!(h.app.preferences.hidden_toolbar_tabs.is_empty());
        assert_eq!(visible_tabs(&h.app), choosable_tabs().collect::<Vec<_>>(), "defaults restore Sheet Metal and Weldments too");
    }

    /// Parameters and Configurations are on the design tabs they were on before the redesign, and a
    /// fresh document reaches Sheet Metal (to flange a sketch or convert a solid) by its tab.
    #[test]
    fn parameters_and_configurations_are_on_model_and_sheet_metal_and_the_sheet_tab_opens_fresh() {
        let specs = solidcraft_engine_app::command_specs();
        for tab in ["MODEL", "SHEET METAL", "SKETCH", "MANAGE"] {
            let ids = panel_ids(tab, &specs);
            assert!(ids.contains(&"parameters.change"), "{tab}: Parameters");
            assert!(ids.contains(&"config.table"), "{tab}: Configurations");
        }
        for tab in ["MODEL", "SHEET METAL", "SKETCH"] {
            let (commands, n) = layout(tab, "CONFIGURE", &specs).unwrap();
            assert_eq!(commands.iter().take(n).map(|c| c.id).collect::<Vec<_>>(), ["parameters.change", "config.table"]);
        }
        let mut h = crate::scenario::Harness::new();
        assert!(sheet_body(&h.app).is_none());
        h.frames(2);
        h.step(&json!({"click":{"handle":"tab:SHEET METAL"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SHEET METAL");
        let specs = solidcraft_engine_app::command_specs();
        let (create, _) = layout("SHEET METAL", "CREATE", &specs).unwrap();
        assert!(create.iter().any(|c| c.id == "sheet.convert"), "Convert to Sheet Metal is in the Sheet Metal tab's Create panel");
        for id in ["sheet.flange", "parameters.change", "config.table"] {
            assert!(crate::scenario::handle_at(&format!("button:{id}")).is_some(), "{id} is a button on the fresh Sheet Metal tab");
        }
        h.step(&json!({"click":{"handle":"button:parameters.change"}})).unwrap();
        assert!(h.app.params.is_some(), "Parameters opens from the Sheet Metal tab");
        assert_eq!(h.app.ui.tab, "SHEET METAL", "and the tab stays");
        h.step(&json!({"click":{"handle":"params:close"}})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SKETCH");
        for id in ["parameters.change", "config.table"] {
            assert!(crate::scenario::handle_at(&format!("button:{id}")).is_some(), "{id} is a button on the Sketch tab");
        }
        h.app.finish_sketch();
        h.step(&json!({"click":{"handle":"tab:MODEL"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"button:config.table"}})).unwrap();
        assert!(matches!(
            h.app.dialog.as_ref().map(|d| &d.kind),
            Some(crate::dialogs::Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. }))
        ));
        assert_eq!(h.app.ui.tab, "MODEL", "Configurations opens from the Model tab without leaving it");
    }

    fn panel_ids(tab: &str, specs: &[&CommandSpec]) -> Vec<&'static str> {
        SECTIONS.iter().filter(|s| s.tab == tab).flat_map(|s| layout(tab, s.panel, specs).unwrap().0).map(|c| c.id).collect()
    }

    #[test]
    fn starts_palette_and_control_use_the_new_destinations() {
        let mut h = crate::scenario::Harness::new();
        // Parameters is also on MODEL, so a start from there stays put; from SURFACE it goes home.
        h.app.ui.tab = "SURFACE".into();
        h.frames(2);
        for (id, tab) in [("parameters.change", "MANAGE"), ("solid.box", "MODEL"), ("surface.patch", "SURFACE")] {
            h.step(&json!({"start":id})).unwrap();
            assert_eq!(h.app.ui.tab, tab, "{id}");
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        h.step(&json!({"key":"S"})).unwrap();
        h.step(&json!({"text":"Change Parameters"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.ui.tab, "MANAGE");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.app.start("parameters.change");
        assert_eq!(h.app.ui.tab, "MANAGE");
        h.frames(2);
        for tab in TABS {
            assert!(crate::scenario::handle_at(&format!("tab:{tab}")).is_some(), "{tab}");
        }
    }

    #[test]
    fn parameters_and_configurations_open_separately() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = layout("MANAGE", "CONFIGURATIONS", &specs).unwrap();
        assert!(commands.iter().any(|c| c.id == "config.configure"));
        h.step(&json!({"click":{"handle":"tab:MANAGE"}})).unwrap();
        h.step(&json!({"click":{"handle":"button:parameters.change"}})).unwrap();
        assert!(h.app.params.is_some(), "the ordinary Parameters button opens the editor");
        assert!(h.app.dialog.is_none());
        assert!(crate::scenario::handle_at("params:view:named").is_some());
        assert!(crate::scenario::handle_at("params:view:dimensions").is_some());
        // Exercise the inline draft row through the public add prompt and Enter.
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        let parameters = h.app.params.as_mut().unwrap();
        parameters.new_name = "width".into();
        parameters.new_expr = "25 mm".into();
        h.frames(3);
        h.step(&json!({"key":"Enter"})).unwrap();
        let values = h.app.session.execute("parameters.list", &json!({})).unwrap();
        assert!(values["parameters"].as_array().unwrap().iter().any(|p| p["name"] == "width" && p["value"] == 25.0));
        h.step(&json!({"click":{"handle":"params:close"}})).unwrap();
        assert!(h.app.params.is_none());
        h.step(&json!({"click":{"handle":"button:config.table"}})).unwrap();
        assert!(h.app.params.is_none());
        assert!(matches!(
            h.app.dialog.as_ref().map(|d| &d.kind),
            Some(crate::dialogs::Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. }))
        ));
        assert!(h.widget("Add column").is_some());
        assert!(h.widget("Add configuration").is_some());
    }

    #[test]
    fn reference_and_surface_edit_command_metadata_matches_the_ribbon() {
        for (tab, panel, commands) in [
            (
                "SKETCH",
                "REFERENCE",
                &[
                    "sketch.project",
                    "sketch.intersect",
                    "sketch.include_3d",
                    "sketch.project_to_surface",
                    "sketch.intersection_curve",
                    "sketch.spun_profile",
                    "sketch.isoparametric_curve",
                    "sketch.fit_curves_to_section",
                ][..],
            ),
            ("SURFACE", "EDIT", &["surface.trim", "surface.untrim", "surface.extend", "surface.stitch"][..]),
        ] {
            for id in commands {
                let command = solidcraft_engine_app::find_command(id).unwrap();
                assert_eq!(destination(command), Some((tab, panel)), "{id}");
                assert_eq!((command.tab, command.panel), (tab, panel), "{id}");
            }
        }
    }

    /// Weld graphics are available beside the frame members they describe.
    #[test]
    fn weld_create_is_next_to_frame_member_in_the_create_section() {
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = layout("WELDMENTS", "CREATE", &specs).unwrap();
        assert_eq!(commands.iter().take(2).map(|c| c.id).collect::<Vec<_>>(), ["frame.member", "weld.create"]);
    }

    /// Shared assembly, sheet and plastic commands remain reachable in their ribbon sections.
    #[test]
    fn ribbon_sections_keep_shared_commands_reachable() {
        let specs = solidcraft_engine_app::command_specs();
        let ids = |tab, panel| layout(tab, panel, &specs).unwrap().0.iter().map(|c| c.id).collect::<Vec<_>>();
        let joints = ids("ASSEMBLE", "JOINTS");
        assert_eq!(joints.first().copied(), Some("joint.create"));
        assert!(ids("ASSEMBLE", "MOTION").contains(&"joint.drive"));
        assert!(ids("ASSEMBLE", "COMPONENTS").contains(&"component.create"));
        let sheet = ids("SHEET METAL", "CREATE");
        assert_eq!(sheet.first().copied(), Some("sheet.flange"));
        assert!(ids("MODEL", "CREATE").contains(&"solid.extrude"));
        assert!(ids("SHEET METAL", "FLAT").contains(&"sheet.flat_pattern"));
        assert!(ids("SHEET METAL", "FLAT").contains(&"sheet.unfold"));
        assert!(ids("MANAGE", "RULES").contains(&"plastic.manage_rules"));
        let create = ids("MODEL", "CREATE");
        assert!(create.contains(&"plastic.boss") && create.contains(&"solid.rib") && create.contains(&"plastic.lip"));
        // Cell Grid cuts a sketch's area into a part, as Hole does: it comes right after Hole.
        let hole = create.iter().position(|id| *id == "solid.hole");
        assert_eq!(hole.and_then(|i| create.get(i + 1)).copied(), Some("solid.cell_grid"), "{create:?}");
        assert!(ids("MODEL", "MODIFY").contains(&"solid.shell"));
        assert_eq!(panels("MANAGE"), ["PARAMETERS", "CONFIGURATIONS", "MATERIALS", "RULES", "DESIGN"]);
        // The former sketch/solid INSPECT panels now share a global INSPECT tab.
        for (panel, commands) in [
            ("CHECK", vec!["inspect.interference", "inspect.draft", "inspect.accessibility"]),
            ("MEASURE", vec!["inspect.center_of_mass"]),
            (
                "SURFACE QUALITY",
                vec![
                    "inspect.zebra",
                    "inspect.curvature_map",
                    "inspect.environment_map",
                    "inspect.minimum_radius",
                    "inspect.isocurve",
                    "inspect.curvature_comb",
                ],
            ),
        ] {
            let actual = ids("INSPECT", panel);
            for id in commands {
                assert!(actual.contains(&id), "{panel}: {id}");
            }
        }
    }

    /// #1240: a saved part reaches an assembly from the ASSEMBLE panel (and the File menu) as a
    /// linked component, and a STEP file picked there is inserted as Insert STEP would.
    #[test]
    fn insert_design_is_on_the_assemble_panel_and_inserts_a_saved_part() {
        use serde_json::json;
        let specs = solidcraft_engine_app::command_specs();
        assert!(layout("ASSEMBLE", "COMPONENTS", &specs).unwrap().0.iter().any(|c| c.id == "component.insert_design"));
        let mut h = crate::scenario::Harness::new();
        let part = h.dir.join("part1.solidcraft");
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("file.save", &json!({"path": part})).unwrap();
        s.execute("file.export", &json!({"path": h.dir.join("part2.step")})).unwrap();
        h.step(&json!({"choose_file": "part1.solidcraft"})).unwrap();
        h.step(&json!({"start": "component.insert_design"})).unwrap();
        // The picked design waits in Insert Design's options panel; OK inserts it.
        for _ in 0..600 {
            if h.app.dialog.is_some() {
                break;
            }
            h.frames(1);
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        // The file pick and the insert finish on later frames; wait for them like the STEP case below
        // instead of assuming three frames is enough on a loaded machine.
        for _ in 0..600 {
            if h.app.session.world_state().unwrap().bodies.len() == 1 {
                break;
            }
            h.frames(1);
        }
        let links = h.app.session.execute("component.links", &json!({})).unwrap();
        assert_eq!(links["links"][0]["name"], "part1", "{links}");
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
        h.step(&json!({"choose_file": "part2.step"})).unwrap();
        h.step(&json!({"start": "component.insert_design"})).unwrap();
        // A STEP file asks its import options first (`import_options`): the defaults. The window
        // opens once the load reaches it, which can take more than a frame or two on a loaded
        // machine.
        for _ in 0..600 {
            if crate::scenario::handle_at("import_options:ok").is_some() {
                break;
            }
            h.frames(1);
        }
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        for _ in 0..600 {
            if h.app.session.world_state().unwrap().bodies.len() == 2 {
                break;
            }
            h.frames(1);
        }
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2, "the STEP file's body is inserted");
    }

    /// Every way into a sketch (New Sketch on the ribbon then a plane, a double-click in the
    /// timeline or the browser, Edit Sketch in the browser's menu) opens the SKETCH tab and looks
    /// at the sketch; Finish Sketch (palette or ribbon) lands on MODEL with the view left where it is
    /// and the sketch still listed, as before the ribbon redesign.
    #[test]
    fn entering_and_finishing_a_sketch_keeps_the_tab_view_and_history() {
        let top = json!({"camera": {"yaw_deg": 0, "pitch_deg": 90}});
        let expect = |h: &mut crate::scenario::Harness, e: &serde_json::Value, what: &str| {
            h.frames(3);
            crate::scenario::check(h, e).unwrap_or_else(|err| panic!("{what}: {err}"));
        };
        let mut h = crate::scenario::Harness::new();
        h.call("ui.view", json!({"view": "iso"}));
        h.frames(3);
        h.step(&json!({"click": {"handle": "button:sketch.create"}})).unwrap();
        h.step(&json!({"click": {"plane": "XY"}})).unwrap();
        expect(&mut h, &top, "New Sketch on XY");
        assert_eq!(h.app.ui.tab, "SKETCH");
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        h.step(&json!({"click": {"handle": "sketch_palette:finish"}})).unwrap();
        expect(&mut h, &json!({"sketching": false, "errors": 0}), "Finish");
        expect(&mut h, &top, "Finish leaves the view where it is");
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(crate::scenario::handle_at("timeline:Sketch1").is_some() && crate::scenario::handle_at("row:Sketch1").is_some());

        let entries = [
            ("timeline double-click", vec![json!({"click": {"handle": "timeline:Sketch1"}, "double": true})]),
            ("browser double-click", vec![json!({"click": {"handle": "row:Sketch1"}, "double": true})]),
            (
                "browser Edit Sketch",
                vec![json!({"click": {"handle": "row:Sketch1"}, "button": "right"}), json!({"click": {"handle": "menu:ui.editSketch"}})],
            ),
        ];
        for (how, steps) in entries {
            for s in steps {
                h.frames(3);
                h.step(&s).unwrap_or_else(|e| panic!("{how}: {e}"));
            }
            expect(&mut h, &json!({"sketching": true}), how);
            expect(&mut h, &top, how);
            assert_eq!(h.app.ui.tab, "SKETCH", "{how}");
            h.step(&json!({"click": {"handle": "button:sketch.finish"}})).unwrap();
            expect(&mut h, &json!({"sketching": false}), how);
            expect(&mut h, &top, how);
            assert_eq!(h.app.ui.tab, "MODEL", "{how}");
        }
    }

    /// Escape and Enter, pressed one at a time, never leave a sketch (#1804); Undo right after
    /// Finish reopens it, and a second Undo removes it and leaves the SKETCH tab.
    #[test]
    fn keys_keep_a_sketch_open_and_undo_after_finish_reopens_it() {
        let mut h = crate::scenario::Harness::new();
        h.frames(3);
        h.step(&json!({"start": "sketch.create"})).unwrap();
        h.step(&json!({"click": {"plane": "XY"}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        for key in [json!({"key": "Escape"}), json!({"key": "Escape"}), json!({"key": "Enter"}), json!({"key": "Enter", "cmd": true})] {
            h.step(&key).unwrap();
            // Well apart, so two presses are never a quick double press.
            h.frames(60);
            assert!(h.app.session.active_sketch.is_some(), "{key}");
            assert_eq!(h.app.ui.tab, "SKETCH", "{key}");
        }
        h.step(&json!({"click": {"handle": "sketch_palette:finish"}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some(), "Undo after Finish reopens the sketch");
        assert_eq!(h.app.ui.tab, "SKETCH");
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_none());
        assert_eq!(h.app.ui.tab, "MODEL");
    }

    /// New Sketch is on the SHEET METAL tab, as it was before the ribbon redesign, and a sketch
    /// started there stays on its tab until it opens.
    #[test]
    fn new_sketch_starts_from_the_sheet_metal_tab() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"name": "Sheet", "body_name": "Sheet"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.ui.tab, "SHEET METAL");
        h.step(&json!({"click": {"handle": "button:sketch.create"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SHEET METAL", "New Sketch is on this tab, so it stays");
        h.step(&json!({"click": {"plane": "XZ"}})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some());
        assert_eq!(h.app.ui.tab, "SKETCH");
    }

    /// New Sketch is on the SURFACE tab too, and a sketch started there stays on that tab until
    /// it opens.
    #[test]
    fn new_sketch_starts_from_the_surface_tab() {
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({"click": {"handle": "tab:SURFACE"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "button:sketch.create"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SURFACE", "New Sketch is on this tab, so it stays");
        h.step(&json!({"click": {"plane": "XY"}})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some());
        assert_eq!(h.app.ui.tab, "SKETCH");
    }

    /// Move 3D Point stays for agents, MCP and scripts; people move a drawn 3D point with the
    /// triad that appears when it is clicked, not a ribbon button.
    #[test]
    fn move3d_is_agent_only() {
        assert!(AGENT_ONLY.contains(&"sketch.move3d"), "sketch.move3d must stay available to agents");
        for section in SECTIONS.iter().filter(|s| s.panel == "SKETCH") {
            assert!(!section.ids.contains(&"sketch.move3d"), "{}/{} must not offer sketch.move3d on the ribbon", section.tab, section.panel);
        }
    }

    /// No ribbon panel offers an agent-only command, even one whose spec names a ribbon place.
    /// Agents, scripts and MCP still run them.
    #[test]
    fn agent_only_commands_are_on_no_ribbon_panel() {
        let specs = solidcraft_engine_app::command_specs();
        for id in AGENT_ONLY {
            let spec = solidcraft_engine_app::find_command(id).unwrap_or_else(|| panic!("{id} must stay a command for agents"));
            assert_eq!(destination(spec), None, "{id}");
            for section in SECTIONS {
                let (commands, _) = layout(section.tab, section.panel, &specs).unwrap();
                assert!(!commands.iter().any(|c| c.id == *id), "{}/{} must not offer {id}", section.tab, section.panel);
            }
        }
    }

    /// Offset Curve has its dialog (#22414), so people find it in SURFACE/CREATE's menu, with its
    /// icon, after the promoted buttons (the buttons people already have stay as they were).
    #[test]
    fn offset_curve_is_in_the_surface_create_menu() {
        let specs = solidcraft_engine_app::command_specs();
        let command = solidcraft_engine_app::find_command("surface.offset_curve").unwrap();
        assert!(!AGENT_ONLY.contains(&"surface.offset_curve"));
        assert_eq!(destination(command), Some(("SURFACE", "CREATE")));
        assert_eq!(command.icon, "surface_offset_curve");
        let (commands, promoted) = layout("SURFACE", "CREATE", &specs).unwrap();
        let ids: Vec<&str> = commands.iter().map(|c| c.id).collect();
        assert_eq!(ids.get(..promoted), Some(&["surface.extrude", "surface.revolve", "surface.sweep", "surface.loft"][..]), "{ids:?}");
        assert!(ids.iter().skip(promoted).any(|id| *id == "surface.offset_curve"), "{ids:?}");
    }

    /// Every view icon colour reads as a 3:1 graphic on its theme's panel, and view kinds map to
    /// a registered ribbon tab.
    #[test]
    fn view_icon_colours_hold_graphic_contrast_and_accent_tabs_exist() {
        for (dark, panel) in [(false, Tokens::light().panel), (true, Tokens::dark().panel)] {
            for kind in ["Model", "Sheet", "Render", "Animation", "other"] {
                let ratio = solidcraft_theme::contrast_ratio(view_icon_colour(kind, dark), panel);
                assert!(ratio >= 3.0, "{kind} dark={dark}: {ratio:.2}:1");
            }
        }
        for kind in ["Model", "Sheet", "Render", "Animation"] {
            assert!(TAB_ACCENTS.contains(view_accent_tab(kind)), "{kind}");
        }
    }

    #[test]
    fn focused_model_views_suspend_and_resume_only_their_own_sketch_ribbon_and_tool() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let owner = h.app.docs.views.active().id;
        let other = crate::documents::view_duplicate(&mut h.app, owner).unwrap();
        crate::documents::focus_view(&mut h.app, owner);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.tool = crate::tools::Tool::for_command("sketch.line");
        let sketch = h.app.session.active_sketch;
        assert_eq!(h.app.ui.tab, "SKETCH");
        crate::documents::focus_view(&mut h.app, other);
        assert!(!visible_tabs(&h.app).contains(&"SKETCH"));
        assert_ne!(h.app.ui.tab, "SKETCH");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"), "another view's Escape cannot discard the owner's suspended tool");
        assert_eq!(h.app.session.active_sketch, sketch);
        crate::documents::focus_view(&mut h.app, owner);
        assert_eq!(h.app.ui.tab, "SKETCH");
        assert!(visible_tabs(&h.app).contains(&"SKETCH"));
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"));
        assert!(h.app.session.take_sketch_finish_event().is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn workspace_switcher_prefers_local_mru_then_foreign_mru_then_opens_a_view() {
        use solidcraft_views::ViewKind;
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let model = app.docs.views.active().id;
        let local = crate::documents::view_open(&mut app, ViewKind::Render, None, false);
        let foreign = crate::documents::view_open(&mut app, ViewKind::Render, None, false);
        app.run("tab.view.move_to_window", json!({"view":foreign})).unwrap();
        let window = app.docs.views.window_of(foreign).unwrap();
        crate::view_windows::focus_view(&mut app, foreign, Some(window)).unwrap();
        crate::sketch_view::sync(&mut app).unwrap();
        crate::documents::focus_view(&mut app, model);
        let count = crate::view_windows::layout_views(&app).len();
        enter(&mut app, "render").unwrap();
        assert_eq!(app.docs.views.active().id, local, "same-window match wins over a newer foreign match");
        assert_eq!(crate::view_windows::layout_views(&app).len(), count);
        crate::documents::focus_view(&mut app, model);
        assert!(crate::documents::view_close(&mut app, local));
        enter(&mut app, "render").unwrap();
        assert_eq!(crate::view_windows::focused_view(&app), foreign);
        assert_eq!(app.docs.views.active().id, model, "focusing another window leaves this window's view intact");
        // Closing a window returns its open views to Main. Close the actual
        // view here so the next switch really has no Render candidate.
        app.run("tab.view.close", json!({"id":foreign})).unwrap();
        assert!(!crate::view_windows::layout_views(&app).iter().any(|(_, view)| view.id == foreign));
        assert!(app.docs.views.window(window).is_none());
        enter(&mut app, "render").unwrap();
        assert_eq!(app.docs.views.active().kind, ViewKind::Render);
        assert_ne!(app.docs.views.active().id, foreign, "a closed MRU ID is never reused as a target");
    }

    #[test]
    fn workspace_switcher_opens_a_missing_kind_beside_the_existing_layout() {
        use solidcraft_views::{Preset, ViewKind};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        crate::documents::view_layout(&mut app, Preset::SideBySide);
        let before = app.docs.views.tiles().unwrap().views();
        enter(&mut app, "render").unwrap();
        let after = app.docs.views.tiles().unwrap().views();
        assert_eq!(app.docs.views.active().kind, ViewKind::Render);
        assert_eq!(after.len(), before.len() + 1);
        assert!(before.iter().all(|id| after.contains(id)), "new fallback keeps every existing tile");
    }

    #[test]
    fn sheet_focus_selects_its_exact_receiver_and_keeps_drawing_open_on_return_to_model() {
        use solidcraft_views::ViewKind;
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let model = app.docs.views.active().id;
        app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        let drawing = app.run("drawing.create", json!({})).unwrap();
        let drawing_id = app.session.open_drawing.unwrap();
        let sheet = solidcraft_engine::doc::ids::decode(drawing["sheets"][0]["id"].as_str().unwrap()).unwrap();
        let camera = app.cam;
        enter(&mut app, "drawing").unwrap();
        assert_eq!(app.docs.views.active().kind, ViewKind::Sheet);
        assert_eq!(app.docs.views.active().subject.as_deref(), Some(crate::sheet_views::subject(drawing_id, sheet).as_str()));
        assert_eq!(crate::drawing_sheet_page::active_sheet(&app), Some(sheet));
        assert!(!app.session.model_focus);
        assert_eq!(visible_tabs(&app), DRAWING_TABS);
        crate::documents::focus_view(&mut app, model);
        assert!(app.session.model_focus);
        assert_eq!(app.session.open_drawing, Some(drawing_id));
        assert_eq!(app.cam, camera);
        assert!(!drawing_tab(&app.ui.tab));
    }

    #[test]
    fn a_hover_and_passive_paint_never_change_workspace_focus_history() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide);
        h.frames(2);
        let focused = h.app.session.view_context.focused();
        let recent = h.app.session.view_context.recent().to_vec();
        let tab = h.app.ui.tab.clone();
        let card = h.app.viewport.cards.first().unwrap().1.center();
        h.step(&json!({"move":[card.x, card.y]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.view_context.focused(), focused);
        assert_eq!(h.app.session.view_context.recent(), recent);
        assert_eq!(h.app.ui.tab, tab);
    }

    #[test]
    fn legacy_workspace_preference_keeps_independent_switching_without_opening_views() {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.workspace_follows_view = false;
        let view = app.docs.views.active().id;
        let before = app.docs.views.len();
        enter(&mut app, "render").unwrap();
        assert!(crate::render_workspace::active(&app));
        assert_eq!(app.docs.views.active().id, view);
        assert_eq!(app.docs.views.len(), before);
        enter(&mut app, "design").unwrap();
        assert!(!crate::render_workspace::active(&app));
    }

    #[test]
    fn a_canvas_press_and_strip_activation_project_focus_without_finishing_the_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide);
        let owner = h.app.docs.views.active().id;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sketch = h.app.session.active_sketch;
        h.frames(2);
        let (other, rect) = h.app.viewport.cards.first().copied().unwrap();
        let at = rect.center();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        assert_eq!(h.app.docs.views.active().id, other);
        assert_ne!(h.app.ui.tab, "SKETCH");
        assert_eq!(h.app.session.active_sketch, sketch);
        h.app.run("tab.view.activate", json!({"id":owner,"window":0})).unwrap();
        assert_eq!(h.app.ui.tab, "SKETCH");
        assert_eq!(h.app.session.active_sketch, sketch);
        assert!(h.app.session.take_sketch_finish_event().is_none());
    }

    #[test]
    fn switching_to_a_hidden_existing_view_keeps_other_cells_in_place() {
        use solidcraft_views::{Preset, Rect, ViewKind};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        crate::documents::view_layout(&mut app, Preset::SideBySide);
        let model = app.docs.views.active().id;
        let hidden = crate::documents::view_open(&mut app, ViewKind::Render, None, false);
        crate::documents::focus_view(&mut app, model);
        let area = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 700.0 };
        let before = app.docs.views.tiles().unwrap().rects(area, 12.0);
        let count = app.docs.views.len();
        enter(&mut app, "render").unwrap();
        assert_eq!(app.docs.views.active().id, hidden);
        let after = app.docs.views.tiles().unwrap().rects(area, 12.0);
        assert_eq!(app.docs.views.len(), count);
        assert!(after.iter().any(|(id, _)| *id == hidden));
        for (id, rect) in before.iter().filter(|(id, _)| *id != model) {
            assert!(after.iter().any(|(next, at)| next == id && at == rect));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_scoped_sheet_window_restores_outer_ribbon_history_receiver_and_focus_order() {
        use solidcraft_views::ViewKind;
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let model = app.docs.views.active().id;
        app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        let drawing = app.run("drawing.create", json!({})).unwrap();
        let drawing_id = app.session.open_drawing.unwrap();
        let sheet = solidcraft_engine::doc::ids::decode(drawing["sheets"][0]["id"].as_str().unwrap()).unwrap();
        let page = crate::documents::view_open(&mut app, ViewKind::Sheet, Some(crate::sheet_views::subject(drawing_id, sheet)), false);
        app.run("tab.view.move_to_window", json!({"view":page})).unwrap();
        let window = app.docs.views.window_of(page).unwrap();
        crate::documents::focus_view(&mut app, model);
        app.ui.tab = "SURFACE".into();
        crate::sketch_view::sync(&mut app).unwrap();
        let recent = app.session.view_context.recent().to_vec();
        crate::view_windows::with_strip(&mut app, Some(window), |app| {
            assert!(drawing_tab(&app.ui.tab));
            assert!(!app.session.model_focus);
            crate::sketch_view::sync(app)?;
            assert_eq!(app.session.view_context.focused(), model, "a passive foreign scope retains true native focus");
            Ok(())
        })
        .unwrap();
        assert_eq!(app.ui.tab, "SURFACE");
        assert!(app.session.model_focus);
        assert_eq!(app.session.view_context.recent(), recent);
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// #20578: a Sheet tab shows its sheet. Activating it brings the Drawing workspace and ribbon,
    /// and a Sheet view popped out to a new window opens on the sheet, not on the model in Design.
    #[test]
    fn a_sheet_tab_and_a_popped_out_sheet_show_the_sheet() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_views_as_tabs = true;
        let model = h.app.docs.views.active().id;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let (drawing, sheet) = (drawing.id, drawing.sheets[0].id);
        crate::documents::view_activate(&mut h.app, model);
        h.frames(4);
        assert!(!crate::drawing_workspace::active(&h.app), "the Model tab shows the model");
        let view =
            crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(crate::sheet_views::subject(drawing, sheet)), true);
        h.frames(4);
        assert_eq!(h.app.docs.views.active().id, view);
        assert!(crate::drawing_workspace::active(&h.app), "the active Sheet tab shows its sheet");
        assert!(h.app.ui.tab.starts_with("DRAWING"), "and the Drawing ribbon: {}", h.app.ui.tab);
        crate::documents::view_activate(&mut h.app, model);
        h.frames(4);
        assert!(!crate::drawing_workspace::active(&h.app), "back on the Model tab, the model shows");
        h.app.run("tab.view.move_to_window", json!({"view":view})).unwrap();
        let window = h.app.docs.views.window_of(view).unwrap();
        crate::view_windows::focus_view(&mut h.app, view, Some(window)).unwrap();
        crate::sketch_view::sync(&mut h.app).unwrap();
        h.frames(4);
        crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
            assert_eq!(app.docs.views.active().id, view);
            assert!(crate::drawing_workspace::active(app), "the popped-out Sheet opens on its sheet");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn control_history_uses_focused_child_sheet_after_the_model_ribbon_is_restored() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let model = h.app.docs.views.active().id;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        h.app.run("drawing.create", json!({"name":"Child drawing"})).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let (drawing, sheet) = (drawing.id, drawing.sheets[0].id);
        let note = h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[50,50],"content":"Undo this note"})).unwrap();
        let note = solidcraft_engine::doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
        let view =
            crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(crate::sheet_views::subject(drawing, sheet)), false);
        h.app.run("tab.view.move_to_window", json!({"view":view})).unwrap();
        let window = h.app.docs.views.window_of(view).unwrap();
        crate::documents::view_activate(&mut h.app, model);
        crate::view_windows::focus_view(&mut h.app, view, Some(window)).unwrap();
        crate::sketch_view::sync(&mut h.app).unwrap();
        crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
            assert_eq!(app.session.history_part(), Some(drawing));
            Ok(())
        })
        .unwrap();
        assert_eq!(h.app.ui.tab, "MODEL");
        let reply = h.call("engine.execute", json!({"command":"edit.undo","params":{}}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(!h.app.session.doc.drawing(drawing).unwrap().has_object(note));
        assert_eq!(h.app.session.history_part(), Some(drawing));
        let reply = h.call(
            "engine.execute",
            json!({"command":"drawing.note.add","params":{
                "anchor":{"sheet":solidcraft_engine::doc::ids::encode(sheet)},"at":[80,80],"content":"Focused child"
            }}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
        let added = solidcraft_engine::doc::ids::decode(reply["result"]["note"].as_str().unwrap()).unwrap();
        assert!(h.app.session.doc.drawing(drawing).unwrap().on_sheet(sheet).notes.contains(&added));
    }
    #[test]
    fn suspended_sketch_tool_hints_follow_owner_focus_without_hiding_other_statuses() {
        fn painted(h: &crate::scenario::Harness, expected: &str) -> bool {
            let mut found = false;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape {
                        found |= text.galley.text() == expected;
                    }
                });
            }
            found
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        let owner = h.app.docs.views.active().id;
        h.app.run("drawing.create", json!({})).unwrap();
        enter(&mut h.app, "drawing").unwrap();
        let sheet = h.app.docs.views.active().id;
        crate::documents::focus_view(&mut h.app, owner);
        let other = crate::documents::view_duplicate(&mut h.app, owner).unwrap();
        let render = crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Render, None, false);
        crate::documents::focus_view(&mut h.app, owner);
        h.app.run("tab.view.beside", json!({"id":render,"edge":"right"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","view":owner})).unwrap();
        let sketch = h.app.session.active_sketch;
        for command in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center"] {
            h.app.start(command);
            assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some(command));
            assert!(h.app.status_is_tool_hint, "all tool starts mark guidance provenance");
            let hint = h.app.status.as_ref().unwrap().0.clone();
            h.frames(2);
            assert!(painted(&h, &hint), "owner paints its actual tool guidance: {command}");
            assert!(h.app.viewport.palette_rect.is_some(), "the owner exposes its actual Sketch palette");
            assert!(painted(&h, "Finish Sketch"));
            for away in [other, render, sheet] {
                crate::documents::focus_view(&mut h.app, away);
                if away == sheet {
                    // Show the focused Drawing's existing property inspector, without
                    // starting a different edit while the Model sketch is parked.
                    h.app.drawing_workspace.settings_open = true;
                }
                h.frames(2);
                assert!(!tool_receives_input(&h.app));
                assert!(!painted(&h, &hint), "a suspended tool gives no click instructions in another Model/Render/Sheet view");
                assert!(h.app.viewport.palette_rect.is_none(), "the Model Sketch palette cannot follow focus into another view");
                assert!(!painted(&h, "Finish Sketch"));
                if away == sheet {
                    assert!(crate::drawing_workspace::inspector_visible(&h.app));
                    assert!(painted(&h, tr!(h.app, "cmd.drawing_sheet_set")), "the focused Sheet's property inspector paints instead");
                    h.app.preferences.workspace_follows_view = false;
                    assert!(crate::sketch_palette::editing(&h.app), "legacy switching retains the old global palette condition");
                    h.app.preferences.workspace_follows_view = true;
                }
                assert_eq!(h.app.status.as_ref().map(|status| &status.0), Some(&hint), "hiding guidance retains its canonical status");
                assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some(command));
                assert_eq!(h.app.session.active_sketch, sketch);
                crate::documents::focus_view(&mut h.app, owner);
                h.frames(2);
                assert!(tool_receives_input(&h.app));
                assert!(painted(&h, &hint), "returning to the owner resumes guidance");
                assert!(h.app.viewport.palette_rect.is_some());
                assert!(painted(&h, "Finish Sketch"));
            }
        }
        crate::documents::focus_view(&mut h.app, render);
        h.app.set_status("Generic status while the tool is suspended", false);
        assert!(!h.app.status_is_tool_hint);
        h.frames(2);
        assert!(painted(&h, "Generic status while the tool is suspended"));
        h.app.set_status("Error while the tool is suspended", true);
        assert!(!h.app.status_is_tool_hint);
        h.frames(2);
        assert!(painted(&h, "Error while the tool is suspended"));
        assert_eq!(h.app.session.active_sketch, sketch);
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.circle.center"));
        assert!(h.app.session.take_sketch_finish_event().is_none());
    }
}
