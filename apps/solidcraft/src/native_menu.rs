//! macOS placement of the AppMenu role. The OS owns its application and window chrome.
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use solidcraft_ui_egui::toolbar::FileAction;
use solidcraft_ui_egui::{
    SolveApp,
    ui_kit::{
        Item,
        present::{
            self,
            ui_intent::{ActionRef, Availability, Node, NodeKind, UiAction},
        },
    },
    window_chrome::native_menu::{self, EditLabels, MenuBar},
};

const RECENT: &str = "menu.file.recent";

fn submenu(id: &str, label: &str, children: Vec<Item>) -> Item {
    Item { children, ..Item::action(id, label, "") }
}

fn leaf(node: &Node, bindings: &solidcraft_ui_egui::MenuBindings) -> Option<Item> {
    let NodeKind::Action(a) = &node.kind else { return None };
    let (id, params) = match &a.action {
        ActionRef::Command { id, params } => (id.clone(), params.clone()),
        ActionRef::Ui(UiAction::ShowHelp { topic }) => ("ui.help".into(), Some(json!({"item":topic}))),
        _ => return None,
    };
    let mut item =
        Item::action(&id, &present::resolve(&a.label), "").alias(&format!("intent:{}", node.id)).on_if(a.availability == Availability::Enabled);
    item.params = params;
    if let Some(chord) = bindings.standard_chord(node.id.as_str()) {
        // AppKit owns these application shortcuts, including Command-Q for Quit.
        item.shortcut = chord.replacen("Ctrl+", "Cmd+", 1);
    }
    Some(item)
}

#[derive(Default)]
struct Placement {
    app: Vec<Item>,
    quit: Item,
    file: Vec<(u8, Item)>,
}

impl Placement {
    fn file(&mut self, app: &SolveApp, node: &Node, bindings: &solidcraft_ui_egui::MenuBindings) {
        if node.id.as_str().contains("/plugins/") {
            return;
        }
        let row = node.id.as_str().rsplit('/').next().unwrap_or_default();
        if let NodeKind::Menu { children, label, .. } = &node.kind {
            if row == "file.open_recent" {
                let items = children
                    .iter()
                    .filter_map(|n| {
                        if matches!(n.kind, NodeKind::Separator) {
                            return Some(Item::sep());
                        }
                        if n.id.as_str().ends_with("/clear_recent") {
                            return None;
                        }
                        let mut item = leaf(n, bindings)?;
                        if let Some(path) = item.params.as_ref().and_then(|p| p["path"].as_str()) {
                            item.label = path.to_owned();
                        }
                        Some(item)
                    })
                    .collect();
                self.file.push((0, submenu(RECENT, &present::resolve(label), items)));
            } else {
                for child in children {
                    self.file(app, child, bindings);
                }
            }
            return;
        }
        let Some(mut item) = leaf(node, bindings) else { return };
        // These are positions in the system menu, including the long, flat format labels.
        let position = match row {
            "settings" | "shortcuts" => {
                self.app.push(item);
                return;
            }
            "quit" => {
                item.label.push_str(" SolidCraft");
                self.quit = item;
                return;
            }
            "new" | "new_drawing" | "new_part" | "new_assembly" | "new_drawing_file" | "open" => 0,
            "file.insert_step" | "file.insert_mesh" | "component.insert_design" | "file.export_view_dxf" | "document.metadata" => {
                let Some(command) = solidcraft_engine_app::find_command(row) else { return };
                let title = if matches!(row, "component.insert_design" | "document.metadata") {
                    command.label.into()
                } else {
                    format!("{}…", command.label)
                };
                item.label = app.tr_label(&title).into();
                match row {
                    "file.insert_step" => 1,
                    "file.insert_mesh" => 2,
                    "component.insert_design" => 3,
                    "file.export_view_dxf" => 8,
                    _ => 14,
                }
            }
            "save" | "save_as" | "save_all" | "revert" | "ui.file.save_json" | "file.verify" => 4,
            // AppKit places the individual export formats in one flat section.
            "ui.file.export" | "ui.file.export_mesh" => match item.params.as_ref().and_then(|p| p["format"].as_str()) {
                Some("stl") => 5,
                Some("3mf") => 6,
                Some("step") => 7,
                Some("obj") => 9,
                Some("urdf") => 10,
                Some("mjcf") => 11,
                Some("sdf") => 12,
                Some("json") => 13,
                _ => return,
            },
            _ => return,
        };
        self.file.push((position, item));
    }

    fn file_items(&mut self) -> Vec<Item> {
        self.file.sort_by_key(|(position, _)| *position);
        let mut items = Vec::new();
        let mut last = None;
        for (position, item) in self.file.drain(..) {
            let group = match position {
                0 => 0,
                1..=3 => 1,
                4 => 2,
                5..=13 => 3,
                _ => 4,
            };
            if last.is_some_and(|g| g != group) {
                items.push(Item::sep());
            }
            last = Some(group);
            items.push(item);
        }
        items
    }
}

#[cfg(test)]
fn menu_bar(app: &SolveApp, recent: &[String]) -> MenuBar {
    build(app, recent).0
}

fn build(app: &SolveApp, recent: &[String]) -> (MenuBar, solidcraft_ui_egui::MenuBindings) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let mut placement = Placement::default();
    let mut menus = Vec::new();
    let (root, bindings) = app.native_menu_description(recent).unzip();
    let bindings = bindings.unwrap_or_default();
    if let Some(Node { kind: NodeKind::Group { children, .. }, .. }) = &root {
        for node in children {
            let NodeKind::Menu { children, label, .. } = &node.kind else { continue };
            let Some(name) = node.id.as_str().strip_prefix("app_menu/") else { continue };
            let rows = if name == "file" {
                placement.file(app, node, &bindings);
                placement.file_items()
            } else if name == "edit" {
                Vec::new()
            } else {
                children
                    .iter()
                    .filter_map(|n| {
                        let item = leaf(n, &bindings)?;
                        if name == "help"
                            && (item.id != "ui.help"
                                || !item.params.as_ref().and_then(|p| p["item"].as_str()).is_some_and(|id| {
                                    matches!(id, "docs" | "updates" | "shortcuts" | "messages" | "report" | "crashes" | "install_cli")
                                }))
                        {
                            return None;
                        }
                        Some(item)
                    })
                    .collect()
            };
            let label = if name == "window" { "Window".into() } else { present::resolve(label) };
            menus.push(submenu(&format!("menu.{name}"), &label, rows));
        }
    }
    let edit_labels = EditLabels {
        undo: solidcraft_ui_egui::tr!(app, "ui.undo").into(),
        redo: solidcraft_ui_egui::tr!(app, "ui.redo").into(),
        cut: solidcraft_ui_egui::tr!(app, "ui.cut").into(),
        copy: solidcraft_ui_egui::tr!(app, "ui.copy").into(),
        paste: solidcraft_ui_egui::tr!(app, "ui.paste").into(),
        select_all: app.tr_label("Select All").into(),
    };
    (
        MenuBar {
            title: "SolidCraft".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            app: placement.app,
            quit: placement.quit,
            menus,
            edit_labels,
        },
        bindings,
    )
}

fn find<'a>(items: &'a [Item], id: &str, params: Option<&Value>) -> Option<&'a Item> {
    items.iter().find_map(|i| if i.id == id && i.params.as_ref() == params { Some(i) } else { find(&i.children, id, params) })
}

fn entry<'a>(bar: &'a MenuBar, id: &str, params: Option<&Value>) -> Option<&'a Item> {
    find(&bar.app, id, params).or_else(|| find(std::slice::from_ref(&bar.quit), id, params)).or_else(|| find(&bar.menus, id, params))
}

#[cfg(target_os = "macos")]
pub struct NativeMenu {
    menu: native_menu::NativeMenu,
    bar: MenuBar,
    recent_paths: Vec<String>,
    bindings: solidcraft_ui_egui::MenuBindings,
}

#[cfg(target_os = "macos")]
impl NativeMenu {
    pub fn new(app: &SolveApp, ctx: &egui::Context) -> Result<Self, String> {
        let recent_paths = app.home.recent.iter().take(32).cloned().collect::<Vec<_>>();
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let (bar, bindings) = build(app, &recent_paths);
        let menu = native_menu::NativeMenu::new(&bar, ctx)?;
        winit::platform::macos::validate_edit_menus();
        let native = Self { menu, bar, recent_paths, bindings };
        native.update(app, ctx);
        Ok(native)
    }

    fn focused_editor(app: &SolveApp, ctx: &egui::Context) -> bool {
        ctx.egui_wants_keyboard_input() && !app.file_picker_busy() && !app.file_load_holds()
    }

    pub fn raw_input_hook(&mut self, app: &mut SolveApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
        for (id, params) in self.menu.events() {
            if let Some(item) = entry(&self.bar, &id, params.as_ref()) {
                let mut picked = item.clone();
                picked.enabled = self.enabled(app, item);
                app.activate_menu_item(ctx, &picked);
            }
        }
        // Edit menu items chosen with the mouse (their keys come as key presses).
        for action in winit::platform::macos::take_chosen_edit_actions() {
            use solidcraft_ui_egui::edit_clipboard::{self, MenuEdit};
            use winit::platform::macos::EditAction;
            let edit = match action {
                EditAction::Undo => MenuEdit::Undo,
                EditAction::Redo => MenuEdit::Redo,
                EditAction::Cut => MenuEdit::Cut,
                EditAction::Copy => MenuEdit::Copy,
                EditAction::Paste => MenuEdit::Paste,
                EditAction::SelectAll => MenuEdit::SelectAll,
            };
            edit_clipboard::menu_edit(app, ctx, raw, edit);
        }
    }

    fn enabled(&self, app: &SolveApp, item: &Item) -> bool {
        item.aliases.iter().find_map(|s| s.strip_prefix("intent:")).is_some_and(|node| self.bindings.enabled(app, node))
    }

    fn update(&self, app: &SolveApp, ctx: &egui::Context) {
        let focus = Self::focused_editor(app, ctx);
        self.menu.update(|id, params| entry(&self.bar, id, params).is_some_and(|i| self.enabled(app, i)));
        // The Edit menu's entries are the system's: winit's view answers them, greyed as here.
        let edit = solidcraft_ui_egui::edit_clipboard::edit_menu(app, ctx);
        winit::platform::macos::set_edit_actions(winit::platform::macos::EditActions {
            undo: FileAction::Undo.menu_enabled(app, focus),
            redo: FileAction::Redo.menu_enabled(app, focus),
            cut: edit.cut,
            copy: edit.copy,
            paste: edit.paste,
            paste_text: edit.paste_text,
            select_all: edit.select_all,
        });
    }

    pub fn tick(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        let changed = !self.recent_paths.iter().eq(app.home.recent.iter().take(32));
        if changed {
            self.recent_paths = app.home.recent.iter().take(32).cloned().collect();
            (self.bar, self.bindings) = build(app, &self.recent_paths);
            if let Some(recent) = find(&self.bar.menus, RECENT, None)
                && let Err(error) = self.menu.replace(RECENT, &recent.children)
            {
                app.set_status(format!("Recent designs menu: {error}"), true);
            }
        }
        self.update(app, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::toolbar::FileAction;
    const OPEN_RECENT: &str = "ui.file.open_recent";
    thread_local! {
        static LEGACY_BAR:MenuBar=menu_bar(&SolveApp::new(Default::default(),Default::default()),&["/work/a.solidcraft".into()]);
    }
    fn id_of(action: &FileAction) -> (String, Option<Value>) {
        let (id, params) = action.menu_command();
        (id.to_owned(), params)
    }
    fn item(_label: &str, action: &FileAction) -> Item {
        let (id, params) = id_of(action);
        LEGACY_BAR.with(|bar| entry(bar, &id, params.as_ref()).cloned().expect("native menu item"))
    }
    /// The Help menu's entries: the control channel's `ui.help {item}`.
    const HELP_ID: &str = "ui.help";
    /// The Help menu's items (`help::run`), top to bottom.
    const HELP: [&str; 7] = ["docs", "updates", "shortcuts", "messages", "report", "crashes", "install_cli"];

    /// What a menu entry runs.
    #[derive(Debug, PartialEq)]
    enum Entry {
        File(FileAction),
        Help(&'static str),
    }

    /// The entries with a key, as menu accelerators.
    const SHORTCUTS: [(FileAction, &str); 6] = [
        (FileAction::Settings, "Cmd+,"),
        (FileAction::Quit, "Cmd+Q"),
        (FileAction::New, "Cmd+N"),
        (FileAction::Open, "Cmd+O"),
        (FileAction::Save, "Cmd+S"),
        (FileAction::SaveAs, "Cmd+Shift+S"),
    ];

    /// The entry with `id` and `params`, `None` for one this menu doesn't have.
    fn entry_of(id: &str, params: Option<&Value>) -> Option<Entry> {
        // Only resolve entries that the actual native placement exposes.
        if !LEGACY_BAR.with(|bar| entry(bar, id, params).is_some()) {
            return None;
        }
        if id == OPEN_RECENT {
            return params.and_then(|p| p.get("path")).and_then(Value::as_str).map(|path| Entry::File(FileAction::OpenRecent(path.to_string())));
        }
        if id == HELP_ID {
            let item = params.and_then(|p| p.get("item")).and_then(Value::as_str);
            return HELP.into_iter().find(|h| Some(*h) == item).map(Entry::Help);
        }
        let wanted = (id.to_string(), params.cloned());
        actions().into_iter().find(|a| id_of(a) == wanted).map(Entry::File)
    }

    /// Every action the menu offers, Open Recent with a path.
    fn actions() -> Vec<FileAction> {
        vec![
            FileAction::Settings,
            FileAction::Shortcuts,
            FileAction::Quit,
            FileAction::New,
            FileAction::NewDrawing,
            FileAction::NewPart,
            FileAction::NewAssembly,
            FileAction::NewDrawingFile,
            FileAction::Open,
            FileAction::ClearRecent,
            FileAction::Save,
            FileAction::SaveAs,
            FileAction::SaveAll,
            FileAction::Revert,
            FileAction::SaveJson,
            FileAction::VerifySignature,
            FileAction::Command("document.metadata"),
            FileAction::AgentChat,
            FileAction::Command("file.insert_step"),
            FileAction::Command("file.insert_mesh"),
            FileAction::Command("component.insert_design"),
            FileAction::ExportMesh("stl"),
            FileAction::ExportMesh("3mf"),
            FileAction::Export("step"),
            FileAction::Command("file.export_view_dxf"),
            FileAction::Export("obj"),
            FileAction::Export("urdf"),
            FileAction::Export("mjcf"),
            FileAction::Export("sdf"),
            FileAction::Export("json"),
            FileAction::OpenRecent("/work/a.solidcraft".into()),
        ]
    }

    #[test]
    fn every_action_and_help_item_round_trips_through_its_id() {
        let mut seen = vec![];
        for action in actions() {
            let (id, params) = id_of(&action);
            assert!(!seen.contains(&(id.clone(), params.clone())), "two actions share `{id}` {params:?}");
            assert_eq!(entry_of(&id, params.as_ref()), Some(Entry::File(action)), "`{id}` {params:?}");
            seen.push((id, params));
        }
        for h in HELP.into_iter().filter(|h| *h != "updates" || !solidcraft_ui_egui::update::STORE_BUILD) {
            assert_eq!(entry_of(HELP_ID, Some(&json!({ "item": h }))), Some(Entry::Help(h)));
        }
        // The control channel's ids where it has one.
        assert_eq!(id_of(&FileAction::Quit), ("app.quit".to_string(), None));
        assert_eq!(id_of(&FileAction::Settings), ("ui.prefs".to_string(), Some(json!({"open": "General"}))));
        assert_eq!(id_of(&FileAction::Shortcuts), ("ui.prefs".to_string(), Some(json!({"open": "Shortcuts"}))));
        assert_eq!(id_of(&FileAction::AgentChat), ("ui.agent_chat".to_string(), Some(json!({"toggle": true}))));
        assert_eq!(entry_of("ui.file.export", Some(&json!({"format": "step"}))), Some(Entry::File(FileAction::Export("step"))));
        for (id, params) in [
            ("ui.file.export", None),
            ("ui.file.export", Some(json!({"format": "dwg"}))),
            (HELP_ID, Some(json!({"item": "nothing"}))),
            (HELP_ID, None),
            ("ui.prefs", None),
            ("solid.nothing", None),
            (OPEN_RECENT, None),
            (RECENT, None),
            (native_menu::WINDOW, None),
        ] {
            assert_eq!(entry_of(id, params.as_ref()), None, "{id} {params:?}");
        }
    }

    #[test]
    fn every_shortcut_is_one_actions_and_the_menu_shows_it() {
        for (i, (action, key)) in SHORTCUTS.iter().enumerate() {
            assert!(SHORTCUTS.iter().skip(i + 1).all(|(a, k)| a != action && k != key), "{action:?} {key}");
            assert_eq!(item("label", action).shortcut, *key);
        }
        assert_eq!(item("label", &FileAction::SaveJson).shortcut, "");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_shortcuts_parse_as_the_keys_they_were() {
        use muda::accelerator::{Accelerator, Code, Modifiers};
        let (cmd, shift) = (Modifiers::META, Modifiers::META | Modifiers::SHIFT);
        let want = [
            Accelerator::new(cmd, Code::Comma),
            Accelerator::new(cmd, Code::KeyQ),
            Accelerator::new(cmd, Code::KeyN),
            Accelerator::new(cmd, Code::KeyO),
            Accelerator::new(cmd, Code::KeyS),
            Accelerator::new(shift, Code::KeyS),
        ];
        for ((action, key), want) in SHORTCUTS.iter().zip(want) {
            assert_eq!(key.parse::<Accelerator>().ok(), Some(want), "{action:?}");
        }
    }

    #[test]
    fn every_entry_of_the_menu_bar_runs_its_action() {
        fn leaves(items: &[Item], out: &mut Vec<Item>) {
            for item in items {
                if item.children.is_empty() {
                    out.push(item.clone());
                } else {
                    leaves(&item.children, out);
                }
            }
        }
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let bar = menu_bar(&app, &["/work/a.solidcraft".to_string()]);
        let mut entries = vec![];
        leaves(&bar.app, &mut entries);
        leaves(std::slice::from_ref(&bar.quit), &mut entries);
        leaves(&bar.menus, &mut entries);
        // Not separators, nor a menu with no entries of its own (Edit has only the system's).
        entries.retain(|i| i.id != "-" && !i.id.starts_with("menu."));
        // App menu 2 + Quit; File: New, New Drawing, New Part, New Assembly, New Drawing File, Open,
        // 1 recent, Clear, 3 inserts, Save, Save As, Save All, Revert, JSON, Verify Signature,
        // 9 exports, Properties; Edit none of its own (the system's); Window 1; Help 7.
        assert_eq!(
            entries.len(),
            38 - usize::from(solidcraft_ui_egui::update::STORE_BUILD),
            "{:?}",
            entries.iter().map(|i| &i.id).collect::<Vec<_>>()
        );
        assert_eq!(
            entries.iter().any(|i| i.id == HELP_ID && i.params.as_ref().is_some_and(|p| p["item"] == "updates")),
            !solidcraft_ui_egui::update::STORE_BUILD
        );
        for item in &entries {
            assert!(entry_of(&item.id, item.params.as_ref()).is_some(), "`{}` {:?} runs nothing", item.id, item.params);
        }
        assert!(bar.menus.iter().all(|m| m.id.starts_with("menu.")), "menu ids are never actions");
    }

    #[test]
    fn native_menu_places_described_nodes_with_their_labels_and_availability() {
        fn gather<'a>(node: &'a Node, nodes: &mut std::collections::BTreeMap<String, &'a Node>) {
            nodes.insert(format!("intent:{}", node.id), node);
            if let NodeKind::Group { children, .. } | NodeKind::Menu { children, .. } = &node.kind {
                for n in children {
                    gather(n, nodes);
                }
            }
        }
        fn check(app: &SolveApp, rows: &[Item], nodes: &std::collections::BTreeMap<String, &Node>, paths: &mut Vec<String>) {
            for item in rows {
                if item.is_sep() || item.id == native_menu::EDIT {
                    continue;
                }
                if !item.children.is_empty() {
                    check(app, &item.children, nodes, paths);
                    continue;
                }
                let target = item.aliases.iter().find_map(|a| nodes.get(a)).expect("native item targets a described node");
                let NodeKind::Action(a) = &target.kind else { panic!("native item targets a non-action") };
                assert_eq!(item.enabled, a.availability == Availability::Enabled, "{}", target.id);
                let label = match item.id.as_str() {
                    "ui.file.open_recent" => item.params.as_ref().unwrap()["path"].as_str().unwrap().into(),
                    "app.quit" => format!("{} SolidCraft", present::resolve(&a.label)),
                    "file.insert_mesh" => app.tr_label("Insert Mesh…").into(),
                    "file.insert_step" => app.tr_label("Insert STEP…").into(),
                    "file.export_view_dxf" => app.tr_label("Export Current View as DXF…").into(),
                    "component.insert_design" => app.tr_label("Insert Design").into(),
                    "document.metadata" => app.tr_label("Design Properties").into(),
                    _ => present::resolve(&a.label),
                };
                assert_eq!(item.label, label, "{}", target.id);
                assert!(!paths.contains(&target.id.to_string()));
                paths.push(target.id.to_string());
            }
        }
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        // AppKit keeps its original bindings while the document and its availability change.
        let (_, bindings) = h.app.native_menu_description(&["/work/design.sc".into()]).unwrap();
        for state in ["home", "design", "drawing"] {
            h.app.home.open = state == "home";
            if state == "drawing" {
                FileAction::NewDrawing.run(&mut h.app);
                assert!(h.app.session.open_drawing.is_some());
            }
            for recent in [vec![], vec!["/work/design.sc".to_owned()]] {
                h.app.home.recent = recent;
                let (description, _) = h.app.native_menu_description(&h.app.home.recent).unwrap();
                let mut nodes = Default::default();
                gather(&description, &mut nodes);
                let bar = menu_bar(&h.app, &h.app.home.recent);
                let mut paths = Vec::new();
                check(&h.app, &bar.app, &nodes, &mut paths);
                check(&h.app, std::slice::from_ref(&bar.quit), &nodes, &mut paths);
                check(&h.app, &bar.menus, &nodes, &mut paths);
                for path in &paths {
                    let NodeKind::Action(a) = &nodes[&format!("intent:{path}")].kind else { panic!("expected a menu action") };
                    assert_eq!(bindings.enabled(&h.app, path), a.availability == Availability::Enabled, "{path}");
                }
                assert_eq!(paths.len(), 37 + h.app.home.recent.len() - usize::from(solidcraft_ui_egui::update::STORE_BUILD));
            }
        }
    }

    /// The Edit menu is the one that takes the system's editing entries, named in the app's
    /// language.
    #[test]
    fn the_edit_menu_names_the_system_editing_entries() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let bar = menu_bar(&app, &[]);
        assert_eq!(bar.menus.iter().filter(|m| m.id == native_menu::EDIT).count(), 1, "one Edit menu");
        let l = &bar.edit_labels;
        assert_eq!([l.undo.as_str(), &l.redo, &l.cut, &l.copy, &l.paste, &l.select_all], ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    }

    /// The entries whose ids are control actions do over the control channel what they do in
    /// the menu.
    #[test]
    fn shared_ids_mean_the_same_over_the_control_channel() {
        use solidcraft_ui_egui::scenario::Harness;
        let mut h = Harness::new();
        h.app.preferences.ai_features = true;
        h.app.agent_chat.open = false;
        let (id, params) = id_of(&FileAction::AgentChat);
        for open in [true, false] {
            let out = h.call(&id, params.clone().unwrap_or_default());
            assert_eq!(out["ok"], true, "{out}");
            assert_eq!(h.app.agent_chat.open, open, "Agent Chat toggles as in the menu");
        }
        for action in [FileAction::Settings, FileAction::Shortcuts] {
            let (id, params) = id_of(&action);
            let out = h.call(&id, params.unwrap_or_default());
            assert_eq!(out["ok"], true, "{action:?}: {out}");
        }
        // install_cli links into the system; its menu and control paths are the same `help::run`.
        for item in HELP.into_iter().filter(|h| *h != "install_cli" && (*h != "updates" || !solidcraft_ui_egui::update::STORE_BUILD)) {
            let out = h.call(HELP_ID, json!({ "item": item }));
            assert_eq!(out["ok"], true, "{item}: {out}");
        }
        assert_eq!(h.call(HELP_ID, json!({"item": "nothing"}))["ok"], false, "an unknown help item is an error");
        let out = h.call(&id_of(&FileAction::Quit).0, json!({}));
        assert_eq!((out["ok"].clone(), h.app.quit_requested), (json!(true), true), "{out}");
    }
}
