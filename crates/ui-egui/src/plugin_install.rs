//! Install plugin…: pick a plugin `.zip`, review what it asks for, and install it with
//! `plugin.install`. Desktop only; Preferences › Plugins and menus call [`start`]. The command itself never asks anything:
//! this question is the menu's.

use serde_json::{Value, json};
use solidcraft_ui_text::{format, tr_by_id};

use crate::{SolveApp, ui_kit};

/// The plugin package jobs running now, for `control.pending` and `control.running` (#20814).
pub fn running_jobs() -> Vec<Value> {
    crate::plugins::running_jobs()
}

/// The plugin waiting for the user's answer.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) ask: Option<Ask>,
    /// A late folder picker answer belongs only to the review that opened it.
    generation: u64,
    pub(crate) url: Option<String>,
    /// The URL form's field asks for the keyboard until it has it, once per opening: asked on
    /// every frame, it would take the keyboard back from Tab (#35802).
    pub(crate) url_focus: bool,
}

pub(crate) struct Ask {
    details: bool,
    pub(crate) path: String,
    /// `plugin.install`'s dry-run reply.
    pub(crate) plugin: Value,
    pub(crate) grants: solidcraft_engine::plugin::Grants,
    /// A downloaded update of an installed plugin (`plugin_updates`).
    pub(crate) update: bool,
    /// URL-only provenance from the dry-run reply, never the manifest's update source.
    pub(crate) source: Option<String>,
}

/// Whether this build installs plugins: the browser has no plugins folder.
pub fn available() -> bool {
    !cfg!(target_arch = "wasm32")
}

/// Whether this build installs plugins from an address: from a URL, a Workshop link or a plugin's
/// GitHub update. Not in the Mac App Store build (the `mas` feature, issue #26091), where App
/// Review guideline 2.5.2 bars downloading code that adds features; there plugins install from a
/// `.zip` the user picks only. `plugin.install` refuses a `url` there too.
pub fn from_addresses() -> bool {
    solidcraft_engine::plugin::install::NETWORK_INSTALLS
}

/// Install plugin…: the file dialog for a `.zip`, then the question.
pub fn start(app: &mut SolveApp) {
    if !available() {
        return;
    }
    app.pick_file(tr!("plugin_install.zip_kind"), &["zip"], |app, path| {
        if let Some(path) = path {
            review(app, path);
        }
    });
}

/// The URL form starts the same background command and permission review as a local archive.
fn show_url(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut url) = app.plugin_install.url.take() else { return };
    if !from_addresses() {
        return;
    }
    let valid = !url.trim().is_empty() && !crate::plugins::busy(app);
    let mut focus = app.plugin_install.url_focus;
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_plugin_install_url"), "import", tr!("plugin_install.url_title"))
        .actions(tr!("plugin_install.url_fetch"), tr!("plugin_install.cancel"), None)
        .show(ctx, valid, |ui| {
            ui_kit::text(ui, tr!("plugin_install.url_label"), ui_kit::Text::Report("plugin_url_label", false));
            let (_, field) = ui_kit::text_field_reserving(ui, &mut url, tr!("plugin_install.url_hint"), 0.0);
            // The field takes the keyboard when the form opens, asked until it has it (over a modal
            // egui drops the first frame's request), then never again, so Tab reaches the buttons
            // (#35802). egui's own focus, not the response's, which also wants the window focused.
            if focus {
                if ui.memory(|m| m.has_focus(field.id)) {
                    focus = false;
                } else {
                    field.request_focus();
                    ui.ctx().request_repaint();
                }
            }
            crate::scenario::publish_target("prefs:plugins:url", field.rect);
            ui_kit::text(ui, tr!("plugin_install.url_hint"), ui_kit::Text::Hint("plugin_url_hint"));
        });
    app.plugin_install.url_focus = focus;
    if !closed && action == ui_kit::Action::None {
        // The open form owns the keys, as Preferences' profile rename does: Preferences types into
        // its own search only while nothing else takes them, and a field's own check misses an
        // unfocused window (#35802). Not on the frame it closes, or the next frame's typing,
        // drawn after Preferences on Home, would go nowhere.
        crate::ui_kit::settings_search::note_key_sink(ctx);
    }
    match action {
        ui_kit::Action::Ok => {
            let source = url.trim().to_string();
            if let Err(error) = crate::plugins::start_package(
                app,
                "plugin.install",
                json!({"url":source,"dry_run":true}),
                crate::plugins::PackageAction::Describe { path: source },
            ) {
                app.set_status(tr!("plugin_install.failed", error = &error), true);
            }
        }
        ui_kit::Action::Cancel => {}
        _ if closed => {}
        _ => app.plugin_install.url = Some(url),
    }
    if app.plugin_install.url.is_none() {
        app.plugin_install.url_focus = false;
    }
}

/// Checks the `.zip` and asks; a `.zip` that can't be installed is said at once.
pub(crate) fn review(app: &mut SolveApp, path: String) {
    let mut params = json!({"path": path, "dry_run": true});
    if let Some(repository) = crate::plugin_updates::repository(app, &path)
        && let Some(fields) = params.as_object_mut()
    {
        fields.insert("repository".into(), json!(repository));
    }
    if let Err(error) = crate::plugins::start_package(app, "plugin.install", params, crate::plugins::PackageAction::Describe { path }) {
        app.set_status(tr!("plugin_install.failed", error = &error), true);
    }
}

/// A checked package; updates reuse named folders only for the same or lower access.
pub(crate) fn described(app: &mut SolveApp, path: String, plugin: Value) {
    let permissions = plugin.get("permissions");
    let stored = plugin
        .get("replaces")
        .and_then(Value::as_str)
        .and_then(|_| plugin.get("id").and_then(Value::as_str))
        .and_then(|id| app.session.plugin_state.grants.get(id));
    let grants = solidcraft_engine::plugin::Grants {
        package_hash: None,
        commands: (!command_pattern_rows(&plugin).is_empty()).then(|| list(plugin.get("commands")).into_iter().collect()),
        command_groups: list(permissions.and_then(|p| p.get("command_groups"))).into_iter().collect(),
        folders: permissions
            .and_then(|p| p.get("files"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|folder| {
                let mut grant = solidcraft_engine::plugin::FileGrant {
                    name: text(folder, "name"),
                    folder: Default::default(),
                    read: folder.get("read").and_then(Value::as_bool).unwrap_or(false),
                    write: folder.get("write").and_then(Value::as_bool).unwrap_or(false),
                };
                if let Some(previous) = stored
                    .and_then(|grants| grants.folders.iter().find(|previous| previous.name == grant.name))
                    .filter(|previous| grant.access() <= previous.access())
                {
                    grant.folder = previous.folder.clone();
                }
                grant
            })
            .collect(),
        fuel: fuel_request(&plugin, app.preferences.plugin_max_fuel),
        memory_mib: memory_request(&plugin, app.preferences.plugin_max_memory_mib),
        input_folder: permissions.and_then(|p| p.get("input_folder")).and_then(Value::as_bool).unwrap_or(false),
    };
    let update = match crate::plugin_updates::prepare(app, &path, &plugin) {
        None => false,
        Some(Ok(())) => true,
        Some(Err(error)) => {
            let name = text(&plugin, "name");
            app.set_status(tr!("plugin_update.failed", plugin = &name, error = &error), true);
            return;
        }
    };
    // These are editable starting values, not grants for the new package. Install validates
    // every folder on its worker, including a stored folder that has since disappeared.
    app.plugin_install.generation = app.plugin_install.generation.wrapping_add(1);
    let source = plugin.get("source").and_then(Value::as_str).map(str::to_owned);
    app.plugin_install.ask = Some(Ask { details: false, path, plugin, grants, update, source });
}

fn browse_folder(app: &mut SolveApp, name: String) {
    let generation = app.plugin_install.generation;
    app.pick_folder("", move |app, path| {
        if app.plugin_install.generation == generation
            && let Some(path) = path
            && let Some(ask) = app.plugin_install.ask.as_mut()
            && let Some(grant) = ask.grants.folders.iter_mut().find(|grant| grant.name == name)
        {
            grant.folder = path.into();
        }
    });
}

/// The memory the plugin asks for, in MiB, when that is more than the user's ceiling for plugins:
/// Install approves it for this package. Within the ceiling there is nothing to approve.
pub(crate) fn memory_request(plugin: &Value, ceiling: usize) -> Option<usize> {
    let asked = plugin.pointer("/limits/memory_mib").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok())?;
    (asked > ceiling && asked <= solidcraft_engine::plugin::MAX_MEMORY_MIB).then_some(asked)
}

/// The manifest's fuel request when it needs approval above Max plugin fuel.
pub(crate) fn fuel_request(plugin: &Value, ceiling: u64) -> Option<u64> {
    let asked = plugin.pointer("/limits/fuel").and_then(Value::as_u64)?;
    (asked > ceiling && asked <= solidcraft_engine::plugin::MAX_APPROVED_FUEL).then_some(asked)
}

fn text(plugin: &Value, key: &str) -> String {
    plugin.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}
fn list(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// Pattern rows keep their reviewed command list, including overlapping namespaces.
fn command_pattern_rows(plugin: &Value) -> Vec<(String, Vec<String>)> {
    plugin
        .get("command_patterns")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(pattern, commands)| (pattern.clone(), list(Some(commands))))
        .collect()
}

fn command_pattern_label(pattern: &str, commands: &[String]) -> String {
    tr!("plugin_install.command_pattern", pattern = pattern, count = &commands.len().to_string())
}

fn show_command_patterns(ui: &mut egui::Ui, plugin: &Value) {
    for (pattern, commands) in command_pattern_rows(plugin) {
        ui.push_id(("command_pattern", text(plugin, "approval"), &pattern), |ui| {
            let id = ui.make_persistent_id("expanded");
            let mut open = ui.ctx().data_mut(|data| data.get_temp::<bool>(id).unwrap_or(false));
            let label = command_pattern_label(&pattern, &commands);
            ui.horizontal(|ui| {
                let t = solidcraft_theme::Tokens::get();
                let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                if ui_kit::disclosure_button_at(ui, rect, open, &label).clicked() {
                    open = !open;
                }
                ui_kit::text(ui, &label, ui_kit::Text::Hint("plugin_command_pattern"));
            });
            ui.ctx().data_mut(|data| data.insert_temp(id, open));
            if open {
                for command in commands {
                    ui_kit::text(ui, &command, ui_kit::Text::Hint("plugin_pattern_command"));
                }
            }
        });
    }
    if let Some(line) = commands_left_out_line(plugin) {
        ui_kit::text(ui, &line, ui_kit::Text::Hint("plugin_commands_left_out"));
    }
}

/// The commands the patterns match but don't cover, for want of their permission.
fn commands_left_out_line(plugin: &Value) -> Option<String> {
    let names = list(plugin.get("commands_left_out"));
    (!names.is_empty()).then(|| tr!("plugin_install.commands_left_out", names = &names.join(", ")))
}

/// What the plugin asks for, one line each, in plain words.
pub(crate) fn permission_lines(plugin: &Value) -> Vec<String> {
    let permissions = plugin.get("permissions");
    let mut lines: Vec<String> = list(permissions.and_then(|p| p.get("command_groups")))
        .iter()
        .map(|group| match group.as_str() {
            "app" | "doc" | "file" | "plugin" => tr_by_id(&std::format!("prefs.plugin_group_{group}")).to_string(),
            other => other.to_string(),
        })
        .collect();
    // Any spelling of the version the loader accepts, such as `@0.1.0`.
    if list(plugin.get("capabilities")).iter().any(|capability| capability.split('@').next() == Some("panel-on-show")) {
        lines.push(tr!("plugin_install.panel_on_show").to_owned());
    }
    for workspace in plugin.get("workspaces").and_then(Value::as_array).into_iter().flatten() {
        let name = workspace.get("name").and_then(Value::as_str).unwrap_or_default();
        lines.push(tr!("ui.plugin_workspace.install", name = name));
        if workspace.get("on_enter").and_then(Value::as_str).is_some() || workspace.get("on_exit").and_then(Value::as_str).is_some() {
            lines.push(tr!("ui.plugin_workspace.hooks").to_owned());
        }
    }
    for folder in permissions.and_then(|p| p.get("files")).and_then(Value::as_array).into_iter().flatten() {
        let name = folder.get("name").and_then(Value::as_str).unwrap_or_default();
        let read = folder.get("read").and_then(Value::as_bool).unwrap_or(false);
        let write = folder.get("write").and_then(Value::as_bool).unwrap_or(false);
        let access = tr_by_id(match (read, write) {
            (true, true) => "prefs.plugin_folder_read_write",
            (false, true) => "prefs.plugin_folder_write",
            _ => "prefs.plugin_folder_read",
        });
        lines.push(tr!("prefs.plugin_folder", name = name, access = access));
    }
    let opens = list(plugin.get("opens"));
    if !opens.is_empty() {
        let extensions = opens.iter().map(|e| std::format!(".{e}")).collect::<Vec<_>>().join(", ");
        lines.push(tr!("plugin_install.opens", extensions = &extensions));
    }
    let writes = list(plugin.get("writes"));
    if !writes.is_empty() {
        let extensions = writes.iter().map(|e| std::format!(".{e}")).collect::<Vec<_>>().join(", ");
        lines.push(tr!("plugin_install.writes", extensions = &extensions));
    }
    if permissions.and_then(|p| p.get("input_folder")).and_then(Value::as_bool).unwrap_or(false) {
        lines.push(tr!("plugin_install.input_folder").to_string());
    }
    if permissions.and_then(|p| p.get("clock")).and_then(Value::as_bool).unwrap_or(false) {
        lines.push(tr!("plugin_install.clock").to_string());
    }
    for panel in plugin.get("panels").and_then(Value::as_array).into_iter().flatten() {
        if let Some(title) = panel.get("title").and_then(Value::as_str) {
            lines.push(tr!("plugin_install.panel", title = title));
        }
    }
    for listener in plugin.get("listeners").and_then(Value::as_array).into_iter().flatten() {
        if let Some(entry) = listener.get("entry").and_then(Value::as_str) {
            let on = list(listener.get("on"));
            // A listener can name events of the design, of the view, or of both.
            if on.iter().any(|event| event != "view.changed") {
                lines.push(tr!("prefs.plugin_design_listener", entry = entry));
            }
            if on.iter().any(|event| event == "view.changed") {
                lines.push(tr!("prefs.plugin_view_listener", entry = entry));
            }
        }
    }
    let covered: std::collections::BTreeSet<String> = command_pattern_rows(plugin).into_iter().flat_map(|(_, ids)| ids).collect();
    let commands = list(plugin.get("commands")).into_iter().filter(|id| !covered.contains(id)).count();
    match commands {
        0 => {}
        1 => lines.push(tr!("plugin_install.command_one").to_string()),
        n => lines.push(tr!("plugin_install.commands", count = &n.to_string())),
    }
    // Backgrounds for the 3D view (shaders@0.1), drawn only when picked in Preferences.
    let shaders = list(plugin.get("shaders"));
    if !shaders.is_empty() {
        lines.push(tr!("plugin_install.shaders", names = &shaders.join(", ")));
    }
    // Colours for the ribbon and panels (shaders@0.2), also only when picked in Preferences.
    let tints = list(plugin.get("tints"));
    if !tints.is_empty() {
        lines.push(tr!("plugin_install.tints", names = &tints.join(", ")));
    }
    let panels = list(plugin.get("panel_shaders"));
    if !panels.is_empty() {
        lines.push(tr!("plugin_install.panel_shaders", names = &panels.join(", ")));
    }
    let themes = plugin.get("themes").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.get("id").and_then(Value::as_str));
    let themes: Vec<&str> = themes.collect();
    if !themes.is_empty() {
        lines.push(tr!("plugin_install.themes", names = &themes.join(", ")));
    }
    // Review every declaration, including capabilities a newer host might grant.
    let granted = list(plugin.get("granted_capabilities"));
    for capability in list(plugin.get("optional_capabilities")) {
        let key = if granted.contains(&capability) {
            "plugin_install.optional_capability_supported"
        } else {
            "plugin_install.optional_capability_unavailable"
        };
        lines.push(format(key, &[("capability", &capability)]));
    }
    lines
}

/// Label the action the user is confirming. A current version in the replacement receipt
/// is the final, space-free word, even when the plugin's name has spaces (#18762).
fn install_action(plugin: &Value) -> &'static str {
    let Some(previous) = plugin.get("replaces").and_then(Value::as_str) else { return "plugin_install.install" };
    if previous.split_whitespace().last() == plugin.get("version").and_then(Value::as_str) {
        "plugin_install.replace"
    } else {
        "plugin_install.update"
    }
}

/// Keep the installed and incoming versions together near the start of the confirmation,
/// before the list of permissions a replacement will request.
fn replacement_comparison(plugin: &Value) -> Option<String> {
    let previous = plugin.get("replaces").and_then(Value::as_str)?;
    let next = std::format!("{} {}", text(plugin, "name"), text(plugin, "version"));
    Some(tr!("plugin_install.version_comparison", installed = previous, new = &next))
}

/// The two approvals an update review compares, with what the plugin could call before and can call
/// after it when either side uses namespace patterns. An approval of exact names holds no list of
/// them: the plugin's own names are read instead, and while those are unknown nothing is compared.
fn compared_grants(
    old: &solidcraft_engine::plugin::Grants,
    new: &solidcraft_engine::plugin::Grants,
    plugin: &Value,
) -> (solidcraft_engine::plugin::Grants, solidcraft_engine::plugin::Grants) {
    let (mut old, mut new) = (old.clone(), new.clone());
    if old.commands.is_some() || new.commands.is_some() {
        let named = |key: &str| plugin.get(key).map(|commands| list(Some(commands)).into_iter().collect());
        let before: Option<std::collections::BTreeSet<String>> = old.commands.take().or_else(|| named("replaced_commands"));
        let after = new.commands.take().or_else(|| named("commands"));
        if before.is_some() && after.is_some() {
            (old.commands, new.commands) = (before, after);
        }
    }
    (old, new)
}

/// Compare named requests with the stored approval, not the selected host paths.
fn permission_changes(old: &solidcraft_engine::plugin::Grants, new: &solidcraft_engine::plugin::Grants) -> (Vec<String>, Vec<String>) {
    use std::collections::BTreeMap;
    fn entries(grants: &solidcraft_engine::plugin::Grants) -> BTreeMap<(u8, String), String> {
        let mut entries = BTreeMap::new();
        for group in &grants.command_groups {
            let label = match group.as_str() {
                "app" | "doc" | "file" | "plugin" => solidcraft_ui_text::tr_by_id(&std::format!("prefs.plugin_group_{group}")).to_string(),
                _ => group.clone(),
            };
            entries.insert((0, group.clone()), label);
        }
        for folder in &grants.folders {
            // Read and write are separate permissions, including write without read.
            for (enabled, kind, key) in [(folder.read, 1, "prefs.plugin_folder_read"), (folder.write, 2, "prefs.plugin_folder_write")] {
                if enabled {
                    entries.insert(
                        (kind, folder.name.clone()),
                        tr!("prefs.plugin_folder", name = &folder.name, access = solidcraft_ui_text::tr_by_id(key)),
                    );
                }
            }
        }
        if grants.input_folder {
            entries.insert((3, String::new()), tr!("plugin_install.input_folder").to_string());
        }
        if let Some(fuel) = grants.fuel {
            entries.insert((4, fuel.to_string()), tr!("plugin_install.comparison_fuel", value = &fuel.to_string()));
        }
        if let Some(memory) = grants.memory_mib {
            entries.insert((5, memory.to_string()), tr!("plugin_install.comparison_memory", value = &memory.to_string()));
        }
        for command in grants.commands.iter().flatten() {
            entries.insert((6, command.clone()), command.clone());
        }
        entries
    }
    let old = entries(old);
    let new = entries(new);
    let added = new.iter().filter(|(key, _)| !old.contains_key(*key)).map(|(_, label)| label.clone()).collect();
    let removed = old.iter().filter(|(key, _)| !new.contains_key(*key)).map(|(_, label)| label.clone()).collect();
    (added, removed)
}

/// The question, while a plugin waits for it.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_url(app, ctx);
    let Some(mut ask) = app.plugin_install.ask.take() else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let plugin = &ask.plugin;
    let (name, version, summary) = (text(plugin, "name"), text(plugin, "version"), text(plugin, "description"));
    let replaces = plugin.get("replaces").and_then(Value::as_str).map(str::to_string);
    let lines = permission_lines(plugin);
    let changes = replaces
        .as_ref()
        .and_then(|_| plugin.get("id").and_then(Value::as_str))
        .and_then(|id| app.session.plugin_state.grants.get(id))
        .map(|old| compared_grants(old, &ask.grants, plugin))
        .map(|(old, new)| permission_changes(&old, &new));
    let title = (if ask.update { tr!("plugin_update.title") } else { tr!("plugin_install.title") }).to_string();
    let install = if ask.update { tr!("plugin_update.update") } else { solidcraft_ui_text::tr_by_id(install_action(plugin)) }.to_string();
    let cancel = tr!("plugin_install.cancel").to_string();
    let valid = crate::plugins::valid_grants(&ask.grants) && !crate::plugins::busy(app);
    let can_browse = !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some();
    let mut browse = None;
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_plugin_install"), "import", &title)
        .tone(if replaces.is_some() { ui_kit::Tone::Warning } else { ui_kit::Tone::Info })
        .actions(&install, &cancel, None)
        .show(ctx, valid, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.55).show(ui, |ui| {
                if let Some(source) = &ask.source {
                    ui_kit::status_line(ui, tr!("plugin_install.custom_banner"), ui_kit::StatusTone::Warning);
                    ui_kit::text(ui, source, ui_kit::Text::Heading("plugin_install_source"));
                }
                ui_kit::text(ui, &std::format!("{name} {version}"), ui_kit::Text::Heading("plugin_install_name"));
                if let Some(comparison) = replacement_comparison(plugin) {
                    ui_kit::text(ui, &comparison, ui_kit::Text::Report("plugin_install_version_comparison", false));
                }
                if replaces.is_some() {
                    ui_kit::text(ui, tr!("plugin_install.comparison_heading"), ui_kit::Text::Heading("plugin_install_changes"));
                    match &changes {
                        Some((added, removed)) => {
                            if added.is_empty() && removed.is_empty() {
                                ui_kit::text(ui, tr!("plugin_install.comparison_unchanged"), ui_kit::Text::Hint("plugin_install_unchanged"));
                            }
                            for (key, lines) in [("plugin_install.comparison_added", added), ("plugin_install.comparison_removed", removed)] {
                                for (i, line) in lines.iter().enumerate() {
                                    ui.push_id((key, i), |ui| {
                                        let line = format(key, &[("permission", line)]);
                                        ui_kit::text(ui, &line, ui_kit::Text::Report("plugin_install_change", false));
                                    });
                                }
                            }
                        }
                        None => {
                            ui_kit::text(ui, tr!("plugin_install.comparison_unavailable"), ui_kit::Text::Hint("plugin_install_unavailable"));
                        }
                    }
                }
                if !summary.is_empty() {
                    ui_kit::text(ui, &summary, ui_kit::Text::Report("plugin_install_summary", false));
                }
                ui_kit::text(ui, tr!("plugin_install.asks"), ui_kit::Text::Report("plugin_install_asks", false));
                if lines.is_empty() && command_pattern_rows(plugin).is_empty() && ask.grants.memory_mib.is_none() && ask.grants.fuel.is_none() {
                    ui_kit::text(ui, tr!("plugin_install.asks_nothing"), ui_kit::Text::Hint("plugin_install_nothing"));
                }
                for (i, line) in lines.iter().enumerate() {
                    ui.push_id(i, |ui| ui_kit::text(ui, &std::format!("• {line}"), ui_kit::Text::Hint("plugin_install_permission")));
                }
                show_command_patterns(ui, plugin);
                if let Some(fuel) = ask.grants.fuel {
                    let line = tr!("plugin_install.fuel", fuel = &fuel.to_string(), limit = &app.preferences.plugin_max_fuel.to_string());
                    ui_kit::text(ui, &std::format!("• {line}"), ui_kit::Text::Hint("plugin_install_fuel"));
                }
                if let Some(memory) = ask.grants.memory_mib {
                    let line = tr!("plugin_install.memory", memory = &memory.to_string(), limit = &app.preferences.plugin_max_memory_mib.to_string());
                    ui_kit::text(ui, &std::format!("• {line}"), ui_kit::Text::Hint("plugin_install_memory"));
                }
                for warning in list(plugin.get("param_warnings")) {
                    ui_kit::status_line(ui, &warning, ui_kit::StatusTone::Warning);
                }
                for grant in &mut ask.grants.folders {
                    let access = tr_by_id(match (grant.read, grant.write) {
                        (true, true) => "prefs.plugin_folder_read_write",
                        (false, true) => "prefs.plugin_folder_write",
                        _ => "prefs.plugin_folder_read",
                    });
                    let label = tr!("prefs.plugin_folder", name = &grant.name, access = access);
                    let mut path = grant.folder.display().to_string();
                    ui.push_id(&grant.name, |ui| {
                        ui_kit::row(ui, &label, |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if can_browse && ui_kit::button(ui, tr!("plugin_install.browse"), ui_kit::Button::Normal).clicked() {
                                    browse = Some(grant.name.clone());
                                }
                                ui_kit::text_field(ui, &mut path, tr!("prefs.plugin_folder_path"));
                            });
                        });
                    });
                    grant.folder = path.into();
                }
                if !ask.grants.folders.is_empty() {
                    ui_kit::text(ui, tr!("prefs.plugin_folder_note"), ui_kit::Text::Hint("plugin_folder"));
                }
                let entries: Vec<solidcraft_engine::plugin::Entry> =
                    plugin.get("entry_points").cloned().and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
                if !entries.is_empty() {
                    ui_kit::text(ui, tr!("prefs.plugin_entries"), ui_kit::Text::Report("plugin_entries", false));
                    ui_kit::checkbox(ui, tr!("plugin_install.entry_details"), &mut ask.details);
                }
                for entry in &entries {
                    ui_kit::text(ui, entry.title.as_deref().unwrap_or(&entry.name), ui_kit::Text::Hint("plugin_entry"));
                    if let Some(description) = &entry.description {
                        ui_kit::text(ui, description, ui_kit::Text::Hint("plugin_entry_description"));
                    }
                    if ask.details {
                        ui_kit::text(ui, &entry.name, ui_kit::Text::Hint("plugin_entry_id"));
                    }
                    for slot in &entry.slots {
                        let (key, name) = match slot {
                            solidcraft_engine::plugin::UiSlot::Menu { name, .. } => {
                                let name = match crate::plugin_slots::menu_name(name) {
                                    Some("File") => tr!("ui.file"),
                                    Some("Help") => tr!("ui.help"),
                                    _ => tr!("ui.plugins"),
                                };
                                ("prefs.plugin_slot_menu", name.to_string())
                            }
                            solidcraft_engine::plugin::UiSlot::Ribbon { name, .. } => (
                                "prefs.plugin_slot_ribbon",
                                // A tab the app doesn't have: the entry goes in the Plugins group.
                                crate::plugin_slots::ribbon_name(name)
                                    .map_or_else(|| tr!("ui.plugins").to_string(), |tab| crate::toolbar::ribbon_label(app, tab)),
                            ),
                        };
                        ui_kit::text(ui, &format(key, &[("name", &name)]), ui_kit::Text::Hint("plugin_entry_slot"));
                    }
                    if entry.slots.is_empty() {
                        ui_kit::text(ui, tr!("prefs.plugin_slot_command"), ui_kit::Text::Hint("plugin_entry_command"));
                    }
                }
                // Keep the existing replacement report after entry-point details. The
                // comparison above is additive and does not move this warning (#18762).
                if let Some(replaces) = &replaces {
                    ui_kit::text(ui, &tr!("plugin_install.replaces", plugin = replaces), ui_kit::Text::Report("plugin_install_replaces", true));
                }
            });
        });
    match action {
        ui_kit::Action::Ok => install_now(app, &ask),
        ui_kit::Action::Cancel => {}
        _ if closed => {}
        _ => {
            app.plugin_install.ask = Some(ask);
            if let Some(name) = browse {
                browse_folder(app, name);
            }
        }
    }
}

/// Installs the reviewed `.zip` with only the permissions and host folders shown in the question.
pub(crate) fn install_now(app: &mut SolveApp, ask: &Ask) {
    let replace = ask.plugin.get("replaces").is_some_and(Value::is_string);
    let folders: Vec<Value> = ask
        .grants
        .folders
        .iter()
        .map(|grant| {
            json!({
                "name":grant.name,"path":grant.folder,"read":grant.read,"write":grant.write
            })
        })
        .collect();
    let mut params = json!({"approval": text(&ask.plugin, "approval"), "archive": text(&ask.plugin, "archive"), "replace": replace, "approve":{"command_groups":ask.grants.command_groups,"folders":folders,"fuel":ask.grants.fuel,"memory_mib":ask.grants.memory_mib,"input_folder":ask.grants.input_folder}});
    if let Some(fields) = params.as_object_mut() {
        fields.insert(if ask.plugin.get("source").is_some() { "url" } else { "path" }.into(), json!(ask.path));
    }
    if let Some(repository) = crate::plugin_updates::repository(app, &ask.path)
        && let Some(fields) = params.as_object_mut()
    {
        fields.insert("repository".into(), json!(repository));
    }
    if let Err(error) = crate::plugins::start_package(app, "plugin.install", params, crate::plugins::PackageAction::Install) {
        app.set_status(tr!("plugin_install.failed", error = &error), true);
    }
}

pub(crate) fn installed(app: &mut SolveApp, plugin: &Value) {
    let shown = std::format!("{} {}", text(plugin, "name"), text(plugin, "version"));
    app.set_status(tr!("plugin_install.done", plugin = &shown), false);
}
#[cfg(test)]
mod tests {
    use super::*;

    fn capture_confirm(app: &mut SolveApp) {
        for (size, filename) in [(egui::vec2(1280.0, 720.0), "plugin-install-confirm.png"), (egui::vec2(640.0, 480.0), "plugin-install-small.png")] {
            let ctx = crate::fonts::test_context();
            let mut textures = std::collections::HashMap::new();
            for frame in 0..6 {
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let mut output =
                    ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.0), ..Default::default() }, |ui| {
                        crate::ui_kit::scope(ui, |ui| show(app, ui.ctx()));
                    });
                crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                output.textures_delta.clear();
                if frame == 5 {
                    let text = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join("\n");
                    assert!(text.contains("Install") && text.contains("exports (write)"), "{text}");
                    assert!(text.contains("10000000000000 fuel") && text.contains("100000000000"), "{text}");
                    assert!(text.contains("Browse…"), "{text}");
                    if size.x > 1000.0 {
                        assert!(text.contains("Menu: Plugins") && text.contains("Ribbon: Plugins"), "{text}");
                    }
                    if let Ok(directory) = std::env::var("SOLIDCRAFT_PLUGINS_EVIDENCE") {
                        let image = crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                        std::fs::create_dir_all(&directory).unwrap();
                        image.save(std::path::Path::new(&directory).join(filename)).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn plugin_install_lists_workspaces_and_read_only_hooks_before_approval() {
        crate::i18n::install();
        let lines = permission_lines(&json!({"workspaces":[
            {"name":"Machining", "on_enter":"refresh"}, {"name":"Review"}
        ]}));
        assert!(lines.iter().any(|line| line.contains("Machining")));
        assert!(lines.iter().any(|line| line.contains("Review")));
        assert!(lines.iter().any(|line| line == tr!("ui.plugin_workspace.hooks")));
        assert!(permission_lines(&json!({})).is_empty());
    }

    #[test]
    fn install_review_uses_entry_titles_and_reveals_ids_in_details() {
        let mut h = crate::scenario::Harness::new();
        described(
            &mut h.app,
            "test.zip".into(),
            json!({
                "name":"Tools", "version":"1", "entry_points":[
                    {"name":"internal-start", "title":"Start a guided part", "description":"Choose the first face"},
                    "legacy-command"
                ]
            }),
        );
        let ctx = crate::fonts::test_context();
        for details in [false, true] {
            h.app.plugin_install.ask.as_mut().unwrap().details = details;
            for frame in 0..6 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                        time: Some((frame + if details { 6 } else { 0 }) as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| ui_kit::scope(ui, |ui| show(&mut h.app, ui.ctx())),
                );
                output.textures_delta.clear();
                if frame == 5 {
                    let text = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join("\n");
                    assert!(text.contains("Start a guided part"), "{text}");
                    assert!(text.contains("Choose the first face"), "{text}");
                    assert!(text.contains("legacy-command"), "{text}");
                    assert_eq!(text.contains("internal-start"), details, "{text}");
                }
            }
        }
    }

    #[test]
    fn install_review_shows_swatch_warnings_and_keeps_install_available() {
        let mut h = crate::scenario::Harness::new();
        let warning = "x-solidcraft-swatch bad.png: invalid image; swatch omitted";
        described(&mut h.app, "test.zip".into(), json!({"name":"Finishes","version":"1","param_warnings":[warning]}));
        let ctx = crate::fonts::test_context();
        for frame in 0..6 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| ui_kit::scope(ui, |ui| show(&mut h.app, ui.ctx())),
            );
            output.textures_delta.clear();
            if frame == 5 {
                let text = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join("\n");
                assert!(text.contains(warning), "{text}");
                assert!(crate::plugins::valid_grants(&h.app.plugin_install.ask.as_ref().unwrap().grants));
                assert!(crate::scenario::handle_at("dialog:ok").is_some());
            }
        }
    }

    // Install from URL…: every build but the Mac App Store one (`mas`).
    #[cfg(not(feature = "mas"))]
    #[test]
    fn plugin_install_url_form_shows_repository_field_without_installing() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_install.url = Some("https://github.com/maker/gears".into());
        for (size, filename) in [(egui::vec2(1280.0, 720.0), "plugin-install-url.png"), (egui::vec2(640.0, 480.0), "plugin-install-url-small.png")] {
            let ctx = crate::fonts::test_context();
            let mut textures = std::collections::HashMap::new();
            for frame in 0..6 {
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let mut output =
                    ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.0), ..Default::default() }, |ui| {
                        crate::ui_kit::scope(ui, |ui| show(&mut h.app, ui.ctx()));
                    });
                crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                output.textures_delta.clear();
                if frame == 5 {
                    let text = crate::test_support::text_shapes(&output).map(|s| s.galley.text().to_owned()).collect::<Vec<_>>().join("\n");
                    assert!(
                        text.contains("Repository on GitHub") && text.contains("Review package") && text.contains("https://github.com/maker/gears"),
                        "{text}"
                    );
                    let field = crate::scenario::rect_of("prefs:plugins:url").unwrap();
                    assert!(bounds.contains_rect(field), "the URL field fits: {field:?}");
                    if let Ok(directory) = std::env::var("SOLIDCRAFT_PLUGINS_EVIDENCE") {
                        let image = crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                        std::fs::create_dir_all(&directory).unwrap();
                        image.save(std::path::Path::new(&directory).join(filename)).unwrap();
                    }
                }
            }
        }
        assert!(h.app.plugin_install.ask.is_none() && !crate::plugins::busy(&h.app));
        assert!(h.app.session.plugin_state.packages.is_empty());
    }

    #[test]
    fn plugin_install_update_shows_command_expansion_changes() {
        use solidcraft_engine::plugin::Grants;
        let old = Grants { commands: Some(["drawing.create".into(), "drawing.old".into()].into()), ..Default::default() };
        let new = Grants { commands: Some(["drawing.create".into(), "drawing.new".into()].into()), ..Default::default() };
        assert_eq!(permission_changes(&old, &new), (vec!["drawing.new".into()], vec!["drawing.old".into()]));
    }

    /// Going from exact names to a pattern, or back, shows only what the plugin gains or loses. An
    /// approval of exact names holds no list, so the plugin's own names stand for it.
    #[test]
    fn an_update_between_exact_names_and_a_pattern_shows_only_the_difference() {
        use solidcraft_engine::plugin::Grants;
        let pattern = Grants { commands: Some(["drawing.create".into(), "drawing.new".into()].into()), ..Default::default() };
        let exact = Grants::default();
        let changes = |old: &Grants, new: &Grants, plugin: &Value| {
            let (old, new) = compared_grants(old, new, plugin);
            permission_changes(&old, &new)
        };
        let to_pattern = json!({"commands":["drawing.create","drawing.new"], "replaced_commands":["drawing.create","solid.box"]});
        assert_eq!(changes(&exact, &pattern, &to_pattern), (vec!["drawing.new".into()], vec!["solid.box".into()]));
        let back = json!({"commands":["drawing.create"], "replaced_commands":["drawing.create","drawing.new"]});
        assert_eq!(changes(&pattern, &exact, &back), (vec![], vec!["drawing.new".into()]));
        // Exact names on both sides are compared as before, by their permissions alone.
        assert_eq!(changes(&exact, &exact, &back), (vec![], vec![]));
        // An installed manifest that can't be read lists nothing as new.
        assert_eq!(changes(&exact, &pattern, &json!({"commands":["drawing.create","drawing.new"]})), (vec![], vec![]));
    }

    #[test]
    fn plugin_install_review_lists_each_pattern_and_covered_commands() {
        crate::i18n::install();
        let plugin = json!({"commands":["drawing.create", "drawing.view.add", "solid.box"],
            "command_patterns":{"drawing.*":["drawing.create", "drawing.view.add"], "drawing.view.*":["drawing.view.add"]}});
        let rows = command_pattern_rows(&plugin);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], ("drawing.*".into(), vec!["drawing.create".into(), "drawing.view.add".into()]));
        assert_eq!(rows[1], ("drawing.view.*".into(), vec!["drawing.view.add".into()]));
        assert_eq!(command_pattern_label(&rows[0].0, &rows[0].1), "drawing.* - 2 commands");
        assert_eq!(permission_lines(&plugin), permission_lines(&json!({"commands":["solid.box"]})));
        let only_patterns = json!({"capabilities":["commands@0.2","command-namespaces@0.1"],
            "commands":["drawing.create"], "command_patterns":{"drawing.*":["drawing.create"]}});
        assert!(permission_lines(&only_patterns).is_empty(), "the pattern's own row says it");
        assert_eq!(commands_left_out_line(&only_patterns), None);
        let left_out = json!({"commands_left_out":["sketch.export_dxf","sketch.export_svg"]});
        let line = commands_left_out_line(&left_out).unwrap();
        assert!(line.ends_with(": sketch.export_dxf, sketch.export_svg"), "{line}");
    }

    #[test]
    fn plugin_install_permissions_use_plain_words_and_exact_folder_access() {
        // Each test runs in its own process under nextest: load the catalogs, or `tr` returns ids.
        crate::i18n::install();
        let plugin = json!({"permissions":{"command_groups":["app","doc","file","plugin"],"files":[
            {"name":"source","read":true,"write":false},
            {"name":"output","read":false,"write":true},
            {"name":"project","read":true,"write":true}
        ]},"listeners":[{"entry":"refresh","on":["design.changed"]}]});
        let lines = permission_lines(&plugin);
        assert_eq!(
            lines,
            [
                "Change application settings and use application diagnostics.",
                "Open, recover or switch designs, and see where the open design is saved.",
                "Read or write files within the approved folders.",
                "Inspect, install, remove or run other plugins.",
                "source (read)",
                "output (write)",
                "project (read and write)",
                "Refresh after design changes (refresh); cannot edit, write files or start jobs"
            ]
        );
    }

    #[test]
    fn plugin_install_review_names_panel_on_show() {
        // Each test runs in its own process under nextest: load the catalogs, or `tr` returns ids.
        crate::i18n::install();
        for capability in ["panel-on-show@0.1", "panel-on-show@0.1.0"] {
            let lines = permission_lines(&json!({"capabilities":["commands@0.2", "ui@0.1", capability]}));
            assert!(lines.iter().any(|line| line.contains("panel-on-show@0.1")), "{capability}: {lines:?}");
        }
    }

    /// The review says what each listener follows: the design, the view, or both.
    #[test]
    fn plugin_install_review_tells_view_listeners_from_design_listeners() {
        crate::i18n::install();
        let design = "Refresh after design changes (refresh); cannot edit, write files or start jobs";
        let view = "Refresh when the view comes to rest (refresh); cannot edit, write files or start jobs";
        for (on, expected) in [
            (json!(["view.changed"]), vec![view]),
            (json!(["design.links_changed"]), vec![design]),
            (json!(["view.changed", "design.changed"]), vec![design, view]),
        ] {
            assert_eq!(permission_lines(&json!({"listeners":[{"entry":"refresh","on":on}]})), expected);
        }
    }

    #[test]
    fn plugin_install_review_names_all_optional_capabilities() {
        crate::i18n::install();
        let plugin = json!({
            "capabilities": ["commands@0.2"],
            "optional_capabilities": ["user-storage@0.1", "future@0.1"],
            "granted_capabilities": ["commands@0.2", "user-storage@0.1"]
        });
        assert_eq!(
            permission_lines(&plugin),
            [
                "Optional capability: user-storage@0.1 (supported by this app)",
                "Optional capability: future@0.1 (not supported by this app; may be enabled by a later version)",
            ]
        );
        assert!(permission_lines(&json!({"capabilities":["commands@0.2"]})).is_empty());
    }

    #[test]
    fn plugin_install_asks_for_memory_only_above_the_ceiling() {
        assert_eq!(memory_request(&json!({"limits":{"memory_mib":1024}}), 128), Some(1024));
        assert_eq!(memory_request(&json!({"limits":{"memory_mib":64}}), 128), None);
        assert_eq!(memory_request(&json!({"limits":{"memory_mib":99999}}), 128), None);
        assert_eq!(memory_request(&json!({}), 128), None);
    }

    /// A review says Update for a different incoming version, Replace for the same version,
    /// and retains Install when no package with the id is installed (#18762).
    #[test]
    fn replacement_review_uses_correct_action_and_both_versions() {
        crate::i18n::install();
        let fresh = json!({"name":"Gear Tools","version":"2.0.0"});
        assert_eq!(install_action(&fresh), "plugin_install.install");
        assert!(replacement_comparison(&fresh).is_none());

        let newer = json!({"name":"Gear Tools","version":"2.0.0","replaces":"Gear Tools 1.0.0"});
        assert_eq!(install_action(&newer), "plugin_install.update");
        let comparison = replacement_comparison(&newer).expect("two versions");
        assert_eq!(comparison, "Installed: Gear Tools 1.0.0. Incoming: Gear Tools 2.0.0.");

        let same = json!({"name":"Gear Tools","version":"2.0.0","replaces":"Gear Tools 2.0.0"});
        assert_eq!(install_action(&same), "plugin_install.replace");
        assert!(replacement_comparison(&same).unwrap().contains("Incoming: Gear Tools 2.0.0"));

        // The actual confirmation draws the replacement text above the permissions.
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.plugin_install.ask =
            Some(Ask { details: false, path: "unused.zip".into(), plugin: newer, grants: Default::default(), update: false, source: None });
        let ctx = crate::fonts::test_context();
        for frame in 0..3 {
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 680.0));
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.0), ..Default::default() }, |ui| {
                crate::ui_kit::scope(ui, |ui| show(&mut app, ui.ctx()))
            });
            if frame == 2 {
                let labels = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join(" ");
                assert!(labels.contains("Update"), "the confirmation uses Update: {labels}");
                assert!(labels.contains("Gear Tools 1.0.0") && labels.contains("Gear Tools 2.0.0"), "old and new versions: {labels}");
            }
            output.textures_delta.clear();
        }
        assert!(app.plugin_install.ask.is_some(), "review never installs without approval");
    }

    #[test]
    fn url_review_shows_custom_banner_and_repository_but_zip_does_not() {
        let _language = solidcraft_ui_text::scope("en");
        let mut h = crate::scenario::Harness::new();
        // These are the URL-only fields returned by plugin.install's dry run.
        // A zip may name the same repository in its manifest's updates field.
        for from_url in [true, false] {
            let mut plugin = json!({"name":"Gears","version":"1.0.0",
                "updates":{"github":"maker/gears"}});
            if from_url {
                plugin["source"] = json!("github.com/maker/gears");
                plugin["repository"] = json!("maker/gears");
            }
            described(&mut h.app, "gears.zip".into(), plugin);
            assert_eq!(h.app.plugin_install.ask.as_ref().unwrap().source.as_deref(), from_url.then_some("github.com/maker/gears"));
            for frame in 0..3 {
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 680.0));
                let mut output = h.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(bounds),
                        time: Some((frame + if from_url { 0 } else { 3 }) as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| crate::ui_kit::scope(ui, |ui| show(&mut h.app, ui.ctx())),
                );
                // Nothing is painted: drop the frame's texture changes.
                output.textures_delta.clear();
                if frame == 2 {
                    let labels = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join(" ");
                    assert_eq!(labels.contains("Not in the Workshop, not reviewed"), from_url, "{labels}");
                    assert_eq!(labels.contains("github.com/maker/gears"), from_url, "{labels}");
                }
            }
            assert!(h.app.plugin_install.ask.is_some(), "review requires approval");
        }
    }

    fn review_folder_package(h: &mut crate::scenario::Harness, version: &str, files: Value) {
        h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
        let manifest = json!({"id":"gears","name":"Gears","version":version,"capabilities":["commands@0.1"],
            "runtime":{"module":"gears.wasm","entries":[{"name":"make"}],"commands":["file.export_stl"],
            "permissions":{"command_groups":["file"],"files":files}}});
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in [("plugin.json", serde_json::to_vec(&manifest).unwrap()), ("gears.wasm", b"\0asm".to_vec())] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, &bytes).unwrap();
        }
        let path = h.dir.join("gears.zip");
        std::fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
        review(&mut h.app, path.to_string_lossy().into_owned());
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(h.app.plugin_install.ask.is_some(), "{:?}", h.app.status);
    }

    fn install_folder_package(h: &mut crate::scenario::Harness, folder: &std::path::Path) {
        install_folder_package_with_access(h, folder, false, true);
    }

    fn install_folder_package_with_access(h: &mut crate::scenario::Harness, folder: &std::path::Path, read: bool, write: bool) {
        review_folder_package(h, "0.1.0", json!([{"name":"exports","read":read,"write":write}]));
        let mut ask = h.app.plugin_install.ask.take().unwrap();
        ask.grants.folders[0].folder = folder.to_path_buf();
        install_now(&mut h.app, &ask);
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(h.app.session.plugin_state.packages.contains_key("gears"), "{:?}", h.app.status);
    }

    #[test]
    fn plugin_install_fresh_folder_starts_empty() {
        let mut h = crate::scenario::Harness::new();
        for id in ["gears", "other-plugin"] {
            h.app.preferences.plugin_grants.insert(
                id.into(),
                solidcraft_engine::plugin::Grants {
                    folders: vec![solidcraft_engine::plugin::FileGrant { name: "exports".into(), folder: h.dir.clone(), read: true, write: true }],
                    ..Default::default()
                },
            );
        }
        review_folder_package(&mut h, "0.1.0", json!([{"name":"exports","write":true}]));
        let ask = h.app.plugin_install.ask.as_ref().unwrap();
        assert!(ask.grants.folders[0].folder.as_os_str().is_empty());
        assert!(!crate::plugins::valid_grants(&ask.grants));
        assert!(!h.dir.join("plugins/gears").exists());
    }

    #[test]
    fn plugin_install_update_read_to_read_prefills() {
        let mut h = crate::scenario::Harness::new();
        let folder = h.dir.join("Read inputs");
        std::fs::create_dir(&folder).unwrap();
        install_folder_package_with_access(&mut h, &folder, true, false);
        let approved = h.app.session.plugin_state.grants.clone();
        review_folder_package(&mut h, "0.2.0", json!([{"name":"exports","read":true}]));
        let ask = h.app.plugin_install.ask.as_ref().unwrap();
        assert_eq!(ask.grants.folders[0].folder, folder);
        assert!(ask.grants.folders[0].read && !ask.grants.folders[0].write);
        assert_eq!(h.app.session.plugin_state.grants, approved);
        assert_eq!(h.app.preferences.plugin_grants, approved, "prefill does not approve an update");
    }

    #[test]
    fn plugin_install_update_write_to_read_prefills() {
        for read in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let folder = h.dir.join("Write exports");
            std::fs::create_dir(&folder).unwrap();
            install_folder_package_with_access(&mut h, &folder, read, true);
            let approved = h.app.session.plugin_state.grants.clone();
            review_folder_package(&mut h, "0.2.0", json!([{"name":"exports","read":true}]));
            let ask = h.app.plugin_install.ask.as_ref().unwrap();
            assert_eq!(ask.grants.folders[0].folder, folder);
            assert!(ask.grants.folders[0].read && !ask.grants.folders[0].write, "the new package gets only the requested access");
            assert_eq!(h.app.session.plugin_state.grants, approved);
            assert_eq!(h.app.preferences.plugin_grants, approved);
        }
    }

    #[test]
    fn plugin_install_update_read_to_write_starts_empty() {
        let mut h = crate::scenario::Harness::new();
        let folder = h.dir.join("Read inputs");
        std::fs::create_dir(&folder).unwrap();
        install_folder_package_with_access(&mut h, &folder, true, false);
        let approved = h.app.session.plugin_state.grants.clone();
        for read in [false, true] {
            review_folder_package(&mut h, "0.2.0", json!([{"name":"exports","read":read,"write":true}]));
            let ask = h.app.plugin_install.ask.as_ref().unwrap();
            assert!(ask.grants.folders[0].folder.as_os_str().is_empty(), "new write access requires choosing the folder again");
            assert_eq!(ask.grants.folders[0].read, read);
            assert!(ask.grants.folders[0].write);
            assert!(!crate::plugins::valid_grants(&ask.grants));
            assert_eq!(h.app.session.plugin_state.grants, approved);
            assert_eq!(h.app.preferences.plugin_grants, approved, "review cannot raise the stored grant's access");
        }
    }

    #[test]
    fn plugin_install_update_prefills_stored_folder_by_name() {
        let mut h = crate::scenario::Harness::new();
        let old_folder = h.dir.join("Old exports");
        let chosen = h.dir.join("New exports");
        std::fs::create_dir(&old_folder).unwrap();
        std::fs::create_dir(&chosen).unwrap();
        install_folder_package(&mut h, &old_folder);
        let approved = h.app.session.plugin_state.grants.clone();
        review_folder_package(&mut h, "0.2.0", json!([{"name":"source","read":true},{"name":"exports","read":true}]));
        let ask = h.app.plugin_install.ask.as_ref().unwrap();
        assert!(ask.grants.folders[0].folder.as_os_str().is_empty(), "a new name starts empty");
        let exports = &ask.grants.folders[1];
        assert_eq!(exports.name, "exports");
        assert_eq!(exports.folder, old_folder, "match the grant name, not its position");
        assert!(exports.read && !exports.write, "use this package's requested access");
        assert_eq!(h.app.session.plugin_state.grants, approved, "review does not approve the update");
        assert_eq!(h.app.preferences.plugin_grants, approved);
        let mut ask = h.app.plugin_install.ask.take().unwrap();
        ask.grants.folders[0].folder = h.dir.clone();
        ask.grants.folders[1].folder = chosen.clone();
        install_now(&mut h.app, &ask);
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        let installed = &h.app.session.plugin_state.grants["gears"];
        assert_ne!(installed.package_hash, approved["gears"].package_hash);
        assert_eq!(installed.folders.iter().find(|f| f.name == "exports").unwrap().folder, chosen);
    }

    #[test]
    fn plugin_install_missing_stored_folder_is_not_granted() {
        let mut h = crate::scenario::Harness::new();
        let folder = h.dir.join("Removed exports");
        std::fs::create_dir(&folder).unwrap();
        install_folder_package(&mut h, &folder);
        let approved = h.app.session.plugin_state.grants.clone();
        let manifest_path = h.dir.join("plugins/gears/plugin.json");
        let original = std::fs::read(&manifest_path).unwrap();
        std::fs::remove_dir(&folder).unwrap();
        review_folder_package(&mut h, "0.2.0", json!([{"name":"exports","write":true}]));
        let ask = h.app.plugin_install.ask.take().unwrap();
        // A retained missing path must go through the command's existing folder error.
        assert_eq!(ask.grants.folders[0].folder, folder);
        install_now(&mut h.app, &ask);
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(h.app.status.as_ref().is_some_and(|s| s.2), "missing folder must report an error");
        assert_eq!(h.app.session.plugin_state.grants, approved, "no approval for the new package");
        assert_eq!(h.app.preferences.plugin_grants, approved);
        assert_eq!(std::fs::read(manifest_path).unwrap(), original, "the installed package is unchanged");
    }

    #[test]
    fn plugin_install_browse_fills_only_the_chosen_field_and_cancel_keeps_it() {
        let mut h = crate::scenario::Harness::new();
        let chosen = h.dir.join("Chosen exports");
        std::fs::create_dir(&chosen).unwrap();
        let answer = chosen.to_string_lossy().into_owned();
        h.app.services.pick_folder = Some(Box::new(move |_: &str| Box::pin(std::future::ready(Some(answer.clone())))));
        review_folder_package(&mut h, "0.1.0", json!([{"name":"source","read":true},{"name":"exports","write":true}]));
        h.frames(3);
        h.step(&json!({"widget":"Browse…","near":"exports (write)"})).unwrap();
        crate::file_picker::tick(&mut h.app, &h.ctx);
        let ask = h.app.plugin_install.ask.as_ref().unwrap();
        assert!(ask.grants.folders[0].folder.as_os_str().is_empty());
        assert_eq!(ask.grants.folders[1].folder, chosen);
        assert!(h.app.session.plugin_state.grants.is_empty(), "Browse does not approve anything");
        h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::ready(None))));
        h.frames(3);
        h.step(&json!({"widget":"Browse…","near":"exports (write)"})).unwrap();
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert_eq!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[1].folder, chosen);
    }

    #[test]
    fn plugin_install_browse_is_hidden_without_a_folder_picker() {
        let mut h = crate::scenario::Harness::new();
        review_folder_package(&mut h, "0.1.0", json!([{"name":"exports","write":true}]));
        h.app.services.pick_folder = None;
        h.frames(3);
        assert!(h.widget("Browse…").is_none());
    }

    #[test]
    fn plugin_install_browse_waits_and_ignores_a_replaced_review() {
        let mut h = crate::scenario::Harness::new();
        let answer = std::rc::Rc::new(std::cell::RefCell::new(None::<Option<String>>));
        let response = answer.clone();
        h.app.services.pick_folder = Some(Box::new(move |_: &str| {
            let response = response.clone();
            Box::pin(std::future::poll_fn(move |_| response.borrow_mut().take().map_or(std::task::Poll::Pending, std::task::Poll::Ready)))
        }));
        review_folder_package(&mut h, "0.1.0", json!([{"name":"exports","write":true}]));
        h.frames(3);
        h.step(&json!({"widget":"Browse…"})).unwrap();
        h.frames(3);
        assert!(h.app.file_picker_busy(), "pending picker returns to the event loop");
        assert!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[0].folder.as_os_str().is_empty());
        *answer.borrow_mut() = Some(Some(h.dir.to_string_lossy().into_owned()));
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert_eq!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[0].folder, h.dir);
        h.frames(3);
        h.step(&json!({"widget":"Browse…"})).unwrap();
        let old = h.app.plugin_install.ask.take().unwrap();
        // Even reopening the very same archive is a separate review.
        described(&mut h.app, old.path, old.plugin);
        *answer.borrow_mut() = Some(Some(h.dir.to_string_lossy().into_owned()));
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[0].folder.as_os_str().is_empty());
        assert!(h.app.session.plugin_state.grants.is_empty());
    }

    #[test]
    fn plugin_install_folder_accepts_typing_and_pasting() {
        let mut h = crate::scenario::Harness::new();
        review_folder_package(&mut h, "0.1.0", json!([{"name":"exports","write":true}]));
        h.app.plugin_install.ask.as_mut().unwrap().grants.folders[0].folder = h.dir.clone();
        h.frames(3);
        h.step(&json!({"widget":h.dir.to_string_lossy()})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        let typed = h.dir.join("Typed folder");
        h.step(&json!({"text":typed.to_string_lossy()})).unwrap();
        assert_eq!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[0].folder, typed);
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        let pasted = h.dir.join("Pasted folder");
        h.frame_with(vec![egui::Event::Paste(pasted.to_string_lossy().into_owned())]);
        assert_eq!(h.app.plugin_install.ask.as_ref().unwrap().grants.folders[0].folder, pasted);
        assert!(h.app.session.plugin_state.grants.is_empty());
    }

    #[test]
    fn plugin_install_asks_for_fuel_only_above_the_default_and_within_the_hard_ceiling() {
        let default = 100_000_000_000_u64;
        assert_eq!(fuel_request(&json!({"limits":{"fuel":10_000_000_000_000_u64}}), default), Some(10_000_000_000_000));
        assert_eq!(fuel_request(&json!({"limits":{"fuel":default}}), default), None);
        assert_eq!(fuel_request(&json!({"limits":{"fuel":10_000_000_000_001_u64}}), default), None);
        assert_eq!(fuel_request(&json!({}), default), None);
    }

    #[test]
    fn install_plugin_reviews_then_installs_and_says_so() {
        let mut h = crate::scenario::Harness::new();
        let plugins = h.dir.join("plugins");
        h.app.session.plugin_state.plugins_dir = Some(plugins.clone());
        let manifest = json!({"id":"gears","name":"Gears","version":"0.1.0","description":"Spur gears","capabilities":["commands@0.1"],
            "runtime":{"limits":{"fuel":10_000_000_000_000_u64,"memory_mib":64,"deadline_ms":5000},"module":"gears.wasm","entries":[{"name":"make","slots":[{"kind":"menu","name":"Manufacturing"},{"kind":"ribbon","name":"Manufacturing"}]}],"commands":["solid.box","file.export_stl"],
            "permissions":{"command_groups":["file"],"files":[{"name":"exports","write":true}]}}});
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in [("gears/plugin.json", serde_json::to_vec(&manifest).unwrap()), ("gears/gears.wasm", b"\0asm".to_vec())] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, &bytes).unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let path = h.dir.join("gears.zip");
        std::fs::write(&path, &zip).unwrap();
        // Dropping the plugin archive has the same reviewed path as Install plugin...
        // and never tries to open a design (#18761).
        let (tabs, before) = (h.app.docs.count(), h.app.session.doc.to_json());
        h.app.drop_path(&path.to_string_lossy());
        assert!(!h.app.file_load.busy(), "the ZIP is not a design");
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert_eq!(h.app.docs.count(), tabs);
        assert_eq!(h.app.session.doc.to_json(), before);
        let ask = h.app.plugin_install.ask.as_ref().expect("asks first");
        assert!(!plugins.join("gears").exists(), "nothing is written before the answer");
        let lines = permission_lines(&ask.plugin);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(!crate::plugins::valid_grants(&ask.grants));
        // The screenshot shows a folder a person would pick; the install below uses the test's own folder.
        h.app.plugin_install.ask.as_mut().unwrap().grants.folders[0].folder = std::path::PathBuf::from("/home/maker/Documents/Gear exports");
        h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::ready(None))));
        capture_confirm(&mut h.app);
        h.app.plugin_install.ask.as_mut().unwrap().grants.folders[0].folder = h.dir.clone();
        let ask = h.app.plugin_install.ask.take().unwrap();
        let reviewed = ask.plugin["approval"].as_str().unwrap();
        assert!(!reviewed.is_empty());
        let mut swapped = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in [("gears/plugin.json", serde_json::to_vec(&manifest).unwrap()), ("gears/gears.wasm", b"changed component".to_vec())] {
            swapped.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut swapped, &bytes).unwrap();
        }
        std::fs::write(&path, swapped.finish().unwrap().into_inner()).unwrap();
        install_now(&mut h.app, &ask);
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(!plugins.exists(), "the UI submits the reviewed hash and refuses a swapped archive");
        assert!(h.app.session.plugin_state.grants.is_empty());
        std::fs::write(&path, zip).unwrap();
        install_now(&mut h.app, &ask);
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(plugins.join("gears/gears.wasm").exists());
        assert!(h.app.session.plugin_state.packages.contains_key("gears"), "loaded without a restart");
        let grants = &h.app.preferences.plugin_grants["gears"];
        assert!(grants.command_groups.contains("file"));
        assert_eq!(grants.folders[0].folder, h.dir);
        assert_eq!(serde_json::to_value(grants).unwrap()["fuel"], 10_000_000_000_000_u64);
        // A broken .zip is refused in plain words, with no question.
        let bad = h.dir.join("bad.ZIP");
        std::fs::write(&bad, b"not a zip").unwrap();
        h.app.drop_path(&bad.to_string_lossy());
        assert!(!h.app.file_load.busy(), "a bad ZIP is still a package, not a design");
        crate::plugins::tick(&mut h.app, &h.ctx, true);
        assert!(h.app.plugin_install.ask.is_none(), "an invalid ZIP never opens an approval dialog");
        assert!(h.app.status.as_ref().is_some_and(|s| s.2), "the plugin review reports the invalid archive");
        assert_eq!(h.app.docs.count(), tabs);
    }
}

#[test]
fn permission_comparison_checks_exact_access_and_ignores_paths() {
    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("en");
    use solidcraft_engine::plugin::{FileGrant, Grants};
    let old = Grants {
        command_groups: ["doc".to_string()].into_iter().collect(),
        folders: vec![FileGrant { name: "data".into(), folder: "/private/old".into(), read: true, write: false }],
        ..Default::default()
    };
    let mut new = old.clone();
    new.folders[0].folder = "/private/new".into();
    assert_eq!(permission_changes(&old, &new), (vec![], vec![]));
    new.folders[0].read = false;
    new.folders[0].write = true;
    new.command_groups.insert("file".into());
    new.input_folder = true;
    let (added, removed) = permission_changes(&old, &new);
    assert_eq!(added.len(), 3);
    assert_eq!(removed.len(), 1);
    assert!(added.iter().any(|line| line.contains("data") && line.contains("write")));
    assert!(removed[0].contains("data") && removed[0].contains("read"));
    assert!(added.iter().chain(&removed).all(|line| !line.contains("/private/")));
}
