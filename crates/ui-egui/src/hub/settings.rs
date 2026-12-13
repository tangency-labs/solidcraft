//! The hub's settings: a window over the darkened app, opened by the gear in the panel's header,
//! where projects are added, named, pointed at their data source and given their synchronisation.
//!
//! The window edits a [`Draft`]; OK writes it to the preferences and Cancel drops it. The draft's
//! rules (add, remove, validate, finish) are plain functions so they are tested without a window.

use std::collections::{BTreeMap, BTreeSet};

use egui::{Id, Sense, Ui, Vec2, vec2};
use solidcraft_theme::Tokens;

use super::HubState;
use super::config::{Every, ProjectConfig, SyncMode, fresh_id};
use super::source::{Field, FieldKind, TYPES, source_type};
use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Container, Surface};

/// The keychain name of a project's secret setting.
fn secret_name(project: &str, key: &str) -> String {
    format!("hub:{project}:{key}")
}

/// The settings being edited: kept apart until OK, dropped by Cancel.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    sync: SyncMode,
    projects: Vec<ProjectConfig>,
    selected: Option<usize>,
    /// Projects taken out of the list: their secrets are forgotten on OK, their ids not reused.
    removed: Vec<ProjectConfig>,
    /// Secrets typed in this window, by keychain name.
    typed: BTreeMap<String, String>,
    /// The keychain names that held a secret when the window opened.
    stored: BTreeSet<String>,
    /// Whether this build has a keychain at all.
    keychain: bool,
    /// The project whose removal is being confirmed.
    removing: Option<usize>,
    /// Why OK could not save.
    error: Option<String>,
}

impl Draft {
    pub(crate) fn new(projects: &[ProjectConfig], sync: SyncMode, stored: BTreeSet<String>, keychain: bool) -> Self {
        Draft {
            sync,
            projects: projects.to_vec(),
            stored,
            keychain,
            ..Default::default()
        }
    }

    /// Add a project of source type `source` and select it; its index.
    pub(crate) fn add(&mut self, source: &str) -> Option<usize> {
        let ty = source_type(source).filter(|t| t.available())?;
        let taken: Vec<ProjectConfig> = self.projects.iter().chain(&self.removed).cloned().collect();
        self.projects.push(ProjectConfig { id: fresh_id(&taken), source: ty.id().into(), ..Default::default() });
        self.selected = Some(self.projects.len() - 1);
        Some(self.projects.len() - 1)
    }

    /// Take project `index` out; the selection stays on a project that is still there.
    pub(crate) fn remove(&mut self, index: usize) {
        if index >= self.projects.len() {
            return;
        }
        let gone = self.projects.remove(index);
        self.typed.retain(|name, _| !name.starts_with(&format!("hub:{}:", gone.id)));
        self.removed.push(gone);
        self.selected = match self.selected {
            _ if self.projects.is_empty() => None,
            Some(s) if s > index || s >= self.projects.len() => Some(s.saturating_sub(1).min(self.projects.len() - 1)),
            other => other,
        };
        self.removing = None;
    }

    /// Open project `index`'s settings, or close them when they are open already.
    pub(crate) fn select(&mut self, index: usize) {
        if index < self.projects.len() {
            self.selected = (self.selected != Some(index)).then_some(index);
        }
    }

    fn set_setting(&mut self, index: usize, key: &str, value: String) {
        if let Some(p) = self.projects.get_mut(index) {
            p.settings.insert(key.to_string(), value);
        }
    }

    /// A folder picked later, by project id (the project may be gone by then).
    fn set_setting_of(&mut self, id: &str, key: &str, value: String) {
        if let Some(at) = self.projects.iter().position(|p| p.id == id) {
            self.set_setting(at, key, value);
        }
    }

    fn has_secret(&self, name: &str) -> bool {
        self.keychain && (self.typed.get(name).is_some_and(|v| !v.is_empty()) || self.stored.contains(name))
    }

    /// Whether a required field of project `index` has nothing in it.
    fn is_empty(&self, index: usize, field: &Field) -> bool {
        let Some(p) = self.projects.get(index) else { return false };
        match field.kind {
            FieldKind::Secret => !self.has_secret(&secret_name(&p.id, field.key)),
            _ => p.setting(field.key).trim().is_empty(),
        }
    }

    /// The required fields still empty, as (project index, field).
    pub(crate) fn missing(&self) -> Vec<(usize, Field)> {
        let mut out = Vec::new();
        for (i, p) in self.projects.iter().enumerate() {
            let Some(ty) = source_type(&p.source) else { continue };
            for field in ty.fields().iter().filter(|f| f.required) {
                if self.is_empty(i, field) {
                    out.push((i, *field));
                }
            }
        }
        out
    }

    pub(crate) fn valid(&self) -> bool {
        self.missing().is_empty()
    }

    /// How project `index` is called in the list: its name, else what its settings give, else a
    /// placeholder naming its kind.
    fn display_name(&self, index: usize) -> String {
        let Some(p) = self.projects.get(index) else { return String::new() };
        let name = p.name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        match source_type(&p.source) {
            Some(ty) => {
                let by_settings = ty.default_name(&p.settings);
                if by_settings.trim().is_empty() { tr!("hub.settings_new_project", source = ty.label()).to_string() } else { by_settings }
            }
            None => p.source.clone(),
        }
    }

    /// The projects and the hub's mode as the preferences keep them: names filled in, empty
    /// settings and secrets left out.
    pub(crate) fn finish(&self) -> (Vec<ProjectConfig>, SyncMode) {
        let projects = self
            .projects
            .iter()
            .map(|p| {
                let mut p = p.clone();
                let ty = source_type(&p.source);
                p.settings.retain(|key, value| {
                    *value = value.trim().to_string();
                    !value.is_empty() && ty.is_none_or(|t| t.fields().iter().all(|f| f.key != key || f.kind != FieldKind::Secret))
                });
                p.name = p.name.trim().to_string();
                if p.name.is_empty()
                    && let Some(ty) = ty
                {
                    p.name = ty.default_name(&p.settings).trim().to_string();
                    if p.name.is_empty() {
                        p.name = ty.label().to_string();
                    }
                }
                p
            })
            .collect();
        (projects, self.sync)
    }

    /// What the keychain must do: forget a removed project's secrets (`None`), keep what was typed.
    pub(crate) fn secret_changes(&self) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        for p in &self.removed {
            for field in source_type(&p.source).map_or(&[][..], |t| t.fields()).iter().filter(|f| f.kind == FieldKind::Secret) {
                out.push((secret_name(&p.id, field.key), None));
            }
        }
        for (name, value) in &self.typed {
            if !value.is_empty() {
                out.push((name.clone(), Some(value.clone())));
            }
        }
        out
    }
}

/// Mode choice as the segmented control numbers it: Manual, Automatic.
fn mode_index(mode: SyncMode) -> usize {
    usize::from(matches!(mode, SyncMode::Auto(_)))
}

fn mode_from_index(current: SyncMode, index: usize) -> SyncMode {
    match (index, current) {
        (0, _) => SyncMode::Manual,
        (_, SyncMode::Auto(e)) => SyncMode::Auto(e),
        _ => SyncMode::Auto(Every::default()),
    }
}

fn every_of(mode: SyncMode) -> Option<usize> {
    match mode {
        SyncMode::Auto(e) => Every::ALL.iter().position(|x| *x == e),
        SyncMode::Manual => None,
    }
}

/// Open the window on the projects as they are.
pub(super) fn open(app: &SolveApp, hub: &mut HubState) {
    let store = app.services.secrets.as_ref();
    let mut stored = BTreeSet::new();
    if let Some(store) = store {
        for p in &app.preferences.hub_projects {
            for field in source_type(&p.source).map_or(&[][..], |t| t.fields()).iter().filter(|f| f.kind == FieldKind::Secret) {
                let name = secret_name(&p.id, field.key);
                if matches!(store.get(&name), Ok(Some(_))) {
                    stored.insert(name);
                }
            }
        }
    }
    hub.settings = Some(Draft::new(&app.preferences.hub_projects, app.preferences.hub_sync, stored, store.is_some()));
}

/// What the body asked for this frame.
#[derive(Default)]
struct Acts {
    add: Option<String>,
    select: Option<usize>,
    remove: Option<usize>,
    /// Close the settings of the project being edited.
    close: bool,
    browse: Option<(String, String, String)>,
}

/// The window, while it is open.
pub(super) fn show(app: &mut SolveApp, hub: &mut HubState, ctx: &egui::Context) {
    let browse = app.services.pick_folder.is_some();
    let Some(draft) = hub.settings.as_mut() else { return };
    let confirming = draft.removing.is_some();
    let valid = draft.valid();
    let window = ui_kit::Window::new(Id::unique("sc_hub_settings"), "settings", tr!("hub.settings_title")).actions("OK", tr!("ui.cancel"), None);
    let mut acts = Acts::default();
    let (closed, action) = modal(ctx, &window, valid, |ui| body(ui, draft, browse, &mut acts));

    if let Some(id) = acts.add.as_deref() {
        draft.add(id);
    }
    if let Some(i) = acts.select {
        draft.select(i);
    }
    if acts.close {
        draft.selected = None;
    }
    if let Some(i) = acts.remove {
        draft.removing = Some(i);
    }
    if let Some((id, key, current)) = acts.browse {
        app.pick_folder(&current, move |app, path| {
            if let Some(path) = path
                && let Some(draft) = app.hub.settings.as_mut()
            {
                draft.set_setting_of(&id, &key, path);
            }
        });
    }

    if let Some(index) = draft.removing {
        let name = draft.display_name(index);
        let question = tr!("hub.settings_remove_question", name = &name);
        let (shut, answer) = ui_kit::Confirm::new(Id::unique("sc_hub_settings_remove"), "delete", tr!("hub.settings_remove_title"))
            .tone(ui_kit::Tone::Danger)
            .actions(tr!("hub.settings_remove"), tr!("ui.cancel"), None)
            .show(ctx, true, |ui| {
                ui_kit::text(ui, &question, ui_kit::Text::Report("hub:settings:remove_question", false));
            });
        if matches!(answer, ui_kit::Action::Ok) {
            draft.remove(index);
        } else if shut || matches!(answer, ui_kit::Action::Cancel) {
            draft.removing = None;
        }
        return;
    }
    if confirming {
        return;
    }
    if matches!(action, ui_kit::Action::Ok) && valid {
        match commit(app, draft) {
            Ok(()) => {
                hub.settings = None;
                hub.reload = true;
            }
            Err(why) => draft.error = Some(why),
        }
    } else if closed || matches!(action, ui_kit::Action::Cancel) {
        hub.settings = None;
    }
}

/// Write the draft: secrets to the keychain, then the projects to the preferences.
fn commit(app: &mut SolveApp, draft: &Draft) -> Result<(), String> {
    if let Some(store) = app.services.secrets.clone() {
        for (name, value) in draft.secret_changes() {
            match value {
                Some(secret) => store.set(&name, &secret).map_err(|e| tr!("hub.settings_keychain_error", error = &e).to_string())?,
                None => {
                    let _ = store.delete(&name);
                }
            }
        }
    }
    let (projects, sync) = draft.finish();
    app.preferences.hub_projects = projects;
    app.preferences.hub_sync = sync;
    Ok(())
}

/// The kit's window card as an input-blocking modal over the darkened app. Esc and the footer
/// answer as in any kit window.
fn modal<'a>(ctx: &egui::Context, window: &ui_kit::Window<'a>, valid: bool, body: impl FnOnce(&mut Ui)) -> (bool, ui_kit::Action) {
    if ui_kit::input_blocked() {
        return (false, ui_kit::Action::None);
    }
    let t = Tokens::get();
    let frame = Container::new(ctx, Surface::Window).frame(ctx, t.dialog_body, crate::frame::Side::Right).inner_margin(0.0);
    let width = (t.form_card_width * 3.0).min(ctx.content_rect().width() - 2.0 * t.space_24).max(0.0);
    let inner = (width - frame.total_margin().sum().x).max(0.0);
    let shown = Container::new(ctx, Surface::Window)
        .modal(Id::unique("sc_hub_settings_modal"))
        .backdrop_color(t.tab_on_fill_dark.gamma_multiply(0.6))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(inner);
            let result = window.content(ui, valid, body, |_| {});
            Container::finish_content(ui, frame);
            result
        });
    solidcraft_ui_registry::publish_rect("dialog:window", shown.response.rect);
    shown.inner
}

/// A list row: the source's icon beside a selectable name.
fn icon_row(ui: &mut Ui, key: &str, icon: &str, label: &str, selected: bool, width: f32) -> egui::Response {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        let (at, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover());
        crate::icons::paint_ink(ui.painter(), at.shrink(t.space_4), icon, t.form_dim);
        ui.allocate_ui(vec2((width - t.control_height - ui.spacing().item_spacing.x).max(0.0), t.control_height), |ui| {
            ui_kit::list_picker(ui, key, label, selected)
        })
        .inner
    })
    .inner
}

fn body(ui: &mut Ui, draft: &mut Draft, browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    ui_kit::heading(ui, tr!("hub.settings_sync"));
    ui_kit::text(ui, tr!("hub.settings_sync_hint"), ui_kit::Text::Hint("hub:settings:sync_hint"));
    let mut mode = mode_index(draft.sync);
    let changed = ui_kit::row(ui, tr!("hub.settings_sync_mode"), |ui| {
        ui_kit::segmented(
            ui,
            &mut mode,
            &[tr!("hub.settings_manual"), tr!("hub.settings_automatic")],
            ui_kit::Segments { targets: &["hub:settings:sync:manual", "hub:settings:sync:auto"], ..Default::default() },
        )
    });
    if changed {
        draft.sync = mode_from_index(draft.sync, mode);
    }
    if let Some(mut at) = every_of(draft.sync) {
        let labels: Vec<&str> = Every::ALL.iter().map(|e| e.label()).collect();
        let r = ui_kit::choice_row(ui, tr!("hub.settings_every"), "sc_hub_settings_every", &mut at, &labels);
        solidcraft_ui_registry::publish_target("hub:settings:sync:every", r.rect);
        if let Some(e) = Every::ALL.get(at) {
            draft.sync = SyncMode::Auto(*e);
        }
    }

    ui.add_space(t.space_8);
    ui_kit::heading(ui, tr!("hub.settings_projects"));

    // The table fills the width; a project being edited narrows it and its settings open beside it.
    let editing = draft.selected.filter(|i| *i < draft.projects.len());
    let key = Id::unique("sc_hub_settings_editor");
    let open = if super::animated(ui.ctx()) { ui.ctx().animate_bool_with_time(key, editing.is_some(), 0.18) } else { f32::from(u8::from(editing.is_some())) };
    let full = ui.available_width();
    let gap = t.space_12;
    let pane = ((full - gap) * EDITOR_SHARE).max(0.0);
    let table_w = (full - (pane + gap) * open).max(0.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(table_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(table_w);
            projects_table(ui, draft, acts);
            ui.add_space(t.space_6);
            add_button(ui, acts);
        });
        if let Some(i) = editing.filter(|_| open > 0.0) {
            ui.add_space(gap);
            let width = (full - table_w - gap).max(0.0);
            ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(width);
                ui.set_opacity(open);
                editor(ui, draft, i, browse, acts);
            });
        }
    });

    if let Some((i, field)) = draft.missing().first() {
        let msg = tr!("hub.settings_required", project = &draft.display_name(*i), field = (field.label)());
        ui.add_space(t.space_4);
        ui_kit::text(ui, &msg, ui_kit::Text::Error("hub:settings:error"));
    }
    if let Some(why) = draft.error.clone() {
        ui_kit::text(ui, &why, ui_kit::Text::Error("hub:settings:save_error"));
    }
}

/// The part of the width a project's settings take beside the table.
const EDITOR_SHARE: f32 = 0.5;

/// "+ Add project": straight away when one kind of source can be added, else a menu of them.
fn add_button(ui: &mut Ui, acts: &mut Acts) {
    let offered: Vec<_> = TYPES.iter().filter(|ty| ty.available() && ty.offered()).collect();
    let label = tr!("hub.settings_add");
    let r = if let [only] = offered.as_slice() {
        let r = ui_kit::button(ui, label, ui_kit::Button::Normal);
        if r.clicked() {
            acts.add = Some(only.id().to_string());
        }
        r
    } else {
        ui_kit::compact_dropdown_menu(ui, "sc_hub_settings_add", label, |ui| {
            let w = ui.available_width();
            for ty in &offered {
                let r = icon_row(ui, &format!("hub_settings_add_{}", ty.id()), ty.icon(), ty.label(), false, w);
                solidcraft_ui_registry::publish_target(&format!("hub:settings:add:{}", ty.id()), r.rect);
                if r.clicked() {
                    acts.add = Some(ty.id().to_string());
                }
            }
        })
    };
    solidcraft_ui_registry::publish_target("hub:settings:add", r.rect);
    drop(r.backing_on_hover_text(tr!("hub.settings_add_tip")));
}

/// How project `p` synchronises, as its row says it.
fn sync_text(p: &ProjectConfig, hub: SyncMode) -> String {
    let mode = |m: SyncMode| match m {
        SyncMode::Manual => tr!("hub.settings_manual").to_string(),
        SyncMode::Auto(e) => e.label().to_string(),
    };
    match p.sync {
        Some(own) => mode(own),
        None => tr!("hub.settings_sync_hub", mode = &mode(hub)).to_string(),
    }
}

/// The projects, a row each: name, kind of source, synchronisation. A click opens its settings,
/// a second click closes them.
fn projects_table(ui: &mut Ui, draft: &Draft, acts: &mut Acts) {
    let columns = [
        ui_kit::Column::new(tr!("hub.settings_name"), 1.4).flex(),
        ui_kit::Column::new(tr!("hub.settings_column_source"), 1.0).flex(),
        ui_kit::Column::new(tr!("hub.settings_sync"), 1.2).flex(),
    ];
    ui_kit::table_fitted(ui, "hub_settings_projects", &columns, tr!("hub.settings_empty"), |ui, table| {
        table.headers(ui, |_, _| false);
        for (i, p) in draft.projects.iter().enumerate() {
            let ty = source_type(&p.source);
            let selected = draft.selected == Some(i);
            let name = draft.display_name(i);
            let source = ty.map_or_else(|| p.source.clone(), |ty| ty.label().to_string());
            let sync = sync_text(p, draft.sync);
            let r = table.row(ui, &p.id, selected, |row| {
                row.cell(|ui| {
                    let t = Tokens::get();
                    let (at, _) = ui.allocate_exact_size(Vec2::splat(t.space_14), Sense::hover());
                    crate::icons::paint_ink(ui.painter(), at, ty.map_or("folder", |ty| ty.icon()), t.form_dim);
                    cell(ui, &name);
                });
                row.cell(|ui| cell(ui, &source));
                row.cell(|ui| cell(ui, &sync));
            });
            solidcraft_ui_registry::publish_target(&format!("hub:settings:project:{i}"), r.rect);
            if r.clicked() {
                acts.select = Some(i);
            }
        }
    });
}

/// A cell's text, not selectable, so a click on it reaches the row (#23396).
fn cell(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text).selectable(false).truncate());
}

/// The settings of project `i`, beside the table: its name and close button, its fields, its
/// synchronisation, and the button that takes it out of the hub.
fn editor(ui: &mut Ui, draft: &mut Draft, i: usize, browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    let left = ui.max_rect().left() - t.space_6;
    t.secondary_vline(ui.painter(), left, ui.max_rect().y_range(), t.border);
    // The project's name as the pane's heading, the button that closes the pane at its right.
    let top = ui.cursor().min.y;
    let side = t.form_close_size;
    let close_at = egui::Rect::from_min_size(egui::pos2(ui.max_rect().right() - side, top), Vec2::splat(side));
    ui.allocate_ui(vec2((ui.available_width() - side - t.space_6).max(0.0), side), |ui| {
        ui_kit::text(ui, &draft.display_name(i), ui_kit::Text::Report("hub:settings:project_name", false));
    });
    let close = ui_kit::icon_button_at(ui, close_at, "close", tr!("hub.settings_close_tip"));
    solidcraft_ui_registry::publish_target("hub:settings:close_project", close.rect);
    if close.clicked() {
        acts.close = true;
    }
    ui.add_space(t.space_4);
    project_form(ui, draft, i, browse, acts);
    ui.add_space(t.space_8);
    let remove = ui_kit::button(ui, tr!("hub.settings_remove"), ui_kit::Button::DangerOutlined).backing_on_hover_text(tr!("hub.settings_remove_tip"));
    solidcraft_ui_registry::publish_target("hub:settings:remove", remove.rect);
    if remove.clicked() {
        acts.remove = Some(i);
    }
}

fn project_form(ui: &mut Ui, draft: &mut Draft, i: usize, browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    let Some(project) = draft.projects.get(i).cloned() else { return };
    let ty = source_type(&project.source);

    let mut name = project.name.clone();
    let hint = ty.map(|ty| ty.default_name(&project.settings)).unwrap_or_default();
    let changed = ui_kit::row(ui, tr!("hub.settings_name"), |ui| {
        let r = ui.scope(|ui| ui_kit::text_field(ui, &mut name, &hint));
        solidcraft_ui_registry::publish_target("hub:settings:name", r.response.rect);
        r.inner.1
    });
    if changed && let Some(p) = draft.projects.get_mut(i) {
        p.name = name;
    }

    for field in ty.map_or(&[][..], |ty| ty.fields()) {
        let label = (field.label)();
        match field.kind {
            FieldKind::Folder | FieldKind::Text => {
                let mut value = project.setting(field.key).to_string();
                let changed = ui_kit::row(ui, label, |ui| {
                    ui.horizontal(|ui| {
                        let show_browse = browse && field.kind == FieldKind::Folder;
                        let browse_label = tr!("hub.settings_browse");
                        let button_w = if show_browse {
                            ui.painter().layout_no_wrap(browse_label.to_string(), egui::FontId::proportional(t.font_label), t.form_ink).size().x
                                + 2.0 * ui.spacing().button_padding.x
                        } else {
                            0.0
                        };
                        let w = (ui.available_width() - button_w - if show_browse { ui.spacing().item_spacing.x } else { 0.0 }).max(0.0);
                        let r = ui.allocate_ui(vec2(w, t.control_height), |ui| ui_kit::text_field(ui, &mut value, ""));
                        solidcraft_ui_registry::publish_target(&format!("hub:settings:field:{}", field.key), r.response.rect);
                        if field.kind == FieldKind::Folder {
                            solidcraft_ui_registry::publish_target("hub:settings:folder", r.response.rect);
                        }
                        if show_browse {
                            let b = ui_kit::button(ui, browse_label, ui_kit::Button::Normal).backing_on_hover_text(tr!("hub.settings_browse_tip"));
                            solidcraft_ui_registry::publish_target("hub:settings:browse", b.rect);
                            if b.clicked() {
                                acts.browse = Some((project.id.clone(), field.key.to_string(), value.clone()));
                            }
                        }
                        r.inner.1
                    })
                    .inner
                });
                if changed {
                    draft.set_setting(i, field.key, value);
                }
            }
            FieldKind::Secret => {
                let name = secret_name(&project.id, field.key);
                if draft.keychain {
                    let mut typed = draft.typed.get(&name).cloned().unwrap_or_default();
                    let hint = if draft.stored.contains(&name) { tr!("hub.settings_secret_saved") } else { "" };
                    let r = ui_kit::row(ui, label, |ui| ui_kit::password_field(ui, Id::unique("sc_hub_settings_secret").with(&name), &mut typed, hint));
                    solidcraft_ui_registry::publish_target(&format!("hub:settings:field:{}", field.key), r.rect);
                    if r.changed() {
                        draft.typed.insert(name, typed);
                    }
                } else {
                    ui_kit::row(ui, label, |ui| ui_kit::text(ui, tr!("hub.settings_keychain_missing"), ui_kit::Text::Hint("hub:settings:keychain")));
                }
            }
        }
    }

    // This project's own synchronisation.
    let mut choice = match project.sync {
        None => 0,
        Some(SyncMode::Manual) => 1,
        Some(SyncMode::Auto(_)) => 2,
    };
    let changed = ui_kit::row(ui, tr!("hub.settings_project_sync"), |ui| {
        ui_kit::segmented(
            ui,
            &mut choice,
            &[tr!("hub.settings_own_sync"), tr!("hub.settings_manual"), tr!("hub.settings_automatic")],
            ui_kit::Segments {
                targets: &["hub:settings:project_sync:inherit", "hub:settings:project_sync:manual", "hub:settings:project_sync:auto"],
                ..Default::default()
            },
        )
    });
    if changed && let Some(p) = draft.projects.get_mut(i) {
        p.sync = match choice {
            0 => None,
            1 => Some(SyncMode::Manual),
            _ => Some(mode_from_index(project.sync.unwrap_or_default(), 1)),
        };
    }
    if let Some(mut at) = project.sync.and_then(every_of) {
        let labels: Vec<&str> = Every::ALL.iter().map(|e| e.label()).collect();
        let r = ui_kit::choice_row(ui, tr!("hub.settings_every"), "sc_hub_settings_project_every", &mut at, &labels);
        solidcraft_ui_registry::publish_target("hub:settings:project_sync:every", r.rect);
        if let (Some(e), Some(p)) = (Every::ALL.get(at), draft.projects.get_mut(i)) {
            p.sync = Some(SyncMode::Auto(*e));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::scenario::{Harness, rect_of};

    fn folder(id: &str, path: &str) -> ProjectConfig {
        ProjectConfig {
            id: id.into(),
            source: "folder".into(),
            settings: std::iter::once(("path".to_string(), path.to_string())).collect(),
            ..Default::default()
        }
    }

    fn draft() -> Draft {
        Draft::new(&[folder("p1", "/work/rover")], SyncMode::Manual, BTreeSet::new(), true)
    }

    #[test]
    fn adding_selects_a_project_that_needs_its_folder_and_never_reuses_an_id() {
        let mut d = draft();
        assert_eq!(d.add("folder"), Some(1));
        assert_eq!(d.selected, Some(1));
        assert_eq!(d.add("nonsense"), None);
        assert_eq!(d.missing().len(), 1);
        assert!(!d.valid());
        d.set_setting(1, "path", "/work/arm".into());
        assert!(d.valid());
        d.remove(1);
        d.add("folder");
        let ids: Vec<_> = d.projects.iter().map(|p| p.id.clone()).collect();
        assert_eq!(ids, ["p1", "p3"], "a removed project's id is not handed out again");
    }

    #[test]
    fn removing_keeps_the_selection_on_a_project_and_asks_to_forget_nothing_for_a_folder() {
        let mut d = draft();
        d.add("folder");
        d.add("folder");
        d.select(0);
        d.remove(0);
        assert_eq!(d.projects.len(), 2);
        assert_eq!(d.selected, Some(0));
        d.remove(5);
        assert_eq!(d.projects.len(), 2);
        d.remove(0);
        d.remove(0);
        assert_eq!(d.selected, None);
        assert!(d.secret_changes().is_empty(), "a folder has no secrets");
    }

    #[test]
    fn finishing_fills_the_name_trims_and_keeps_the_hub_mode() {
        let mut d = draft();
        d.sync = SyncMode::Auto(Every::Minutes5);
        d.set_setting(0, "path", "  /work/rover ".into());
        let (projects, sync) = d.finish();
        assert_eq!(sync, SyncMode::Auto(Every::Minutes5));
        assert_eq!(projects[0].name, "rover");
        assert_eq!(projects[0].setting("path"), "/work/rover");
        d.projects[0].name = " Mine ".into();
        assert_eq!(d.finish().0[0].name, "Mine");
    }

    #[test]
    fn the_workshop_is_not_offered_and_a_second_click_closes_a_project() {
        let offered: Vec<&str> = TYPES.iter().filter(|ty| ty.offered()).map(|ty| ty.id()).collect();
        assert_eq!(offered, ["folder"], "the Workshop comes from a link on its site");
        let mut d = draft();
        assert_eq!(d.selected, None, "the table opens full width");
        d.select(0);
        assert_eq!(d.selected, Some(0));
        d.select(0);
        assert_eq!(d.selected, None);
        let follows = sync_text(&d.projects[0], SyncMode::Manual);
        d.projects[0].sync = Some(SyncMode::Manual);
        assert_ne!(sync_text(&d.projects[0], SyncMode::Manual), follows, "its own setting reads apart from the hub's");
    }

    #[test]
    fn sync_choices_keep_the_frequency() {
        let auto = SyncMode::Auto(Every::Hour1);
        assert_eq!(mode_from_index(auto, 1), auto);
        assert_eq!(mode_from_index(auto, 0), SyncMode::Manual);
        assert_eq!(mode_from_index(SyncMode::Manual, 1), SyncMode::Auto(Every::default()));
        assert_eq!(every_of(auto), Some(5));
        assert_eq!(every_of(SyncMode::Manual), None);
    }

    /// One frame of the window alone, with `events` and the time `t`.
    fn frame(h: &mut Harness, t: f64, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))),
            time: Some(t),
            events,
            ..Default::default()
        };
        let app = &mut h.app;
        h.ctx
            .run_ui(raw, |ui| {
                let mut hub = std::mem::take(&mut app.hub);
                show(app, &mut hub, ui.ctx());
                app.hub = hub;
            })
            .textures_delta
            .clear();
    }

    fn click(h: &mut Harness, t: &mut f64, handle: &str) {
        let at = rect_of(handle).unwrap_or_else(|| panic!("no target {handle}")).center();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
        ] {
            *t += 0.05;
            frame(h, *t, events);
        }
        for _ in 0..3 {
            *t += 0.05;
            frame(h, *t, vec![]);
        }
    }

    #[test]
    fn the_window_adds_a_project_and_ok_saves_it_while_cancel_and_escape_drop_it() {
        let mut h = Harness::new();
        let mut t = 100.0;
        let _ = json!({});
        let mut hub = std::mem::take(&mut h.app.hub);
        open(&h.app, &mut hub);
        h.app.hub = hub;
        for _ in 0..4 {
            t += 0.05;
            frame(&mut h, t, vec![]);
        }
        assert!(h.app.hub.settings.is_some());
        click(&mut h, &mut t, "hub:settings:add");
        assert_eq!(h.app.hub.settings.as_ref().map(|d| d.projects.len()), Some(1), "only folders can be added: the button adds one at once");
        assert_eq!(h.app.hub.settings.as_ref().and_then(|d| d.selected), Some(0), "the new project's settings open beside the table");
        // Its settings close, and a click on its row opens them again.
        click(&mut h, &mut t, "hub:settings:close_project");
        assert_eq!(h.app.hub.settings.as_ref().and_then(|d| d.selected), None);
        for _ in 0..4 {
            t += 0.05;
            frame(&mut h, t, vec![]);
        }
        click(&mut h, &mut t, "hub:settings:project:0");
        assert_eq!(h.app.hub.settings.as_ref().and_then(|d| d.selected), Some(0));
        assert!(h.app.preferences.hub_projects.is_empty(), "nothing is saved before OK");
        // A required folder is empty: OK does nothing.
        click(&mut h, &mut t, "dialog:ok");
        assert!(h.app.hub.settings.is_some(), "OK is refused while the folder is empty");
        if let Some(d) = h.app.hub.settings.as_mut() {
            d.set_setting(0, "path", "/work/rover".into());
        }
        // The error line goes away and the window settles on its new size before OK is clicked.
        for _ in 0..4 {
            t += 0.05;
            frame(&mut h, t, vec![]);
        }
        click(&mut h, &mut t, "dialog:ok");
        assert!(h.app.hub.settings.is_none() && h.app.hub.reload);
        assert_eq!(h.app.preferences.hub_projects.len(), 1);
        assert_eq!(h.app.preferences.hub_projects[0].name, "rover");

        // Escape drops a draft.
        let mut hub = std::mem::take(&mut h.app.hub);
        open(&h.app, &mut hub);
        h.app.hub = hub;
        for _ in 0..4 {
            t += 0.05;
            frame(&mut h, t, vec![]);
        }
        if let Some(d) = h.app.hub.settings.as_mut() {
            d.projects.clear();
        }
        t += 0.05;
        frame(
            &mut h,
            t,
            vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
        );
        assert!(h.app.hub.settings.is_none());
        assert_eq!(h.app.preferences.hub_projects.len(), 1, "a dropped draft changes nothing");
    }
}
