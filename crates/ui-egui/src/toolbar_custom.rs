//! Toolbar customisation: which commands each panel shows as buttons, per workspace and tab.
//! A command's menu (right-click on a toolbar button, a panel drop-down row or an S box row)
//! pins it to the toolbar, removes it, or pins it to the S box's favourites; buttons are dragged
//! to reorder them within and between panels; a drop-down row dragged onto the toolbar pins it
//! there, a button dragged off the toolbar (or back into the drop-down) leaves it; the pin icon
//! on a hovered drop-down row pins or unpins; the toolbar's own menu (the plus after the tabs,
//! or right-click its empty space or a tab) shows or hides each tab, and has Customize Toolbar…
//! (a window listing every command of the tab with a check box) and Reset Toolbar; Reset Toolbar
//! restores the tab. The window also has Reset All Tabs, which asks first and then runs
//! `view.toolbar_reset_all`. A button is large (icon and label) or a small icon cell of its
//! panel's gallery; the command's menu and Customize Toolbar switch it. The buttons are kept with
//! the preferences and exported or imported with the keyboard shortcuts; hidden tabs are kept in
//! the `hidden_toolbar_tabs` preference.
//!
//! The quick-access command inventory (#10223) is kept here too. The application bar's saved
//! item list owns their order, zones and visibility. The inventory is empty until a command is added.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_engine::{CommandSpec, command_specs};

use crate::ui_kit::Item;
use crate::{SolveApp, ui_kit};

/// The only workspace so far.
pub const WORKSPACE: &str = "DESIGN";

#[derive(Default, Clone, Debug, PartialEq)]
pub struct ToolbarCustom {
    /// `"<workspace>/<tab>/<panel>"` → the panel's buttons, in order (only panels the user
    /// changed).
    pub panels: BTreeMap<String, Vec<String>>,
    /// `"<workspace>/<tab>/<command>"` → shown as a small gallery cell (true) or a large button
    /// (false), only where the user changed the default.
    pub small: BTreeMap<String, bool>,
    /// `"<workspace>/<tab>/<panel>"` → the order of the panel's drop-down, as the user dragged
    /// it (#5080; only menus the user changed).
    pub menus: BTreeMap<String, Vec<String>>,
    /// Pinned commands in enrolment order (#10223); `app_bar` owns their drawing order.
    pub quick_access: Vec<String>,
    /// Plugin commands the user removed from the Model ribbon (all start pinned).
    /// Stable plugin/entry IDs survive disabling or updating a plugin.
    pub plugin_unpinned: BTreeSet<String>,
    /// The Model ribbon's plugin buttons in the order the person dragged them into (only once
    /// dragged). It keeps the buttons of plugins that are off or gone.
    pub plugin_order: Vec<String>,
    /// One saved list for every movable application-bar control.
    pub app_bar: ui_kit::app_bar_items::Layout,
    /// Ribbon tab id â†’ the name the person gave the tab, shown in every language instead of its
    /// own (only tabs renamed).
    pub tab_names: BTreeMap<String, String>,
    /// Ribbon tab ids in the order the person put them (only once reordered): the tabs listed
    /// come first, in this order, and the others follow in their usual order.
    pub tab_order: Vec<String>,
    /// Newer versions' toolbar keys survive importing and saving on this version.
    pub extra: BTreeMap<String, Value>,
    /// The Customize Toolbar window is open (not kept).
    pub customizing: bool,
    /// The application-bar editor is open (not kept).
    pub app_bar_customizing: bool,
    /// The window asks whether to reset every tab (#11471; not kept).
    pub confirm_reset_all: bool,
}

/// Lists of command ids by panel key, as saved: at most 500 lists of 100 ids.
fn id_lists(v: &Value) -> BTreeMap<String, Vec<String>> {
    v.as_object()
        .map(|o| {
            o.iter()
                .take(500)
                .filter_map(|(k, v)| {
                    let ids: Vec<String> = v.as_array()?.iter().take(100).filter_map(|x| x.as_str().map(str::to_string)).collect();
                    Some((k.clone(), ids))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Most commands the quick-access bar holds.
pub const MAX_QUICK_ACCESS: usize = 24;

/// Longest name a ribbon tab can be given, in characters.
pub const MAX_TAB_NAME: usize = 40;

/// Whether id can name a ribbon tab in a saved list: a short tab id.
fn tab_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64
}

/// The names given to ribbon tabs, as saved: at most 64, each a tab id and a name of 1 to
/// [MAX_TAB_NAME] characters (trimmed, without control characters). Others are dropped.
fn tab_names(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .into_iter()
        .flatten()
        .take(64)
        .filter(|(tab, _)| tab_id(tab))
        .filter_map(|(tab, name)| {
            let name = name.as_str()?.trim();
            let fits = !name.is_empty() && name.chars().count() <= MAX_TAB_NAME && !name.chars().any(char::is_control);
            fits.then(|| (tab.clone(), name.to_string()))
        })
        .collect()
}

/// The person's order of ribbon tabs, as saved: at most 64 tab ids, each once.
fn tab_order(v: &Value) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    for tab in v.as_array().into_iter().flatten().take(64).filter_map(Value::as_str) {
        if tab_id(tab) && !order.iter().any(|t| t == tab) {
            order.push(tab.to_string());
        }
    }
    order
}

/// The most plugin buttons the saved order names.
const MAX_PLUGIN_ORDER: usize = 2000;

/// The person's order of the Model ribbon's plugin buttons, as saved: each button once.
fn plugin_order(v: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| plugin_button(id) && seen.insert(*id))
        .take(MAX_PLUGIN_ORDER)
        .map(str::to_string)
        .collect()
}

/// Whether `id` can name a plugin's button on the Model ribbon: a command's, or a declared
/// group's.
fn plugin_button(id: &str) -> bool {
    (id.starts_with(crate::plugin_menu::RIBBON_PREFIX) || id.starts_with(crate::plugin_menu::RIBBON_GROUP_PREFIX)) && id.len() <= 256
}

impl ToolbarCustom {
    /// Whether a command's button on a panel is a small gallery cell: the user's choice, or the
    /// default ([`small_by_default`]).
    pub fn is_small(&self, tab: &str, panel: &str, id: &str, small_icons: bool, pinned: bool) -> bool {
        self.small.get(&format!("{WORKSPACE}/{tab}/{id}")).copied().unwrap_or_else(|| small_by_default(tab, panel, id, small_icons, pinned))
    }

    pub fn prefs(&self) -> Value {
        let mut value =
            json!({"version": 4, "panels": self.panels, "small": self.small, "quick_access": self.quick_access, "app_bar": self.app_bar.to_value()});
        if !self.plugin_unpinned.is_empty() {
            value["plugin_unpinned"] = json!(self.plugin_unpinned);
        }
        if !self.plugin_order.is_empty() {
            value["plugin_order"] = json!(self.plugin_order);
        }
        // Saved only once a menu was reordered, so other settings stay as they were.
        if !self.menus.is_empty() {
            value["menus"] = json!(self.menus);
        }
        // Saved only once a tab was renamed or the tabs reordered.
        if !self.tab_names.is_empty() {
            value["tab_names"] = json!(self.tab_names);
        }
        if !self.tab_order.is_empty() {
            value["tab_order"] = json!(self.tab_order);
        }
        if let Some(object) = value.as_object_mut() {
            for (key, value) in &self.extra {
                object.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        value
    }

    pub fn plugin_pinned(&self, id: &str) -> bool {
        !self.plugin_unpinned.contains(id)
    }

    pub fn toggle_plugin_pin(&mut self, id: &str) {
        if !id.starts_with(crate::plugin_menu::RIBBON_PREFIX) || id.len() > 256 {
            return;
        }
        if !self.plugin_unpinned.insert(id.to_owned()) {
            self.plugin_unpinned.remove(id);
        }
    }

    /// Put the Model ribbon's plugin buttons in the person's order. The ones that order names
    /// share out the places they hold between them; any other (a command added since) stays.
    pub(crate) fn order_plugin_buttons(&self, buttons: &mut [crate::plugin_menu::RibbonButton]) {
        if self.plugin_order.is_empty() {
            return;
        }
        let places: BTreeMap<&str, usize> = self.plugin_order.iter().enumerate().map(|(place, id)| (id.as_str(), place)).collect();
        let place = |b: &crate::plugin_menu::RibbonButton| places.get(b.id.as_str()).copied();
        let mut ordered: Vec<_> = buttons.iter().filter_map(|b| Some((place(b)?, b.clone()))).collect();
        ordered.sort_by_key(|(place, _)| *place);
        for (slot, (_, button)) in buttons.iter_mut().filter(|b| place(b).is_some()).zip(ordered) {
            *slot = button;
        }
    }

    pub fn load(&mut self, v: &Value) {
        let version = v.get("version").and_then(Value::as_u64).unwrap_or(0);
        let current = version >= 2;
        self.extra = v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, value)| {
                !matches!(
                    key.as_str(),
                    "version"
                        | "panels"
                        | "small"
                        | "gallery_buttons"
                        | "quick_access"
                        | "app_bar"
                        | "menus"
                        | "plugin_unpinned"
                        | "plugin_order"
                        | "tab_names"
                        | "tab_order"
                ) && (current || !value.is_array())
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let panels = if current { v.get("panels").unwrap_or(&Value::Null) } else { v };
        self.panels = id_lists(panels);
        self.small = v
            .get("small")
            .and_then(Value::as_object)
            .map(|o| o.iter().take(1000).filter_map(|(k, v)| Some((k.clone(), v.as_bool()?))).collect())
            .unwrap_or_default();
        // Settings saved before any button could be made small kept the commands dragged out of
        // the constraint gallery (`"<workspace>/<tab>"` → ids): those are large.
        if let Some(o) = v.get("gallery_buttons").and_then(Value::as_object) {
            for (k, ids) in o.iter().take(500) {
                for id in ids.as_array().into_iter().flatten().take(100).filter_map(Value::as_str) {
                    self.small.entry(format!("{k}/{id}")).or_insert(false);
                }
            }
        }
        self.menus = if current { id_lists(v.get("menus").unwrap_or(&Value::Null)) } else { BTreeMap::new() };
        // Saved ids are kept as they are, each once; one this version lacks is not drawn.
        self.quick_access.clear();
        for id in v.get("quick_access").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).take(100) {
            if !id.is_empty() && id.len() <= 200 && !self.quick_access.iter().any(|q| q == id) && self.quick_access.len() < MAX_QUICK_ACCESS {
                self.quick_access.push(id.to_string());
            }
        }
        self.plugin_unpinned = v
            .get("plugin_unpinned")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| id.starts_with(crate::plugin_menu::RIBBON_PREFIX) && id.len() <= 256)
            .map(str::to_string)
            .collect();
        self.plugin_order = plugin_order(v.get("plugin_order").unwrap_or(&Value::Null));
        self.tab_names = tab_names(v.get("tab_names").unwrap_or(&Value::Null));
        self.tab_order = tab_order(v.get("tab_order").unwrap_or(&Value::Null));
        if !current {
            self.migrate();
        }
        if version < 3 {
            self.migrate_render_tabs();
        }
        let defaults = ui_kit::app_bar_items::Layout::default_for(self.quick_access.iter().map(String::as_str));
        self.app_bar = v.get("app_bar").map_or_else(|| defaults.clone(), |v| ui_kit::app_bar_items::Layout::from_value(v, &defaults));
    }

    /// Shared apply path for imports and the future editor. Legacy hide settings are checked
    /// independently when drawing, so applying or resetting a layout never changes them.
    pub fn apply_app_bar(&mut self, mut layout: ui_kit::app_bar_items::Layout) {
        layout.sanitize(&ui_kit::app_bar_items::Layout::default_for(self.quick_access.iter().map(String::as_str)));
        self.app_bar = layout;
    }

    pub fn reset_app_bar(&mut self) {
        self.app_bar = ui_kit::app_bar_items::Layout::default_for(self.quick_access.iter().map(String::as_str));
    }
    /// Split the former six-section Render ribbon without losing personal pins or removals.
    fn migrate_render_tabs(&mut self) {
        let mut migrated_panels: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (old_tab, old, targets) in [
            ("RENDER", "SCENE", &[("RENDER CAMERA", "SHOTS"), ("RENDER CAMERA", "VIEW"), ("RENDER SCENE", "STUDIO")][..]),
            ("RENDER", "APPEARANCE", &[("RENDER APPEARANCE", "APPEARANCE")][..]),
            ("RENDER", "LIGHTING", &[("RENDER SCENE", "STUDIO")][..]),
            ("RENDER", "ENVIRONMENT", &[("RENDER SCENE", "STAGE")][..]),
            ("RENDER", "CAMERA", &[("RENDER CAMERA", "LENS"), ("RENDER CAMERA", "FRAME"), ("RENDER CAMERA", "VIEW")][..]),
            ("RENDER", "IMAGE", &[("RENDER", "IMAGE"), ("RENDER", "RENDER"), ("RENDER", "RESULT")][..]),
            ("RENDER LIGHTING", "LIGHTING", &[("RENDER SCENE", "STUDIO"), ("RENDER SCENE", "LIGHTS")][..]),
            ("RENDER LIGHTING", "ENVIRONMENT", &[("RENDER SCENE", "STAGE"), ("RENDER SCENE", "STUDIO")][..]),
            ("RENDER", "OUTPUT", &[("RENDER", "RENDER"), ("RENDER", "IMAGE")][..]),
            ("RENDER", "RESULTS", &[("RENDER", "RESULT"), ("RENDER", "IMAGE")][..]),
        ] {
            let Some(ids) = self.panels.remove(&key(old_tab, old)) else { continue };
            for &(tab, panel) in targets {
                let k = key(tab, panel);
                let migrated: Vec<_> = ids
                    .iter()
                    .filter(|id| solidcraft_engine::find_command(id).and_then(crate::workspace::legacy_render_destination) == Some((tab, panel)))
                    .cloned()
                    .collect();
                let list = migrated_panels.entry(k).or_default();
                for id in migrated {
                    if !list.contains(&id) {
                        list.push(id);
                    }
                }
            }
            // Preserve deliberately cross-pinned commands with no destination in this split.
            if let Some(&(tab, panel)) = targets.first() {
                let list = migrated_panels.entry(key(tab, panel)).or_default();
                for id in ids {
                    let destination = solidcraft_engine::find_command(&id).and_then(crate::workspace::legacy_render_destination);
                    if !targets.iter().any(|target| Some(*target) == destination) && !list.contains(&id) {
                        list.push(id);
                    }
                }
            }
        }
        for (k, ids) in migrated_panels {
            // New-layout customisation is authoritative when both versions are present.
            self.panels.entry(k).or_insert(ids);
        }
    }

    fn migrate(&mut self) {
        use std::collections::BTreeSet;
        let specs = command_specs();
        let mut pins: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut removals: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let old = std::mem::take(&mut self.panels);
        for (k, ids) in old {
            let parts: Vec<_> = k.split('/').collect();
            let ["DESIGN", tab, panel] = parts.as_slice() else {
                self.panels.insert(k, ids);
                continue;
            };
            if crate::workspace::legacy_panel(tab, panel).is_none() {
                self.panels.insert(k, ids);
                continue;
            }
            if let Some((t, p)) = crate::workspace::legacy_panel(tab, panel) {
                pins.entry(key(t, p)).or_default();
            }
            for id in crate::workspace::legacy_buttons(tab, panel) {
                if !ids.iter().any(|x| x == id)
                    && let Some((t, p)) = crate::workspace::legacy_destination(tab, panel, id)
                {
                    removals.entry(key(t, p)).or_default().insert(id.into());
                }
            }
            for id in ids {
                if let Some((t, p)) = crate::workspace::legacy_destination(tab, panel, &id) {
                    let list = pins.entry(key(t, p)).or_default();
                    if !list.contains(&id) {
                        list.push(id);
                    }
                }
            }
        }
        let touched: BTreeSet<_> = pins.keys().chain(removals.keys()).cloned().collect();
        for k in touched {
            if self.panels.contains_key(&k) {
                continue;
            } // An existing new destination wins.
            let mut ids = pins.remove(&k).unwrap_or_default();
            let parts: Vec<_> = k.split('/').collect();
            if let [_, tab, panel] = parts.as_slice()
                && let Some((cmds, n)) = crate::workspace::layout(tab, panel, &specs)
            {
                for c in cmds.iter().take(n) {
                    if !ids.iter().any(|id| id == c.id) && !removals.get(&k).is_some_and(|r| r.contains(c.id)) {
                        ids.push(c.id.into());
                    }
                }
            }
            self.panels.insert(k, ids);
        }
    }
}

fn key(tab: &str, panel: &str) -> String {
    format!("{WORKSPACE}/{tab}/{panel}")
}

/// A command is a small gallery cell by default: in the panel's default gallery (the small-icon
/// ribbon's, or the constraint gallery), or a constraint the user pinned to Constrain
/// (`pinned`: the `pinned_constraints_in_grid` preference).
pub fn small_by_default(tab: &str, panel: &str, id: &str, small_icons: bool, pinned: bool) -> bool {
    crate::workspace::grid_index(tab, panel, id, small_icons).is_some()
        || ((tab, panel) == ("SKETCH", "CONSTRAIN") && pinned && crate::workspace::constraint_cell(id))
}

/// The buttons a panel shows: the user's list, or the first `promoted` commands of the panel
/// (and, in the small-icon ribbon, its gallery).
pub fn buttons(app: &SolveApp, tab: &str, panel: &str, cmds: &[&'static CommandSpec], promoted: usize) -> Vec<&'static CommandSpec> {
    if tab == "DRAWING LAYOUT" && panel == "VIEWS" {
        let flat_pattern = "drawing.view.flat_pattern";
        let sheet_metal = crate::workspace::sheet_body(app).is_some();
        if let Some(ids) = app.toolbar_custom.panels.get(&key(tab, panel)) {
            return ids
                .iter()
                .filter(|id| id.as_str() != "drawing.view.projected.planned" && (id.as_str() != flat_pattern || sheet_metal))
                .filter_map(|id| solidcraft_engine::find_command(id))
                .collect();
        }
        let mut shown: Vec<_> = cmds.iter().take(promoted).copied().collect();
        if sheet_metal
            && let Some(flat) = cmds.iter().find(|command| command.id == flat_pattern)
            && let Some(break_view) = shown.iter_mut().find(|command| command.id == "drawing.view.break")
        {
            *break_view = *flat;
        }
        return shown;
    }
    match app.toolbar_custom.panels.get(&key(tab, panel)) {
        Some(ids) => ids.iter().filter_map(|id| solidcraft_engine::find_command(id)).collect(),
        None => {
            let mut out: Vec<_> = cmds.iter().take(promoted).copied().collect();
            if app.preferences.ribbon_small_icons {
                for c in crate::workspace::grid(tab, panel, true).iter().filter_map(|id| solidcraft_engine::find_command(id)) {
                    // Construction-line commands stay hidden while their preference is off, as in `cmds`.
                    let hidden = !app.preferences.sketch_construction_lines && solidcraft_engine::cmd::construction_line_mode(c.id).is_some();
                    if !hidden && !out.iter().any(|o| o.id == c.id) {
                        out.push(c);
                    }
                }
            }
            out
        }
    }
}

/// A panel's small gallery cells, in order: the default gallery's commands in their fixed places,
/// then the ones the user made small, in button order.
pub fn gallery_cells(app: &SolveApp, tab: &str, panel: &str, shown: &[&'static CommandSpec]) -> Vec<&'static CommandSpec> {
    let small_icons = app.preferences.ribbon_small_icons;
    let mut cells: Vec<_> = shown.iter().copied().filter(|c| in_gallery(app, tab, panel, c.id)).collect();
    let fixed = crate::workspace::grid(tab, panel, small_icons).len();
    cells.sort_by_key(|c| crate::workspace::grid_index(tab, panel, c.id, small_icons).unwrap_or(fixed));
    cells
}

/// Show a command's button small (a gallery cell) or large on a tab, against the default of the
/// panel it is on now (its home panel when it is not on the toolbar).
pub fn set_small(app: &mut SolveApp, tab: &str, id: &str, small: bool) {
    let k = format!("{WORKSPACE}/{tab}/{id}");
    let (small_icons, pinned) = (app.preferences.ribbon_small_icons, app.preferences.pinned_constraints_in_grid);
    let panel = pinned_on(app, tab, id).or_else(|| home_panel(app, tab, id));
    let default = panel.is_some_and(|panel| small_by_default(tab, panel, id, small_icons, pinned));
    if small == default {
        app.toolbar_custom.small.remove(&k);
    } else {
        app.toolbar_custom.small.insert(k, small);
    }
}

/// A tab's panels with their commands and default button counts.
pub type PanelLists = Vec<(&'static str, Vec<&'static CommandSpec>, usize)>;

/// The panels of a tab with their commands and default button counts (what the toolbar draws).
/// Made from the command registry and the ribbon's layout, which never change while the app
/// runs, so each tab's lists are worked out once: the toolbar asks for them every frame, and
/// working them out matches every command against every section (about a millisecond a frame).
pub fn panel_lists(tab: &str) -> PanelLists {
    shared_panel_lists(tab, false).as_ref().clone()
}

pub(crate) fn shared_panel_lists(tab: &str, legacy_surface: bool) -> std::sync::Arc<PanelLists> {
    use std::sync::{Arc, LazyLock, Mutex};
    if tab == "SURFACE" && legacy_surface {
        static LEGACY: LazyLock<Arc<PanelLists>> = LazyLock::new(|| Arc::new(panel_lists_of_layout("SURFACE", true)));
        return LEGACY.clone();
    }
    static LISTS: Mutex<BTreeMap<String, Arc<PanelLists>>> = Mutex::new(BTreeMap::new());
    let Ok(mut lists) = LISTS.lock() else { return Arc::new(panel_lists_of(tab)) };
    if let Some(panels) = lists.get(tab) {
        return panels.clone();
    }
    let panels = Arc::new(panel_lists_of(tab));
    lists.insert(tab.into(), panels.clone());
    panels
}

/// The Surface layout is selectable without invalidating the other tabs' cached lists.
pub(crate) fn panel_lists_for(app: &SolveApp, tab: &str) -> PanelLists {
    shared_panel_lists(tab, app.preferences.legacy_surface_toolbar).as_ref().clone()
}

/// [`panel_lists`] worked out from the registry.
fn panel_lists_of(tab: &str) -> PanelLists {
    panel_lists_of_layout(tab, false)
}

fn panel_lists_of_layout(tab: &str, legacy_surface: bool) -> PanelLists {
    let specs = command_specs();
    crate::toolbar::panels(tab)
        .iter()
        .map(|panel| if legacy_surface && *panel == "MESH" { "CONVERT" } else { *panel })
        .filter_map(|panel| {
            let (cmds, n) = crate::workspace::layout_for(tab, panel, &specs, legacy_surface)?;
            (!cmds.is_empty() || panel == "SELECT").then_some((panel, cmds, n))
        })
        .collect()
}

/// The buttons of a panel as ids, made the user's own list (so it can change).
fn own(app: &mut SolveApp, tab: &str, panel: &str) -> Vec<String> {
    let k = key(tab, panel);
    if let Some(v) = app.toolbar_custom.panels.get(&k) {
        return v.clone();
    }
    panel_lists_for(app, tab)
        .iter()
        .find(|(p, ..)| *p == panel)
        .map(|(p, cmds, n)| buttons(app, tab, p, cmds, *n).iter().map(|c| c.id.to_string()).collect())
        .unwrap_or_default()
}

/// Where a command is a button on a tab now: its panel.
pub fn pinned_on(app: &SolveApp, tab: &str, id: &str) -> Option<&'static str> {
    panel_lists_for(app, tab).into_iter().find(|(panel, cmds, n)| buttons(app, tab, panel, cmds, *n).iter().any(|c| c.id == id)).map(|(p, ..)| p)
}

/// The panel a command belongs to on a tab (its drop-down), or the tab's first panel.
fn home_panel(app: &SolveApp, tab: &str, id: &str) -> Option<&'static str> {
    let lists = panel_lists_for(app, tab);
    lists.iter().find(|(_, cmds, _)| cmds.iter().any(|c| c.id == id)).or(lists.first()).map(|(p, ..)| *p)
}

/// FINISH EDITING, shown only while a linked design is edited in place, keeps its one button:
/// nothing moves into it, and Finish Edit moves nowhere else. So does ACTIVE COMPONENT, shown
/// only while a component is active, with Activate Parent.
fn fixed(tab: &str, panel: &str, id: &str) -> bool {
    (tab == "MODEL" && matches!(panel, "ACTIVE COMPONENT" | "FINISH EDITING")) || matches!(id, "component.activate.parent" | "component.finish_edit")
}

/// Pin a command to the toolbar of a tab (as a button of its panel, at the end).
pub fn pin(app: &mut SolveApp, tab: &str, id: &str) -> Result<(), String> {
    if solidcraft_engine::find_command(id).is_none() {
        return Err(format!("no command `{id}`"));
    }
    if pinned_on(app, tab, id).is_some() || fixed(tab, "", id) {
        return Ok(());
    }
    let panel = home_panel(app, tab, id).ok_or_else(|| format!("the {tab} tab has no panels"))?;
    // A fresh pin uses the compact constraint grid, even if an earlier drag made it full-size.
    if tab == "SKETCH" && crate::workspace::constraint_cell(id) {
        app.toolbar_custom.small.remove(&format!("{WORKSPACE}/{tab}/{id}"));
    }
    let mut ids = own(app, tab, panel);
    ids.push(id.to_string());
    app.toolbar_custom.panels.insert(key(tab, panel), ids);
    Ok(())
}

/// Remove a command's button from a tab (it stays in its panel's drop-down).
pub fn remove(app: &mut SolveApp, tab: &str, id: &str) {
    let Some(panel) = pinned_on(app, tab, id).filter(|panel| !fixed(tab, panel, id)) else { return };
    let mut ids = own(app, tab, panel);
    ids.retain(|x| x != id);
    app.toolbar_custom.panels.insert(key(tab, panel), ids);
}

/// [`ToolbarCustom::is_small`] with the user's preferences.
pub fn in_gallery(app: &SolveApp, tab: &str, panel: &str, id: &str) -> bool {
    app.toolbar_custom.is_small(tab, panel, id, app.preferences.ribbon_small_icons, app.preferences.pinned_constraints_in_grid)
}

/// Move a button before another one (`before`: None puts it at the end of `panel`).
pub fn reorder(app: &mut SolveApp, tab: &str, id: &str, panel: &str, before: Option<&str>) {
    if fixed(tab, panel, id) {
        return;
    }
    // A button dropped on a gallery cell becomes a small cell; a small cell dropped anywhere else
    // becomes a full-size button.
    let into_gallery = before.is_some_and(|b| in_gallery(app, tab, panel, b));
    let from_gallery = pinned_on(app, tab, id).is_some_and(|from| in_gallery(app, tab, from, id));
    if let Some(from) = pinned_on(app, tab, id) {
        let mut ids = own(app, tab, from);
        ids.retain(|x| x != id);
        app.toolbar_custom.panels.insert(key(tab, from), ids);
    }
    let mut ids = own(app, tab, panel);
    ids.retain(|x| x != id);
    let at = before.and_then(|b| ids.iter().position(|x| x == b)).unwrap_or(ids.len());
    ids.insert(at, id.to_string());
    app.toolbar_custom.panels.insert(key(tab, panel), ids);
    // After the move, so the size is measured against the panel it was dropped on.
    if into_gallery || from_gallery {
        set_small(app, tab, id, into_gallery);
    }
}

/// `order`, the plugin buttons on the ribbon, with those of `saved` whose plugin is off or gone:
/// each keeps its place, after the one it followed. Past [`MAX_PLUGIN_ORDER`] the absent ones are
/// left out, so a button that is there never is for their sake.
fn with_absent(mut order: Vec<String>, saved: &[String]) -> Vec<String> {
    order.truncate(MAX_PLUGIN_ORDER);
    let mut previous: Option<&String> = None;
    for id in saved {
        if !order.contains(id) {
            if order.len() >= MAX_PLUGIN_ORDER {
                continue;
            }
            let at = previous.and_then(|p| order.iter().position(|x| x == p)).map_or(0, |p| p + 1);
            order.insert(at, id.clone());
        }
        previous = Some(id);
    }
    order
}

/// Move a plugin's button on the Model ribbon before another one (`before`: None puts it last).
pub fn reorder_plugin(app: &mut SolveApp, id: &str, before: Option<&str>) {
    let mut buttons = crate::plugin_menu::ribbon_buttons(app);
    app.toolbar_custom.order_plugin_buttons(&mut buttons);
    let drawn: Vec<String> = buttons.into_iter().map(|b| b.id).filter(|id| plugin_button(id)).collect();
    let mut order = drawn.clone();
    order.retain(|x| x != id);
    if order.len() == drawn.len() {
        return;
    }
    let at = before.and_then(|b| order.iter().position(|x| x == b)).unwrap_or(order.len());
    order.insert(at, id.to_string());
    if order == drawn {
        return;
    }
    app.toolbar_custom.plugin_order = with_absent(order, &app.toolbar_custom.plugin_order);
}

/// The pin icon of a drop-down row: pin the command, or remove it when it is pinned.
pub fn toggle(app: &mut SolveApp, tab: &str, id: &str) {
    if pinned_on(app, tab, id).is_some() {
        remove(app, tab, id);
    } else if let Err(e) = pin(app, tab, id) {
        app.set_status(e, true);
    }
}

/// Add a command to the end of the quick-access bar (#10223); a command already there stays put.
pub fn quick_add(app: &mut SolveApp, id: &str) -> Result<(), String> {
    let spec = solidcraft_engine::find_command(id).ok_or_else(|| format!("no command `{id}`"))?;
    let list = &mut app.toolbar_custom.quick_access;
    if list.iter().any(|q| q == spec.id) {
        return Ok(());
    }
    if list.len() >= MAX_QUICK_ACCESS {
        return Err(tr!("ui.quick_access_full", count = &MAX_QUICK_ACCESS.to_string()));
    }
    list.push(spec.id.to_string());
    let layout = app.toolbar_custom.app_bar.clone();
    app.toolbar_custom.apply_app_bar(layout);
    Ok(())
}

/// Take a command off the quick-access bar.
pub fn quick_remove(app: &mut SolveApp, id: &str) {
    app.toolbar_custom.quick_access.retain(|q| q != id);
    app.toolbar_custom.app_bar.items.retain(|p| p.id != format!("quick:{id}"));
}

/// Reset Toolbar: a tab's panels, and the order of their drop-downs, back to their defaults.
pub fn reset(app: &mut SolveApp, tab: &str) {
    let prefix = format!("{WORKSPACE}/{tab}/");
    app.toolbar_custom.panels.retain(|k, _| !k.starts_with(&prefix));
    app.toolbar_custom.small.retain(|k, _| !k.starts_with(&prefix));
    app.toolbar_custom.menus.retain(|k, _| !k.starts_with(&prefix));
    if tab == "MODEL" {
        app.toolbar_custom.plugin_unpinned.clear();
        app.toolbar_custom.plugin_order.clear();
    }
}

/// A drop-down's commands (as `workspace::grouped_commands` lists them) in the user's order
/// (#5080). Within each group, the commands the saved order names take its order among the
/// places they hold; any other (a command added since) keeps its place. The group's heading
/// stays on its first command.
pub fn order_grouped<'a>(
    app: &SolveApp,
    tab: &str,
    panel: &str,
    grouped: Vec<(Option<&'static str>, &'a CommandSpec)>,
) -> Vec<(Option<&'static str>, &'a CommandSpec)> {
    let Some(saved) = app.toolbar_custom.menus.get(&key(tab, panel)) else { return grouped };
    let groups = crate::workspace::groups(tab, panel);
    let group_of = |id: &str| groups.iter().position(|g| g.ids.contains(&id));
    let rank = |id: &str| saved.iter().position(|s| s == id);
    let mut out = grouped;
    let mut start = 0;
    while start < out.len() {
        let group = out.get(start).map(|(_, c)| group_of(c.id)).unwrap_or_default();
        let end = (start..out.len()).find(|i| out.get(*i).is_some_and(|(_, c)| group_of(c.id) != group)).unwrap_or(out.len());
        let heading = out.get(start).and_then(|(h, _)| *h);
        let Some(run) = out.get_mut(start..end) else { break };
        let slots: Vec<usize> = (0..run.len()).filter(|i| run.get(*i).is_some_and(|(_, c)| rank(c.id).is_some())).collect();
        let mut named: Vec<_> = slots.iter().filter_map(|i| run.get(*i).map(|(_, c)| *c)).collect();
        named.sort_by_key(|c| rank(c.id));
        for (slot, c) in slots.iter().zip(named) {
            if let Some(entry) = run.get_mut(*slot) {
                entry.1 = c;
            }
        }
        for (i, entry) in run.iter_mut().enumerate() {
            entry.0 = if i == 0 { heading } else { None };
        }
        start = end;
    }
    out
}

/// Which group of `panel`'s drop-down command `id` is in (past the last for one in none).
pub fn group_index(tab: &str, panel: &str, id: &str) -> usize {
    let groups = crate::workspace::groups(tab, panel);
    groups.iter().position(|g| g.ids.contains(&id)).unwrap_or(groups.len())
}

/// Move a command in its panel's drop-down before `before` (None: to the end), within its own
/// group: a place in another group moves it to the nearest end of its own (#5080).
/// Whether `id` is one of `panel`'s own commands, which [`move_in_menu`] can reorder. A command
/// pinned there from another panel is shown in its drop-down but keeps its place (#5080).
pub fn movable_in_menu(tab: &str, panel: &str, id: &str) -> bool {
    panel_lists(tab).iter().any(|(p, cmds, _)| *p == panel && cmds.iter().any(|c| c.id == id))
}

pub fn move_in_menu(app: &mut SolveApp, tab: &str, panel: &str, id: &str, before: Option<&str>) {
    let lists = panel_lists(tab);
    let Some((_, cmds, _)) = lists.iter().find(|(p, ..)| *p == panel) else { return };
    let order: Vec<&str> = order_grouped(app, tab, panel, crate::workspace::grouped_commands(tab, panel, cmds)).iter().map(|(_, c)| c.id).collect();
    if !order.contains(&id) || before == Some(id) {
        return;
    }
    let groups = crate::workspace::groups(tab, panel);
    let group_of = |x: &str| groups.iter().position(|g| g.ids.contains(&x)).unwrap_or(groups.len());
    let own = group_of(id);
    let mut ids: Vec<&str> = order.into_iter().filter(|x| *x != id).collect();
    let first = ids.iter().position(|x| group_of(x) == own);
    let after_last = ids.iter().rposition(|x| group_of(x) == own).map(|i| i + 1);
    let end_of_group = after_last.or(first).unwrap_or_else(|| ids.iter().position(|x| group_of(x) > own).unwrap_or(ids.len()));
    let at = match before.and_then(|b| ids.iter().position(|x| *x == b).map(|i| (i, group_of(b)))) {
        Some((i, g)) if g == own => i,
        Some((_, g)) if g < own => first.unwrap_or(end_of_group),
        _ => end_of_group,
    };
    ids.insert(at.min(ids.len()), id);
    app.toolbar_custom.menus.insert(key(tab, panel), ids.into_iter().map(str::to_string).collect());
}

/// Every tab's buttons, and the tabs' names and order, back to their defaults
/// (`view.toolbar_reset_all`). Only the Design workspace has a customisable toolbar, so this is
/// the whole workspace. Hidden tabs stay hidden.
pub fn reset_all(app: &mut SolveApp) {
    app.toolbar_custom.tab_names.clear();
    app.toolbar_custom.tab_order.clear();
    let prefix = format!("{WORKSPACE}/");
    app.toolbar_custom.panels.retain(|k, _| !k.starts_with(&prefix));
    app.toolbar_custom.small.retain(|k, _| !k.starts_with(&prefix));
    app.toolbar_custom.menus.retain(|k, _| !k.starts_with(&prefix));
    app.toolbar_custom.plugin_unpinned.clear();
    app.toolbar_custom.plugin_order.clear();
}

/// The menu of a command (toolbar button, drop-down row, S box row).
pub fn command_items(app: &SolveApp, id: &str) -> Vec<Item> {
    let tab = app.ui.tab.clone();
    let on = pinned_on(app, &tab, id).is_some();
    let listed = crate::drawing_workspace::listed_id(id);
    let fav = app.sbox.pinned.iter().any(|p| p == listed);
    let mut v = Vec::new();
    v.push(if on {
        Item::action("ui.toolbarRemove", "Remove from Toolbar", "close").with(json!({ "command": id }))
    } else {
        Item::action("ui.toolbarPin", "Pin to Toolbar", "plus").with(json!({ "command": id }))
    });
    if let Some(panel) = pinned_on(app, &tab, id) {
        let small = in_gallery(app, &tab, panel, id);
        let label = if small { "Show Large" } else { "Show Small" };
        v.push(Item::action("ui.toolbarSize", label, "settings").with(json!({ "command": id, "small": !small })));
    }
    v.push(
        Item::action("ui.shortcutPin", if fav { "Unpin from Shortcuts" } else { "Pin to Shortcuts" }, "status_pin").with(json!({ "command": id })),
    );
    // The application bar's quick-access buttons (#10223).
    v.push(if app.toolbar_custom.quick_access.iter().any(|q| q == id) {
        Item::action("ui.quickAccessRemove", "Remove from Quick Access", "close").with(json!({ "command": id }))
    } else {
        Item::action("ui.quickAccessAdd", "Add to Quick Access", "plus").with(json!({ "command": id }))
    });
    v.push(Item::action("ui.shortcutKey", "Change Keyboard Shortcut…", "settings").with(json!({ "command": id })));
    v.push(Item::sep());
    v.push(Item::action("ui.toolbarCustomize", "Customize Toolbar…", "settings"));
    v.push(Item::action("ui.toolbarReset", "Reset Toolbar", "restore").with(json!({ "tab": tab })));
    v
}

/// The toolbar's own menu (right-click on its empty space or a tab): every tab that can be shown
/// or hidden, ticked when on, then the button customisation of the selected tab.
pub fn toolbar_items(app: &SolveApp) -> Vec<Item> {
    let mut v = Vec::new();
    if !crate::render_workspace::active(app) {
        v.push(Item::heading(tr!(app, "prefs.toolbar_tabs")));
        for tab in crate::workspace::choosable_tabs() {
            let on = crate::workspace::tab_turned_on(app, tab);
            // The row reads as the tab does, in every language.
            let item = Item::action("ui.toolbarTab", &crate::toolbar::tab_title(app, tab), crate::workspace::tab_icon(tab))
                .with(json!({ "tab": tab, "shown": !on }));
            v.push(if on { item.key("current") } else { item });
        }
        // With every tab hidden there is no tab to customise.
        v.push(Item::sep());
        // Fold the ribbon to its tab row, or show it whole again (#10112).
        let on = app.preferences.ribbon_tabs_only;
        let item = crate::context_menu::cmd(app, "view.ribbon_tabs_only", "Ribbon Tabs Only").with(json!({ "on": !on }));
        let item = crate::context_menu::checked_choice(app, item, &json!(on));
        v.push(if on { item.key("") } else { item });
        if !crate::workspace::visible_tabs(app).contains(&app.ui.tab.as_str()) {
            return v;
        }
        v.push(Item::sep());
    }
    v.push(Item::action("ui.toolbarCustomize", "Customize Toolbar…", "settings"));
    v.push(Item::action("ui.toolbarReset", "Reset Toolbar", "restore").with(json!({ "tab": app.ui.tab })));
    v
}

/// Run a toolbar item from a menu.
pub fn run(app: &mut SolveApp, action: &str, p: &Value) {
    let tab = p.get("tab").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| app.ui.tab.clone());
    let id = p.get("command").and_then(Value::as_str).unwrap_or("");
    match action {
        "ui.toolbarPin" => {
            if let Err(e) = pin(app, &tab, id) {
                app.set_status(e, true);
            }
        }
        "ui.toolbarRemove" => remove(app, &tab, id),
        "ui.toolbarSize" => set_small(app, &tab, id, p.get("small").and_then(Value::as_bool).unwrap_or(false)),
        "ui.toolbarReset" => reset(app, &tab),
        "ui.toolbarCustomize" => app.toolbar_custom.customizing = true,
        "ui.toolbarTab" => crate::workspace::set_tab_shown(app, &tab, p.get("shown").and_then(Value::as_bool).unwrap_or(true)),
        "ui.shortcutPin" => app.sbox.toggle_pin(id),
        "ui.quickAccessAdd" => {
            if let Err(e) = quick_add(app, id) {
                app.set_status(e, true);
            }
        }
        "ui.quickAccessRemove" => quick_remove(app, id),
        "ui.appBarReset" => app.toolbar_custom.reset_app_bar(),
        "ui.shortcutKey" => crate::keymap::open_for(app, id),
        _ => {}
    }
}

/// Shortcut keys, S box favourites, toolbar and navigation bar as one file (Keyboard Shortcuts › Export).
pub fn export(app: &SolveApp) -> Value {
    json!({ "format": "solidcraft-shortcuts/1", "shortcuts": app.keymap.prefs(), "favourites": app.sbox.pinned, "toolbar": app.toolbar_custom.prefs(),
        "navigation_bar": app.preferences.navigation_bar, "preview_reselect_modifier": app.preferences.preview_reselect_modifier,
        "keyboard_profile": app.preferences.keyboard_profile })
}

/// The largest shortcuts file Import… reads (hostile input; an export is a few tens of KiB).
pub const MAX_IMPORT_BYTES: usize = 1 << 20;

pub fn import(app: &mut SolveApp, v: &Value) -> Result<(), String> {
    if v.get("format").and_then(Value::as_str) != Some("solidcraft-shortcuts/1") {
        return Err("not a SolidCraft shortcuts file".into());
    }
    let navigation_bar = v
        .get("navigation_bar")
        .map(|value| {
            crate::navigation_bar::validate(value)?;
            serde_json::from_value::<crate::navigation_bar::NavigationBar>(value.clone()).map_err(|e| e.to_string())
        })
        .transpose()?;
    let preview_modifier = v
        .get("preview_reselect_modifier")
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(|error| format!("preview modifier: {error}"))?;
    // The keys a file changes are changes from its keyboard profile (#15302); older files have none.
    let keyboard_profile = match v.get("keyboard_profile") {
        None => None,
        Some(Value::String(id)) if id.len() <= 64 => Some(id.clone()),
        Some(_) => return Err("keyboard profile: not a profile name".into()),
    };
    if let Some(bar) = navigation_bar {
        app.preferences.navigation_bar = bar;
    }
    if let Some(id) = keyboard_profile {
        app.preferences.keyboard_profile = id;
    }
    if let Some(binding) = preview_modifier {
        app.preferences.preview_reselect_modifier = binding;
    }
    if let Some(s) = v.get("shortcuts") {
        app.keymap.load(s);
    }
    if let Some(f) = v.get("favourites").and_then(Value::as_array) {
        app.sbox.pinned = crate::shortcut_box::entries(f.iter().take(64).filter_map(|x| x.as_str().map(str::to_string)).collect());
    }
    if let Some(t) = v.get("toolbar") {
        app.toolbar_custom.load(t);
    }
    Ok(())
}

/// A command's icon in the Customize Toolbar list: the one its ribbon button shows right now.
fn row_icon(app: &SolveApp, command: &CommandSpec) -> &'static str {
    crate::render_workspace::interactive_command_info(app, command).icon
}

/// A plugin's own ribbon buttons, as Customize Toolbar lists them on the Model tab: each command
/// button the Plugins menu can pin or remove (#34988). A plugin's declared group button has no
/// pin of its own and stays on the ribbon, so it has no row.
fn plugin_rows(app: &SolveApp, tab: &str) -> Vec<crate::plugin_menu::RibbonButton> {
    if tab != "MODEL" {
        return Vec::new();
    }
    crate::plugin_menu::ribbon_buttons(app).into_iter().filter(|b| b.id.starts_with(crate::plugin_menu::RIBBON_PREFIX)).collect()
}

/// Customize Toolbar: every command of the tab's panels with a check box (on the toolbar or
/// not) and its ribbon icon, then on the Model tab each plugin command's button
/// ([`plugin_rows`]), how to drag them, and Reset Toolbar.
pub fn window(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.toolbar_custom.customizing {
        return;
    }
    let tab = app.ui.tab.clone();
    let plugins = plugin_rows(app, &tab);
    let mut plugin_pins: Vec<(String, bool)> = Vec::new();
    let mut changes: Vec<(&'static str, bool)> = Vec::new();
    let mut sizes: Vec<(&'static str, bool)> = Vec::new();
    let mut reset_tab = false;
    let mut ask_all = false;
    let t = solidcraft_theme::Tokens::get();
    // This long card grows as sections open. A top-left pivot keeps its controls at their
    // published positions instead of shifting them after egui measures the taller content.
    let origin =
        egui::pos2((ctx.content_rect().center().x - t.form_card_width).max(ctx.content_rect().left()), ctx.content_rect().top() + t.space_24 * 2.0);
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_toolbar_customize"), "settings", solidcraft_ui_text::tr_label("Customize Toolbar"))
            .placed(egui::Align2::LEFT_TOP, origin)
            .cards(2.0)
            .actions("", "ui.close", None)
            .show_with_left(
                ctx,
                true,
                |ui| {
                    ui_kit::text(ui, &tr!("toolbar.customize_note", tab = app.tr_label(&tab)), ui_kit::Text::Note("customize"));
                    egui::ScrollArea::vertical()
                        .max_height(
                            (ctx.content_rect().height() - solidcraft_theme::Tokens::get().control_height * 8.0)
                                .min(solidcraft_theme::Tokens::get().control_height * 20.0),
                        )
                        .show(ui, |ui| {
                            for (panel, cmds, n) in panel_lists_for(app, &tab) {
                                if cmds.is_empty() {
                                    continue;
                                }
                                ui_kit::section(ui, panel, app.tr_label(panel), true, |ui| {
                                    let shown = buttons(app, &tab, panel, &cmds, n);
                                    for c in &cmds {
                                        let mut on = shown.iter().any(|b| b.id == c.id) || pinned_on(app, &tab, c.id).is_some();
                                        ui.horizontal(|ui| {
                                            let r = ui_kit::checkbox_icon(ui, app.tr_command(c.id, c.label), row_icon(app, c), &mut on);
                                            crate::scenario::publish_handle(&format!("customize:{}", c.id), r.rect.center());
                                            if r.changed() {
                                                changes.push((c.id, on));
                                            }
                                            // Small: an icon cell of the panel's gallery instead of a large button.
                                            if on {
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    let mut small = in_gallery(app, &tab, panel, c.id);
                                                    let r = ui_kit::checkbox(ui, solidcraft_ui_text::tr_label("Small"), &mut small);
                                                    crate::scenario::publish_handle(&format!("customize:small:{}", c.id), r.rect.center());
                                                    if r.changed() {
                                                        sizes.push((c.id, small));
                                                    }
                                                });
                                            }
                                        });
                                    }
                                });
                            }
                            // The same pin as the Plugins menu's Remove from Toolbar.
                            if !plugins.is_empty() {
                                ui_kit::section(ui, "customize_plugins", tr!(app, "ui.plugins"), true, |ui| {
                                    for b in &plugins {
                                        let mut on = app.toolbar_custom.plugin_pinned(&b.id);
                                        // Named as its ribbon button is, so the two can be matched.
                                        let r = ui_kit::checkbox_icon(ui, &b.label, &b.icon, &mut on);
                                        crate::scenario::publish_handle(&format!("customize:{}", b.id), r.rect.center());
                                        if r.changed() {
                                            plugin_pins.push((b.id.clone(), on));
                                        }
                                    }
                                });
                            }
                        });
                },
                |ui| {
                    let reset = ui_kit::button(ui, solidcraft_ui_text::tr_label("Reset Toolbar"), ui_kit::Button::Normal);
                    crate::scenario::publish_target("customize:reset", reset.rect);
                    reset_tab |= reset.clicked();
                    let reset_all = ui_kit::button(ui, tr!(app, "toolbar.reset_all_tabs"), ui_kit::Button::Normal);
                    crate::scenario::publish_target("customize:reset_all", reset_all.rect);
                    ask_all |= reset_all.clicked();
                },
            );
    for (id, on) in changes {
        if on {
            if let Err(e) = pin(app, &tab, id) {
                app.set_status(e, true);
            }
        } else {
            remove(app, &tab, id);
        }
    }
    for (id, small) in sizes {
        set_small(app, &tab, id, small);
    }
    for (id, on) in plugin_pins {
        if app.toolbar_custom.plugin_pinned(&id) != on {
            app.toolbar_custom.toggle_plugin_pin(&id);
        }
    }
    if reset_tab {
        reset(app, &tab);
    }
    app.toolbar_custom.confirm_reset_all |= ask_all;
    app.toolbar_custom.customizing = !closed && action != ui_kit::Action::Cancel;
    if !app.toolbar_custom.customizing {
        app.toolbar_custom.confirm_reset_all = false;
    }
    confirm_reset_all(app, ctx);
}

/// Asks before Reset All Tabs; Reset runs `view.toolbar_reset_all`, Cancel keeps every button.
fn confirm_reset_all(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.toolbar_custom.confirm_reset_all {
        return;
    }
    let (closed, action) =
        ui_kit::Confirm::new(egui::Id::unique("sc_toolbar_reset_confirm"), "restore", solidcraft_ui_text::tr_label("Reset Toolbar"))
            .tone(ui_kit::Tone::Warning)
            .actions(tr!(app, "toolbar.reset"), "Cancel", None)
            .show(ctx, true, |ui| {
                ui_kit::text(ui, tr!(app, "toolbar.reset_all_tabs_confirm"), ui_kit::Text::Report("reset", false));
            });
    match action {
        ui_kit::Action::Ok => {
            app.toolbar_custom.confirm_reset_all = false;
            if let Err(e) = app.run("view.toolbar_reset_all", json!({})) {
                app.set_status(e, true);
            }
        }
        ui_kit::Action::Cancel => app.toolbar_custom.confirm_reset_all = false,
        _ if closed => app.toolbar_custom.confirm_reset_all = false,
        _ => {}
    }
}

#[cfg(test)]
mod row_icon_tests {
    use super::*;
    use crate::scenario::Harness;

    /// A row shows the icon its ribbon button shows, also while the command's state changes it:
    /// Play History shows Stop while History plays.
    #[test]
    fn a_row_follows_the_ribbon_icon_of_play_history() {
        let mut h = Harness::new();
        h.app.home.open = false;
        for corner in [[0, 0, 0], [30, 0, 0]] {
            h.app.run("solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10})).unwrap();
        }
        h.app.run("timeline.roll_to", json!({"position": 0})).unwrap();
        let command = solidcraft_engine_app::find_command("timeline.play").unwrap();
        assert_eq!(row_icon(&h.app, command), "timeline_play");
        h.app.start(command.id);
        assert!(h.app.timeline_playback.is_some(), "History plays");
        assert_eq!(row_icon(&h.app, command), "timeline_stop");
        assert_eq!(row_icon(&h.app, command), crate::render_workspace::interactive_command_info(&h.app, command).icon);
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn app_bar_context_menu_rows_edit_the_saved_list() {
        use crate::context_menu::{Target, items, run_item};
        use ui_kit::app_bar_items::Zone;
        let mut h = crate::scenario::Harness::new();
        let target = Target::AppBar { id: Some("save".into()) };
        let rows = items(&h.app, &target);
        assert_eq!(rows.iter().filter(|r| !r.is_sep()).count(), 6);
        for (action, zone) in [("end", Zone::End), ("start", Zone::Start)] {
            let row = rows.iter().find(|r| r.params.as_ref().and_then(|p| p.get("action")).and_then(Value::as_str) == Some(action)).unwrap();
            run_item(&mut h.app, row, egui::Pos2::ZERO);
            assert_eq!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().zone, zone);
        }
        let hide = rows.iter().find(|r| r.params.as_ref().and_then(|p| p.get("action")).and_then(Value::as_str) == Some("hide")).unwrap();
        run_item(&mut h.app, hide, egui::Pos2::ZERO);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().shown);
        for id in ["logo", "tabs", "more", "captions", "managed", "offered"] {
            let rows = items(&h.app, &Target::AppBar { id: Some(id.into()) });
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, "ui.appBarCustomize");
        }
        let empty = items(&h.app, &Target::AppBar { id: None });
        let file_rows = items(&h.app, &Target::AppBar { id: Some("file".into()) });
        assert!(!file_rows[0].enabled, "File can move but Hide is disabled");
        run_item(&mut h.app, &file_rows[0], egui::Pos2::ZERO);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "file").unwrap().shown);
        assert_eq!(empty.len(), 2);
        run_item(&mut h.app, empty.iter().find(|r| r.id == "ui.appBarReset").unwrap(), egui::Pos2::ZERO);
        assert_eq!(h.app.toolbar_custom.app_bar, ui_kit::app_bar_items::Layout::default());
        run_item(&mut h.app, &empty[0], egui::Pos2::ZERO);
        assert!(h.app.toolbar_custom.app_bar_customizing);
    }

    #[test]
    fn app_bar_migrates_old_quick_access_and_preserves_future_toolbar_keys() {
        solidcraft_engine_app::install();
        let mut legacy = ToolbarCustom::default();
        legacy.load(&json!({"DESIGN/future/panel":["future.command"],"future_setting":{"keep":true}}));
        assert_eq!(legacy.prefs()["future_setting"], json!({"keep":true}));
        for quick in [json!([]), json!(["solid.box", "future.command", "solid.box"])] {
            let mut custom = ToolbarCustom::default();
            custom.load(&json!({"version":3,"quick_access":quick,"future_setting":{"keep":true},"panels":{"OTHER/future/panel":["future.command"]}}));
            assert_eq!(custom.app_bar, ui_kit::app_bar_items::Layout::default_for(custom.quick_access.iter().map(String::as_str)));
            let value = custom.prefs();
            assert_eq!(value["version"], 4);
            assert_eq!(value["future_setting"], json!({"keep":true}));
            let mut loaded = ToolbarCustom::default();
            loaded.load(&value);
            assert_eq!(custom, loaded);
        }
    }

    #[test]
    fn app_bar_apply_export_import_and_reset_share_the_saved_list() {
        let mut h = crate::scenario::Harness::new();
        quick_add(&mut h.app, "solid.box").unwrap();
        let mut layout = h.app.toolbar_custom.app_bar.clone();
        layout.items.reverse();
        layout.items[0].shown = false;
        layout.items.push(ui_kit::app_bar_items::Placement { id: "future:item".into(), zone: ui_kit::app_bar_items::Zone::End, shown: false });
        h.app.toolbar_custom.apply_app_bar(layout.clone());
        let exported = export(&h.app);
        h.app.toolbar_custom.reset_app_bar();
        import(&mut h.app, &exported).unwrap();
        assert_eq!(h.app.toolbar_custom.app_bar, layout);
        run(&mut h.app, "ui.appBarReset", &json!({}));
        assert_eq!(h.app.toolbar_custom.app_bar, ui_kit::app_bar_items::Layout::default_for(["solid.box"]));
        assert_eq!(h.app.toolbar_custom.quick_access, ["solid.box"]);
        assert!(h.app.dialog.is_none());
    }

    #[test]
    fn quick_access_add_remove_and_reorder_keep_placements_in_step() {
        let mut h = crate::scenario::Harness::new();
        quick_add(&mut h.app, "solid.box").unwrap();
        quick_add(&mut h.app, "solid.fillet").unwrap();
        quick_add(&mut h.app, "solid.box").unwrap();
        let defaults = ui_kit::app_bar_items::Layout::default_for(h.app.toolbar_custom.quick_access.iter().map(String::as_str));
        h.app.toolbar_custom.app_bar.move_before("quick:solid.fillet", ui_kit::app_bar_items::Zone::Start, Some("quick:solid.box"), &defaults);
        let quick: Vec<_> = h.app.toolbar_custom.app_bar.items.iter().filter_map(|p| p.id.strip_prefix("quick:")).collect();
        assert_eq!(quick, ["solid.fillet", "solid.box"]);
        quick_remove(&mut h.app, "solid.fillet");
        assert!(!h.app.toolbar_custom.app_bar.items.iter().any(|p| p.id == "quick:solid.fillet"));
        assert_eq!(h.app.toolbar_custom.quick_access, ["solid.box"]);
    }

    /// Each tab's panel lists are worked out once and come back the same as worked out anew,
    /// for every tab the ribbon has (and an unknown one).
    #[test]
    fn panel_lists_are_kept_and_match_the_registry() {
        solidcraft_engine_app::install();
        let tabs: std::collections::BTreeSet<&str> = crate::workspace::SECTIONS.iter().map(|s| s.tab).chain(["NO SUCH TAB"]).collect();
        let ids = |l: &PanelLists| l.iter().map(|(p, cmds, n)| (*p, cmds.iter().map(|c| c.id).collect::<Vec<_>>(), *n)).collect::<Vec<_>>();
        for tab in tabs {
            let fresh = panel_lists_of(tab);
            assert_eq!(ids(&panel_lists(tab)), ids(&fresh), "{tab}");
            assert_eq!(ids(&panel_lists(tab)), ids(&fresh), "{tab}, kept");
        }
    }

    #[test]
    fn legacy_pins_split_merge_and_preserve_removals_and_unknown_keys() {
        solidcraft_engine_app::install();
        let mut custom = ToolbarCustom::default();
        custom.load(&json!({
            "DESIGN/SOLID/CREATE":["solid.hole","solid.revolve","solid.move"],
            "DESIGN/PLASTIC/CREATE":["plastic.boss","plastic.rest","sketch.create"],
            "DESIGN/SOLID/MODIFY":["solid.chamfer"],
            "DESIGN/UTILITIES/SELECT":[],
            "DESIGN/future/panel":["future.command"],
            "OTHER/SOLID/CREATE":["solid.extrude"]
        }));
        let create = &custom.panels["DESIGN/MODEL/CREATE"];
        assert_eq!(create, &["plastic.boss", "plastic.rest", "solid.hole", "solid.revolve"]);
        assert!(!create.iter().any(|id| id == "solid.extrude"));
        assert!(custom.panels["DESIGN/MODEL/ARRANGE"].contains(&"solid.move".into()));
        assert!(!custom.panels["DESIGN/MODEL/MODIFY"].contains(&"solid.fillet".into()));
        assert!(custom.panels["DESIGN/MODEL/MODIFY"].contains(&"solid.chamfer".into()));
        assert_eq!(custom.panels["DESIGN/future/panel"], vec!["future.command"]);
        assert!(custom.panels.contains_key("OTHER/SOLID/CREATE"));
        assert!(!custom.panels.contains_key("DESIGN/SOLID/CREATE"));
        let saved = custom.prefs();
        let mut reloaded = ToolbarCustom::default();
        reloaded.load(&saved);
        assert_eq!(custom, reloaded, "migration runs once, even for unchanged SKETCH/SURFACE keys");
    }

    #[test]
    fn empty_old_panels_keep_default_button_removals() {
        solidcraft_engine_app::install();
        let mut custom = ToolbarCustom::default();
        custom.load(&json!({"DESIGN/SOLID/CREATE":[],"DESIGN/SKETCH/CONSTRAINTS":[],"DESIGN/PLASTIC/SETUP":[]}));
        assert!(!custom.panels["DESIGN/MODEL/SKETCH"].contains(&"sketch.create".into()));
        assert!(!custom.panels["DESIGN/MODEL/CREATE"].contains(&"solid.extrude".into()));
        assert!(!custom.panels["DESIGN/MANAGE/RULES"].contains(&"plastic.manage_rules".into()));
        assert_eq!(custom.panels["DESIGN/SKETCH/CONSTRAIN"], vec!["sketch.dimension"]);
    }
}

#[cfg(test)]
mod tab_name_tests {
    use super::*;

    #[test]
    fn renamed_and_reordered_tabs_show_everywhere_and_survive_saving() {
        solidcraft_engine_app::install();
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.sketch_tab_always = true;
        h.app.preferences.hidden_toolbar_tabs = vec!["INSERT".into()];
        let usual = crate::workspace::visible_tabs(&h.app);
        h.app.toolbar_custom.load(&json!({
            "version": 4,
            "tab_names": {"MODEL": "  Features ", "INSPECT": "Evaluate", "SURFACE": "", "VIEW": "x".repeat(MAX_TAB_NAME + 1), "ANNOTATE": "a\nb"},
            "tab_order": ["MODEL", "SURFACE", "INSPECT", "MODEL", "NOT A TAB", "INSERT"],
        }));
        let custom = &h.app.toolbar_custom;
        assert_eq!(custom.tab_names.len(), 2, "empty, overlong and multi-line names are dropped: {:?}", custom.tab_names);
        assert_eq!(custom.tab_names["MODEL"], "Features", "a name is trimmed");
        assert_eq!(custom.tab_order, ["MODEL", "SURFACE", "INSPECT", "NOT A TAB", "INSERT"], "each tab once");
        assert!(!custom.extra.contains_key("tab_names") && !custom.extra.contains_key("tab_order"), "known keys aren't kept as unknown");
        let tabs = crate::workspace::visible_tabs(&h.app);
        assert_eq!(tabs[..4], ["MODEL", "SKETCH", "SURFACE", "INSPECT"], "listed tabs first, Sketch after Model");
        assert!(!tabs.contains(&"INSERT"), "a hidden tab stays hidden");
        let rest: Vec<_> = usual.iter().filter(|t| !matches!(**t, "MODEL" | "SKETCH" | "SURFACE" | "INSPECT")).collect();
        assert_eq!(tabs[4..].iter().collect::<Vec<_>>(), rest, "the others keep their usual order");
        assert_eq!(crate::toolbar::tab_title(&h.app, "MODEL"), "Features");
        assert_eq!(crate::toolbar::tab_title(&h.app, "SURFACE"), crate::toolbar::ribbon_label(&h.app, "SURFACE"));
        let menu = toolbar_items(&h.app);
        assert!(menu.iter().any(|item| item.label == "Features"), "the toolbar's menu names the tab as its tab does");
        let saved = h.app.toolbar_custom.prefs();
        let mut reloaded = ToolbarCustom::default();
        reloaded.load(&saved);
        assert_eq!(reloaded.tab_names, h.app.toolbar_custom.tab_names);
        assert_eq!(reloaded.tab_order, h.app.toolbar_custom.tab_order);
        reset_all(&mut h.app);
        assert!(h.app.toolbar_custom.tab_names.is_empty() && h.app.toolbar_custom.tab_order.is_empty());
        assert_eq!(crate::workspace::visible_tabs(&h.app), usual, "Reset All puts the tabs back");
        assert!(ToolbarCustom::default().prefs().get("tab_names").is_none(), "nothing saved until a tab is renamed");
    }
}

#[cfg(test)]
mod plugin_pin_tests {
    use super::*;

    #[test]
    fn plugin_commands_start_pinned_and_keep_individual_choices_in_toolbar_preferences() {
        let measure = "plugin_entry:workshop-helper:measure";
        let report = "plugin_entry:workshop-helper:report";
        let added_later = "plugin_entry:workshop-helper:calibrate";
        let mut settings = ToolbarCustom::default();
        assert!(settings.plugin_pinned(measure) && settings.plugin_pinned(report));
        settings.toggle_plugin_pin(measure);
        assert!(!settings.plugin_pinned(measure));
        assert!(settings.plugin_pinned(report));

        let saved = settings.prefs();
        assert_eq!(saved["version"], 4, "pin state coexists with the current application-bar layout");
        assert!(saved.get("app_bar").is_some(), "retain upstream application-bar customisation");
        let mut reloaded = ToolbarCustom::default();
        reloaded.load(&saved);
        assert!(!reloaded.extra.contains_key("plugin_unpinned"), "known pin state must not be stored as an unknown toolbar key");
        assert!(!reloaded.plugin_pinned(measure), "disabled or updated plugins keep their pin choices");
        assert!(reloaded.plugin_pinned(report));
        assert!(reloaded.plugin_pinned(added_later), "a new entry starts pinned");
        reloaded.toggle_plugin_pin(measure);
        assert!(reloaded.plugin_pinned(measure));

        let mut old = ToolbarCustom::default();
        old.load(&json!({"version": 3, "panels": {}, "quick_access": []}));
        assert!(old.plugin_pinned(measure), "old toolbar settings retain all plugin buttons");
    }

    #[test]
    fn plugin_pin_settings_ignore_unrelated_or_oversized_ids() {
        let mut settings = ToolbarCustom::default();
        settings.load(&json!({"version": 3, "plugin_unpinned": [
            "solid.box", "plugin_entry:workshop:run",
            format!("plugin_entry:{}", "x".repeat(300))
        ]}));
        assert_eq!(settings.plugin_unpinned.len(), 1);
        assert!(!settings.plugin_pinned("plugin_entry:workshop:run"));
        assert!(settings.plugin_pinned("solid.box"));
    }

    /// Customize Toolbar lists a plugin's command buttons on the Model tab (#34988): clearing a
    /// row's check box takes that button off the ribbon, as the Plugins menu's pin does, and
    /// ticking it puts the button back. Other tabs have no plugin buttons, so no rows.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn customize_toolbar_lists_plugin_buttons_and_removes_them_from_the_ribbon() {
        use crate::scenario::{Harness, handle_at, rect_of};
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1800, "height": 1000}));
        let root = h.dir.join("customize-plugin-buttons");
        let package = root.join("toolbox");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("entry.wasm"), []).unwrap();
        let manifest = json!({
            "id":"toolbox", "name":"Toolbox", "version":"1.0", "capabilities":["commands@0.1"],
            "runtime":{"module":"entry.wasm","commands":[],"entries":[{"name":"one","effect":"read"},{"name":"two","effect":"read"}]}
        });
        std::fs::write(package.join("plugin.json"), manifest.to_string()).unwrap();
        h.app.session.plugin_state.plugins_dir = Some(root);
        crate::plugin_menu::refresh(&mut h.app);
        let one = "plugin_entry:toolbox:one";
        let two = "plugin_entry:toolbox:two";
        assert_eq!(plugin_rows(&h.app, "MODEL").iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), [one, two]);
        assert!(plugin_rows(&h.app, "INSPECT").is_empty());

        h.app.ui.tab = "MODEL".into();
        h.app.toolbar_custom.customizing = true;
        h.frames(3);
        // The plugin rows come last: scroll the list to its end (scrolling past it does nothing).
        let footer = rect_of("dialog:footer").unwrap();
        let body = footer.center_top() - egui::vec2(0.0, 120.0);
        for _ in 0..20 {
            h.call("ui.scroll", json!({"x": body.x, "y": body.y, "delta": -1000}));
            h.frames(3);
        }
        let row = handle_at(&format!("customize:{one}")).expect("the plugin's button has a row");
        assert!(row.y < footer.top(), "the row is in view above the footer: {row:?} {footer:?}");
        assert!(handle_at(&format!("customize:{two}")).is_some());

        h.call("ui.click", json!({"x": row.x, "y": row.y}));
        h.frames(2);
        assert!(!h.app.toolbar_custom.plugin_pinned(one), "clearing the row takes the button off the ribbon");
        assert!(h.app.toolbar_custom.plugin_pinned(two), "the other button stays");
        assert!(h.app.toolbar_custom.customizing, "the window stays open");

        let row = handle_at(&format!("customize:{one}")).unwrap();
        h.call("ui.click", json!({"x": row.x, "y": row.y}));
        h.frames(2);
        assert!(h.app.toolbar_custom.plugin_pinned(one), "ticking the row puts the button back");
    }

    /// #37112: a plugin's button dragged to another place in the Plugins group stays there after
    /// a restart. It can't leave the group, and Reset Toolbar puts every button back.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn plugin_buttons_are_dragged_into_another_order_that_is_kept() {
        use crate::scenario::{Harness, handle_at};
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 2400, "height": 1000}));
        let root = h.dir.join("plugin-button-order");
        let install = |plugin: &str, entries: &[&str]| {
            let package = root.join(plugin);
            std::fs::create_dir_all(&package).unwrap();
            std::fs::write(package.join("entry.wasm"), []).unwrap();
            let entries: Vec<Value> = entries.iter().map(|name| json!({"name": name, "effect": "read"})).collect();
            let manifest = json!({
                "id": plugin, "name": plugin, "version": "1.0", "capabilities": ["commands@0.1"],
                "runtime": {"module": "entry.wasm", "commands": [], "entries": entries}
            });
            std::fs::write(package.join("plugin.json"), manifest.to_string()).unwrap();
        };
        install("gauges", &["one", "two"]);
        install("toolbox", &["three", "four"]);
        h.app.session.plugin_state.plugins_dir = Some(root.clone());
        crate::plugin_menu::refresh(&mut h.app);
        h.app.home.open = false;
        h.app.ui.tab = "MODEL".into();
        h.frames(3);
        let names = ["gauges:one", "gauges:two", "toolbox:three", "toolbox:four"];
        // The buttons as they stand on the ribbon, from left to right.
        let shown = || {
            let mut at: Vec<(f32, &str)> =
                names.iter().filter_map(|name| Some((handle_at(&format!("button:plugin_entry:{name}"))?.x, *name))).collect();
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            at.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
        };
        let drag = |h: &mut Harness, from: &str, to: &str| {
            let from = handle_at(&format!("button:plugin_entry:{from}")).unwrap();
            let to = handle_at(to).unwrap();
            h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]]})).unwrap();
            h.frames(3);
        };
        assert_eq!(shown(), names);

        drag(&mut h, "toolbox:four", "button:plugin_entry:gauges:one");
        assert_eq!(shown(), ["toolbox:four", "gauges:one", "gauges:two", "toolbox:three"], "dropped before the first button");
        drag(&mut h, "gauges:one", "ribbon:section:MODEL:PLUGINS");
        let order = ["toolbox:four", "gauges:two", "toolbox:three", "gauges:one"];
        assert_eq!(shown(), order, "dropped on the group's label: last");

        let panels = h.app.toolbar_custom.panels.clone();
        drag(&mut h, "gauges:two", "button:solid.shell");
        assert_eq!(shown(), order, "a plugin's button stays in its group");
        assert_eq!(h.app.toolbar_custom.panels, panels);

        // A restart reads the saved settings.
        let saved = h.app.toolbar_custom.prefs();
        h.app.toolbar_custom = ToolbarCustom::default();
        h.frames(2);
        assert_eq!(shown(), names);
        h.app.toolbar_custom.load(&saved);
        h.frames(2);
        assert_eq!(shown(), order);

        // A plugin that is off for a while keeps its buttons' places, also when others move.
        std::fs::rename(root.join("toolbox"), h.dir.join("toolbox-away")).unwrap();
        crate::plugin_menu::refresh(&mut h.app);
        h.frames(3);
        assert_eq!(shown(), ["gauges:two", "gauges:one"]);
        drag(&mut h, "gauges:one", "button:plugin_entry:gauges:two");
        assert_eq!(shown(), ["gauges:one", "gauges:two"]);
        std::fs::rename(h.dir.join("toolbox-away"), root.join("toolbox")).unwrap();
        crate::plugin_menu::refresh(&mut h.app);
        h.frames(3);
        assert_eq!(shown(), ["toolbox:four", "gauges:one", "gauges:two", "toolbox:three"]);

        reset(&mut h.app, "MODEL");
        h.frames(2);
        assert_eq!(shown(), names);
        assert!(h.app.toolbar_custom.prefs().get("plugin_order").is_none(), "nothing is saved without an own order");
    }

    #[test]
    fn a_saved_plugin_order_keeps_only_plugin_buttons_each_once() {
        let mut settings = ToolbarCustom::default();
        settings.load(&json!({"version": 4, "plugin_order": [
            "plugin_entry:workshop:run", "solid.box", 7, "plugin_group:workshop:0", "plugin_entry:workshop:run",
            format!("plugin_entry:{}", "x".repeat(300))
        ]}));
        assert_eq!(settings.plugin_order, ["plugin_entry:workshop:run", "plugin_group:workshop:0"]);
        assert!(!settings.extra.contains_key("plugin_order"));
        settings.load(&json!({"version": 4, "plugin_order": "plugin_entry:workshop:run"}));
        assert!(settings.plugin_order.is_empty());
    }

    /// A long list of buttons whose plugins are gone doesn't push one that is there out of the order.
    #[test]
    fn a_full_plugin_order_drops_absent_buttons_only() {
        let id = |name: &str, n: usize| format!("plugin_entry:{name}:{n}");
        let shown: Vec<String> = (0..3).map(|n| id("here", n)).collect();
        assert_eq!(
            with_absent(shown.clone(), &[id("gone", 0), id("here", 0), id("gone", 1), id("here", 2)]),
            [id("gone", 0), id("here", 0), id("gone", 1), id("here", 1), id("here", 2)]
        );
        let saved: Vec<String> = (0..MAX_PLUGIN_ORDER).map(|n| id("gone", n)).collect();
        let order = with_absent(shown.clone(), &saved);
        assert_eq!(order.len(), MAX_PLUGIN_ORDER);
        assert_eq!(order.iter().filter(|x| shown.contains(x)).collect::<Vec<_>>(), shown.iter().collect::<Vec<_>>());
    }

    #[test]
    fn all_unpinned_plugin_commands_survive_preference_reload() {
        let mut settings = ToolbarCustom::default();
        for n in 0..=1000 {
            settings.toggle_plugin_pin(&format!("plugin_entry:workshop:command-{n}"));
        }
        let mut restored = ToolbarCustom::default();
        restored.load(&settings.prefs());
        assert_eq!(restored.plugin_unpinned.len(), 1001);
        for n in 0..=1000 {
            assert!(!restored.plugin_pinned(&format!("plugin_entry:workshop:command-{n}")));
        }
    }
}

#[cfg(test)]
mod menu_order_tests {
    use super::*;

    /// A tab panel's drop-down ids as the menu shows them.
    fn menu(app: &SolveApp, tab: &str, panel: &str) -> Vec<&'static str> {
        let lists = panel_lists(tab);
        let cmds = &lists.iter().find(|(p, ..)| *p == panel).unwrap().1;
        order_grouped(app, tab, panel, crate::workspace::grouped_commands(tab, panel, cmds)).iter().map(|(_, c)| c.id).collect()
    }

    /// #5080: a command moves before another one of its menu; the order is saved with the
    /// toolbar (only once a menu changed), comes back on load and goes with Reset Toolbar.
    #[test]
    fn a_menu_command_moves_and_the_order_is_kept() {
        let mut h = crate::scenario::Harness::new();
        let before = menu(&h.app, "MODEL", "CREATE");
        assert!(!h.app.toolbar_custom.prefs().as_object().unwrap().contains_key("menus"), "nothing saved while no menu changed");
        move_in_menu(&mut h.app, "MODEL", "CREATE", "solid.sphere", Some("solid.extrude"));
        let after = menu(&h.app, "MODEL", "CREATE");
        assert_eq!(after.first(), Some(&"solid.sphere"));
        assert_eq!(after.len(), before.len());
        move_in_menu(&mut h.app, "MODEL", "CREATE", "solid.extrude", None);
        assert_eq!(menu(&h.app, "MODEL", "CREATE").last(), Some(&"solid.extrude"), "None: to the end");
        let mut reloaded = ToolbarCustom::default();
        reloaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(reloaded, h.app.toolbar_custom);
        reset(&mut h.app, "MODEL");
        assert_eq!(menu(&h.app, "MODEL", "CREATE"), before, "Reset Toolbar restores the order");
        move_in_menu(&mut h.app, "MODEL", "CREATE", "solid.sphere", Some("solid.extrude"));
        reset_all(&mut h.app);
        assert_eq!(menu(&h.app, "MODEL", "CREATE"), before, "Reset All Tabs restores the order");
    }

    /// In a menu with group headings (MODEL MODIFY), a command stays in its group: a place in
    /// a later group puts it at its group's end, an earlier one at its start; headings stay on
    /// each group's first command.
    #[test]
    fn a_menu_command_stays_in_its_group() {
        let mut h = crate::scenario::Harness::new();
        move_in_menu(&mut h.app, "MODEL", "MODIFY", "solid.fillet", Some("solid.shell"));
        let ids = menu(&h.app, "MODEL", "MODIFY");
        assert_eq!(ids.get(..3), Some(&["solid.chamfer", "solid.vertex_chamfer", "solid.fillet"][..]), "{ids:?}");
        move_in_menu(&mut h.app, "MODEL", "MODIFY", "solid.scale", Some("solid.chamfer"));
        let ids = menu(&h.app, "MODEL", "MODIFY");
        let shell = ids.iter().position(|id| *id == "solid.shell").unwrap();
        assert_eq!(ids.get(shell - 1), Some(&"solid.scale"), "to the start of its own group: {ids:?}");
        let lists = panel_lists("MODEL");
        let cmds = &lists.iter().find(|(p, ..)| *p == "MODIFY").unwrap().1;
        let grouped = order_grouped(&h.app, "MODEL", "MODIFY", crate::workspace::grouped_commands("MODEL", "MODIFY", cmds));
        let headings: Vec<_> = grouped.iter().filter_map(|(h, c)| h.map(|h| (h, c.id))).collect();
        assert_eq!(headings.first(), Some(&("Edges", "solid.chamfer")));
        assert!(headings.contains(&("Bodies", "solid.scale")), "{headings:?}");
    }

    /// A command the saved order doesn't name (added in a later version) keeps its built-in
    /// place; an unknown saved id is ignored.
    #[test]
    fn a_command_the_saved_order_lacks_keeps_its_place() {
        let mut h = crate::scenario::Harness::new();
        let built_in = menu(&h.app, "MODEL", "CREATE");
        let mut saved: Vec<String> = built_in.iter().filter(|id| **id != "solid.loft").rev().map(|id| id.to_string()).collect();
        saved.push("no.such.command".into());
        h.app.toolbar_custom.menus.insert(key("MODEL", "CREATE"), saved);
        let ids = menu(&h.app, "MODEL", "CREATE");
        assert_eq!(ids.iter().position(|id| *id == "solid.loft"), built_in.iter().position(|id| *id == "solid.loft"));
        assert_eq!(ids.len(), built_in.len());
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    use crate::scenario::{Harness, handle_at, rect_of};

    /// A real click at `at`, then frames for the window to answer it.
    fn click(h: &mut Harness, at: egui::Pos2) {
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
    }

    /// The customised panels, as `"<workspace>/<tab>/<panel>"` keys.
    fn design_keys(h: &Harness) -> Vec<String> {
        h.app.toolbar_custom.panels.keys().cloned().collect()
    }

    /// Customised buttons on the Model tab and on the Inspect tab.
    fn customised() -> Harness {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1800, "height": 1000}));
        h.app.ui.tab = "MODEL".into();
        pin(&mut h.app, "MODEL", "solid.sweep").unwrap();
        h.app.toolbar_custom.panels.insert(format!("{WORKSPACE}/INSPECT/MEASURE"), vec![]);
        assert!(design_keys(&h).iter().any(|k| k.starts_with("DESIGN/MODEL/")), "{:?}", design_keys(&h));
        h
    }

    #[test]
    fn reset_buttons_share_the_footer_with_close_at_both_window_sizes() {
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let mut h = Harness::new();
            h.call("ui.resize", json!({"width": width, "height": height}));
            h.app.toolbar_custom.customizing = true;
            h.frames(3);

            let reset = rect_of("customize:reset").unwrap();
            let reset_all = rect_of("customize:reset_all").unwrap();
            let close = rect_of("dialog:cancel").unwrap();
            let footer = rect_of("dialog:footer").unwrap();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));

            assert!(viewport.contains_rect(footer), "{width}×{height}: {footer:?}");
            assert!([reset, reset_all, close].into_iter().all(|button| footer.contains_rect(button)));
            assert!(reset.right() < reset_all.left() && reset_all.right() < close.left());
            assert!((reset.center().y - close.center().y).abs() <= 1.0);
            assert!((reset_all.center().y - close.center().y).abs() <= 1.0);

            click(&mut h, close.center());
            assert!(!h.app.toolbar_custom.customizing);
        }
    }

    /// Reset Toolbar still resets this tab at once (#11471 keeps it); Reset All Tabs asks first,
    /// Cancel keeps every button and the window, and Reset puts every tab back.
    #[test]
    fn reset_toolbar_resets_this_tab_and_reset_all_tabs_asks_first() {
        let mut h = customised();
        let customized = design_keys(&h);
        h.app.toolbar_custom.customizing = true;
        h.frames(3);

        click(&mut h, rect_of("customize:reset_all").unwrap().center());
        assert!(h.app.toolbar_custom.confirm_reset_all);
        assert_eq!(design_keys(&h), customized, "nothing is reset before the answer");
        click(&mut h, handle_at("dialog:Cancel").unwrap());
        assert!(!h.app.toolbar_custom.confirm_reset_all);
        assert_eq!(design_keys(&h), customized, "Cancel keeps every button");
        assert!(h.app.toolbar_custom.customizing, "Cancel answers the question, not the window");

        click(&mut h, rect_of("customize:reset").unwrap().center());
        assert!(!h.app.toolbar_custom.confirm_reset_all, "Reset Toolbar asks nothing");
        assert_eq!(design_keys(&h), vec![format!("{WORKSPACE}/INSPECT/MEASURE")], "only the Model tab is reset");

        click(&mut h, rect_of("customize:reset_all").unwrap().center());
        click(&mut h, handle_at("dialog:Reset").unwrap());
        assert!(design_keys(&h).is_empty(), "every tab is reset");
        assert!(!h.app.toolbar_custom.confirm_reset_all);
    }

    /// Escape while Reset All Tabs asks answers the question without resetting, and reopening the
    /// window shows no leftover question.
    #[test]
    fn escape_drops_the_reset_all_question() {
        let mut h = customised();
        let customized = design_keys(&h);
        h.app.toolbar_custom.customizing = true;
        h.frames(3);
        click(&mut h, rect_of("customize:reset_all").unwrap().center());
        assert!(h.app.toolbar_custom.confirm_reset_all);
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(2);
        assert!(!h.app.toolbar_custom.confirm_reset_all, "the question is gone");
        assert_eq!(design_keys(&h), customized, "nothing is reset");
        h.app.toolbar_custom.customizing = true;
        h.frames(3);
        assert!(!h.app.toolbar_custom.confirm_reset_all);
        assert!(handle_at("dialog:Reset").is_none(), "no leftover question when the window opens again");
    }

    /// Agents and scripts reach Reset All Tabs as a command through `engine.execute`, with no
    /// dialog; command search does not offer it to people, who use the window's button.
    #[test]
    fn engine_execute_resets_every_tab_without_a_dialog() {
        let mut h = customised();
        let reply = h.call("engine.execute", json!({"command": "view.toolbar_reset_all", "params": {}}));
        assert_eq!(reply["result"], json!({}), "{reply}");
        assert!(design_keys(&h).is_empty(), "every tab is reset");
        assert!(!h.app.toolbar_custom.confirm_reset_all && !h.app.toolbar_custom.customizing, "nothing asks or opens");
        assert!(h.call("engine.execute", json!({"command": "view.toolbar_reset_all", "params": {"tab": "MODEL"}}))["error"].is_string());
        assert!(crate::workspace::AGENT_ONLY.contains(&"view.toolbar_reset_all"));
    }
}
