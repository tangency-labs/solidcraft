//! Content and activation of the application menus. Hosts choose which menus to place.
use crate::SolveApp;
use crate::toolbar::{self, FileAction};
use crate::ui_intent::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) struct AppMenu(ModuleId);

impl AppMenu {
    pub(crate) fn new() -> Result<Self, IdError> {
        ModuleId::new("app_menu").map(Self)
    }
}

fn msg(id: &str) -> Text {
    Text::Msg { id: MessageId(id.into()), args: Default::default() }
}

impl FileAction {
    /// Standard application accelerators, in the same platform-neutral spelling as the keymap.
    fn standard_chord(&self) -> Option<&'static str> {
        Some(match self {
            Self::New => "Ctrl+N",
            Self::Open => "Ctrl+O",
            Self::Save => "Ctrl+S",
            Self::SaveAs => "Ctrl+Shift+S",
            Self::Undo => "Ctrl+Z",
            Self::Redo => "Ctrl+Shift+Z",
            Self::Settings => "Ctrl+,",
            Self::Quit => "Ctrl+Q",
            _ => return None,
        })
    }

    /// The command represented by this menu activation.
    pub fn menu_command(&self) -> (&str, Option<Value>) {
        match self {
            FileAction::Settings => ("ui.prefs", Some(json!({ "open": "General" }))),
            FileAction::Shortcuts => ("ui.prefs", Some(json!({ "open": "Shortcuts" }))),
            FileAction::Quit => ("app.quit", None),
            FileAction::New => ("ui.file.new", None),
            FileAction::NewDrawing => ("ui.file.new_drawing", None),
            FileAction::NewPart => ("ui.file.new_part", None),
            FileAction::NewAssembly => ("ui.file.new_assembly", None),
            FileAction::NewDrawingFile => ("ui.file.new_drawing_file", None),
            FileAction::Open => ("ui.file.open", None),
            FileAction::OpenRecent(path) => ("ui.file.open_recent", Some(json!({ "path": path }))),
            FileAction::ClearRecent => ("ui.file.clear_recent", None),
            FileAction::Save => ("ui.file.save", None),
            FileAction::SaveAs => ("ui.file.save_as", None),
            FileAction::SaveAll => ("ui.file.save_all", None),
            FileAction::Revert => ("ui.file.revert", None),
            FileAction::SaveJson => ("ui.file.save_json", None),
            FileAction::VerifySignature => ("file.verify", None),
            FileAction::Export(format) => ("ui.file.export", Some(json!({ "format": format }))),
            FileAction::ExportMesh(format) => ("ui.file.export_mesh", Some(json!({ "format": format }))),
            FileAction::Command(command) => (command, None),
            FileAction::Undo => ("edit.undo", None),
            FileAction::Redo => ("edit.redo", None),
            FileAction::AgentChat => ("ui.agent_chat", Some(json!({ "toggle": true }))),
        }
    }
}

enum Binding {
    File(FileAction),
    DesignFile(FileAction),
    Start(&'static str),
    ClearRecent,
    ExportOptions(&'static str),
    VisibleOnly,
    Help(String),
    Plugin { command: String, needs_design: bool },
    Package,
    Download,
    BrowserFiles,
    Install,
    Plugins,
    Customize,
}

impl Binding {
    fn reference(&self) -> ActionRef {
        let (id, params) = match self {
            Self::File(action) | Self::DesignFile(action) => action.menu_command(),
            Self::Start(id) => (*id, None),
            Self::ClearRecent => ("ui.file.clear_recent", None),
            Self::ExportOptions("step") => return ActionRef::Ui(UiAction::OpenPanel { panel: "export_step_options".into() }),
            Self::ExportOptions(_) => return ActionRef::Ui(UiAction::OpenPanel { panel: "export_iges_options".into() }),
            Self::VisibleOnly => return ActionRef::Ui(UiAction::Toggle),
            Self::Help(topic) if matches!(topic.as_str(), "docs" | "about" | "version" | "kofi" | "discord" | "connect") => {
                return ActionRef::Ui(UiAction::ShowHelp { topic: topic.clone() });
            }
            Self::Help(item) => ("ui.help", Some(json!({"item":item}))),
            Self::Plugin { command, .. } => (command.as_str(), None),
            Self::Package => ("file.package", None),
            Self::Download => ("download", None),
            Self::BrowserFiles => return ActionRef::Ui(UiAction::OpenPanel { panel: "browser_files".into() }),
            Self::Install => return ActionRef::Ui(UiAction::OpenPanel { panel: "install".into() }),
            Self::Plugins => ("ui.prefs", Some(json!({"open":"Plugins"}))),
            Self::Customize => ("ui.appBarCustomize", None),
        };
        ActionRef::Command { id: id.into(), params }
    }

    fn enabled(&self, app: &SolveApp) -> bool {
        match self {
            Self::DesignFile(action) => toolbar::design_shown(app) && action.enabled(app),
            Self::File(action) => action.enabled(app),
            Self::Start("drawing.print") => true,
            Self::Start("file.send_to_slicer") => toolbar::design_shown(app) && crate::dialogs_save_mesh::available(app),
            Self::Start(_) => toolbar::design_shown(app),
            Self::Plugin { needs_design, .. } => !*needs_design || toolbar::design_shown(app),
            Self::ClearRecent => !app.home.recent.is_empty() && !app.file_picker_busy() && !app.file_load_holds() && app.issue_report.draft.is_none(),
            Self::Help(item) => crate::help::available(app, item) && crate::help::listed(item),
            Self::ExportOptions(format) => toolbar::design_shown(app) && FileAction::Export(format).enabled(app),
            Self::Package | Self::Download | Self::VisibleOnly => toolbar::design_shown(app),
            _ => true,
        }
    }

    // The File popup keeps its document rows available while a design is shown. FileAction::run
    // checks the picker and report again, as it does for the corresponding native menu action.
    fn popup_enabled(&self, app: &SolveApp) -> bool {
        use FileAction as F;
        match self {
            Self::File(F::New | F::Open | F::OpenRecent(_) | F::Settings | F::Shortcuts | F::Quit) => true,
            Self::File(F::Save | F::SaveAs | F::SaveAll | F::Command(_) | F::Export("glb" | "usd")) | Self::DesignFile(_) => {
                toolbar::design_shown(app)
            }
            Self::File(F::Revert | F::VerifySignature) => toolbar::design_shown(app) && app.session.path.is_some(),
            _ => self.enabled(app),
        }
    }

    fn run(self, app: &mut SolveApp) {
        match self {
            Self::File(action) | Self::DesignFile(action) => action.run(app),
            Self::Start(id) => app.start(id),
            Self::ClearRecent => FileAction::ClearRecent.run(app),
            Self::ExportOptions(format) => toolbar::run_export_options(app, format),
            Self::VisibleOnly => app.preferences.export_visible_only = !app.preferences.export_visible_only,
            Self::Help(item) => app.run_menu_help(&item),
            Self::Plugin { command, .. } => crate::plugin_slots::begin(app, &command),
            Self::Package => crate::dialogs_package::open(app),
            Self::Download => toolbar::download_design(app),
            Self::BrowserFiles => {
                if let Some(show) = &app.services.browser_files {
                    show();
                }
            }
            Self::Install => {
                if let Some(offer) = crate::install::offered(app) {
                    crate::install::start(app, offer);
                }
            }
            Self::Plugins => crate::prefs::open_at(app, crate::prefs::PAGE_PLUGINS),
            Self::Customize => app.start("ui.appBarCustomize"),
        }
    }
}

/// A menu is built the same way for describe and handle. Only a currently enabled
/// leaf with the requested identity supplies an activation.
#[derive(Clone, Copy)]
enum Capture<'a> {
    Description,
    Activate(&'a NodeId),
    FileRow(&'a str),
    Native,
}

struct Menu<'a> {
    id: NodeId,
    app: &'a SolveApp,
    capture: Capture<'a>,
    children: Vec<Node>,
    bindings: MenuBindings,
}

/// Interactive OS menus outlive a frame. Keep the bindings from the description so
/// AppKit can ask about enabled state without rebuilding and translating the tree each tick.
#[derive(Default)]
pub struct MenuBindings(std::collections::BTreeMap<String, Binding>);

impl MenuBindings {
    pub fn standard_chord(&self, node: &str) -> Option<&'static str> {
        match self.0.get(node)? {
            Binding::File(action) => action.standard_chord(),
            _ => None,
        }
    }

    pub fn enabled(&self, app: &SolveApp, node: &str) -> bool {
        self.0.get(node).is_some_and(|action| action.enabled(app))
    }
}

impl<'a> Menu<'a> {
    fn new(id: NodeId, app: &'a SolveApp, capture: Capture<'a>) -> Self {
        Self { id, app, capture, children: Vec::new(), bindings: MenuBindings::default() }
    }

    fn add(&mut self, key: &str, label: Text, icon: &str, binding: Binding, shortcut: Option<String>) -> Option<&mut Action> {
        let id = self.id.child(key).ok()?;
        let reference = binding.reference();
        let available = if matches!(self.capture, Capture::Native) { binding.enabled(self.app) } else { binding.popup_enabled(self.app) };
        let capture = match self.capture {
            Capture::Description => false,
            Capture::Native => true,
            Capture::Activate(target) => target == &id && available,
            Capture::FileRow(row) => available && (key == row || matches!(&reference,ActionRef::Command{id,..} if id==row)),
        };
        if capture {
            self.bindings.0.insert(id.to_string(), binding);
        }
        let availability = if available { Availability::Enabled } else { Availability::Disabled(disabled_reason(self.app, &reference, &label)) };
        let action = Action {
            label,
            icon: Some(IconRef(icon.into())),
            action: reference,
            availability,
            checked: None,
            pressed: false,
            busy: false,
            help: None,
            shortcut,
        };
        self.children.push(Node { id, kind: NodeKind::Action(action), hints: Hints::default() });
        match &mut self.children.last_mut()?.kind {
            NodeKind::Action(a) => Some(a),
            _ => None,
        }
    }

    fn file(&mut self, key: &str, label: &str, icon: &str, action: FileAction, shortcut: Option<String>) {
        // Save As shows the effective, rebindable shortcut in the popup. Its AppKit
        // accelerator, like Settings and Quit in the application menu, is fixed.
        let shortcut = match action {
            FileAction::SaveAs | FileAction::Undo | FileAction::Redo => shortcut,
            FileAction::Settings | FileAction::Quit if !cfg!(target_os = "macos") => None,
            _ => shortcut.or_else(|| action.standard_chord().map(crate::keymap::chord_label)),
        };
        self.add(key, msg(label), icon, Binding::File(action), shortcut);
    }

    fn command(&mut self, id: &'static str, label: &str, icon: &str) {
        let shortcut = crate::keymap::display_for(self.app, id);
        self.file(id, label, icon, FileAction::Command(id), shortcut);
    }

    fn start(&mut self, id: &'static str, label: &str, icon: &str) {
        self.add(id, msg(label), icon, Binding::Start(id), crate::keymap::display_for(self.app, id));
    }

    /// The OS starts these writers directly. Starting their interactive commands in the
    /// in-window menu also ends the running tool. Give the two activations distinct ids.
    fn format(&mut self, format: &'static str, label: &str, icon: &str) {
        let id = format!("file.export_{format}");
        let Some(command) = solidcraft_engine_app::find_command(&id) else { return };
        self.command(command.id, label, icon);
        let source = format!("{}…", command.label);
        let action = if matches!(format, "3mf" | "stl") { FileAction::ExportMesh(format) } else { FileAction::Export(format) };
        self.native_format(format, &source, action);
    }

    fn native_format(&mut self, format: &str, source: &str, action: FileAction) {
        let Ok(parent) = self.id.child(format) else { return };
        let mut entry = Menu::new(parent, self.app, self.capture);
        let id = match action {
            FileAction::ExportMesh(_) => "ui.file.export_mesh",
            _ => "ui.file.export",
        };
        let label = super::command_catalog::label(source, self.app.tr_label(source));
        entry.add(id, label, "export", Binding::File(action), None);
        self.append(entry);
    }

    fn append(&mut self, menu: Menu<'a>) {
        self.bindings.0.extend(menu.bindings.0);
        self.children.extend(menu.children);
    }

    fn sep(&mut self, key: &str) {
        if let Ok(id) = self.id.child(key) {
            self.children.push(Node { id, kind: NodeKind::Separator, hints: Hints::default() });
        }
    }

    fn menu(&mut self, key: &str, label: &str, icon: &str, build: impl FnOnce(&mut Menu<'a>)) {
        let Ok(id) = self.id.child(key) else { return };
        let mut menu = Menu::new(id.clone(), self.app, self.capture);
        build(&mut menu);
        self.bindings.0.extend(menu.bindings.0);
        let label = super::command_catalog::label(label, self.app.tr_label(label));
        let kind = NodeKind::Menu { label, icon: Some(IconRef(icon.into())), children: menu.children };
        self.children.push(Node { id, kind, hints: Hints::default() });
    }

    fn plugins(&mut self, name: &'static str) {
        let entries = crate::plugin_slots::items(self.app, crate::plugin_slots::Slot::Menu(name));
        if !entries.is_empty() {
            self.sep("before_plugins");
        }
        let Ok(parent) = self.id.child("plugins") else { return };
        let mut plugin_rows = Menu::new(parent, self.app, self.capture);
        for item in entries {
            let needs_design = name == "File" && !item.importer;
            plugin_rows.add(
                &plugin_key(&plugin_rows.id, &item.command),
                Text::User(item.label),
                &item.icon,
                Binding::Plugin { command: item.command, needs_design },
                None,
            );
        }
        self.append(plugin_rows);
    }
}

fn plugin_key(parent: &NodeId, id: &str) -> String {
    if parent.child(id).is_ok() { id.into() } else { format!("plugin:{:x}", Sha256::digest(id.as_bytes())) }
}

fn disabled_reason(app: &SolveApp, reference: &ActionRef, label: &Text) -> Text {
    if app.file_picker_busy() || app.file_load_holds() {
        return msg("file_load.waiting");
    }
    if app.issue_report.draft.is_some() {
        return msg("app_menu.close_report");
    }
    if let ActionRef::Command { id, .. } = reference {
        if id == "ui.file.clear_recent" {
            return msg("home.recent_empty");
        }
        if app.home.open {
            let name = match label {
                Text::Msg { id, .. } => app.tr_by_id(&id.0),
                Text::User(s) => s,
            };
            return Text::Msg { id: MessageId("ui.needs_design".into()), args: [("command".into(), Arg::Text(name.into()))].into() };
        }
        match id.as_str() {
            "file.verify" if app.session.path.is_none() => return msg("ui.verify_needs_file"),
            "file.verify" if app.verifying.is_some() => return msg("ui.verify_checking"),
            "ui.file.revert" if app.session.path.is_none() => return msg("document.not_saved_yet"),
            "ui.file.new_drawing" => return msg("ui.no_geometry_yet"),
            "file.send_to_slicer" => return msg("ui.send_to_slicer_unavailable"),
            _ => {}
        }
        if let Some(spec) = solidcraft_engine_app::find_command(id)
            && let Some(reason) = crate::render_workspace::interactive_command_info(app, spec).disabled_reason
        {
            return super::command_catalog::label(&reason, app.tr_label(&reason));
        }
    }
    msg("ui.drawing_first.unavailable")
}

fn file(menu: &mut Menu<'_>, recent: &[String]) {
    use FileAction as F;
    let app = menu.app;
    let drawing = crate::drawing_workspace::active(app) && app.session.open_drawing.is_some();
    menu.file("new", "ui.new_design", "new", F::New, None);
    menu.file("new_drawing", "ui.new_drawing", "new", F::NewDrawing, None);
    menu.file("new_part", "ui.new_part", "new", F::NewPart, None);
    menu.file("new_assembly", "ui.new_assembly", "new", F::NewAssembly, None);
    menu.file("new_drawing_file", "app_menu.new_drawing_file.dialog", "new", F::NewDrawingFile, None);
    menu.file("open", "app_menu.open.dialog", "open", F::Open, None);
    menu.menu("file.open_recent", "ui.open_recent", "open", |menu| {
        let mut seen = std::collections::BTreeSet::new();
        for path in recent {
            if !seen.insert(path) {
                continue;
            }
            let missing = if crate::home::available(app, path) { "" } else { " (missing)" };
            let (label, full) = toolbar::recent_row_text(path, missing);
            let key = format!("recent:{:x}", Sha256::digest(path.as_bytes()));
            if let Some(action) = menu.add(&key, Text::User(label), "open", Binding::File(F::OpenRecent(path.clone())), None) {
                action.help = Some(Text::User(full));
            }
        }
        menu.sep("before_clear");
        menu.add("clear_recent", msg("ui.clear_recent"), "delete", Binding::ClearRecent, None);
        menu.file("ui.file.clear_recent", "ui.clear_recent", "delete", F::ClearRecent, None);
    });
    if app.services.browser_files.is_some() {
        menu.add("browser_files", msg("file_menu.browser_files"), "open", Binding::BrowserFiles, None);
    }
    menu.sep("before_save");
    menu.file("save", "ui.save", "save", F::Save, None);
    menu.file("save_as", "app_menu.save_as.dialog", "save", F::SaveAs, crate::keymap::display_for(app, "file.save_as"));
    menu.file("save_all", "cmd.file.save_all", "save", F::SaveAll, crate::keymap::display_for(app, "file.save_all"));
    menu.file("revert", "ui.revert_to_saved", "open", F::Revert, None);
    menu.file("ui.file.save_json", "Save As JSON…", "save", F::SaveJson, None);
    if !cfg!(target_arch = "wasm32") {
        menu.add("package", msg("app_menu.file.package.dialog"), "save", Binding::Package, None);
    }
    if app.services.download_design.is_some() {
        menu.add("download", msg("Download design"), "export", Binding::Download, None);
    }
    menu.sep("before_insert");
    menu.menu("file.menu.insert", "file_menu.insert", "import", |m| {
        m.file("component.insert_design", "file_menu.design", "component", F::Command("component.insert_design"), None);
        m.command("file.insert_step", "file_menu.step", "import");
        m.command("file.insert_mesh", "file_menu.mesh_file", "mesh_import");
        m.start("pointcloud.insert", "file_menu.point_cloud", "import");
    });
    if drawing {
        menu.start("drawing.export", "app_menu.drawing_export.title.dialog", "export");
    }
    menu.menu("file.menu.export", "file_menu.export", "export", |m| {
        if let Some(action) = m.add(toolbar::EXPORT_VISIBLE_ONLY, msg("file_menu.visible_bodies_only"), "eye", Binding::VisibleOnly, None) {
            action.checked = Some(app.preferences.export_visible_only);
        }
        m.sep("after_visible_only");
        m.menu("file.menu.cad_2d", "file_menu.cad_2d", "export", |m| {
            m.format("step", "file_menu.step", "export");
            m.add("export_step_options", msg("file_menu.step_options"), "export", Binding::ExportOptions("step"), None);
            m.file("export_iges", "file_menu.iges", "export", F::Export("igs"), None);
            m.add("export_iges_options", msg("file_menu.iges_options"), "export", Binding::ExportOptions("igs"), None);
            m.command("file.export_view_dxf", "file_menu.view_dxf", "export");
        });
        m.menu("file.menu.mesh", "file_menu.mesh", "mesh_export", |m| {
            m.format("3mf", "file_menu.3mf", "mesh_export");
            m.format("stl", "file_menu.stl", "mesh_export");
            m.format("obj", "file_menu.obj", "mesh_export");
        });
        m.menu("file.menu.scene", "file_menu.scene", "export", |m| {
            m.file("export_glb", "file_menu.glb", "export", F::Export("glb"), None);
            m.file("export_usd", "file_menu.openusd", "export", F::Export("usd"), None);
        });
        m.menu("file.menu.simulation", "file_menu.simulation", "export", |m| {
            m.format("urdf", "file_menu.urdf", "export");
            m.format("mjcf", "file_menu.mjcf", "export");
            m.format("sdf", "file_menu.sdf", "export");
        });
        m.sep("before_json");
        m.add("export_scad", msg("file_menu.openscad"), "export", Binding::DesignFile(F::Export("scad")), None);
        m.add("export_json", msg("file_menu.design_json"), "export", Binding::DesignFile(F::Export("json")), None);
        m.native_format("json", "Export Design as JSON…", F::Export("json"));
        let formats = crate::plugin_slots::export_slots(app);
        if !formats.is_empty() {
            m.menu("file.menu.additional_formats", "file_menu.additional_formats", "export", |m| {
                for (id, label) in formats {
                    m.add(
                        &plugin_key(&m.id, &format!("plugin_export:{id}")),
                        Text::User(label),
                        "export",
                        Binding::Plugin { command: id, needs_design: true },
                        None,
                    );
                }
            });
        }
    });
    menu.start("file.send_to_slicer", "cmd.file_send_to_slicer", "mesh_export");
    if drawing {
        menu.start("drawing.print", "app_menu.drawing_print.menu.dialog", "export");
    }
    menu.sep("before_properties");
    menu.file("document.metadata", "app_menu.document_metadata.dialog", "settings", F::Command("document.metadata"), None);
    if crate::drawing_workspace::drawing_settings::available(app) {
        menu.file("drawing.set", "app_menu.drawing_set.dialog", "settings", F::Command("drawing.set"), None);
    }
    menu.file("file.verify", "cmd.file.verify", "shield", F::VerifySignature, crate::keymap::display_for(app, "file.verify"));
    menu.sep("before_settings");
    menu.menu("file.menu.settings", "file_menu.settings", "settings", |m| {
        m.file("settings", "app_menu.preferences.dialog", "settings", F::Settings, None);
        m.file("shortcuts", "app_menu.keyboard_shortcuts.dialog", "list", F::Shortcuts, None);
        m.add("ui.appbarcustomize", msg("cmd.ui.appBarCustomize"), "settings", Binding::Customize, None);
        if !cfg!(target_arch = "wasm32") {
            m.add("plugins.preferences", msg("app_menu.plugins.dialog"), "prefs_plugins", Binding::Plugins, None);
        }
    });
    menu.plugins("File");
    menu.sep("before_quit");
    if crate::install::offered(app).is_some()
        && let Some(a) = menu.add("install", msg("install.menu"), "new", Binding::Install, None)
    {
        a.help = Some(msg("install.button_tip"));
    }
    menu.file("quit", "ui.quit", "close", F::Quit, None);
}

fn help(menu: &mut Menu<'_>) {
    let app = menu.app;
    for (id, label, icon) in [
        ("docs", "Documentation", "library"),
        ("about", "About SolidCraft", "help"),
        ("version", "help.version", "update"),
        ("updates", "update.check_for_updates", "update"),
        ("shortcuts", "Keyboard Shortcuts", "list"),
        ("messages", "Messages…", "list"),
        ("report", "Report an Issue…", "bug_report"),
        ("crashes", "Crash Reports…", "status_error"),
        ("connect", "Connect AI assistants…", "settings"),
        ("install_cli", "Install solidcraft-cli command", "settings"),
    ] {
        if id == "updates" && !crate::help::listed(id) || id == "version" && app.header.version != toolbar::VersionPlace::HelpMenu {
            continue;
        }
        let text = match id {
            "version" => {
                Text::Msg { id: MessageId(label.into()), args: [("version".into(), Arg::Text(crate::update::current_version().into()))].into() }
            }
            "updates" => msg(label),
            _ => super::command_catalog::label(label, app.tr_label(label)),
        };
        menu.add(id, text, icon, Binding::Help(id.into()), None);
    }
    menu.sep("before_links");
    for link in crate::links::LINKS {
        menu.add(link.id, msg(link.menu), link.icon, Binding::Help(link.id.into()), None);
    }
    menu.plugins("Help");
}

impl AppMenu {
    fn contents<'a>(&self, app: &'a SolveApp, recent: &[String], capture: Capture<'a>) -> Menu<'a> {
        let mut root = Menu::new(self.0.as_node_id().clone(), app, capture);
        root.menu("file", "ui.file", "", |m| file(m, recent));
        root.menu("edit", "Edit", "", |m| {
            m.file("edit.undo", "ui.undo", "", FileAction::Undo, crate::keymap::display_for(app, "edit.undo"));
            m.file("edit.redo", "ui.redo", "", FileAction::Redo, crate::keymap::display_for(app, "edit.redo"));
        });
        root.menu("window", "window_menu.window", "", |m| {
            if let Some(action) = m.add(
                "ui.agent_chat",
                super::command_catalog::label("Agent Chat", app.tr_label("Agent Chat")),
                "",
                Binding::File(FileAction::AgentChat),
                None,
            ) {
                action.checked = Some(app.agent_chat.open);
            }
        });
        root.menu("help", "ui.help", "", help);
        root
    }

    pub(crate) fn run_file_row(&self, app: &mut SolveApp, row: &str) {
        let Ok(id) = self.0.as_node_id().child("file") else { return };
        // Main runs Send to App from command search without listing it in the File menu.
        if row == "file.send_to_app" {
            app.start(row);
            return;
        }
        if let Some(index) = row.strip_prefix("recent:").and_then(|i| i.parse::<usize>().ok()) {
            if let Some(path) = app.home.recent.get(index).cloned() {
                FileAction::OpenRecent(path).run(app);
            }
            return;
        }
        let row = if row == "save_json" { "ui.file.save_json" } else { row };
        let mut menu = Menu::new(id, app, Capture::FileRow(row));
        file(&mut menu, &app.home.recent);
        if let Some((_, binding)) = menu.bindings.0.pop_first() {
            binding.run(app);
        }
    }

    fn activate(&self, app: &mut SolveApp, node: &NodeId) {
        if let Some(binding) = self.contents(app, &app.home.recent, Capture::Activate(node)).bindings.0.remove(node.as_str()) {
            binding.run(app);
        }
    }

    fn snapshot(&self, app: &SolveApp, recent: &[String], capture: Capture<'_>) -> (Node, MenuBindings) {
        let root = self.contents(app, recent, capture);
        (
            Node {
                id: root.id,
                kind: NodeKind::Group { purpose: GroupPurpose::Toolbar, label: None, children: root.children },
                hints: Hints::default(),
            },
            root.bindings,
        )
    }

    pub(crate) fn native(&self, app: &SolveApp, recent: &[String]) -> (Node, MenuBindings) {
        self.snapshot(app, recent, Capture::Native)
    }

    pub(crate) fn tree(&self, app: &SolveApp, recent: &[String]) -> Node {
        self.snapshot(app, recent, Capture::Description).0
    }
}

impl Module<SolveApp> for AppMenu {
    fn id(&self) -> &ModuleId {
        &self.0
    }
    fn role(&self) -> Role {
        Role::AppMenu
    }
    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.0.to_string(), instance: 0 }
    }
    fn describe(&self, app: &SolveApp) -> Node {
        self.tree(app, &app.home.recent)
    }
    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.act == Act::Activate && intent.phase == Phase::Commit {
            self.activate(app, &intent.node);
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_menu_item_posts_nothing_and_a_stale_enabled_item_cannot_run() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let find_save = |app: &SolveApp| toolbar::file_rows(app).into_iter().find(|row| row.id == "save_as").unwrap();
        let stale = find_save(&h.app);
        h.app.home.open = true;
        let disabled = find_save(&h.app);
        assert!(stale.enabled && !disabled.enabled);
        // An unrelated queued intent lets us observe whether the disabled click posted and drained.
        let menu = AppMenu::new().unwrap();
        h.app
            .ui_runtime
            .post()
            .post(Intent {
                node: NodeId::new("app_menu/help/messages").unwrap(),
                instance: menu.instance(),
                act: Act::Activate,
                phase: Phase::Commit,
            })
            .unwrap();
        h.app.activate_menu_item(&h.ctx, &disabled);
        assert!(!h.app.messages.open);
        h.app.activate_menu_item(&h.ctx, &stale);
        assert!(h.app.messages.open);
        assert!(!h.app.file_picker_busy() && h.app.session.path.is_none());
    }

    #[test]
    fn empty_recent_list_disables_clear_recent() {
        let h = crate::scenario::Harness::new();
        assert!(h.app.home.recent.is_empty());
        let recent = toolbar::file_rows(&h.app).into_iter().find(|r| r.id == "file.open_recent").unwrap();
        assert!(!recent.children.iter().find(|row| row.id == "clear_recent").unwrap().enabled);
    }

    #[test]
    fn edit_menu_shows_the_effective_undo_and_redo_bindings() {
        let mut h = crate::scenario::Harness::new();
        h.app.keymap.custom.insert("edit.undo".into(), vec!["Ctrl+U".into()]);
        h.app.keymap.custom.insert("edit.redo".into(), Vec::new());
        let rows = h.app.app_menu_rows("edit");
        assert_eq!(rows.iter().find(|row| row.id == "edit.undo").unwrap().shortcut, crate::keymap::chord_label("Ctrl+U"));
        assert!(rows.iter().find(|row| row.id == "edit.redo").unwrap().shortcut.is_empty());
    }

    #[test]
    fn replacing_a_recent_file_does_not_retarget_an_old_activation() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.recent = vec!["/previous.sc".into()];
        let recent = toolbar::file_rows(&h.app).into_iter().find(|r| r.id == "file.open_recent").unwrap();
        let target = recent.children[0].aliases.iter().find_map(|s| s.strip_prefix("intent:")).unwrap();
        let menu = AppMenu::new().unwrap();
        let target = NodeId::new(target).unwrap();
        h.app.home.recent.insert(0, "/replacement.sc".into());
        assert!(matches!(
            menu.contents(&h.app, &h.app.home.recent, Capture::Activate(&target)).bindings.0.get(target.as_str()),
            Some(Binding::File(FileAction::OpenRecent(path))) if path == "/previous.sc"
        ));
        h.app.home.recent.pop();
        assert!(menu.contents(&h.app, &h.app.home.recent, Capture::Activate(&target)).bindings.0.is_empty());
    }
}
