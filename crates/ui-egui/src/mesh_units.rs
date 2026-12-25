//! Asking which unit an STL or OBJ file is in. These formats carry no unit, so a file made in
//! inches would come in 25.4 times too small. When a person opens, inserts or drops one, a small
//! dialog asks for the unit first: OK imports with it (`units` of `file.insert_mesh` and
//! `doc.open`, which scale the coordinates to millimetres as the file is read), Cancel imports
//! nothing. The design keeps the millimetre mesh and not the unit, so a different unit is tried by
//! importing the file again. The same dialog offers Move to origin (`origin` of the same
//! commands, off unless ticked, #12543): the import is moved so its box is centred on X and Y
//! with its base on Z = 0. Import mesh in the Form panel asks the same question before it opens
//! the file as editable Forms (`units` of `form.mesh.import`); a Form keeps the file's
//! coordinates, so Move to origin is not offered there.
//!
//! Only interactive entry points ask ([`file_load::begin`]): a script, the control channel or MCP
//! calls the commands with their own `units`, or none for millimetres, and never meets a dialog.

use serde_json::json;
use solidcraft_engine::doc::point_cloud::UNITS;

use crate::import_options::{Picked, Prompt, answered, enqueue};
use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, file_load, ui_kit};

/// A file waiting for its unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// The file.
    pub path: String,
    /// Insert it into the design (else open it as a new design).
    pub insert: bool,
    /// The chosen unit: an index into the unit list, millimetres first.
    pub choice: usize,
    /// Insert it as a mesh whatever its extension says (a PLY chosen with Insert Mesh).
    pub mesh: bool,
    /// Move it to the origin as it comes in (`origin`); off until ticked.
    pub origin: bool,
    /// The destination tab when inserting into a design.
    pub tab: Option<u64>,
    /// More files chosen with the first. They take the same unit and the same origin tick.
    pub also: Vec<String>,
    /// Their places in a pick of several files in File > Open, the first's and then `also`'s.
    pub picked: Option<Picked>,
    /// Open it as editable Forms (`form.mesh.import`) instead of importing it as a mesh body.
    pub form: bool,
}

impl Ask {
    /// The tab of the design the file opens as Forms in; none for an ordinary import.
    pub(crate) fn form_tab(&self) -> Option<u64> {
        self.tab.filter(|_| self.form)
    }
}

/// Files that state no unit of their own and take one when imported.
pub fn needs_unit(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".stl") || lower.ends_with(".obj")
}

/// Ask for the unit of `path` before it is imported. Returns whether the file was held for the
/// answer (the caller then stops: the dialog starts the import itself). The web app asks too, for
/// the file a person uploaded, before its mesh is made.
pub fn ask(app: &mut SolveApp, path: &str, insert: bool) -> bool {
    if !needs_unit(path) {
        return false;
    }
    let tab = insert.then(|| app.docs.active_tab());
    enqueue(
        app,
        Prompt::Mesh(Ask {
            path: path.into(),
            insert,
            choice: default_choice(),
            mesh: false,
            origin: false,
            tab,
            also: Vec::new(),
            picked: None,
            form: false,
        }),
    );
    true
}

/// Ask for the unit of `path` before Import mesh opens it as editable Forms in the design shown
/// now. Returns whether the file was held for the answer; a 3MF file states its own unit and goes
/// on at once.
pub fn ask_form(app: &mut SolveApp, path: &str) -> bool {
    if !needs_unit(path) {
        return false;
    }
    let tab = Some(app.docs.active_tab());
    enqueue(
        app,
        Prompt::Mesh(Ask {
            path: path.into(),
            insert: false,
            choice: default_choice(),
            mesh: false,
            origin: false,
            tab,
            also: Vec::new(),
            picked: None,
            form: true,
        }),
    );
    true
}

/// Insert Mesh was chosen and `path` is a PLY: ask its unit, then insert it as a mesh (its faces)
/// and not as the point cloud every other way of inserting a PLY makes. Returns whether it was
/// held for the answer; another file goes on as the extension says.
pub fn ask_ply_as_mesh(app: &mut SolveApp, path: &str) -> bool {
    if !solidcraft_engine::io::is_ply_path(path) {
        return false;
    }
    let tab = Some(app.docs.active_tab());
    enqueue(
        app,
        Prompt::Mesh(Ask {
            path: path.into(),
            insert: true,
            choice: default_choice(),
            mesh: true,
            origin: false,
            tab,
            also: Vec::new(),
            picked: None,
            form: false,
        }),
    );
    true
}

/// Insert Mesh chose these files. STL, OBJ and PLY share one unit dialog; every other mesh starts
/// at once. Cancelling the dialog imports none of the files that were waiting for a unit.
pub fn insert_chosen(app: &mut SolveApp, paths: Vec<String>) {
    let mut units = Vec::new();
    for path in paths {
        if needs_unit(&path) || solidcraft_engine::io::is_ply_path(&path) {
            units.push(path);
        } else {
            app.insert_path_async(&path);
        }
    }
    if !units.is_empty() {
        ask_batch(app, units);
    }
}

/// Hold `paths` for one unit answer. The first is the dialog's file; the rest are [`Ask::also`].
fn ask_batch(app: &mut SolveApp, mut paths: Vec<String>) {
    let Some(first) = paths.first().cloned() else { return };
    paths.remove(0);
    let mesh = solidcraft_engine::io::is_ply_path(&first);
    if !mesh && !needs_unit(&first) {
        return;
    }
    let tab = Some(app.docs.active_tab());
    enqueue(
        app,
        Prompt::Mesh(Ask { path: first, insert: true, choice: default_choice(), mesh, origin: false, tab, also: paths, picked: None, form: false }),
    );
}

/// The question about the STL and OBJ files among several picked in File > Open: one unit for all
/// of them, each opened as a design of its own.
pub(crate) fn question(paths: Vec<String>, picked: Picked) -> Option<Ask> {
    let mut paths = paths.into_iter();
    let path = paths.next()?;
    Some(Ask {
        path,
        insert: false,
        choice: default_choice(),
        mesh: false,
        origin: false,
        tab: None,
        also: paths.collect(),
        picked: Some(picked),
        form: false,
    })
}

/// The unit chosen when the dialog opens: millimetres, the unit a file is read in without one.
fn default_choice() -> usize {
    UNITS.iter().position(|(name, _)| *name == "mm").unwrap_or(0)
}

/// The unit's id for `units` (`mm`, `in`, ...) at `choice`.
fn unit_at(choice: usize) -> &'static str {
    UNITS.get(choice).map_or("mm", |(name, _)| name)
}

/// The dialog, while a file waits for its unit.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut ask) = app.mesh_units.clone() else { return };
    // Forms open in the design they were asked for (`import_options::next_prompt`).
    if ask.form_tab().is_some_and(|tab| tab != app.docs.current_tab()) {
        return;
    }
    let file = file_label(&ask);
    // The symbols themselves (mm, cm, m, in, ft), as everywhere else units are chosen.
    let names: Vec<&str> = UNITS.iter().map(|(name, _)| *name).collect();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_mesh_units"), "import", tr!("ui.point_cloud_units")).show(ctx, true, |ui| {
        ui_kit::text(ui, &file, ui_kit::Text::Report("file", false));
        ui_kit::choice_row(ui, tr!("ui.units"), "mesh_units", &mut ask.choice, &names);
        // A Form keeps the file's coordinates: there is nothing to move.
        if !ask.form {
            let origin = ui_kit::checkbox(ui, tr!("ui.mesh_import_origin"), &mut ask.origin).backing_on_hover_text(tr!("ui.mesh_import_origin_tip"));
            // Named like the dialog's buttons: outside a labelled row the checkbox's own handle
            // is a bare `dialog:`, which scripts can't tell apart.
            crate::scenario::publish_handle("mesh_units:origin", origin.rect.center());
        }
    });
    for (handle, key) in [("mesh_units:ok", "dialog:ok"), ("mesh_units:cancel", "dialog:cancel")] {
        if let Some(at) = crate::scenario::handle_at(key) {
            crate::scenario::publish_handle(handle, at);
        }
    }
    match action {
        ui_kit::Action::Ok => {
            app.mesh_units = None;
            match &ask.picked {
                _ if ask.form => crate::forms_prototype::start_mesh_import(app, ask.path.clone(), Some(unit_at(ask.choice))),
                Some(picked) => answered(app, picked, requests(&ask)),
                None => {
                    for request in requests(&ask) {
                        let _ = file_load::begin_request(app, request);
                    }
                }
            }
        }
        ui_kit::Action::None if !closed => app.mesh_units = Some(ask),
        _ => {
            app.mesh_units = None;
            if let Some(picked) = &ask.picked {
                answered(app, picked, Vec::new());
            }
        }
    }
    if app.mesh_units.is_none() && !app.import_options_waiting.is_empty() {
        ctx.request_repaint();
    }
}

/// The import the dialog's answer starts: the file with its unit, and `origin` when ticked (left
/// out otherwise, so the command's default stands).
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// One file shows its name. A selection shows every name, so the one unit answer is for all of them.
fn file_label(ask: &Ask) -> String {
    let mut names = Vec::with_capacity(1 + ask.also.len());
    names.push(file_name(&ask.path));
    names.extend(ask.also.iter().map(|path| file_name(path)));
    names.join(", ")
}

fn request(ask: &Ask) -> file_load::Request {
    request_path(&ask.path, ask.insert, ask.mesh, ask)
}

fn request_path(path: &str, insert: bool, mesh: bool, ask: &Ask) -> file_load::Request {
    let kind = if insert { file_load::Kind::Insert } else { file_load::Kind::Open };
    let mut request = file_load::Request::new(path, kind);
    request.tab = ask.tab;
    request.mesh = mesh;
    request.options.insert("units".into(), json!(unit_at(ask.choice)));
    if ask.origin {
        request.options.insert("origin".into(), json!(true));
    }
    request
}

/// The first file, then each file chosen with it, all with the dialog's unit.
fn requests(ask: &Ask) -> Vec<file_load::Request> {
    let mut out = vec![request(ask)];
    for path in &ask.also {
        out.push(request_path(path, ask.insert, ask.insert && solidcraft_engine::io::is_ply_path(path), ask));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stl_and_obj_files_ask() {
        for path in ["part.stl", "PART.STL", "a/b/c.Obj", "x.obj"] {
            assert!(needs_unit(path), "{path}");
        }
        for path in ["part.3mf", "part.step", "part.glb", "part.ply", "stl", "part.stl.txt", ""] {
            assert!(!needs_unit(path), "{path}");
        }
    }

    #[test]
    fn a_ply_asks_only_when_it_is_inserted_as_a_mesh() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        // Open and Insert keep sending a PLY to the point cloud: no dialog.
        assert!(!ask(&mut app, "scan.ply", true) && !ask(&mut app, "scan.PLY", false));
        assert!(app.mesh_units.is_none());
        // Insert Mesh is explicit: the dialog, then the mesh command.
        assert!(!ask_ply_as_mesh(&mut app, "part.stl"), "only a PLY needs this route");
        assert!(ask_ply_as_mesh(&mut app, "scan.ply"));
        let held = app.mesh_units.clone().expect("held");
        assert_eq!((held.path.as_str(), held.insert, held.mesh, unit_at(held.choice)), ("scan.ply", true, true, "mm"));
    }

    #[test]
    fn millimetres_come_first_and_a_bad_choice_is_millimetres() {
        assert_eq!(unit_at(0), "mm");
        assert_eq!(unit_at(3), "in");
        assert_eq!(unit_at(99), "mm");
    }

    #[test]
    fn an_stl_waits_for_its_unit_and_the_control_channel_does_not() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        file_load::begin(&mut app, "part.stl", true);
        let ask = app.mesh_units.clone().expect("asked");
        assert_eq!((ask.path.as_str(), ask.insert, unit_at(ask.choice)), ("part.stl", true, "mm"));
        let tab = app.docs.current_tab();
        crate::documents::open_tab(&mut app, solidcraft_engine::Session::default()).unwrap();
        assert_ne!(app.docs.current_tab(), tab);
        assert_eq!(request(&ask).tab, Some(tab), "the destination was chosen before the question");
        assert!(app.file_load.idle(), "nothing is imported until OK");
    }

    #[test]
    fn move_to_origin_is_off_until_ticked_and_then_sent() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(ask(&mut app, "part.stl", true));
        let mut held = app.mesh_units.clone().expect("asked");
        assert!(!held.origin, "off by default");
        assert!(!request(&held).options.contains_key("origin"), "unticked: the command's default");
        held.origin = true;
        held.choice = 3;
        let sent = request(&held);
        assert_eq!((sent.options.get("origin"), sent.options.get("units")), (Some(&json!(true)), Some(&json!("in"))));
    }

    /// A minimal valid ASCII STL in a temporary file: one triangle. The format states no unit,
    /// so an imported file waits for the answer.
    fn ascii_stl(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("solidcraft-mesh-units-{}-{name}.stl", std::process::id()));
        std::fs::write(
            &path,
            "solid part\n  facet normal 0 0 1\n    outer loop\n      vertex 0 0 0\n      vertex 10 0 0\n      vertex 0 10 0\n    endloop\n  endfacet\nendsolid part\n",
        )
        .unwrap();
        path
    }

    /// The unit of an imported mesh is asked on the screen the import starts: the start page
    /// asks it too (#15598). The file is chosen and imported the way a person does it, so the
    /// whole path is the one the report describes.
    #[test]
    fn the_unit_is_asked_on_the_start_page_where_the_import_starts() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        h.frames(3);
        let path = ascii_stl("import");
        h.step(&json!({"choose_file": path.to_string_lossy()})).unwrap();
        h.step(&json!({"click": {"handle": "home:import"}})).unwrap();
        h.frames(3);
        assert!(h.app.home.open, "the start page stays open while the file waits for its unit");
        assert!(h.app.mesh_units.is_some(), "the import asked for the unit of the file it was given");
        assert!(crate::scenario::handle_at("mesh_units:ok").is_some(), "the unit is asked on the start page too");
        let _ = std::fs::remove_file(&path);
    }

    /// One Escape gives the pending question up, and leaves the start page open: the question
    /// is a dialog of its own, not the page's own Escape (#15598).
    #[test]
    fn escape_gives_the_pending_question_up_and_keeps_the_start_page() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        h.frames(3);
        let path = ascii_stl("escape");
        h.step(&json!({"choose_file": path.to_string_lossy()})).unwrap();
        h.step(&json!({"click": {"handle": "home:import"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("mesh_units:ok").is_some(), "the question is asked");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
        assert!(h.app.mesh_units.is_none(), "Escape gives the question up: nothing is imported");
        assert!(h.app.home.open, "Escape does not close the start page behind the question");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn several_meshes_share_one_unit() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        insert_chosen(&mut app, vec!["a.stl".into(), "b.obj".into(), "c.ply".into()]);
        let held = app.mesh_units.clone().expect("one dialog for the files that have no unit");
        assert_eq!(held.path, "a.stl");
        assert_eq!(held.also, vec!["b.obj".to_string(), "c.ply".to_string()]);
        assert!(!held.mesh, "an STL is already a mesh");
        held_shares_the_answer(&held);
        assert_eq!(file_label(&held), "a.stl, b.obj, c.ply");
    }

    #[test]
    fn a_ply_chosen_with_other_meshes_stays_a_mesh() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        insert_chosen(&mut app, vec!["scan.ply".into(), "part.stl".into()]);
        let held = app.mesh_units.clone().expect("asked");
        assert!(held.mesh, "the PLY is inserted as a mesh");
        assert_eq!(held.also, vec!["part.stl".to_string()]);
        let sent = requests(&held);
        assert!(sent[0].mesh);
        assert!(!sent[1].mesh);
    }

    fn held_shares_the_answer(held: &Ask) {
        let mut held = held.clone();
        held.choice = 3;
        held.origin = true;
        let sent = requests(&held);
        assert_eq!(sent.len(), 3);
        assert!(sent.iter().all(|r| r.options.get("units") == Some(&json!("in")) && r.options.get("origin") == Some(&json!(true))));
        assert!(sent[2].mesh, "the PLY is inserted as a mesh");
    }

    /// Whether the shown design holds a Form opened from a file, once the worker is done.
    fn form_imported(h: &mut crate::scenario::Harness) -> bool {
        for _ in 0..500 {
            if h.app.session.forms_prototype.as_ref().is_some_and(|f| f.imported.is_some()) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.frames(1);
        }
        false
    }

    #[test]
    fn import_mesh_as_form_asks_the_unit_without_move_to_origin_and_starts_the_form_import() {
        let mut h = crate::scenario::Harness::new();
        assert!(!ask_form(&mut h.app, "part.3mf"), "a 3MF states its own unit");
        let path = ascii_stl("form");
        assert!(ask_form(&mut h.app, &path.to_string_lossy()));
        h.frames(3);
        assert!(crate::scenario::handle_at("mesh_units:ok").is_some());
        assert!(crate::scenario::handle_at("mesh_units:origin").is_none(), "a Form keeps the file's coordinates");
        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.mesh_units.is_none());
        assert!(form_imported(&mut h), "OK opens the file as a Form");
        assert!(h.app.file_load.idle(), "and no mesh body import");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_forms_unit_question_waits_for_its_design_and_goes_with_it() {
        let mut h = crate::scenario::Harness::new();
        let path = ascii_stl("tab");
        let first = h.app.docs.active_tab();
        assert!(ask_form(&mut h.app, &path.to_string_lossy()));
        // Another design is shown: the question is not, and nothing can start there.
        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        let second = h.app.docs.current_tab();
        assert_ne!(second, first);
        h.frames(3);
        assert!(crate::scenario::handle_at("mesh_units:ok").is_none(), "asked for the first design only");
        assert_eq!(h.app.import_options_waiting.len(), 1, "it still waits");
        assert!(!crate::forms_prototype::interchange_running(&h.app));
        // Back in its design the question comes back, and OK starts the import there.
        assert!(crate::documents::select_tab(&mut h.app, first));
        h.frames(3);
        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.mesh_units.is_none());
        assert!(form_imported(&mut h), "the Form opens in its design");
        assert_eq!(h.app.docs.current_tab(), first);
        // A question whose design is closed is dropped.
        let mut h = crate::scenario::Harness::new();
        let first = h.app.docs.active_tab();
        assert!(ask_form(&mut h.app, &path.to_string_lossy()));
        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        crate::documents::close_clean_tab(&mut h.app, first, &json!({}), None).unwrap();
        h.frames(3);
        assert!(h.app.mesh_units.is_none() && h.app.import_options_waiting.is_empty(), "its design is gone");
        assert!(!crate::forms_prototype::interchange_running(&h.app) && h.app.session.forms_prototype.is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_forms_question_does_not_hold_up_the_questions_of_another_design() {
        let mut h = crate::scenario::Harness::new();
        let (form, mesh) = (ascii_stl("held-form"), ascii_stl("other-mesh"));
        let first = h.app.docs.active_tab();
        assert!(ask_form(&mut h.app, &form.to_string_lossy()));
        h.frames(2);
        // Two questions in another design, a Form's and a mesh's: each is asked there, in order.
        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        h.app.home.open = false;
        assert!(ask_form(&mut h.app, &mesh.to_string_lossy()));
        assert!(ask(&mut h.app, &mesh.to_string_lossy(), true));
        h.frames(3);
        assert!(h.app.mesh_units.as_ref().is_some_and(|held| held.form && held.path == mesh.to_string_lossy()));
        h.step(&json!({"click": {"handle": "mesh_units:cancel"}})).unwrap();
        h.frames(3);
        assert!(h.app.mesh_units.as_ref().is_some_and(|held| held.insert), "the mesh is asked next");
        h.step(&json!({"click": {"handle": "mesh_units:cancel"}})).unwrap();
        h.frames(3);
        assert!(h.app.mesh_units.is_none(), "the first design's question is not shown here");
        assert!(!crate::import_options::asks_here(&h.app), "nor does it count as a question here");
        assert!(h.app.imports_waiting(), "its file is still to be read");
        // Back in the first design its question is still there, and opens the Form.
        assert!(crate::documents::select_tab(&mut h.app, first));
        h.frames(3);
        assert!(h.app.mesh_units.as_ref().is_some_and(|held| held.path == form.to_string_lossy()));
        assert!(crate::import_options::asks_here(&h.app));
        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        assert!(form_imported(&mut h), "the Form opens in its design");
        let _ = (std::fs::remove_file(form), std::fs::remove_file(mesh));
    }

    #[test]
    fn a_forms_question_goes_when_its_design_is_replaced_in_the_tab() {
        let mut h = crate::scenario::Harness::new();
        let path = ascii_stl("replaced");
        let tab = h.app.docs.active_tab();
        // One question shown and one waiting behind it.
        assert!(ask_form(&mut h.app, &path.to_string_lossy()));
        assert!(ask_form(&mut h.app, &path.to_string_lossy()));
        h.frames(3);
        assert!(h.app.mesh_units.is_some() && h.app.import_options_waiting.len() == 1);
        h.app.run("file.new", json!({})).unwrap();
        assert_eq!(h.app.docs.current_tab(), tab, "a new design in the same tab");
        h.frames(3);
        assert!(h.app.mesh_units.is_none() && h.app.import_options_waiting.is_empty(), "asked for the design before");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_move_to_origin_checkbox_is_found_by_its_name() {
        let mut h = crate::scenario::Harness::new();
        assert!(ask(&mut h.app, "part.stl", true));
        h.frames(3);
        for handle in ["mesh_units:origin", "mesh_units:ok", "mesh_units:cancel"] {
            assert!(crate::scenario::handle_at(handle).is_some(), "missing {handle}");
        }
    }
}
