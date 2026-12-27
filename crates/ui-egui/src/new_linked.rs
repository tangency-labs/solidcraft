//! New Part, New Assembly and New Drawing File: the Linked design way of starting, beside New
//! Design's Unified design (after MisterMakerNL's New window in #26746). The extension is only a
//! label and a starting point: a new part or assembly is a new design whose first Save offers
//! `.scprt` or `.scasm`, and nothing it may hold changes. New Drawing File asks for the part or
//! assembly file to draw, opens it (in its tab when it is open already), and makes a drawing of it
//! kept in a `.scdwg` beside it (`drawing.create`, then `drawing.save_file`), open in Drawing. When
//! that drawing file is there already it asks whether to open it or make another.

use serde_json::json;

use crate::SolveApp;
use crate::ui_kit;

/// A new design in a new tab or the blank one, its first Save offering `extension`, started
/// where a file of that kind opens (`file_kind_start`).
fn new_with_extension(app: &mut SolveApp, extension: &'static str) {
    crate::documents::new_design(app);
    if !app.home.open && crate::documents::active_is_blank(app) {
        app.session.save_extension = Some(extension);
        if let Some(start) = crate::file_kind_start::start_of_extension(extension) {
            crate::file_kind_start::begin(app, start);
        }
    }
}

/// File › New Part: a design saved as `.scprt`.
pub(crate) fn new_part(app: &mut SolveApp) {
    new_with_extension(app, solidcraft_engine::io::PART_EXT);
}

/// File › New Assembly: a design saved as `.scasm`.
pub(crate) fn new_assembly(app: &mut SolveApp) {
    new_with_extension(app, solidcraft_engine::io::ASSEMBLY_EXT);
}

/// File › New Drawing File: pick the part or assembly file to draw, then make its drawing file.
pub(crate) fn new_drawing_file(app: &mut SolveApp) {
    if app.file_picker_busy() {
        return;
    }
    app.pick_open_for(&solidcraft_engine::io::DESIGN_EXTS, |app, path| {
        if let Some(path) = path {
            make_drawing_file(app, &path);
        }
    });
}

/// The drawing file a new drawing of the design at `design` is kept in: `<stem>.scdwg` beside it,
/// or with `another`, the first of `<stem> 2.scdwg`, `<stem> 3.scdwg`, ... not there yet.
pub(crate) fn drawing_file_for(design: &str, another: bool) -> String {
    let file = std::path::Path::new(design);
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let named = |n: usize| {
        let name = if n < 2 { stem.clone() } else { format!("{stem} {n}") };
        file.with_file_name(format!("{name}.{}", solidcraft_engine::io::DRAWING_EXT))
    };
    let first = named(1);
    if !another {
        return first.to_string_lossy().into_owned();
    }
    (2..10_000).map(named).find(|path| !path.exists()).unwrap_or(first).to_string_lossy().into_owned()
}

/// Make a drawing file of the design at `design`; when one is beside it already, ask first.
pub(crate) fn make_drawing_file(app: &mut SolveApp, design: &str) {
    let drawing = drawing_file_for(design, false);
    if std::path::Path::new(&drawing).is_file() {
        app.existing_drawing = Some((design.to_string(), drawing));
        return;
    }
    make_now(app, design, drawing);
}

/// Open the design at `design` and make its drawing file `drawing` once it is shown.
fn make_now(app: &mut SolveApp, design: &str, drawing: String) {
    app.pending_drawing_file = Some((design.to_string(), drawing));
    match crate::documents::reuse_path(app, design) {
        Ok(true) => after_open(app),
        Ok(false) => {
            app.home.open = false;
            app.open_chosen_file(design);
        }
        Err(e) => {
            app.pending_drawing_file = None;
            app.set_status(e, true);
        }
    }
}

/// A design just opened: when it is the one New Drawing File waits for, make its drawing there,
/// keep it in its drawing file and show it in Drawing. A step that fails says why on the status
/// line; the drawing made stays in the design, as New Drawing leaves one.
pub(crate) fn after_open(app: &mut SolveApp) {
    // Only the next design shown answers: one that failed to open leaves nothing waiting.
    let Some((design, drawing)) = app.pending_drawing_file.take() else { return };
    if !app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &design)) {
        return;
    }
    // The short reply: the full one weighs the title block's mass on this thread (#36128).
    // In the app's language, as New Drawing's (#19884).
    let params = crate::prefs::drawing_started_in_app(app, json!({"reply": "short"}));
    let made = app.run("drawing.create", params).and_then(|made| app.run("drawing.save_file", json!({"path": drawing})).map(|saved| (made, saved)));
    match made {
        Ok((made, saved)) => {
            if let Some(id) = made["id"].as_str().and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_workspace::show_drawing_file(app, id);
            }
            let written = saved["path"].as_str().unwrap_or(&drawing).to_string();
            app.home.add_recent(&written);
            let name = std::path::Path::new(&written).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(written);
            app.set_localized_status(tr!(app, "drawing.file_saved", name = &name), false);
        }
        Err(e) => app.set_status(e, true),
    }
}

/// The question when the design to draw has its drawing file beside it already: Open Drawing (the
/// answer Enter gives) opens that file, New Drawing makes another drawing file all the same,
/// Cancel, Esc and the close button do nothing. MisterMakerNL's question from #26746.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((design, drawing)) = app.existing_drawing.clone() else { return };
    let file_name = |path: &str| std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = tr!(app, "new_linked.existing_title").to_string();
    let open = tr!(app, "new_linked.open_drawing").to_string();
    let another = tr!(app, "ui.new_drawing").to_string();
    let cancel = app.tr_label("Cancel").to_string();
    let message = tr!(app, "new_linked.existing_message", drawing = &file_name(&drawing), design = &file_name(&design)).to_string();
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_existing_drawing_file"), "new", &title)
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
            let another = drawing_file_for(&design, true);
            make_now(app, &design, another);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn saved_part(h: &mut Harness, name: &str) -> String {
        h.app.run("solid.box", json!({"length":20,"width":10,"height":5})).unwrap();
        let path = h.dir.join(name).to_string_lossy().into_owned();
        h.app.run("file.save_as", json!({"path": path})).unwrap();
        path
    }

    /// New Part and New Assembly make a design whose first Save offers its type; New Design after
    /// them offers `.sc` again, even in the blank tab it keeps.
    #[test]
    fn new_part_and_assembly_offer_their_type_on_the_first_save() {
        for (new, extension) in [(new_part as fn(&mut SolveApp), "scprt"), (new_assembly, "scasm")] {
            let mut h = Harness::new();
            let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let seen = offered.clone();
            let dir = h.dir.clone();
            h.app.services.pick_save = Some(Box::new(move |name, _| {
                seen.borrow_mut().push(name.to_string());
                Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
            }));
            h.app.home.open = false;
            new(&mut h.app);
            assert_eq!(h.app.session.save_extension, Some(extension));
            // A new assembly starts in Assemble mode, where geometry waits for Finish.
            if h.app.session.assembling() {
                h.app.run("assemble.finish", json!({})).unwrap();
            }
            h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
            crate::toolbar::FileAction::Save.run(&mut h.app);
            h.frames(3);
            h.settle();
            let name = offered.borrow().last().cloned().unwrap_or_default();
            assert!(name.ends_with(&format!(".{extension}")), "{name}");
            assert!(h.app.session.path.as_deref().is_some_and(|p| p.ends_with(&format!(".{extension}"))));
            crate::documents::new_design(&mut h.app);
            assert_eq!(h.app.session.save_extension, None, "New Design is a Unified design again");
        }
    }

    /// New Assembly starts in Assemble mode and New Part on the MODEL tab, as their files open
    /// (`file_kind_start`); New Design starts as before. Finish leaves the mode as usual.
    #[test]
    fn new_part_and_assembly_start_where_their_files_open() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.tab = "INSPECT".into();
        new_assembly(&mut h.app);
        h.frames(2);
        assert!(h.app.session.assembling(), "New Assembly starts in Assemble mode");
        assert_eq!(h.app.ui.tab, crate::workspace::ASSEMBLE_MODE_TAB);
        h.app.run("assemble.finish", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "ASSEMBLE");

        h.app.ui.tab = "INSPECT".into();
        new_part(&mut h.app);
        h.frames(2);
        assert!(!h.app.session.assembling());
        assert_eq!(h.app.ui.tab, "MODEL", "New Part starts modelling");

        h.app.ui.tab = "INSPECT".into();
        crate::documents::new_design(&mut h.app);
        h.frames(2);
        assert!(!h.app.session.assembling());
        assert_eq!(h.app.ui.tab, "INSPECT", "New Design starts as before");
    }

    /// New Drawing File of a saved part: its drawing is kept in `<part>.scdwg` beside it, open in
    /// Drawing, and the part's own file holds no drawing after it is saved. A second one asks
    /// first, and its New Drawing makes `<part> 2.scdwg`.
    #[test]
    fn new_drawing_file_keeps_the_drawing_beside_the_part() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let part = saved_part(&mut h, "bracket.scprt");
        make_drawing_file(&mut h.app, &part);
        h.frames(2);
        let drawing = h.dir.join("bracket.scdwg");
        assert!(drawing.is_file(), "the drawing file is written");
        assert!(crate::drawing_workspace::active(&h.app) && h.app.session.open_drawing.is_some());
        assert!(!h.app.session.is_dirty(), "a new drawing kept in its own file leaves nothing to save");
        h.app.run("file.save", json!({})).unwrap();
        assert!(solidcraft_engine::io::read_design(&std::fs::read(&part).unwrap()).unwrap().drawings.is_empty());

        make_drawing_file(&mut h.app, &part);
        assert_eq!(h.app.existing_drawing, Some((part.clone(), drawing.to_string_lossy().into_owned())), "asks first");
        h.app.existing_drawing = None;
        assert_eq!(drawing_file_for(&part, true), h.dir.join("bracket 2.scdwg").to_string_lossy());
    }

    /// New Drawing File writes its drawing in the app's language, as New Drawing does (#19884).
    #[test]
    fn new_drawing_file_takes_the_apps_language() {
        crate::i18n::install();
        let mut h = Harness::new();
        h.app.home.open = false;
        let part = saved_part(&mut h, "bracket.scprt");
        h.app.preferences.language = "fr".into();
        make_drawing_file(&mut h.app, &part);
        h.frames(2);
        assert_eq!(h.app.session.drawing("test").unwrap().language, "fr");
        assert!(h.dir.join("bracket.scdwg").is_file());
    }
}
