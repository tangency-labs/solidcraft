//! SolidCraft's macOS menu bar: its entries as kit menu items
//! (`solidcraft_ui_egui::window_chrome::native_menu`), each with a command id or a `ui.*` id, run
//! through the same actions as the application bar's File menu (`toolbar::FileAction`).
//!
//! Entries that are control actions use their ids and do the same there: `app.quit`,
//! `ui.prefs {open}` (Settings and Keyboard Shortcuts), `ui.agent_chat {toggle}`, `ui.help {item}`.
//! The Edit menu has only the system's entries (Undo, Redo, Cut, Copy, Paste, Select All). Their
//! keys reach SolidCraft's window as key presses; chosen with the mouse, each does what its key
//! does (`edit_clipboard::menu_edit`). In a save panel each acts on the panel's name field.
//! The other entries' ids are defined here: `ui.file.new`,
//! `ui.file.new_drawing`, `ui.file.open`, `ui.file.open_recent {path}`, `ui.file.clear_recent`, `ui.file.save`,
//! `ui.file.save_as`, `ui.file.save_all`, `ui.file.revert`, `ui.file.save_json`, `ui.file.export {format}`,
//! `ui.file.export_mesh {format}`. Menus are `menu.file`, `menu.file.recent`, `menu.edit`,
//! `menu.window` and `menu.help`.
//!
//! The menu bar itself is macOS's; the entries and their ids build everywhere, so their tests run
//! on every system.

use serde_json::{Value, json};
use solidcraft_ui_egui::{
    SolveApp,
    toolbar::FileAction,
    ui_kit::{Container, Item},
    window_chrome::native_menu::{self, EditLabels, MenuBar},
};

/// The Open Recent submenu, refilled when the recent designs change.
const RECENT: &str = "menu.file.recent";
const OPEN_RECENT: &str = "ui.file.open_recent";
/// Recent designs listed.
#[cfg(target_os = "macos")]
const RECENT_COUNT: usize = 32;

/// File > Insert entries.
const INSERTS: [(&str, FileAction); 3] = [
    ("Insert STEP\u{2026}", FileAction::Command("file.insert_step")),
    ("Insert Mesh\u{2026}", FileAction::Command("file.insert_mesh")),
    ("Insert Design", FileAction::Command("component.insert_design")),
];

/// File > Export entries.
const EXPORTS: [(&str, FileAction); 9] = [
    ("Export STL\u{2026}", FileAction::ExportMesh("stl")),
    ("Export 3MF\u{2026}", FileAction::ExportMesh("3mf")),
    ("Export STEP\u{2026}", FileAction::Export("step")),
    ("Export Current View as DXF\u{2026}", FileAction::Command("file.export_view_dxf")),
    ("Export OBJ\u{2026}", FileAction::Export("obj")),
    ("Export URDF\u{2026}", FileAction::Export("urdf")),
    ("Export MJCF\u{2026}", FileAction::Export("mjcf")),
    ("Export SDF Model\u{2026}", FileAction::Export("sdf")),
    ("Export Design as JSON\u{2026}", FileAction::Export("json")),
];

const DESIGN_PROPERTIES: FileAction = FileAction::Command("document.metadata");

/// The other actions with a fixed id (all but Open Recent), to map an id back to its action.
const FIXED: &[FileAction] = &[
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
    DESIGN_PROPERTIES,
    FileAction::AgentChat,
];

/// The Help menu's entries: the control channel's `ui.help {item}`.
const HELP_ID: &str = "ui.help";
/// The Help menu's items (`help::run`), top to bottom.
const HELP: [&str; 7] = ["docs", "updates", "shortcuts", "messages", "report", "crashes", "install_cli"];

fn help_label<'a>(app: &'a SolveApp, item: &str) -> &'a str {
    match item {
        "docs" => app.tr_label("Documentation"),
        "updates" => solidcraft_ui_egui::tr!(app, "update.check_for_updates"),
        "shortcuts" => app.tr_label("Keyboard Shortcuts"),
        "messages" => app.tr_label("Messages\u{2026}"),
        "report" => app.tr_label("Report an Issue\u{2026}"),
        "crashes" => app.tr_label("Crash Reports\u{2026}"),
        _ => app.tr_label("Install solidcraft-cli command"),
    }
}

/// What a menu entry runs.
#[derive(Debug, PartialEq)]
enum Entry {
    File(FileAction),
    Help(&'static str),
}

/// The entry's id and parameters for `action`.
fn id_of(action: &FileAction) -> (String, Option<Value>) {
    let fixed = |id: &str| (id.to_string(), None);
    match action {
        FileAction::Settings => ("ui.prefs".into(), Some(json!({ "open": "General" }))),
        FileAction::Shortcuts => ("ui.prefs".into(), Some(json!({ "open": "Shortcuts" }))),
        FileAction::Quit => fixed("app.quit"),
        FileAction::New => fixed("ui.file.new"),
        FileAction::NewDrawing => fixed("ui.file.new_drawing"),
        FileAction::NewPart => fixed("ui.file.new_part"),
        FileAction::NewAssembly => fixed("ui.file.new_assembly"),
        FileAction::NewDrawingFile => fixed("ui.file.new_drawing_file"),
        FileAction::Open => fixed("ui.file.open"),
        FileAction::OpenRecent(path) => (OPEN_RECENT.into(), Some(json!({ "path": path }))),
        FileAction::ClearRecent => fixed("ui.file.clear_recent"),
        FileAction::Save => fixed("ui.file.save"),
        FileAction::SaveAs => fixed("ui.file.save_as"),
        FileAction::SaveAll => fixed("ui.file.save_all"),
        FileAction::Revert => fixed("ui.file.revert"),
        FileAction::SaveJson => fixed("ui.file.save_json"),
        FileAction::VerifySignature => fixed("file.verify"),
        FileAction::Export(format) => ("ui.file.export".into(), Some(json!({ "format": format }))),
        FileAction::ExportMesh(format) => ("ui.file.export_mesh".into(), Some(json!({ "format": format }))),
        FileAction::Command(command) => fixed(command),
        FileAction::Undo => fixed("edit.undo"),
        FileAction::Redo => fixed("edit.redo"),
        FileAction::AgentChat => ("ui.agent_chat".into(), Some(json!({ "toggle": true }))),
    }
}

/// The entry with `id` and `params`, `None` for one this menu doesn't have.
fn entry_of(id: &str, params: Option<&Value>) -> Option<Entry> {
    if id == OPEN_RECENT {
        return params.and_then(|p| p.get("path")).and_then(Value::as_str).map(|path| Entry::File(FileAction::OpenRecent(path.to_string())));
    }
    if id == HELP_ID {
        let item = params.and_then(|p| p.get("item")).and_then(Value::as_str);
        return HELP.into_iter().find(|h| Some(*h) == item).map(Entry::Help);
    }
    let wanted = (id.to_string(), params.cloned());
    FIXED.iter().cloned().chain(INSERTS.map(|(_, a)| a)).chain(EXPORTS.map(|(_, a)| a)).find(|a| id_of(a) == wanted).map(Entry::File)
}

/// Whether a card asking a question ("Save changes?", "Revert?") keeps `entry` from running. No
/// shortcut or click in the window reaches what is behind such a card, so the menu bar's don't
/// either. Quit stays, as the window's close button does.
fn behind_card(ctx: &egui::Context, entry: &Entry) -> bool {
    *entry != Entry::File(FileAction::Quit) && Container::modal_input_blocked(ctx)
}

/// Run the entry chosen in the menu, or by its key.
fn run_entry(app: &mut SolveApp, ctx: &egui::Context, entry: Entry) {
    if behind_card(ctx, &entry) {
        return;
    }
    match entry {
        Entry::Help(item) => solidcraft_ui_egui::help::run(app, ctx, item),
        Entry::File(action) => action.run(app),
    }
}

/// Whether the menu shows `entry` enabled. `focus`: a widget has keyboard focus.
fn entry_enabled(app: &SolveApp, ctx: &egui::Context, entry: &Entry, focus: bool) -> bool {
    !behind_card(ctx, entry)
        && match entry {
            Entry::File(action) => action.menu_enabled(app, focus),
            Entry::Help(item) => solidcraft_ui_egui::help::available(app, item),
        }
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

fn item(label: &str, action: &FileAction) -> Item {
    let (id, params) = id_of(action);
    let shortcut = SHORTCUTS.iter().find(|(a, _)| a == action).map_or("", |(_, k)| *k);
    let mut item = Item::action(&id, label, "").key(shortcut);
    item.params = params;
    item
}

fn submenu(id: &str, label: &str, children: Vec<Item>) -> Item {
    let mut menu = Item::action(id, label, "");
    menu.children = children;
    menu
}

fn recent_items(app: &SolveApp, paths: &[String]) -> Vec<Item> {
    let mut items: Vec<Item> = paths.iter().map(|path| item(path, &FileAction::OpenRecent(path.clone()))).collect();
    items.push(Item::sep());
    items.push(item(solidcraft_ui_egui::tr!(app, "ui.clear_recent"), &FileAction::ClearRecent));
    items
}

fn menu_bar(app: &SolveApp, recent: &[String]) -> MenuBar {
    let more = |key: &str| format!("{}\u{2026}", app.tr_by_id(key));
    let mut file = vec![item(solidcraft_ui_egui::tr!(app, "ui.new_design"), &FileAction::New)];
    file.push(item(solidcraft_ui_egui::tr!(app, "ui.new_drawing"), &FileAction::NewDrawing));
    file.push(item(solidcraft_ui_egui::tr!(app, "ui.new_part"), &FileAction::NewPart));
    file.push(item(solidcraft_ui_egui::tr!(app, "ui.new_assembly"), &FileAction::NewAssembly));
    file.push(item(&format!("{}\u{2026}", solidcraft_ui_egui::tr!(app, "ui.new_drawing_file")), &FileAction::NewDrawingFile));
    file.extend([
        item(&more("ui.open"), &FileAction::Open),
        submenu(RECENT, solidcraft_ui_egui::tr!(app, "ui.open_recent"), recent_items(app, recent)),
        Item::sep(),
    ]);
    file.extend(INSERTS.iter().map(|(label, action)| item(app.tr_label(label), action)));
    file.extend([
        Item::sep(),
        item(solidcraft_ui_egui::tr!(app, "ui.save"), &FileAction::Save),
        item(&more("ui.save_as"), &FileAction::SaveAs),
        item(solidcraft_ui_egui::tr!(app, "cmd.file.save_all"), &FileAction::SaveAll),
        item(solidcraft_ui_egui::tr!(app, "ui.revert_to_saved"), &FileAction::Revert),
        item(app.tr_label("Save As JSON\u{2026}"), &FileAction::SaveJson),
        item(solidcraft_ui_egui::tr!(app, "cmd.file.verify"), &FileAction::VerifySignature),
        Item::sep(),
    ]);
    file.extend(EXPORTS.iter().map(|(label, action)| item(app.tr_label(label), action)));
    file.extend([Item::sep(), item(app.tr_label("Design Properties"), &DESIGN_PROPERTIES)]);
    let window = vec![item(app.tr_label("Agent Chat"), &FileAction::AgentChat)];
    // The Mac App Store build has no Check for Updates (`update::STORE_BUILD`).
    let help = HELP
        .iter()
        .filter(|h| **h != "updates" || !solidcraft_ui_egui::update::STORE_BUILD)
        .map(|h| Item::action(HELP_ID, help_label(app, h), "").with(json!({ "item": h })))
        .collect();
    MenuBar {
        title: "SolidCraft".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        app: vec![item(&more("ui.preferences"), &FileAction::Settings), item(&more("ui.keyboard_shortcuts"), &FileAction::Shortcuts)],
        quit: item(&format!("{} SolidCraft", solidcraft_ui_egui::tr!(app, "ui.quit")), &FileAction::Quit),
        menus: vec![
            submenu("menu.file", solidcraft_ui_egui::tr!(app, "ui.file"), file),
            submenu(native_menu::EDIT, app.tr_label("Edit"), Vec::new()),
            submenu(native_menu::WINDOW, "Window", window),
            submenu("menu.help", solidcraft_ui_egui::tr!(app, "ui.help"), help),
        ],
        edit_labels: EditLabels {
            undo: solidcraft_ui_egui::tr!(app, "ui.undo").into(),
            redo: solidcraft_ui_egui::tr!(app, "ui.redo").into(),
            cut: solidcraft_ui_egui::tr!(app, "ui.cut").into(),
            copy: solidcraft_ui_egui::tr!(app, "ui.copy").into(),
            paste: solidcraft_ui_egui::tr!(app, "ui.paste").into(),
            select_all: app.tr_label("Select All").into(),
        },
    }
}

/// The menu bar, owned and updated on eframe's main thread.
#[cfg(target_os = "macos")]
pub struct NativeMenu {
    menu: native_menu::NativeMenu,
    recent_paths: Vec<String>,
}

#[cfg(target_os = "macos")]
impl NativeMenu {
    pub fn new(app: &SolveApp, ctx: &egui::Context) -> Result<Self, String> {
        let recent_paths: Vec<String> = app.home.recent.iter().take(RECENT_COUNT).cloned().collect();
        // The system's About and Hide entries are labelled here, outside any frame's language.
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let menu = native_menu::NativeMenu::new(&menu_bar(app, &recent_paths), ctx)?;
        // The menu bar's own items are on as set; AppKit asks the first responder about the Edit
        // menu's, so a save panel's name field and SolidCraft's window each grey what does nothing.
        winit::platform::macos::validate_edit_menus();
        let native = Self { menu, recent_paths };
        native.update(app, ctx);
        Ok(native)
    }

    pub fn raw_input_hook(&mut self, app: &mut SolveApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
        for (id, params) in self.menu.events() {
            match entry_of(&id, params.as_ref()) {
                Some(entry) => run_entry(app, ctx, entry),
                None => log::warn!("native menu: no entry `{id}`"),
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

    fn update(&self, app: &SolveApp, ctx: &egui::Context) {
        let focus = ctx.egui_wants_keyboard_input();
        self.menu.update(|id, params| entry_of(id, params).is_some_and(|entry| entry_enabled(app, ctx, &entry, focus)));
        // The Edit menu's entries are the system's: winit's view answers them, greyed as here.
        let edit = solidcraft_ui_egui::edit_clipboard::edit_menu(app, ctx);
        // Behind a card these act only in the card's own fields, as their keys do.
        let reaches = focus || !Container::modal_input_blocked(ctx);
        winit::platform::macos::set_edit_actions(winit::platform::macos::EditActions {
            undo: reaches && FileAction::Undo.menu_enabled(app, focus),
            redo: reaches && FileAction::Redo.menu_enabled(app, focus),
            cut: edit.cut,
            copy: edit.copy,
            paste: edit.paste,
            paste_text: edit.paste_text,
            select_all: reaches && edit.select_all,
        });
    }

    pub fn tick(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        if !self.recent_paths.iter().eq(app.home.recent.iter().take(RECENT_COUNT)) {
            self.recent_paths = app.home.recent.iter().take(RECENT_COUNT).cloned().collect();
            if let Err(error) = self.menu.replace(RECENT, &recent_items(app, &self.recent_paths)) {
                app.set_status(format!("Recent designs menu: {error}"), true);
            }
        }
        self.update(app, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every action the menu offers, Open Recent with a path.
    fn actions() -> Vec<FileAction> {
        let mut all: Vec<FileAction> = FIXED.iter().cloned().chain(INSERTS.map(|(_, a)| a)).chain(EXPORTS.map(|(_, a)| a)).collect();
        all.push(FileAction::OpenRecent("/work/a.solidcraft".into()));
        all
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
        for h in HELP {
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
        let app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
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
        assert_eq!(entries.len(), 3 + 8 + 3 + 5 + 1 + 9 + 1 + 1 + 7, "{:?}", entries.iter().map(|i| &i.id).collect::<Vec<_>>());
        for item in &entries {
            assert!(entry_of(&item.id, item.params.as_ref()).is_some(), "`{}` {:?} runs nothing", item.id, item.params);
        }
        assert!(bar.menus.iter().all(|m| m.id.starts_with("menu.")), "menu ids are never actions");
    }

    /// The Edit menu is the one that takes the system's editing entries, named in the app's
    /// language.
    #[test]
    fn the_edit_menu_names_the_system_editing_entries() {
        let app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
        let bar = menu_bar(&app, &[]);
        assert_eq!(bar.menus.iter().filter(|m| m.id == native_menu::EDIT).count(), 1, "one Edit menu");
        let l = &bar.edit_labels;
        assert_eq!([l.undo.as_str(), &l.redo, &l.cut, &l.copy, &l.paste, &l.select_all], ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    }

    #[test]
    fn a_card_asking_a_question_keeps_the_menu_bar_from_what_is_behind_it() {
        use solidcraft_ui_egui::scenario::Harness;
        let mut h = Harness::new();
        h.app.preferences.ai_features = true;
        h.app.agent_chat.open = false;
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        assert_eq!(h.call("ui.documents", json!({"action": "close"}))["ok"], true);
        h.frames(2);
        assert!(h.app.docs.closing.is_some(), "the Save changes? card is up");
        let ctx = h.ctx.clone();
        for action in [FileAction::AgentChat, FileAction::ClearRecent, FileAction::Export("json")] {
            assert!(!entry_enabled(&h.app, &ctx, &Entry::File(action.clone()), false), "{action:?} is greyed");
        }
        run_entry(&mut h.app, &ctx, Entry::File(FileAction::AgentChat));
        assert!(!h.app.agent_chat.open, "Agent Chat did not open behind the card");
        let quit = Entry::File(FileAction::Quit);
        assert!(entry_enabled(&h.app, &ctx, &quit, false), "Quit stays, as the close button does");
        // Answered, the menu works again.
        assert_eq!(h.call("ui.documents", json!({"answer": "cancel"}))["ok"], true);
        h.frames(2);
        run_entry(&mut h.app, &ctx, Entry::File(FileAction::AgentChat));
        assert!(h.app.agent_chat.open);
    }

    /// The entries whose ids are control actions do over the control channel what they do in
    /// the menu.
    #[test]
    fn shared_ids_mean_the_same_over_the_control_channel() {
        use solidcraft_ui_egui::scenario::Harness;
        solidcraft_engine_app::install();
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
        for item in HELP.into_iter().filter(|h| *h != "install_cli") {
            let out = h.call(HELP_ID, json!({ "item": item }));
            assert_eq!(out["ok"], true, "{item}: {out}");
        }
        assert_eq!(h.call(HELP_ID, json!({"item": "nothing"}))["ok"], false, "an unknown help item is an error");
        let out = h.call(&id_of(&FileAction::Quit).0, json!({}));
        assert_eq!((out["ok"].clone(), h.app.quit_requested), (json!(true), true), "{out}");
    }
}
