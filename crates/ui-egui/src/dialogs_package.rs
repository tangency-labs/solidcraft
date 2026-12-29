//! File → Package (#23178, #23179): save the design and everything it links as one plain design
//! file to send. Keep history (on by default) packages the timeline, each linked design coming
//! in as a component with its own history; off packages the bodies only, each as exact B-rep or
//! as a mesh. A design with saved notes (`design_notes.list`) asks whether they go along: they hold
//! what the person typed to the Assistant. OK asks where to save the new file and runs `file.package`; the open design and its
//! file stay as they are. A script, the control channel or MCP calls the command directly.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::Field;
use serde_json::{Value, json};

/// How the design is packaged.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    /// Package the timeline (true) or the bodies only.
    pub keep_history: bool,
    /// Send the design's saved notes along; `None` when it has none, so nothing is asked.
    pub notes: Option<bool>,
    /// Without history: each body by name, and whether it goes in as a mesh (else exact B-rep).
    pub bodies: Vec<(String, bool)>,
}

/// Open the window: history kept, every body exact B-rep when it is turned off.
pub fn open(app: &mut SolveApp) {
    let bodies = app.session.world_state().map(|w| w.bodies.iter().map(|b| (b.name.clone(), false)).collect()).unwrap_or_default();
    let notes = app.session.doc.has_saved_notes().then_some(true);
    app.dialog = Some(Dialog::new(Kind::Package(Package { keep_history: true, notes, bodies }), Vec::new()));
}

pub fn rows(host: &mut impl ToolBody, f: &mut Package) {
    host.show([Field::toggle("keep_history", "package.keep_history", &mut f.keep_history).target("dialog:package:keep_history")]);
    if f.keep_history {
        host.show([Field::hint("package_history", tr!("package.history_help"))]);
        if let Some(notes) = &mut f.notes {
            host.show([Field::toggle("design_notes", "package.design_notes", notes).target("dialog:package:design_notes")]);
            host.show([Field::hint("package_notes", tr!("package.design_notes_help"))]);
        }
        return;
    }
    host.show([Field::hint("package_bodies", tr!("package.bodies_help"))]);
    let kinds = ["package.brep", "package.mesh"];
    for (name, mesh) in &mut f.bodies {
        let mut selected = usize::from(*mesh);
        host.show([Field::choice(&format!("package_body:{name}"), name, &mut selected, &kinds)]);
        *mesh = selected == 1;
    }
}

/// The parameters of `file.package` for the file at `path`.
pub fn params(f: &Package, path: &str) -> Value {
    let mut p = json!({"path": path});
    if !f.keep_history {
        p["keep_history"] = json!(false);
        let meshes: Vec<&str> = f.bodies.iter().filter(|(_, mesh)| *mesh).map(|(name, _)| name.as_str()).collect();
        if !meshes.is_empty() {
            p["as_mesh"] = json!(meshes);
        }
    } else if f.notes == Some(false) {
        p["design_notes"] = json!(false);
    }
    p
}

/// OK: ask where to save the package, then make it.
pub fn run(app: &mut SolveApp, f: &Package) -> Result<(), String> {
    let form = f.clone();
    let name = format!("{}.{}", app.session.save_as_name(), solidcraft_engine::io::DESIGN_EXT);
    app.pick_save(&name, &[solidcraft_engine::io::DESIGN_EXT], move |app, path| {
        let Some(path) = path else { return };
        let params = params(&form, &path);
        // The window asks when it opens: notes added since (an Assistant's turn ending) are asked
        // about here.
        if form.keep_history && form.notes.is_none() {
            crate::copy_notes::package(app, params);
        } else {
            send(app, params);
        }
    });
    Ok(())
}

/// Make the package `params` ask for, and say how it went.
pub(crate) fn send(app: &mut SolveApp, params: Value) {
    let path = params["path"].as_str().unwrap_or_default().to_owned();
    if let Ok(r) = app.run("file.package", params) {
        report(app, &path, &r);
    }
}

/// The status once packaged: the links that could not come in, or else what a package without
/// history leaves out, are said, each one in the log.
pub(crate) fn report(app: &mut SolveApp, path: &str, r: &Value) {
    let shown = crate::display_user_path(path).to_string();
    let listed = |key: &str| -> Vec<&str> { r[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect() };
    let (missing, left_out) = (listed("not_included"), listed("left_out"));
    for m in missing.iter().chain(&left_out) {
        app.session.echo(format!("Package: {m}"));
    }
    if let Some(first) = missing.first() {
        let count = missing.len().to_string();
        let first = crate::i18n::tr_diagnostic(first);
        app.set_localized_status(solidcraft_ui_text::format("package.done_missing", &[("path", &shown), ("count", &count), ("first", &first)]), true);
    } else if let Some(first) = left_out.first() {
        let count = left_out.len().to_string();
        let first = crate::i18n::tr_diagnostic(first);
        app.set_localized_status(
            solidcraft_ui_text::format("package.done_left_out", &[("path", &shown), ("count", &count), ("first", &first)]),
            true,
        );
    } else {
        app.set_localized_status(solidcraft_ui_text::format("package.done", &[("path", &shown)]), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_on_sends_only_the_path_and_off_names_the_mesh_bodies() {
        let mut f = Package { keep_history: true, notes: None, bodies: vec![("Plate".into(), true), ("Pin".into(), false)] };
        assert_eq!(params(&f, "p.sc"), json!({"path": "p.sc"}));
        f.keep_history = false;
        assert_eq!(params(&f, "p.sc"), json!({"path": "p.sc", "keep_history": false, "as_mesh": ["Plate"]}));
        f.bodies[0].1 = false;
        assert_eq!(params(&f, "p.sc"), json!({"path": "p.sc", "keep_history": false}));
    }

    #[test]
    fn file_package_opens_the_window_and_ok_writes_the_package_beside_the_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"})).unwrap();
        crate::toolbar::run_file_row(&mut h.app, "package");
        let Some(Kind::Package(form)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no Package window") };
        assert!(form.keep_history);
        assert_eq!(form.bodies, [("Cube".to_string(), false)]);
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("sent.sc").to_string_lossy().into_owned())))));
        run(&mut h.app, &form).unwrap();
        h.settle();
        assert!(h.dir.join("sent.sc").exists());
        assert!(h.app.session.path.is_none(), "the design stays on its own file");
        assert!(h.app.messages.iter().any(|m| m.text.contains("sent.sc")), "{:?}", h.app.messages.iter().map(|m| &m.text).collect::<Vec<_>>());
    }

    /// #33142: a design with saved notes asks whether they go along; unticked, the package has none and
    /// the open design keeps them. A design without notes is asked nothing.
    #[test]
    fn a_design_with_notes_can_be_packaged_without_them() {
        use solidcraft_engine::doc::design_notes::DesignNote;
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let form = |h: &mut crate::scenario::Harness| {
            open(&mut h.app);
            let Some(Kind::Package(form)) = h.app.dialog.take().map(|d| d.kind) else { panic!("no Package window") };
            form
        };
        assert_eq!(form(&mut h).notes, None);
        h.app.session.doc_mut().design_notes.push(DesignNote { request: "zebra-quilt-4711".into(), ..DesignNote::default() });
        let mut asked = form(&mut h);
        assert_eq!(asked.notes, Some(true), "sent along unless the person says otherwise");
        assert_eq!(params(&asked, "p.sc"), json!({"path": "p.sc"}));
        for (name, keep) in [("with.json", true), ("without.json", false)] {
            asked.notes = Some(keep);
            let path = h.dir.join(name);
            let reply = h.app.run("file.package", params(&asked, &path.to_string_lossy())).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap().contains("zebra-quilt-4711"), keep, "{name}");
            assert_eq!(reply["left_out"].as_array().map_or(0, Vec::len), usize::from(!keep), "{reply}");
        }
        assert_eq!(h.app.session.doc.design_notes.entries.len(), 1, "the open design keeps its own");
        asked.keep_history = false;
        assert!(params(&asked, "p.sc").get("design_notes").is_none(), "a package without history holds none anyway");
    }

    /// #33142: a note added after the window opened, as an Assistant's turn ending adds it, is asked
    /// about before the package is written; the open design keeps it either way.
    #[test]
    fn a_note_added_while_the_package_window_is_open_is_asked_about() {
        use crate::copy_notes::{Answer, answer};
        for (given, kept) in [(Answer::Include, Some(1)), (Answer::LeaveOut, Some(0)), (Answer::Cancel, None)] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
            open(&mut h.app);
            let Some(Kind::Package(form)) = h.app.dialog.take().map(|d| d.kind) else { panic!("no Package window") };
            assert_eq!(form.notes, None);
            let path = h.dir.join("sent.sc");
            let chosen = path.to_string_lossy().into_owned();
            h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
            run(&mut h.app, &form).unwrap();
            h.app.session.doc_mut().design_notes.push(Default::default());
            crate::file_picker::tick(&mut h.app, &h.ctx);
            assert!(h.app.copy_notes.is_some() && !path.exists(), "{given:?}: nothing goes along unasked");
            h.frames(2);
            answer(&mut h.app, given);
            let sent = path.exists().then(|| solidcraft_engine::io::read_design(&std::fs::read(&path).unwrap()).unwrap().design_notes.entries.len());
            assert_eq!(sent, kept, "{given:?}");
            assert_eq!(h.app.session.doc.design_notes.entries.len(), 1, "{given:?}");
        }
    }

    #[test]
    fn links_that_could_not_come_in_are_said_in_the_status() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        report(&mut app, "p.sc", &json!({"not_included": ["the history of plate couldn't be brought in"]}));
        assert!(
            app.messages.iter().any(|m| m.text.contains("p.sc") && m.text.contains('1')),
            "{:?}",
            app.messages.iter().map(|m| &m.text).collect::<Vec<_>>()
        );
        assert!(app.session.log.iter().any(|l| l.contains("plate")));
    }

    #[test]
    fn a_package_without_history_says_what_it_leaves_out() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"})).unwrap();
        h.app.run("drawing.create", json!({"name": "Cube sheet"})).unwrap();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("flat.sc").to_string_lossy().into_owned())))));
        run(&mut h.app, &Package { keep_history: false, notes: None, bodies: vec![("Cube".into(), false)] }).unwrap();
        h.settle();
        assert!(h.dir.join("flat.sc").exists());
        assert!(
            h.app.messages.iter().any(|m| m.text.contains("flat.sc") && m.text.contains("Cube sheet")),
            "{:?}",
            h.app.messages.iter().map(|m| &m.text).collect::<Vec<_>>()
        );
        assert!(h.app.session.log.iter().any(|l| l.contains("Cube sheet")), "{:?}", h.app.session.log);
    }
}
