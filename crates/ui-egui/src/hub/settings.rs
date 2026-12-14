//! The hub's settings: a window over the darkened app, opened by the gear in the panel's header.
//! The hub's synchronisation at the top, applied as it is chosen; the projects in a table; under
//! it, the project being edited: its name, its kind of source and that source's settings, its own
//! synchronisation, and New, Save edit and Delete. Save edit keeps the project at once; a project
//! left without saving is dropped.
//!
//! The rules (new, edit, change of source, what is missing, the project as kept) are plain
//! functions on [`Draft`], tested without a window.

use std::collections::{BTreeMap, BTreeSet};

use egui::{Id, Ui, Vec2, vec2};
use solidcraft_theme::Tokens;

use super::HubState;
use super::config::{Every, ProjectConfig, SyncMode, fresh_id};
use super::source::{Field, FieldKind, SourceType, TYPES, source_type};
use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Container, Surface};

/// The keychain name of a project's secret setting.
fn secret_name(project: &str, key: &str) -> String {
    format!("hub:{project}:{key}")
}

/// The project being edited, apart from the kept one until Save edit.
#[derive(Clone, Debug, Default)]
pub(crate) struct Editing {
    /// Not kept yet: made by New.
    new: bool,
    project: ProjectConfig,
    /// Secrets typed for it, by keychain name.
    typed: BTreeMap<String, String>,
}

/// The window's state: the project being edited, and what the keychain holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    editing: Option<Editing>,
    /// The keychain names that held a secret when the window opened, or were saved since.
    stored: BTreeSet<String>,
    /// Whether this build has a keychain at all.
    keychain: bool,
    /// Delete is being confirmed.
    deleting: bool,
    /// Why Save edit could not keep the project.
    error: Option<String>,
}

/// The kinds of source the window can give a project: those offered, and the project's own.
fn kinds_for(current: &str) -> Vec<&'static dyn SourceType> {
    TYPES.iter().copied().filter(|ty| ty.available() && (ty.offered() || ty.id() == current)).collect()
}

impl Draft {
    pub(crate) fn new(stored: BTreeSet<String>, keychain: bool) -> Self {
        Draft { stored, keychain, ..Default::default() }
    }

    /// New: a project of the first kind offered, not kept until Save edit.
    pub(crate) fn new_project(&mut self, kept: &[ProjectConfig]) {
        let Some(ty) = kinds_for("").first().copied() else { return };
        let project = ProjectConfig { id: fresh_id(kept), source: ty.id().into(), ..Default::default() };
        self.editing = Some(Editing { new: true, project, typed: BTreeMap::new() });
        (self.deleting, self.error) = (false, None);
    }

    /// Edit kept project `index`; a second click on the one being edited stops editing it.
    pub(crate) fn edit(&mut self, kept: &[ProjectConfig], index: usize) {
        let Some(project) = kept.get(index) else { return };
        if self.editing.as_ref().is_some_and(|e| !e.new && e.project.id == project.id) {
            self.editing = None;
        } else {
            self.editing = Some(Editing { new: false, project: project.clone(), typed: BTreeMap::new() });
        }
        (self.deleting, self.error) = (false, None);
    }

    /// Give the project being edited another kind of source: settings it no longer has go.
    pub(crate) fn set_source(&mut self, id: &str) {
        let (Some(editing), Some(ty)) = (self.editing.as_mut(), source_type(id)) else { return };
        if editing.project.source == id {
            return;
        }
        editing.project.source = id.to_string();
        let fields = ty.fields();
        editing.project.settings.retain(|key, _| fields.iter().any(|f| f.key == key));
        editing.typed.clear();
    }

    fn set_setting(&mut self, key: &str, value: String) {
        if let Some(e) = self.editing.as_mut() {
            e.project.settings.insert(key.to_string(), value);
        }
    }

    /// A folder picked later, for project `id` (which may not be edited any more by then).
    fn set_setting_of(&mut self, id: &str, key: &str, value: String) {
        if self.editing.as_ref().is_some_and(|e| e.project.id == id) {
            self.set_setting(key, value);
        }
    }

    fn has_secret(&self, name: &str) -> bool {
        let typed = self.editing.as_ref().and_then(|e| e.typed.get(name)).is_some_and(|v| !v.is_empty());
        self.keychain && (typed || self.stored.contains(name))
    }

    /// The first required field of the project being edited that has nothing in it.
    pub(crate) fn missing(&self) -> Option<Field> {
        let e = self.editing.as_ref()?;
        let ty = source_type(&e.project.source)?;
        ty.fields().iter().copied().find(|field| {
            field.required
                && match field.kind {
                    FieldKind::Secret => !self.has_secret(&secret_name(&e.project.id, field.key)),
                    _ => e.project.setting(field.key).trim().is_empty(),
                }
        })
    }

    /// Whether Save edit would change anything: a new project, a changed one, or a secret typed.
    pub(crate) fn dirty(&self, kept: &[ProjectConfig]) -> bool {
        let Some(e) = &self.editing else { return false };
        e.new || e.typed.values().any(|v| !v.is_empty()) || kept.iter().find(|p| p.id == e.project.id).is_none_or(|p| *p != e.project)
    }

    /// The project being edited as the preferences keep it: name filled in, settings trimmed,
    /// empty ones and secrets left out.
    pub(crate) fn finished(&self) -> Option<ProjectConfig> {
        let mut p = self.editing.as_ref()?.project.clone();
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
        Some(p)
    }

    /// How the project being edited is called: its name, else what its settings give, else a
    /// placeholder naming its kind.
    fn display_name(&self) -> String {
        let Some(e) = &self.editing else { return String::new() };
        let p = &e.project;
        if !p.name.trim().is_empty() {
            return p.name.trim().to_string();
        }
        match source_type(&p.source) {
            Some(ty) => {
                let by_settings = ty.default_name(&p.settings);
                if by_settings.trim().is_empty() { tr!("hub.settings_new_project", source = ty.label()).to_string() } else { by_settings }
            }
            None => p.source.clone(),
        }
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
    hub.settings = Some(Draft::new(stored, store.is_some()));
}

/// What the body asked for this frame.
#[derive(Default)]
struct Acts {
    sync: Option<SyncMode>,
    edit: Option<usize>,
    new: bool,
    save: bool,
    delete: bool,
    browse: Option<(String, String, String)>,
}

/// The window, while it is open.
pub(super) fn show(app: &mut SolveApp, hub: &mut HubState, ctx: &egui::Context) {
    let browse = app.services.pick_folder.is_some();
    let kept = app.preferences.hub_projects.clone();
    let hub_sync = app.preferences.hub_sync;
    let Some(draft) = hub.settings.as_mut() else { return };
    let window = ui_kit::Window::new(Id::unique("sc_hub_settings"), "settings", tr!("hub.settings_title")).actions("", "ui.close", None);
    let mut acts = Acts::default();
    let (closed, action) = modal(ctx, &window, |ui| body(ui, draft, &kept, hub_sync, browse, &mut acts));

    if let Some(mode) = acts.sync {
        app.preferences.hub_sync = mode;
    }
    if let Some(i) = acts.edit {
        draft.edit(&kept, i);
    }
    if acts.new {
        draft.new_project(&kept);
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
    if acts.save {
        match save(app, draft) {
            Ok(()) => hub.reload = true,
            Err(why) => draft.error = Some(why),
        }
    }
    if acts.delete {
        // A project not kept yet is only dropped; a kept one is asked about first.
        match &draft.editing {
            Some(e) if e.new => draft.editing = None,
            Some(_) => draft.deleting = true,
            None => {}
        }
    }

    if draft.deleting {
        let name = draft.display_name();
        let question = tr!("hub.settings_remove_question", name = &name);
        let (shut, answer) = ui_kit::Confirm::new(Id::unique("sc_hub_settings_remove"), "delete", tr!("hub.settings_remove_title"))
            .tone(ui_kit::Tone::Danger)
            .actions(tr!("hub.settings_delete"), tr!("ui.cancel"), None)
            .show(ctx, true, |ui| {
                ui_kit::text(ui, &question, ui_kit::Text::Report("hub:settings:remove_question", false));
            });
        if matches!(answer, ui_kit::Action::Ok) {
            delete(app, draft);
            hub.reload = true;
        } else if shut || matches!(answer, ui_kit::Action::Cancel) {
            draft.deleting = false;
        }
        return;
    }
    if closed || matches!(action, ui_kit::Action::Cancel | ui_kit::Action::Ok) {
        hub.settings = None;
    }
}

/// Save edit: the typed secrets to the keychain, then the project to the preferences, in its
/// place or at the end for a new one.
fn save(app: &mut SolveApp, draft: &mut Draft) -> Result<(), String> {
    if let Some(field) = draft.missing() {
        return Err(tr!("hub.settings_required", project = &draft.display_name(), field = (field.label)()).to_string());
    }
    let (Some(project), Some(editing)) = (draft.finished(), draft.editing.as_mut()) else { return Ok(()) };
    if let Some(store) = app.services.secrets.clone() {
        for (name, value) in editing.typed.iter().filter(|(_, v)| !v.is_empty()) {
            store.set(name, value).map_err(|e| tr!("hub.settings_keychain_error", error = &e).to_string())?;
            draft.stored.insert(name.clone());
        }
    }
    let projects = &mut app.preferences.hub_projects;
    match projects.iter_mut().find(|p| p.id == project.id) {
        Some(kept) => *kept = project.clone(),
        None => projects.push(project.clone()),
    }
    *editing = Editing { new: false, project, typed: BTreeMap::new() };
    draft.error = None;
    Ok(())
}

/// Delete: the project leaves the hub (its files stay) and its secrets leave the keychain.
fn delete(app: &mut SolveApp, draft: &mut Draft) {
    draft.deleting = false;
    let Some(editing) = draft.editing.take() else { return };
    let p = &editing.project;
    app.preferences.hub_projects.retain(|kept| kept.id != p.id);
    if let Some(store) = app.services.secrets.clone() {
        for field in source_type(&p.source).map_or(&[][..], |t| t.fields()).iter().filter(|f| f.kind == FieldKind::Secret) {
            let name = secret_name(&p.id, field.key);
            let _ = store.delete(&name);
            draft.stored.remove(&name);
        }
    }
}

/// The kit's window card as an input-blocking modal over the darkened app. Esc and the footer
/// answer as in any kit window.
fn modal<'a>(ctx: &egui::Context, window: &ui_kit::Window<'a>, body: impl FnOnce(&mut Ui)) -> (bool, ui_kit::Action) {
    if ui_kit::input_blocked() {
        return (false, ui_kit::Action::None);
    }
    let t = Tokens::get();
    let frame = Container::new(ctx, Surface::Window).frame(ctx, t.dialog_body, crate::frame::Side::Right).inner_margin(0.0);
    let width = (t.form_card_width * 2.4).min(ctx.content_rect().width() - 2.0 * t.space_24).max(0.0);
    let inner = (width - frame.total_margin().sum().x).max(0.0);
    let shown = Container::new(ctx, Surface::Window)
        .modal(Id::unique("sc_hub_settings_modal"))
        .backdrop_color(t.tab_on_fill_dark.gamma_multiply(0.6))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(inner);
            let result = window.content(ui, true, body, |_| {});
            Container::finish_content(ui, frame);
            result
        });
    solidcraft_ui_registry::publish_rect("dialog:window", shown.response.rect);
    shown.inner
}

fn body(ui: &mut Ui, draft: &mut Draft, kept: &[ProjectConfig], hub_sync: SyncMode, browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    let top = ui.cursor().top();
    ui_kit::heading(ui, tr!("hub.settings_sync"));
    ui_kit::text(ui, tr!("hub.settings_sync_hint"), ui_kit::Text::Hint("hub:settings:sync_hint"));
    let mut mode = mode_index(hub_sync);
    let changed = ui_kit::row(ui, tr!("hub.settings_sync_mode"), |ui| {
        ui_kit::segmented(
            ui,
            &mut mode,
            &[tr!("hub.settings_manual"), tr!("hub.settings_automatic")],
            ui_kit::Segments { targets: &["hub:settings:sync:manual", "hub:settings:sync:auto"], ..Default::default() },
        )
    });
    if changed {
        acts.sync = Some(mode_from_index(hub_sync, mode));
    }
    if let Some(mut at) = every_of(hub_sync) {
        let labels: Vec<&str> = Every::ALL.iter().map(|e| e.label()).collect();
        let r = ui_kit::choice_row(ui, tr!("hub.settings_every"), "sc_hub_settings_every", &mut at, &labels);
        solidcraft_ui_registry::publish_target("hub:settings:sync:every", r.rect);
        if let Some(e) = Every::ALL.get(at).filter(|e| SyncMode::Auto(**e) != hub_sync) {
            acts.sync = Some(SyncMode::Auto(*e));
        }
    }

    ui.add_space(t.space_8);
    ui_kit::heading(ui, tr!("hub.settings_projects"));
    // Many projects scroll in the table, which takes the height the window has left once the
    // editor below has its own (measured last frame): the window itself never scrolls.
    let below_key = Id::unique("sc_hub_settings_below");
    let below = ui.ctx().data(|d| d.get_temp::<f32>(below_key)).unwrap_or(0.0);
    let room = (body_room(ui.ctx()) - (ui.cursor().top() - top) - below).max(0.0);
    let rows = TABLE_ROWS as f32 + 1.0;
    let least = 3.0 * ui_kit::table_row_height();
    let table_h = (rows * ui_kit::table_row_height() + t.space_12).min(room).max(least);
    egui::ScrollArea::vertical()
        .id_salt("sc_hub_settings_projects")
        .max_height(table_h)
        .auto_shrink([false, true])
        .show(ui, |ui| projects_table(ui, draft, kept, hub_sync, acts));
    let after_table = ui.cursor().top();
    ui.add_space(t.space_4);
    let new = ui_kit::button(ui, tr!("hub.settings_new"), ui_kit::Button::Normal).backing_on_hover_text(tr!("hub.settings_new_tip"));
    solidcraft_ui_registry::publish_target("hub:settings:new", new.rect);
    acts.new |= new.clicked();
    ui.add_space(t.space_8);
    editor(ui, draft, kept, browse, acts);
    let measured = ui.cursor().top() - after_table + t.space_8;
    ui.ctx().data_mut(|d| d.insert_temp(below_key, measured));
}

/// The height a kit window's body may take on this screen, as the window gives it.
fn body_room(ctx: &egui::Context) -> f32 {
    let t = Tokens::get();
    (ctx.content_rect().height() - t.form_header_height - t.form_footer_height - t.space_24 * 2.0 - t.space_12 * 2.0).max(0.0)
}

/// How many projects the table shows before it scrolls.
const TABLE_ROWS: usize = 5;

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

/// A cell's text, not selectable, so a click on it reaches the row (#23396).
fn cell(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text).selectable(false).truncate());
}

/// The projects kept, a row each: name, kind of source, synchronisation. A click edits it.
fn projects_table(ui: &mut Ui, draft: &Draft, kept: &[ProjectConfig], hub_sync: SyncMode, acts: &mut Acts) {
    let columns = [
        ui_kit::Column::new(tr!("hub.settings_name"), 1.4).flex(),
        ui_kit::Column::new(tr!("hub.settings_column_source"), 1.0).flex(),
        ui_kit::Column::new(tr!("hub.settings_sync"), 1.2).flex(),
    ];
    let edited = draft.editing.as_ref().filter(|e| !e.new).map(|e| e.project.id.as_str());
    ui_kit::table_fitted(ui, "hub_settings_projects", &columns, tr!("hub.settings_empty"), |ui, table| {
        table.headers(ui, |_, _| false);
        for (i, p) in kept.iter().enumerate() {
            let ty = source_type(&p.source);
            let source = ty.map_or_else(|| p.source.clone(), |ty| ty.label().to_string());
            let sync = sync_text(p, hub_sync);
            let r = table.row(ui, &p.id, edited == Some(p.id.as_str()), |row| {
                row.cell(|ui| {
                    let t = Tokens::get();
                    let (at, _) = ui.allocate_exact_size(Vec2::splat(t.space_14), egui::Sense::hover());
                    crate::icons::paint_ink(ui.painter(), at, ty.map_or("folder", |ty| ty.icon()), t.form_dim);
                    cell(ui, &p.name);
                });
                row.cell(|ui| cell(ui, &source));
                row.cell(|ui| cell(ui, &sync));
            });
            solidcraft_ui_registry::publish_target(&format!("hub:settings:project:{i}"), r.rect);
            if r.clicked() {
                acts.edit = Some(i);
            }
        }
    });
}

/// Under the table, always there: the project being edited in two columns (what it reads on the
/// left, how it synchronises on the right), Save edit and Delete at the right. With no project
/// being edited, the same fields stand empty and disabled.
fn editor(ui: &mut Ui, draft: &mut Draft, kept: &[ProjectConfig], browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    let editing = draft.editing.is_some();
    let heading = if editing { draft.display_name() } else { tr!("hub.settings_pick").to_string() };
    ui_kit::heading(ui, &heading);
    let mut blank = Draft {
        editing: Some(Editing { project: ProjectConfig { source: "folder".into(), ..Default::default() }, ..Default::default() }),
        ..Default::default()
    };
    let mut ignored = Acts::default();
    let (form, form_acts) = if editing { (&mut *draft, &mut *acts) } else { (&mut blank, &mut ignored) };
    ui.add_enabled_ui(editing, |ui| {
        ui.columns(2, |cols| {
            if let [left, right] = cols {
                left.set_min_height(3.0 * (t.control_height + t.form_gap_y));
                source_fields(left, form, browse, form_acts);
                sync_fields(right, form);
            }
        });
    });
    let problem = draft
        .missing()
        .map(|field| tr!("hub.settings_required", project = &draft.display_name(), field = (field.label)()).to_string())
        .or_else(|| draft.error.clone());
    let can_save = draft.dirty(kept) && draft.missing().is_none();
    ui.add_space(t.space_6);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_6;
        if let Some(problem) = &problem {
            ui_kit::text(ui, problem, ui_kit::Text::Error("hub:settings:error"));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let delete =
                ui_kit::button(ui, tr!("hub.settings_delete"), if editing { ui_kit::Button::DangerOutlined } else { ui_kit::Button::Enabled(false) })
                    .backing_on_hover_text(tr!("hub.settings_remove_tip"));
            solidcraft_ui_registry::publish_target("hub:settings:delete", delete.rect);
            acts.delete |= delete.clicked() && editing;
            let save = ui_kit::button(ui, tr!("hub.settings_save"), if can_save { ui_kit::Button::Primary } else { ui_kit::Button::Enabled(false) })
                .backing_on_hover_text(tr!("hub.settings_save_tip"));
            solidcraft_ui_registry::publish_target("hub:settings:save", save.rect);
            acts.save |= save.clicked() && can_save;
        });
    });
}

/// The left column: name, kind of source, and that source's settings.
fn source_fields(ui: &mut Ui, draft: &mut Draft, browse: bool, acts: &mut Acts) {
    let t = Tokens::get();
    let Some(project) = draft.editing.as_ref().map(|e| e.project.clone()) else { return };
    let ty = source_type(&project.source);

    let mut name = project.name.clone();
    let hint = ty.map(|ty| ty.default_name(&project.settings)).unwrap_or_default();
    let changed = ui_kit::row(ui, tr!("hub.settings_name"), |ui| {
        let r = ui.scope(|ui| ui_kit::text_field(ui, &mut name, &hint));
        solidcraft_ui_registry::publish_target("hub:settings:name", r.response.rect);
        r.inner.1
    });
    if changed && let Some(e) = draft.editing.as_mut() {
        e.project.name = name;
    }

    // The kind of source: the offered ones, and the project's own.
    let kinds = kinds_for(&project.source);
    let labels: Vec<&str> = kinds.iter().map(|k| k.label()).collect();
    let mut at = kinds.iter().position(|k| k.id() == project.source).unwrap_or(0);
    let r = ui_kit::choice_row(ui, tr!("hub.settings_column_source"), "sc_hub_settings_source", &mut at, &labels);
    solidcraft_ui_registry::publish_target("hub:settings:source", r.rect);
    if let Some(kind) = kinds.get(at).filter(|k| k.id() != project.source) {
        // The new kind's fields are drawn from the next frame on.
        draft.set_source(kind.id());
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
                            // The label's width and the button's padding on both sides.
                            let padding = 2.0 * ui.spacing().button_padding.x;
                            ui.painter().layout_no_wrap(browse_label.to_string(), egui::FontId::proportional(t.font_label), t.form_ink).rect.width()
                                + padding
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
                    draft.set_setting(field.key, value);
                }
            }
            FieldKind::Secret => {
                let name = secret_name(&project.id, field.key);
                if draft.keychain {
                    let mut typed = draft.editing.as_ref().and_then(|e| e.typed.get(&name)).cloned().unwrap_or_default();
                    let hint = if draft.stored.contains(&name) { tr!("hub.settings_secret_saved") } else { "" };
                    let r =
                        ui_kit::row(ui, label, |ui| ui_kit::password_field(ui, Id::unique("sc_hub_settings_secret").with(&name), &mut typed, hint));
                    solidcraft_ui_registry::publish_target(&format!("hub:settings:field:{}", field.key), r.rect);
                    if r.changed()
                        && let Some(e) = draft.editing.as_mut()
                    {
                        e.typed.insert(name, typed);
                    }
                } else {
                    ui_kit::row(ui, label, |ui| ui_kit::text(ui, tr!("hub.settings_keychain_missing"), ui_kit::Text::Hint("hub:settings:keychain")));
                }
            }
        }
    }
}

/// The right column: the project's own synchronisation, and its frequency when automatic.
fn sync_fields(ui: &mut Ui, draft: &mut Draft) {
    let Some(sync) = draft.editing.as_ref().map(|e| e.project.sync) else { return };
    let mut choice = match sync {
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
    if changed && let Some(e) = draft.editing.as_mut() {
        e.project.sync = sync_choice(sync, choice);
        return;
    }
    if let Some(mut at) = sync.and_then(every_of) {
        let labels: Vec<&str> = Every::ALL.iter().map(|e| e.label()).collect();
        let r = ui_kit::choice_row(ui, tr!("hub.settings_every"), "sc_hub_settings_project_every", &mut at, &labels);
        solidcraft_ui_registry::publish_target("hub:settings:project_sync:every", r.rect);
        // Only a frequency picked changes it: Manual or the hub's setting chosen above stay.
        if let (Some(every), Some(e)) = (Every::ALL.get(at).filter(|e| Some(SyncMode::Auto(**e)) != sync), draft.editing.as_mut()) {
            e.project.sync = Some(SyncMode::Auto(*every));
        }
    }
}

/// A project's synchronisation once `choice` (the hub's, Manual, Automatic) is picked; an
/// automatic one keeps its frequency.
fn sync_choice(current: Option<SyncMode>, choice: usize) -> Option<SyncMode> {
    match choice {
        0 => None,
        1 => Some(SyncMode::Manual),
        _ => Some(mode_from_index(current.unwrap_or_default(), 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, rect_of};

    fn folder(id: &str, path: &str) -> ProjectConfig {
        ProjectConfig {
            id: id.into(),
            name: String::new(),
            source: "folder".into(),
            settings: std::iter::once(("path".to_string(), path.to_string())).collect(),
            sync: None,
        }
    }

    #[test]
    fn new_makes_a_folder_project_that_needs_its_folder_and_takes_a_free_id() {
        let kept = [folder("p1", "/work/rover")];
        let mut d = Draft::new(BTreeSet::new(), true);
        d.new_project(&kept);
        let e = d.editing.as_ref().map(|e| (e.new, e.project.id.clone(), e.project.source.clone()));
        assert_eq!(e, Some((true, "p2".to_string(), "folder".to_string())));
        assert!(d.missing().is_some(), "the folder is required");
        assert!(d.dirty(&kept), "a new project is always worth saving");
        d.set_setting("path", "  /work/arm ".into());
        assert!(d.missing().is_none());
        let p = d.finished().unwrap_or_default();
        assert_eq!((p.name.as_str(), p.setting("path")), ("arm", "/work/arm"), "the name comes from the folder, the path is trimmed");
    }

    #[test]
    fn a_second_click_stops_editing_and_an_unchanged_project_is_not_dirty() {
        let kept = [folder("p1", "/work/rover"), folder("p2", "/work/arm")];
        let mut d = Draft::new(BTreeSet::new(), true);
        d.edit(&kept, 1);
        assert_eq!(d.editing.as_ref().map(|e| e.project.id.as_str()), Some("p2"));
        assert!(!d.dirty(&kept));
        d.set_setting("path", "/work/other".into());
        assert!(d.dirty(&kept));
        d.edit(&kept, 0);
        assert_eq!(d.editing.as_ref().map(|e| e.project.id.as_str()), Some("p1"), "another row drops the edit");
        d.edit(&kept, 0);
        assert!(d.editing.is_none());
        d.edit(&kept, 9);
        assert!(d.editing.is_none(), "a row that isn't there edits nothing");
    }

    #[test]
    fn the_workshop_is_offered_only_to_a_workshop_project_and_a_change_of_source_drops_old_settings() {
        let offered: Vec<&str> = kinds_for("folder").iter().map(|k| k.id()).collect();
        assert_eq!(offered, ["folder"], "the Workshop comes from a link on its site");
        let own: Vec<&str> = kinds_for("workshop").iter().map(|k| k.id()).collect();
        assert_eq!(own, ["folder", "workshop"], "a Workshop project still shows its own kind");
        let kept = [folder("p1", "/work/rover")];
        let mut d = Draft::new(BTreeSet::new(), true);
        d.edit(&kept, 0);
        d.set_source("workshop");
        assert!(d.editing.as_ref().is_some_and(|e| e.project.source == "workshop" && e.project.settings.is_empty()));
        d.set_source("nonsense");
        assert!(d.editing.as_ref().is_some_and(|e| e.project.source == "workshop"));
    }

    #[test]
    fn a_project_set_to_automatic_goes_back_to_manual_or_the_hubs_setting() {
        let auto = Some(SyncMode::Auto(Every::Minutes5));
        assert_eq!(sync_choice(auto, 1), Some(SyncMode::Manual));
        assert_eq!(sync_choice(auto, 0), None);
        assert_eq!(sync_choice(auto, 2), auto, "Automatic again keeps its frequency");
        assert_eq!(sync_choice(None, 2), Some(SyncMode::Auto(Every::default())));
    }

    #[test]
    fn sync_choices_keep_the_frequency() {
        let auto = SyncMode::Auto(Every::Hour1);
        assert_eq!(mode_from_index(auto, 1), auto);
        assert_eq!(mode_from_index(auto, 0), SyncMode::Manual);
        assert_eq!(mode_from_index(SyncMode::Manual, 1), SyncMode::Auto(Every::default()));
        assert_eq!(every_of(auto), Some(5));
        assert_eq!(every_of(SyncMode::Manual), None);
        let mut p = folder("p1", "/x");
        let follows = sync_text(&p, SyncMode::Manual);
        p.sync = Some(SyncMode::Manual);
        assert_ne!(sync_text(&p, SyncMode::Manual), follows, "its own setting reads apart from the hub's");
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

    fn settle(h: &mut Harness, t: &mut f64) {
        for _ in 0..4 {
            *t += 0.05;
            frame(h, *t, vec![]);
        }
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
        settle(h, t);
    }

    #[test]
    fn new_save_edit_and_delete_keep_and_forget_projects_and_escape_closes() {
        let mut h = Harness::new();
        let mut t = 100.0;
        let mut hub = std::mem::take(&mut h.app.hub);
        open(&h.app, &mut hub);
        h.app.hub = hub;
        settle(&mut h, &mut t);
        click(&mut h, &mut t, "hub:settings:new");
        assert!(h.app.hub.settings.as_ref().is_some_and(|d| d.editing.is_some()));
        assert!(h.app.preferences.hub_projects.is_empty(), "nothing is kept before Save edit");
        // The folder is required: Save edit does nothing.
        click(&mut h, &mut t, "hub:settings:save");
        assert!(h.app.preferences.hub_projects.is_empty());
        if let Some(d) = h.app.hub.settings.as_mut() {
            d.set_setting("path", "/work/rover".into());
        }
        settle(&mut h, &mut t);
        click(&mut h, &mut t, "hub:settings:save");
        assert_eq!(h.app.preferences.hub_projects.len(), 1, "Save edit keeps the project at once");
        assert_eq!(h.app.preferences.hub_projects[0].name, "rover");
        assert!(h.app.hub.reload);

        // An automatic project shows its frequency, and the frequency row leaves the mode alone.
        let sync = |h: &Harness| h.app.hub.settings.as_ref().and_then(|d| d.editing.as_ref()).and_then(|e| e.project.sync);
        if let Some(e) = h.app.hub.settings.as_mut().and_then(|d| d.editing.as_mut()) {
            e.project.sync = Some(SyncMode::Auto(Every::Minutes5));
        }
        settle(&mut h, &mut t);
        assert!(rect_of("hub:settings:project_sync:every").is_some());
        assert_eq!(sync(&h), Some(SyncMode::Auto(Every::Minutes5)));

        // Delete asks, then forgets it.
        click(&mut h, &mut t, "hub:settings:delete");
        assert!(h.app.hub.settings.as_ref().is_some_and(|d| d.deleting));
        click(&mut h, &mut t, "dialog:ok");
        assert!(h.app.preferences.hub_projects.is_empty(), "the project is gone from the hub");

        // Escape closes the window.
        t += 0.05;
        frame(
            &mut h,
            t,
            vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
        );
        assert!(h.app.hub.settings.is_none());
    }
}
