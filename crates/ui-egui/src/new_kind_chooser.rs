//! The New window (#22732): with Preferences › Design › File kinds set to Parts and assemblies,
//! File › New, its shortcut and the File view's New ask what to make, as a column of tiles: Part,
//! Assembly, Drawing, Hybrid design. A design tile makes that design at once. Drawing asks for
//! the part or assembly to draw, then makes a drawing file named after it that links it (Insert
//! Design), so its views show only linked parts, and opens a drawing of it in Drawing. Cancel, Esc and the close button make
//! nothing. With Hybrid only (the default) New makes a design without asking, as before.
//! `file.new`, scripts and the control channel never open it: they say the kind with `kind`.

use solidcraft_engine::doc::file_kind::FileKind;

use crate::SolveApp;
use crate::prefs::FileKinds;
use crate::ui_kit;

/// What a tile of the window makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A new design of this kind (`None`: a hybrid design).
    Design(Option<FileKind>),
    /// A drawing file of a design file the user picks.
    Drawing,
}

/// The window's tiles, top to bottom, with each one's icon and handle.
const CHOICES: [(Choice, &str, &str); 4] = [
    (Choice::Design(Some(FileKind::Part)), "box", "new_kind:part"),
    (Choice::Design(Some(FileKind::Assembly)), "component", "new_kind:assembly"),
    (Choice::Drawing, "drawing_base_view", "new_kind:drawing"),
    (Choice::Design(None), "new", "new_kind:hybrid"),
];

/// What File › New does: ask what to make when Preferences offers parts and assemblies, else
/// make a design as before.
pub fn new_design(app: &mut SolveApp) {
    if app.file_picker_busy() {
        return;
    }
    if app.preferences.file_kinds == FileKinds::PartsAndAssemblies {
        app.new_kind_chooser = true;
    } else {
        crate::documents::new_design(app);
    }
}

/// Make what `choice` names: a design in a new tab or the blank one, or, once a design file is
/// picked, a drawing file of it.
pub fn make(app: &mut SolveApp, choice: Choice) {
    app.new_kind_chooser = false;
    match choice {
        Choice::Design(kind) => {
            crate::documents::new_design(app);
            if !app.home.open && crate::documents::active_is_blank(app) {
                crate::prefs::apply_new_design_kind(app, kind);
            }
        }
        Choice::Drawing => app.pick_open_for(&solidcraft_engine::io::DESIGN_EXTS, |app, path| {
            if let Some(path) = path {
                make_drawing(app, &path);
            }
        }),
    }
}

/// A new drawing file of the design file at `path`, in a new tab or the blank one: named after
/// the design (`bracket_prt.sc` gives `bracket`, saved as `bracket_drw.sc`), linking it (Insert
/// Design), with a drawing of it open in Drawing. A step that fails says why on the status line
/// and leaves what was made so far, which Undo or closing the tab takes back.
pub fn make_drawing(app: &mut SolveApp, path: &str) {
    let (name, existing) = drawing_named_for(app, path);
    if let Some(drawing) = existing {
        app.existing_drawing = Some((path.to_string(), drawing));
        return;
    }
    make_drawing_now(app, path, &name);
}

/// The name a drawing of the design file at `path` gets (`bracket` for `bracket_prt.sc`), and the
/// drawing file of that name beside it (`bracket_drw.sc`) when there already is one.
fn drawing_named_for(app: &SolveApp, path: &str) -> (String, Option<String>) {
    let file = std::path::Path::new(path);
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tags = crate::prefs::kind_tags(&app.preferences);
    let name = tags.name_in(tags.kind_of(&stem), &stem).to_string();
    let drawing = file.with_file_name(format!("{}.{}", tags.file_stem(Some(FileKind::Drawing), &name), solidcraft_engine::io::DESIGN_EXT));
    let existing = (drawing != file && drawing.is_file()).then(|| drawing.to_string_lossy().into_owned());
    (name, existing)
}

/// The question when the design to draw already has a drawing file beside it: Open drawing (the
/// answer Enter gives) opens that file, New drawing makes another drawing file all the same,
/// Cancel, Esc and the close button do nothing.
fn show_existing(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((design, drawing)) = app.existing_drawing.clone() else { return };
    let file_name = |path: &str| std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = tr!(app, "new_kind.existing_title").to_string();
    let open = tr!(app, "new_kind.open_drawing").to_string();
    let another = tr!(app, "home.new_drawing").to_string();
    let cancel = app.tr_label("Cancel").to_string();
    let message = tr!("new_kind.existing_message", drawing = &file_name(&drawing), design = &file_name(&design)).to_string();
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_existing_drawing"), "drawing_base_view", &title)
        .actions(&open, &cancel, Some(&another))
        .secondary_left()
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &message, ui_kit::Text::Report("existing_drawing", false));
        });
    if !closed && action == ui_kit::Action::None {
        return;
    }
    app.existing_drawing = None;
    match action {
        _ if closed => {}
        ui_kit::Action::Ok => {
            app.home.open = false;
            app.open_chosen_file(&drawing);
        }
        ui_kit::Action::Apply => {
            let (name, _) = drawing_named_for(app, &design);
            make_drawing_now(app, &design, &name);
        }
        _ => {}
    }
}

/// Make the drawing file of the design at `path`, named `name`, without asking.
fn make_drawing_now(app: &mut SolveApp, path: &str, name: &str) {
    crate::documents::new_design(app);
    if !crate::documents::active_is_blank(app) {
        return;
    }
    let made = app
        .run("file.new", serde_json::json!({"name": name, "kind": FileKind::Drawing.id()}))
        .and_then(|_| app.run("component.insert_design", serde_json::json!({"path": path})));
    match made {
        Ok(_) => crate::toolbar::FileAction::NewDrawing.run(app),
        Err(e) => app.set_status(e, true),
    }
}

/// File › New Drawing with parts, assemblies and drawings on: a drawing file of the open design,
/// which links its saved file. A design not saved yet, or with changes not saved, can't be
/// linked as it shows: the status line says to save it first, and nothing is made.
pub fn drawing_of_open_design(app: &mut SolveApp) {
    match app.session.path.clone() {
        Some(path) if !app.session.is_dirty() => make_drawing(app, &path),
        _ => app.set_status(tr!(app, "new_kind.save_before_drawing").to_string(), true),
    }
}

/// Draw the window while it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_existing(app, ctx);
    if !app.new_kind_chooser {
        return;
    }
    let title = app.tr_label("New").to_string();
    let cancel = app.tr_label("Cancel").to_string();
    let tiles: Vec<(Choice, &str, &str, String, String, bool)> = CHOICES
        .iter()
        .map(|(choice, icon, handle)| {
            let (label, hint, enabled) = match choice {
                Choice::Design(Some(FileKind::Part)) => (tr!(app, "ui.design_properties.kind_part"), tr!(app, "home.new_part_hint"), true),
                Choice::Design(Some(FileKind::Assembly)) => {
                    (tr!(app, "ui.design_properties.kind_assembly"), tr!(app, "home.new_assembly_hint"), true)
                }
                Choice::Design(None) => (tr!(app, "ui.design_properties.kind_hybrid"), tr!(app, "new_kind.hybrid_hint"), true),
                Choice::Drawing | Choice::Design(Some(FileKind::Drawing)) => {
                    (tr!(app, "ui.design_properties.kind_drawing"), tr!(app, "new_kind.drawing_hint"), true)
                }
            };
            (*choice, *icon, *handle, label.to_string(), hint.to_string(), enabled)
        })
        .collect();
    let mut chosen = None;
    let window = ui_kit::Window::new(egui::Id::unique("sc_new_kind_chooser"), "new", &title).actions("", &cancel, None);
    let (closed, action) = window.show(ctx, true, |ui| {
        let width = ui.available_width().max(ui_kit::FileView::tile_min_width());
        for (index, (choice, icon, handle, label, hint, enabled)) in tiles.iter().enumerate() {
            if index > 0 {
                ui.add_space(solidcraft_theme::Tokens::get().space_8);
            }
            let response = ui.add_enabled_ui(*enabled, |ui| ui_kit::FileView::action_tile(ui, handle, width, *icon, label, hint, index == 0)).inner;
            crate::scenario::publish_target(handle, response.rect);
            if *enabled && response.clicked() {
                chosen = Some(*choice);
            }
        }
    });
    if let Some(choice) = chosen {
        make(app, choice);
    } else if closed || action == ui_kit::Action::Cancel {
        app.new_kind_chooser = false;
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::doc::file_kind::FileKind;

    use crate::prefs::FileKinds;
    use crate::scenario::Harness;

    fn click(h: &mut Harness, handle: &str) {
        h.frames(2);
        h.step(&serde_json::json!({"click": {"handle": handle}})).unwrap();
        h.frames(2);
    }

    /// #22732: with Hybrid only, New makes a design without asking, as before.
    #[test]
    fn new_asks_nothing_with_hybrid_only() {
        let mut h = Harness::new();
        h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        super::new_design(&mut h.app);
        assert!(!h.app.new_kind_chooser);
        assert_eq!((h.app.docs.count(), h.app.session.doc.kind), (2, None));
    }

    /// #22732: with Parts and assemblies, New asks; each tile makes a clean design of its kind in
    /// a new tab, and Cancel makes nothing.
    #[test]
    fn new_asks_for_the_kind_with_parts_and_assemblies() {
        for (handle, kind) in [("new_kind:part", Some(FileKind::Part)), ("new_kind:assembly", Some(FileKind::Assembly)), ("new_kind:hybrid", None)] {
            let mut h = Harness::new();
            h.app.preferences.file_kinds = FileKinds::PartsAndAssemblies;
            h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
            super::new_design(&mut h.app);
            assert!(h.app.new_kind_chooser, "{handle}: New asks");
            assert_eq!(h.app.docs.count(), 1, "{handle}: nothing is made before a choice");
            click(&mut h, handle);
            assert!(!h.app.new_kind_chooser, "{handle}: the window closes");
            assert_eq!((h.app.docs.count(), h.app.session.doc.kind), (2, kind), "{handle}");
            assert!(!h.app.session.is_dirty() && h.app.session.undo.is_empty(), "{handle}: a new design is clean");
        }
        let mut h = Harness::new();
        h.app.preferences.file_kinds = FileKinds::PartsAndAssemblies;
        h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        super::new_design(&mut h.app);
        click(&mut h, "dialog:cancel");
        assert!(!h.app.new_kind_chooser);
        assert_eq!(h.app.docs.count(), 1, "Cancel makes nothing");
    }

    /// #22732: Drawing makes a drawing file of a design file: named after it without its tag,
    /// linking it (so the views show only linked parts), with a drawing of it open in Drawing.
    /// Making a body there is refused.
    #[test]
    fn drawing_makes_a_drawing_file_that_links_the_picked_design() {
        let folder = std::env::temp_dir().join(format!("sc-new-drawing-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let part = folder.join("bracket_prt.sc");
        let mut h = Harness::new();
        h.app.run("file.new", serde_json::json!({"name": "bracket", "kind": "part"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 20, "height": 5})).unwrap();
        h.app.run("file.save", serde_json::json!({"path": part.to_string_lossy()})).unwrap();

        super::make_drawing(&mut h.app, &part.to_string_lossy());
        h.frames(2);
        let doc = &h.app.session.doc;
        assert_eq!((h.app.docs.count(), doc.kind, doc.name.as_str()), (2, Some(FileKind::Drawing), "bracket"));
        assert_eq!(doc.links.len(), 1, "the part is linked");
        assert!(doc.kind_breaches().is_empty());
        assert!(h.app.session.open_drawing.is_some(), "a drawing of it is open");
        assert!(crate::drawing_workspace::active(&h.app), "in the Drawing workspace");
        assert_eq!(crate::prefs::kind_tags(&h.app.preferences).file_stem(doc.kind, &doc.name), "bracket_drw");
        let refused = h.app.run("solid.box", serde_json::json!({"length": 1, "width": 1, "height": 1})).unwrap_err();
        assert!(refused.contains("linked parts"), "{refused}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// #22732: with parts, assemblies and drawings on, File › New Drawing makes a drawing file that
    /// links the open, saved part, in a tab of its own; the part keeps no drawing. A part with
    /// changes not saved is asked to be saved first, and nothing is made.
    #[test]
    fn new_drawing_makes_a_drawing_file_linking_the_saved_part() {
        let folder = std::env::temp_dir().join(format!("sc-new-drawing-menu-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let part = folder.join("plate_prt.sc");
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.file_kinds = FileKinds::PartsAndAssemblies;
        h.app.run("file.new", serde_json::json!({"name": "plate", "kind": "part"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length": 30, "width": 30, "height": 4})).unwrap();
        crate::toolbar::FileAction::NewDrawing.run(&mut h.app);
        assert_eq!(h.app.docs.count(), 1, "an unsaved part makes no drawing file");
        h.app.run("file.save", serde_json::json!({"path": part.to_string_lossy()})).unwrap();

        crate::toolbar::FileAction::NewDrawing.run(&mut h.app);
        h.frames(2);
        let doc = &h.app.session.doc;
        assert_eq!((h.app.docs.count(), doc.kind, doc.name.as_str(), doc.links.len()), (2, Some(FileKind::Drawing), "plate", 1));
        assert!(h.app.session.open_drawing.is_some() && crate::drawing_workspace::active(&h.app));
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.session.doc.drawings.is_empty(), "the part keeps no drawing");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// #22732: a part whose drawing file is already beside it asks before making another: Open
    /// drawing opens that file, New drawing makes another drawing file all the same, Cancel does
    /// nothing.
    #[test]
    fn a_drawing_file_already_beside_the_part_is_offered_to_open() {
        let folder = std::env::temp_dir().join(format!("sc-existing-drawing-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (part, drawing) = (folder.join("bracket_prt.sc"), folder.join("bracket_drw.sc"));
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.file_kinds = FileKinds::PartsAndAssemblies;
        h.app.run("file.new", serde_json::json!({"name": "bracket", "kind": "part"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 20, "height": 5})).unwrap();
        h.app.run("file.save", serde_json::json!({"path": part.to_string_lossy()})).unwrap();
        let part = part.to_string_lossy().into_owned();
        super::make_drawing(&mut h.app, &part);
        h.app.run("file.save", serde_json::json!({"path": drawing.to_string_lossy()})).unwrap();
        crate::documents::close(&mut h.app, 1, true);
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1);

        for (answer, tabs) in [("dialog:cancel", 1), ("dialog:apply", 2)] {
            super::make_drawing(&mut h.app, &part);
            assert!(h.app.existing_drawing.is_some(), "{answer}: asked first");
            assert_eq!(h.app.docs.count(), 1, "{answer}: nothing made before the answer");
            click(&mut h, answer);
            assert!(h.app.existing_drawing.is_none());
            assert_eq!(h.app.docs.count(), tabs, "{answer}");
        }
        assert_eq!(h.app.session.doc.kind, Some(FileKind::Drawing), "New drawing made another drawing file");
        crate::documents::close(&mut h.app, 1, true);
        h.frames(2);

        super::make_drawing(&mut h.app, &part);
        click(&mut h, "dialog:ok");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.file_load.busy() && std::time::Instant::now() < deadline {
            h.frames(1);
            std::thread::yield_now();
        }
        h.frames(2);
        let opened = h.app.session.path.clone().unwrap_or_default();
        assert!(opened.ends_with("bracket_drw.sc"), "the drawing file is open: {opened}");
        assert_eq!(h.app.session.doc.kind, Some(FileKind::Drawing));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
