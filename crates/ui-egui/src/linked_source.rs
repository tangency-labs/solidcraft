//! Explicitly choose a linked component's source, for all its placements or for one of them.
//! Extract makes a component that is not linked the source of its own design file.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::SolveApp;

/// What Insert Design asks of `component.insert_design` for a design that has components of
/// its own, from its options panel (`dialogs_insert_design`): keep them as components inside the
/// linked one (`keep`), and bring its joints too (`flexible`), which needs them. One component is
/// what the command does when it is not told, so nothing is asked for it.
pub(crate) fn insert_design_options(keep: bool, flexible: bool) -> Vec<(&'static str, bool)> {
    match (keep, flexible) {
        (false, _) => Vec::new(),
        (true, true) => vec![("structure", true), ("flexible", true)],
        (true, false) => vec![("structure", true)],
    }
}

/// The switch the menu of `occurrence`, an occurrence of linked component `component`, offers
/// for how the link keeps its design: keep its components when it keeps none, else make this
/// occurrence flexible or rigid again (each occurrence is one or the other on its own). `None`
/// for a link that keeps its design's components and found none: there is nothing to switch.
///
/// A link that keeps none is always offered the switch. What it holds does not say whether its
/// design has components (an assembly of one part has one body, and a part can have several),
/// and a menu reads no file to find out. The command does, and says when the design has none
/// ([`change_mode`]).
pub(crate) fn link_mode_item(doc: &solidcraft_engine::doc::Document, component: u64, occurrence: u64) -> Option<(&'static str, serde_json::Value)> {
    let link = doc.links.get(&component)?;
    Some(match link.tree.as_ref() {
        None => ("Keep Its Components", json!({"component": component, "structure": true})),
        Some(tree) if tree.components.is_empty() || occurrence == 0 => return None,
        Some(tree) => {
            let flexible = tree.flexible.contains_key(&occurrence);
            (if flexible { "Make Rigid" } else { "Make Flexible" }, json!({"component": component, "occurrence": occurrence, "flexible": !flexible}))
        }
    })
}

/// Change how a link keeps its design, from its menu (Keep Its Components, Make Flexible, Make
/// Rigid), and put what the command has to say in the status line: with a linked design that
/// has no components of its own, or no joints, nothing else shows what happened.
pub(crate) fn change_mode(app: &mut SolveApp, params: Value) {
    let Ok(result) = app.run("component.link_mode", params) else { return };
    let warnings: Vec<&str> = result["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
    if !warnings.is_empty() {
        let text = warnings.join("; ");
        app.session.echo(text.clone());
        app.set_status(text, true);
    }
}

/// Relink Source for the selection, which must name exactly one linked component, through
/// its browser rows or placements.
pub(crate) fn start_selected(app: &mut SolveApp) {
    let mut components = app.tree.picked_components.clone();
    for selection in &app.session.selection {
        if let solidcraft_engine::Sel::Occurrence { path } = selection
            && let Ok(placement) = app.session.occurrence_placement(path)
        {
            components.push(placement.component);
        }
    }
    components.sort_unstable();
    components.dedup();
    if let [component] = components.as_slice()
        && app.session.doc.links.contains_key(component)
    {
        start(app, *component, None);
    } else {
        app.set_status(tr!(app, "ui.relink_select_one").to_string(), true);
    }
}

/// Ask for the design a linked component shows instead: in all its placements, or with
/// `occurrence` in that one only.
pub(crate) fn start(app: &mut SolveApp, component: u64, occurrence: Option<u64>) {
    start_with(app, component, occurrence, false);
}

/// Read the saved configurations of the source this placement already shows.
pub(crate) fn start_configuration(app: &mut SolveApp, component: u64, occurrence: u64) {
    if app.file_picker_busy() || app.file_load_holds() {
        return;
    }
    let Some(link) = app.session.doc.links.get(&component).filter(|link| link.is_design() && !link.path.is_empty()) else { return };
    if !app.session.doc.occurrences.iter().any(|placement| placement.id == occurrence && placement.component == component) {
        return;
    }
    let path = solidcraft_engine::cmd::resolve_design_link_path(app.session.path.as_deref(), &link.path).to_string_lossy().into_owned();
    crate::network_prompt::change_configuration(app, path, component, occurrence);
}

pub(crate) fn report_configuration_changed(app: &mut SolveApp, result: &Value) {
    report(app, result, "insert_design.change_configuration_done");
}

/// `start`; with `sync` the bodies take the new source's names (#16711).
pub(crate) fn start_with(app: &mut SolveApp, component: u64, occurrence: Option<u64>, sync: bool) {
    if app.file_picker_busy() || app.file_load_holds() {
        return;
    }
    if !app.session.doc.links.contains_key(&component) {
        app.set_status(app.tr_label("ui.relink_not_linked").to_string(), true);
        return;
    }
    let document = app.session.doc.clone();
    // A design of any release, or a plain JSON design: what Insert Design takes.
    let mut extensions = solidcraft_engine::io::DESIGN_EXTS.to_vec();
    extensions.push("json");
    app.pick_open_for(&extensions, move |app, path| {
        let Some(path) = path else { return };
        // A host or programmatic caller can replace/edit a design while a native picker is
        // pending. Never apply that old component id to a different design or newer revision.
        if !Arc::ptr_eq(&document, &app.session.doc) {
            app.set_status(app.tr_label("ui.relink_design_changed").to_string(), true);
            return;
        }
        // Picked in the file dialog: its server is the user's choice.
        let hosts: Vec<String> = solidcraft_engine::io::vfs::network_host(&path).into_iter().collect();
        let mut params = json!({"component": component, "path": path});
        if let Some(occurrence) = occurrence {
            params["occurrence"] = json!(occurrence);
        }
        if sync {
            params["names"] = json!("sync");
        }
        let relinked = solidcraft_engine::io::vfs::allowing_hosts(&hosts, || app.run("component.relink", params));
        if let Ok(result) = relinked {
            let done = if occurrence.is_some() { app.tr_label("ui.relink_one_done") } else { app.tr_label("ui.relink_done") }.to_string();
            let warnings: Vec<&str> = result["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
            if warnings.is_empty() {
                app.set_status(done, false);
            } else {
                let text = format!("{done} {}", warnings.join("; "));
                app.session.echo(text.clone());
                app.set_status(text, true);
            }
        }
    });
}

/// Ask where the component's design goes, then move its history there and link it.
pub(crate) fn extract(app: &mut SolveApp, component: u64) {
    extract_with(app, component, false);
}

/// [`extract`]; `keep` keeps the component's subcomponents here, inside the linked component (a
/// linked subassembly).
pub(crate) fn extract_with(app: &mut SolveApp, component: u64, keep: bool) {
    if app.file_picker_busy() || app.file_load_holds() || crate::weld_wait::refuses_file(app, "component.extract") {
        return;
    }
    let Some(name) = app.session.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()) else { return };
    let document = app.session.doc.clone();
    let ext = solidcraft_engine::io::DESIGN_EXT;
    app.pick_save(&format!("{name}.{ext}"), &[ext], move |app, path| {
        let Some(mut path) = path else { return };
        if !Arc::ptr_eq(&document, &app.session.doc) {
            app.set_status(app.tr_label("ui.extract_design_changed").to_string(), true);
            return;
        }
        if std::path::Path::new(&path).extension().is_none() {
            path = format!("{path}.{ext}");
        }
        let mut params = json!({"component": component, "path": &path});
        for (option, on) in insert_design_options(keep, false) {
            params[option] = json!(on);
        }
        // Picked in the file dialog: its server is the user's choice.
        let hosts: Vec<String> = solidcraft_engine::io::vfs::network_host(&path).into_iter().collect();
        if let Ok(result) = solidcraft_engine::io::vfs::allowing_hosts(&hosts, || app.run("component.extract", params)) {
            report(app, &result, "ui.extract_done");
            let copies: Vec<(u64, String)> = result["copies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| Some((c["component"].as_u64()?, c["name"].as_str().unwrap_or_default().to_string())))
                .collect();
            if !copies.is_empty() {
                app.menu.link_copies = Some(Copies { linked: component, document: app.session.doc.clone(), copies });
            }
        }
    });
}

/// Ask where the component's part file goes (a `.scprt` beside the design), then move its history
/// there and link it (`component.save_part`): one step of a Linked design.
pub(crate) fn save_part(app: &mut SolveApp, component: u64) {
    if app.file_picker_busy() || app.file_load_holds() || crate::weld_wait::refuses_file(app, "component.save_part") {
        return;
    }
    let Some(name) = app.session.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()) else { return };
    let document = app.session.doc.clone();
    let ext = solidcraft_engine::io::PART_EXT;
    app.pick_save(&format!("{name}.{ext}"), &[ext], move |app, path| {
        let Some(mut path) = path else { return };
        if !Arc::ptr_eq(&document, &app.session.doc) {
            app.set_status(app.tr_label("ui.extract_design_changed").to_string(), true);
            return;
        }
        if std::path::Path::new(&path).extension().is_none() {
            path = format!("{path}.{ext}");
        }
        let hosts: Vec<String> = solidcraft_engine::io::vfs::network_host(&path).into_iter().collect();
        let params = json!({"component": component, "path": path});
        if let Ok(result) = solidcraft_engine::io::vfs::allowing_hosts(&hosts, || app.run("component.save_part", params)) {
            report(app, &result, "ui.save_part_file_done");
        }
    });
}

/// Every component at the top of the design to a part file beside it (`component.split_all`),
/// then the offer to save the design itself as the assembly file (`.scasm`): Save As, which the
/// person may cancel to keep the design's own file.
pub(crate) fn split_all(app: &mut SolveApp) {
    if app.file_picker_busy() || app.file_load_holds() {
        return;
    }
    let Ok(result) = app.run("component.split_all", json!({})) else { return };
    report(app, &result, "ui.split_part_files_done");
    let Some(assembly) = result["assembly"].as_str().map(str::to_string) else { return };
    let name = std::path::Path::new(&assembly).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(assembly);
    let ext = solidcraft_engine::io::ASSEMBLY_EXT;
    app.pick_save(&name, &[ext], move |app, path| {
        let Some(mut path) = path else { return };
        if std::path::Path::new(&path).extension().is_none() {
            path = format!("{path}.{ext}");
        }
        let _ = app.run("file.save_as", json!({"path": path}));
    });
}

/// Why the design's components can't be split into part files now, for the greyed menu entry:
/// the design has no file to put them beside, or no component at its top can go.
pub(crate) fn split_refusal(app: &SolveApp) -> Option<String> {
    let doc = &app.session.doc;
    if app.session.path.is_none() {
        return Some(app.tr_label("ui.split_part_files_save_first").to_string());
    }
    let any = doc.components.iter().any(|c| c.id != 0 && c.parent == 0 && !doc.links.contains_key(&c.id) && app.session.can_extract(c.id));
    (!any).then(|| app.tr_label("ui.split_part_files_none").to_string())
}

/// The status line after a command: `done`, then its warnings and notices.
fn report(app: &mut SolveApp, result: &Value, done: &str) {
    let notes: Vec<&str> =
        ["warnings", "notices"].iter().flat_map(|k| result[*k].as_array().into_iter().flatten()).filter_map(|w| w.as_str()).collect();
    if notes.is_empty() {
        app.set_status(app.tr_label(done).to_string(), false);
    } else {
        let text = format!("{} {}", app.tr_label(done), notes.join("; "));
        app.session.echo(text.clone());
        app.set_status(text, true);
    }
}

/// A linked design file as it is on disk: its modification time and size (`None`: not there,
/// not allowed, or the platform keeps no times).
pub(crate) type Stamp = Option<(std::time::SystemTime, u64)>;

/// Run `component.links` once when disk link tracking is active (`on`, non-wasm, and the design
/// has links).
fn query_links(session: &mut solidcraft_engine::Session, on: bool) -> Option<Value> {
    if cfg!(target_arch = "wasm32") || !on || session.doc.links.is_empty() {
        return None;
    }
    session.execute("component.links", &json!({})).ok()
}

/// Extract `(component, Stamp)` entries from a `component.links` reply using the exact file
/// stamps captured by the engine in the same pass that decided `changed`.
fn stamps_from(session: &solidcraft_engine::Session, links: &Value) -> Vec<(u64, Stamp)> {
    links["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let component = l["component"].as_u64()?;
            let found = l["found"].as_bool() == Some(true);
            let stamp = if found { session.last_link_stamps().get(&component).copied().flatten() } else { None };
            Some((component, stamp))
        })
        .collect()
}

/// Extract component ids whose files are no longer what the design last read (`changed: true`)
/// from a `component.links` reply (#9739).
fn changed_from(links: &Value) -> Vec<u64> {
    links["links"].as_array().into_iter().flatten().filter(|l| l["changed"].as_bool() == Some(true)).filter_map(|l| l["component"].as_u64()).collect()
}

/// Extract resolved `(component, PathBuf)` entries from a `component.links` reply.
fn files_from(links: &Value) -> Vec<(u64, PathBuf)> {
    links["links"].as_array().into_iter().flatten().filter_map(|l| Some((l["component"].as_u64()?, PathBuf::from(l["file"].as_str()?)))).collect()
}

/// The shown design's linked components with their files as they are on disk now: `None` for a
/// file that is missing, or on a network location not allowed, which is never looked at
/// (`component.links` reports it unfound). The web build keeps no times, so it looks at nothing.
fn disk_stamps(app: &mut SolveApp) -> Vec<(u64, Stamp)> {
    let on = app.preferences.update_changed_links;
    stamps_of(&mut app.session, on)
}

/// [`disk_stamps`] for any open design (`on`: the preference `update_changed_links`).
pub(crate) fn stamps_of(session: &mut solidcraft_engine::Session, on: bool) -> Vec<(u64, Stamp)> {
    query_links(session, on).as_ref().map(|links| stamps_from(session, links)).unwrap_or_default()
}

/// Set `component`'s entry in `stamps` (each link's file as the design last read it).
pub(crate) fn record(stamps: &mut Vec<(u64, Stamp)>, component: u64, stamp: Stamp) {
    match stamps.iter_mut().find(|(c, _)| *c == component) {
        Some(entry) => entry.1 = stamp,
        None => stamps.push((component, stamp)),
    }
}

/// The links of the shown design it holds no record of yet (it was just opened, a link was just
/// made) are taken as their files are now, except a file that changed since the design last read
/// it (#9739): that one counts as not read yet, so [`update_changed`] reads it.
pub(crate) fn note_unread(app: &mut SolveApp) {
    if app.session.doc.links.keys().all(|c| app.docs.link_stamps.iter().any(|(k, _)| k == c)) {
        return;
    }
    let Some(links) = query_links(&mut app.session, app.preferences.update_changed_links) else { return };
    let now = stamps_from(&app.session, &links);
    let stale = if now.is_empty() { Vec::new() } else { changed_from(&links) };
    for (c, s) in now {
        if !app.docs.link_stamps.iter().any(|(k, _)| *k == c) {
            app.docs.link_stamps.push((c, if stale.contains(&c) { None } else { s }));
        }
    }
}

/// The KiCad boards the shown design links to that the engine doesn't look at, as they are outside
/// the design's folder and in no folder the user allowed: each with its folder. One that is not
/// there, one a plugin reads and one on a network location are not among them, nor is any while a
/// program opens the design, which asks nothing (`links`: a `component.links` reply).
fn refused_boards(app: &SolveApp, links: &Value) -> Vec<(u64, String)> {
    use solidcraft_engine::io::vfs;
    if app.docs.quiet_open {
        return Vec::new();
    }
    let boards = links["links"].as_array().into_iter().flatten().filter(|l| {
        l["state"].as_str() == Some("not_allowed") && l["importer"]["format"].as_str() == Some("kicad") && l["importer"]["plugin"].is_null()
    });
    boards
        .filter_map(|l| {
            let (component, file) = (l["component"].as_u64()?, l["file"].as_str()?);
            // A path on a server or a device is refused for that, and never asked of the disk.
            if vfs::design_path_refusal(file, app.session.path.as_deref()).is_some() || !vfs::is_file(file) {
                return None;
            }
            let folder = lexical(Path::new(file)).parent()?.to_path_buf();
            let allowed = app.preferences.linked_file_folders.iter().any(|f| folder_within(&folder, Path::new(f)));
            (!allowed).then(|| (component, folder.to_string_lossy().into_owned()))
        })
        .collect()
}

/// Update Links was chosen in the window: ask about the folders of the boards it may not read
/// ([`refused_boards`]), also after Not now. The links left to read meanwhile, or `None` when no
/// board is asked about and all of them are.
pub(crate) fn ask_for_boards(app: &mut SolveApp) -> Option<Vec<u64>> {
    // Looking at the links takes time in a large assembly: only for a design with a board.
    if !app.session.doc.links.values().any(|l| l.importer.as_ref().is_some_and(|i| i.is_kicad())) {
        return None;
    }
    crate::link_folders_prompt::allow_in_session(app);
    let links = query_links(&mut app.session, true)?;
    let boards = refused_boards(app, &links);
    if boards.is_empty() {
        return None;
    }
    // Naming a component that is gone would fail the whole run.
    let there = |c: &u64| app.session.doc.components.iter().any(|x| x.id == *c);
    let rest = app.session.doc.links.keys().copied().filter(|c| there(c) && boards.iter().all(|(b, _)| b != c)).collect();
    crate::link_folders_prompt::ask(app, boards);
    Some(rest)
}

/// The shown design came back to its tab, or was just opened: read again, off the window thread
/// as Update Links does, the linked designs whose files changed since it last read them. All in
/// one run, so they come in as one undo step (#9743); one that cannot be read holds up no other,
/// keeps its bodies and is tried again next time.
pub(crate) fn update_changed(app: &mut SolveApp) {
    if app.docs.keep_saved_links_on_open || app.session.read_only {
        return;
    }
    let links = query_links(&mut app.session, app.preferences.update_changed_links);
    let now = links.as_ref().map(|l| stamps_from(&app.session, l)).unwrap_or_default();
    // Links met here for the first time: those whose files changed since the design last read
    // them (#9739) are read again too.
    let first: Vec<u64> = now.iter().map(|(c, _)| *c).filter(|c| !app.docs.link_stamps.iter().any(|(k, _)| k == c)).collect();
    let stale = if first.is_empty() { Vec::new() } else { links.as_ref().map(changed_from).unwrap_or_default() };
    // Only links inside the design's own folder, or in a folder the user allowed linked files from
    // (`linked_file_folders`), are read unasked, when the design is met or when their files change
    // later: a design received from someone else names what it likes as "changed since last read",
    // and one reaching out of its folder would copy another design of the user's into it. For the
    // others the user is asked whether to load them (`link_folders_prompt`); after Not now they stay
    // out of date until their folder is allowed, and Update Links reads them anyway.
    let design = app.session.path.clone();
    let design_folder = DesignFolder::of(design.as_deref());
    let outside: Vec<u64> = now
        .iter()
        .map(|(c, _)| *c)
        .filter(|c| !app.session.doc.links.get(c).is_some_and(|l| design_folder.as_ref().is_some_and(|f| f.contains(&l.path))))
        .collect();
    let files = if outside.is_empty() { Vec::new() } else { links.as_ref().map(files_from).unwrap_or_default() };
    let mut allowed: Vec<u64> = Vec::new();
    let mut ask: Vec<(u64, String)> = Vec::new();
    for &c in &outside {
        // The folder of the file the engine reads for the link, as it resolves it.
        let Some(folder) = files.iter().find(|(k, _)| *k == c).and_then(|(_, f)| lexical(f).parent().map(Path::to_path_buf)) else { continue };
        // A design opened by a program reads none of them unasked, allowed folders included: it
        // may work within narrower folders than the user's, and it asks nothing.
        if app.docs.quiet_open {
            continue;
        }
        if app.preferences.linked_file_folders.iter().any(|f| folder_within(&folder, Path::new(f))) {
            allowed.push(c);
            continue;
        }
        // Not now (or a question still open) holds the link back until its folder is allowed.
        if crate::link_folders_prompt::held(app, c) {
            continue;
        }
        let changed_later = now.iter().any(|(k, s)| *k == c && s.is_some() && app.docs.link_stamps.iter().any(|(x, was)| *x == c && was != s));
        if (first.contains(&c) && stale.contains(&c)) || (changed_later && design.is_some()) {
            ask.push((c, folder.to_string_lossy().into_owned()));
        } else if changed_later {
            // An unsaved design has no folder: its links follow their files as before.
            allowed.push(c);
        }
    }
    let may_read = |c: &u64| !outside.contains(c) || allowed.contains(c);
    // A file an importer plugin reads waits for Update Links: this reads without being asked, and
    // running a plugin's code takes the user's go.
    let by_plugin = |c: &u64| app.session.doc.links.get(c).is_some_and(|l| l.importer.is_some());
    let changed: Vec<u64> = now
        .iter()
        .filter(|(c, s)| {
            s.is_some()
                && may_read(c)
                && !by_plugin(c)
                && (app.docs.link_stamps.iter().any(|(k, was)| k == c && was != s) || (first.contains(c) && stale.contains(c)))
        })
        .map(|(c, _)| *c)
        .collect();
    // Only a file that is there to read is asked about (a missing one, or one on a server not
    // allowed, has no stamp).
    ask.retain(|(c, _)| now.iter().any(|(k, s)| k == c && s.is_some()));
    // A board outside the design's folder is not looked at before its folder is allowed, so
    // whether it changed is not known: the user is asked all the same, or it could never be read.
    // Only as the design is met: one a program opened was met then, and its tab coming back asks
    // nothing either.
    let boards = links.as_ref().map(|l| refused_boards(app, l)).unwrap_or_default();
    ask.extend(boards.into_iter().filter(|(c, _)| first.contains(c) && !crate::link_folders_prompt::held(app, *c)));
    for (c, s) in now {
        if !app.docs.link_stamps.iter().any(|(k, _)| *k == c) {
            app.docs.link_stamps.push((c, if changed.contains(&c) { None } else { s }));
        }
    }
    crate::link_folders_prompt::ask(app, ask);
    // No room to wait: they are still changed when the tab next comes back.
    if changed.is_empty() || app.file_load.room() == 0 {
        return;
    }
    read_unasked(app, changed);
}

/// Remember the links in `after` that `before` did not have, or that name another file now, as
/// brought in within `scope`: a model that reaches files only through the app inserted or relinked
/// them, so they are read again later within its folders, as links a plugin brings in are
/// (`solidcraft_engine::plugin::link_read_scope`).
pub(crate) fn remember_links_brought_in(
    before: &std::collections::BTreeMap<u64, solidcraft_engine::doc::DesignLink>,
    after: &std::collections::BTreeMap<u64, solidcraft_engine::doc::DesignLink>,
    scope: &solidcraft_engine::io::vfs::PathScope,
) {
    for (c, link) in after {
        if before.get(c).is_none_or(|was| was.path != link.path) {
            solidcraft_engine::plugin::remember_link_scope(&link.path, scope.clone());
        }
    }
}

/// Read `components`, links of the shown design, again off the window thread (Update Links for
/// those alone), as the user asked to (Load in the linked-folders question).
pub(crate) fn read(app: &mut SolveApp, components: Vec<u64>) {
    begin_read(app, components, None);
}

/// [`read`], for the reads the design makes by itself (its tab came back, it was just opened):
/// within the folders of the program that opened the design, if one did. Otherwise a link a
/// plugin inserted is read within the folders that plugin could read, on its own.
fn read_unasked(app: &mut SolveApp, components: Vec<u64>) {
    let (mut plain, mut scoped) = (Vec::new(), Vec::new());
    for c in components {
        let plugin = app
            .docs
            .link_scope
            .is_none()
            .then(|| app.session.doc.links.get(&c).and_then(|l| solidcraft_engine::plugin::link_read_scope(&l.path)))
            .flatten();
        match plugin {
            Some(scope) => scoped.push((vec![c], scope)),
            None => plain.push(c),
        }
    }
    if !plain.is_empty() {
        let scope = app.docs.link_scope.clone();
        begin_read(app, plain, scope);
    }
    for (components, scope) in scoped {
        begin_read(app, components, Some(scope));
    }
}

/// One Update Links run for `components`, within `scope` when given (otherwise the caller's own).
fn begin_read(app: &mut SolveApp, components: Vec<u64>, scope: Option<solidcraft_engine::io::vfs::PathScope>) {
    let mut request = crate::file_load::Request::new("", crate::file_load::Kind::UpdateLinks);
    if scope.is_some() {
        request.scope = scope;
    }
    request.options.insert("components".into(), json!(components));
    // A linked design saved without the bodies of its own links reads them no further than this
    // design's folder and its own: the user allowed those two, not what the design names.
    request.options.insert("linked_bodies".into(), json!("folder"));
    // Nobody asked for this read: a part an older version read at the wrong size, which may be
    // scaled to correct it since, is resized by Update Links alone (#33773).
    request.options.insert("keep_units".into(), json!(true));
    request.design.clone_from(&app.session.path);
    let _ = crate::file_load::begin_request(app, request);
}

/// `p` with `.` and `..` taken out, judged from the text alone.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// The folder a saved design lives in, with its lexical absolute path computed once and its
/// canonical path resolved at most once across all links of the design.
struct DesignFolder {
    dir: PathBuf,
    real: std::cell::OnceCell<Option<PathBuf>>,
}

impl DesignFolder {
    fn of(design: Option<&str>) -> Option<Self> {
        let dir = design.and_then(|d| Path::new(d).parent()).filter(|d| !d.as_os_str().is_empty())?;
        let dir = lexical(&std::path::absolute(dir).ok()?);
        Some(Self { dir, real: std::cell::OnceCell::new() })
    }

    /// Whether `link` names a file inside this folder or below it, judged from the link's text
    /// (`..` is followed, the link itself is not asked of the disk). Counts both the folder as the
    /// design's path names it and as the disk resolves it (for symlinked folders).
    fn contains(&self, link: &str) -> bool {
        let target = lexical(&self.dir.join(link));
        if target.starts_with(&self.dir) {
            return true;
        }
        let real = self.real.get_or_init(|| std::fs::canonicalize(&self.dir).ok());
        real.as_ref().is_some_and(|real| target.starts_with(real))
    }
}

/// Whether `link`, as the design saved at `design` keeps it, names a file in the design's own
/// folder or below it, judged from the link's text (`..` is followed, the link itself is not
/// asked of the disk). An unsaved design has no folder.
#[cfg(test)]
fn inside_design_folder(design: Option<&str>, link: &str) -> bool {
    DesignFolder::of(design).is_some_and(|folder| folder.contains(link))
}

/// Whether `folder` is `allowed` or below it. Windows paths compare without case, as Windows does,
/// and a drive path matches its `\\?\` spelling (`\\?\C:\parts` is `C:\parts`), the form
/// `canonicalize` and some folder pickers return.
fn folder_within(folder: &Path, allowed: &Path) -> bool {
    // Both sides are normalised after the `\\?\` comes off: inside a verbatim path only `\`
    // separates names, outside it `/` does too, so a `..` written with `/` resolves here.
    let (folder, allowed) = (lexical(&drive_path(folder)), lexical(&drive_path(allowed)));
    if allowed.as_os_str().is_empty() || !allowed.is_absolute() {
        return false;
    }
    if cfg!(windows) {
        let (mut f, mut a) = (folder.components(), allowed.components());
        loop {
            match (f.next(), a.next()) {
                (_, None) => return true,
                (Some(x), Some(y)) if x.as_os_str().eq_ignore_ascii_case(y.as_os_str()) => {}
                _ => return false,
            }
        }
    }
    folder.starts_with(&allowed)
}

/// `p` without the `\\?\` of a verbatim drive path (`\\?\C:\parts` is `C:\parts`). Other verbatim
/// paths (`\\?\UNC\…`, `\\?\Volume{…}\…`) have no drive spelling and stay as they are.
fn drive_path(p: &Path) -> PathBuf {
    let text = p.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()) => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Update Links (`options` as it was asked) read the shown design's links again: those it read
/// without an error (`result`'s `failed` names the others) are now as their files are.
pub(crate) fn read_again(app: &mut SolveApp, options: &serde_json::Map<String, Value>, result: &Value) {
    let asked: Option<Vec<u64>> = match (options.get("component"), options.get("components")) {
        (Some(c), _) => Some(c.as_u64().into_iter().collect()),
        (None, Some(list)) => Some(list.as_array().into_iter().flatten().filter_map(Value::as_u64).collect()),
        (None, None) => None,
    };
    let failed: Vec<u64> = result["failed"].as_array().into_iter().flatten().filter_map(|f| f["component"].as_u64()).collect();
    for (c, s) in disk_stamps(app).into_iter().filter(|(c, _)| asked.as_ref().is_none_or(|a| a.contains(c)) && !failed.contains(c)) {
        record(&mut app.docs.link_stamps, c, s);
    }
}

/// Components Extract to File found to build the same bodies as the one it linked.
#[derive(Clone, Debug)]
pub struct Copies {
    linked: u64,
    document: Arc<solidcraft_engine::doc::Document>,
    copies: Vec<(u64, String)>,
}

/// Link the copies too, or leave them as they are (also the card's buttons).
pub fn link_copies(app: &mut SolveApp, accept: bool) -> bool {
    let Some(c) = app.menu.link_copies.take() else { return false };
    // The design changed since they were found: the ids may name something else now
    if accept && Arc::ptr_eq(&c.document, &app.session.doc) {
        let ids: Vec<u64> = c.copies.iter().map(|(id, _)| *id).collect();
        if let Ok(result) = app.run("component.replace_with_link", json!({"components": ids, "with": c.linked})) {
            report(app, &result, "ui.replace_with_link_done");
        }
    }
    true
}

/// The card offering to link the copies Extract to File found.
pub fn show_copies(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(c) = app.menu.link_copies.clone() else { return };
    let name = app.session.doc.components.iter().find(|x| x.id == c.linked).map(|x| x.name.clone()).unwrap_or_default();
    let (closed, action) =
        crate::ui_kit::Confirm::new(egui::Id::unique("sc_link_copies"), "help", solidcraft_ui_text::tr_label("Link Identical Copies"))
            .actions("Link", "Keep", None)
            .show(ctx, true, |ui| {
                let text = tr!("ui.link_copies_text", name = &name);
                crate::ui_kit::text(ui, &text, crate::ui_kit::Text::Report("copies", false));
                for (id, copy) in &c.copies {
                    crate::ui_kit::text(ui, &format!("  • {copy}"), crate::ui_kit::Text::Report(&format!("copy:{id}"), false));
                }
            });
    match action {
        crate::ui_kit::Action::Ok => drop(link_copies(app, true)),
        crate::ui_kit::Action::Cancel => drop(link_copies(app, false)),
        _ if closed => drop(link_copies(app, false)),
        _ => {}
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::context_menu::{self, Target};
    use solidcraft_engine::Session;
    use std::path::PathBuf;

    fn fixture(name: &str) -> (SolveApp, u64, u64, PathBuf, PathBuf) {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-relink-ui-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("source.solidcraft");
        let moved = folder.join("moved.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        part.execute("file.save", &json!({"path": source})).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let inserted = app.run("component.insert_design", json!({"path": source})).unwrap();
        let component = inserted["component"].as_u64().unwrap();
        let occurrence = inserted["occurrence"].as_u64().unwrap();
        std::fs::rename(&source, &moved).unwrap();
        (app, component, occurrence, folder, moved)
    }

    fn menu(app: &SolveApp, target: Target) -> Option<crate::ui_kit::Item> {
        context_menu::entries(app, &target).into_iter().find(|i| i.id == "ui.relinkSource")
    }

    fn answer(app: &mut SolveApp, path: Option<String>) {
        app.services.pick_open = Some(Box::new(move |groups| {
            assert_eq!(
                crate::OpenFilter::every(groups),
                ["sc", "scprt", "scasm", "solidcraft", "json"],
                "a design of any release, or a plain JSON design"
            );
            let result = path.clone();
            Box::pin(async move { result })
        }));
    }

    /// How Insert Design asks for a design that has components, from its panel's two options.
    #[test]
    fn insert_design_takes_how_a_linked_design_comes_in_from_its_options() {
        assert_eq!(insert_design_options(false, false), [], "both off: one component, which is what the command does untold");
        assert_eq!(insert_design_options(false, true), [], "one component has no joints to bring");
        assert_eq!(insert_design_options(true, true), [("structure", true), ("flexible", true)]);
        assert_eq!(insert_design_options(true, false), [("structure", true)], "its components kept, rigid");
    }

    /// Insert Design's options panel (#5526): a picked design waits in it, both options off;
    /// Flexible is greyed until Keep its components is ticked; Cancel inserts nothing; OK inserts
    /// with what was ticked, as `structure` and `flexible`.
    #[test]
    fn insert_designs_panel_asks_how_a_picked_design_comes_in() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.clone();
        let plate = dir.join("plate.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        part.execute("file.save", &json!({"path": plate})).unwrap();
        // The unit: the plate twice, the second on a slider from the first.
        let mut design = solidcraft_engine_app::session();
        design.execute("component.insert_design", &json!({"path": plate})).unwrap();
        design.execute("component.insert_design", &json!({"path": plate, "reuse": true, "translate": [40, 0, 0]})).unwrap();
        let origin = |occurrence: &str| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
        design
            .execute("joint.create", &json!({"type": "slider", "name": "Slide", "flip": true, "a": origin("plate:1"), "b": origin("plate:2")}))
            .unwrap();
        design.execute("file.save", &json!({"path": dir.join("unit.solidcraft")})).unwrap();
        let panel = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| d.kind.clone()) {
            Some(crate::dialogs::Kind::InsertDesign(f)) => Some(f),
            _ => None,
        };
        let pick = |h: &mut crate::scenario::Harness| {
            h.step(&json!({"choose_file": "unit.solidcraft"})).unwrap();
            h.app.start("component.insert_design");
            h.frames(3);
        };
        let click = |h: &mut crate::scenario::Harness, handle: &str| {
            h.step(&json!({"click": {"handle": handle}})).unwrap();
            h.frames(2);
        };
        // Picked: the panel waits, both off, and nothing is read yet.
        pick(&mut h);
        let f = panel(&h).expect("the options panel");
        assert!(f.path.ends_with("unit.solidcraft") && !f.keep && !f.flexible, "{f:?}");
        assert!(!h.app.file_load.busy() && h.app.session.doc.links.is_empty());
        // Flexible is greyed until the components are kept.
        click(&mut h, "dialog:insert_design:flexible");
        assert!(!panel(&h).unwrap().flexible, "greyed while the design comes in as one component");
        // Cancel inserts nothing.
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(panel(&h).is_none() && h.app.session.doc.links.is_empty(), "nothing inserted");
        // Both ticked, OK: a linked subassembly whose occurrence is flexible.
        pick(&mut h);
        click(&mut h, "dialog:insert_design:keep");
        click(&mut h, "dialog:insert_design:flexible");
        let f = panel(&h).unwrap();
        assert!(f.keep && f.flexible, "{f:?}");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(panel(&h).is_none());
        let tree = h.app.session.doc.links.values().find_map(|link| link.tree.clone()).expect("the link keeps its design's components");
        assert!(!tree.components.is_empty() && !tree.flexible.is_empty(), "kept and flexible: {tree:?}");
        assert!(h.app.insert_design_keeps_components, "remembered for a paste");
        // OK with both off: one linked component, as the command makes it untold.
        pick(&mut h);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.links.values().filter(|link| link.tree.is_none()).count(), 1, "one component");
        assert!(!h.app.insert_design_keeps_components);
    }

    /// A linked design that has components (#5526): its menu switches it between rigid and
    /// flexible, and a component it gave opens the design it is changed in.
    #[test]
    fn a_linked_assemblys_menu_makes_it_flexible_and_rigid_again() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-link-mode-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (plate, unit) = (folder.join("plate.sc"), folder.join("unit.sc"));
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        part.execute("file.save", &json!({"path": plate})).unwrap();
        // The unit: the plate twice, the second on a slider from the first. An occurrence is
        // flexible by the joints it has from its linked design, so the unit needs one.
        let mut design = solidcraft_engine_app::session();
        design.execute("component.insert_design", &json!({"path": plate})).unwrap();
        design.execute("component.insert_design", &json!({"path": plate, "reuse": true, "translate": [40, 0, 0]})).unwrap();
        let origin = |occurrence: &str| json!({"occurrence": occurrence, "point": [0, 0, 0], "z": [0, 0, 1]});
        design
            .execute("joint.create", &json!({"type": "slider", "name": "Slide", "flip": true, "a": origin("plate:1"), "b": origin("plate:2")}))
            .unwrap();
        design.execute("file.save", &json!({"path": unit})).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        let linked = app.run("component.insert_design", json!({"path": unit, "structure": true})).unwrap()["component"].as_u64().unwrap();
        let own = app.run("component.insert_design", json!({"path": plate, "translate": [50, 0, 0]})).unwrap()["component"].as_u64().unwrap();
        let switch =
            |app: &SolveApp, id: u64| context_menu::entries(app, &Target::Component { id }).into_iter().find(|i| i.id == "component.link_mode");
        let flexible = |app: &SolveApp| app.session.doc.links.get(&linked).and_then(|link| link.tree.as_ref()).map(|tree| !tree.flexible.is_empty());
        // The unit keeps its plate as a component: rigid as it comes in, and it can be made flexible.
        let item = switch(&app, linked).unwrap();
        assert_eq!((item.label.as_str(), flexible(&app)), ("Make Flexible", Some(false)));
        assert!(item.enabled && item.icon == "chain", "the link icon, as the other link commands have: {:?}", item.icon);
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert_eq!(flexible(&app), Some(true));
        let item = switch(&app, linked).unwrap();
        assert_eq!(item.label, "Make Rigid");
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert_eq!(flexible(&app), Some(false));
        // Each occurrence has its own switch: a second one made flexible leaves the first rigid.
        let first = app.session.doc.occurrences.iter().find(|o| o.component == linked).map(|o| o.id).unwrap();
        let second = app.run("component.insert_design", json!({"path": unit, "reuse": true, "translate": [0, 80, 0]})).unwrap()["occurrence"]
            .as_u64()
            .unwrap();
        let on = |app: &SolveApp, occurrence: u64| {
            context_menu::entries(app, &Target::Occurrence { path: vec![occurrence] }).into_iter().find(|i| i.id == "component.link_mode").unwrap()
        };
        let item = on(&app, second);
        assert_eq!(item.params, Some(json!({"component": linked, "occurrence": second, "flexible": true})));
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        let flexible_now: Vec<u64> = app.session.doc.links[&linked].tree.as_ref().unwrap().flexible.keys().copied().collect();
        assert_eq!(flexible_now, [second]);
        assert_eq!((on(&app, first).label.as_str(), on(&app, second).label.as_str()), ("Make Flexible", "Make Rigid"));
        let item = on(&app, second);
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert_eq!(flexible(&app), Some(false));
        // A link that keeps no components is offered to keep them, whatever it holds: the menu
        // reads no file, so it does not know that this one's design is a part.
        assert_eq!(switch(&app, own).unwrap().label, "Keep Its Components");
        // The plate inside the unit is the unit's design's: its menu opens that design, and
        // it cannot be moved on its own.
        let kept = app.session.doc.components.iter().find(|c| app.session.doc.link_keeping_component(c.id) == Some(linked)).map(|c| c.id).unwrap();
        let items = context_menu::entries(&app, &Target::Component { id: kept });
        let open = items.iter().find(|i| i.id == "ui.openLinkedDesign").unwrap();
        assert_eq!(open.params, Some(json!({"component": linked})));
        assert!(items.iter().all(|i| i.id != "ui.editInPlace" && i.id != "component.link_mode"));
        // The plate has a file of its own, which the unit links: a second row opens that one,
        // also in the menus of the plate's body, its face and its edge in the 3D view (#26482, #33740).
        let own_file = |app: &SolveApp, target: Target| context_menu::entries(app, &target).into_iter().find(|i| i.id == "ui.openComponentDesign");
        let row = own_file(&app, Target::Component { id: kept }).unwrap();
        assert_eq!((row.label.as_str(), &row.params), ("Open This Component's Design", &Some(json!({"component": kept}))));
        assert!(own_file(&app, Target::Component { id: linked }).is_none(), "Open Linked Design opens that one");
        let world = app.session.world_state().unwrap();
        let body = world.bodies.iter().find(|b| app.session.doc.model_body_component(b) == kept).map(|b| b.name.clone()).unwrap();
        let in_view = [
            solidcraft_engine::Sel::Body { name: body.clone() },
            solidcraft_engine::Sel::Face { body: body.clone(), index: 0, point: Default::default() },
            solidcraft_engine::Sel::Edge { body: body.clone(), index: 0, point: Default::default() },
        ];
        // The rows inside the submenu `label` of a menu as it is shown.
        let inside = |app: &SolveApp, target: &Target, label: &str| -> Vec<String> {
            let menu = context_menu::shown(app, target);
            menu.into_iter().find(|i| i.label == label).map(|i| i.children.into_iter().map(|row| row.id).collect()).unwrap_or_default()
        };
        let both = ["ui.openLinkedDesign", "ui.openComponentDesign"];
        for picked in in_view {
            app.session.selection = vec![picked.clone()];
            assert_eq!(own_file(&app, Target::Viewport).map(|i| i.params), Some(row.params.clone()), "{picked:?}");
            let modify = inside(&app, &Target::Viewport, "Modify");
            assert!(both.iter().all(|id| modify.iter().any(|row| row == id)), "{picked:?}: {modify:?}");
        }
        // A placement picked in the 3D view has the two alone in its Modify submenu.
        let path = app.session.doc.first_path(kept);
        app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path }];
        assert_eq!(inside(&app, &Target::Viewport, "Modify"), both);
        app.session.selection.clear();
        // The component's own menu keeps Open Linked Design in the list, the other in Component.
        let menu = context_menu::shown(&app, &Target::Component { id: kept });
        assert!(menu.iter().any(|i| i.id == both[0]) && menu.iter().all(|i| i.id != both[1]));
        assert!(inside(&app, &Target::Component { id: kept }, "Component").iter().any(|row| row == both[1]));
        assert!(!items.iter().find(|i| i.id == "ui.moveOccurrence").unwrap().enabled, "held where the unit's design has it");
        // A link that keeps the design in one component offers to keep its components.
        app.run("component.link_mode", json!({"component": linked, "structure": false})).unwrap();
        assert_eq!(switch(&app, linked).unwrap().label, "Keep Its Components");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Keep Its Components is offered on every link that keeps none: what a link holds does not
    /// say whether its design has components. An assembly of one part, one body in all, takes
    /// the offer and keeps its part. A part is told that its design has none, and its link then
    /// keeps what the design has, so the offer is not made again.
    #[test]
    fn keep_its_components_is_offered_whatever_the_link_holds() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-keep-components-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (plate, unit) = (folder.join("plate.sc"), folder.join("unit.sc"));
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        part.execute("file.save", &json!({"path": plate})).unwrap();
        // The unit: an assembly of the one plate.
        let mut design = solidcraft_engine_app::session();
        design.execute("component.insert_design", &json!({"path": plate})).unwrap();
        design.execute("file.save", &json!({"path": unit})).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        let linked = app.run("component.insert_design", json!({"path": unit})).unwrap()["component"].as_u64().unwrap();
        let own = app.run("component.insert_design", json!({"path": plate, "translate": [50, 0, 0]})).unwrap()["component"].as_u64().unwrap();
        let switch =
            |app: &SolveApp, id: u64| context_menu::entries(app, &Target::Component { id }).into_iter().find(|i| i.id == "component.link_mode");
        let kept = |app: &SolveApp, id: u64| app.session.doc.links.get(&id).and_then(|link| link.tree.as_ref()).map(|tree| tree.components.len());
        // Each link holds one body and keeps no components.
        assert_eq!((kept(&app, linked), kept(&app, own)), (None, None));
        // The unit has a component to keep.
        let item = switch(&app, linked).unwrap();
        assert_eq!(item.label, "Keep Its Components");
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert_eq!(kept(&app, linked), Some(1));
        // The plate has none: the status line says so.
        let item = switch(&app, own).unwrap();
        assert_eq!(item.label, "Keep Its Components");
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert!(app.status.as_ref().is_some_and(|(s, _, _)| s.contains("no components of its own")), "{:?}", app.status);
        assert_eq!(kept(&app, own), Some(0));
        assert!(switch(&app, own).is_none(), "asked once: the link keeps what its design has from now on");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn relink_menu_uses_the_selected_link_from_components_and_occurrences() {
        let (mut app, component, occurrence, folder, moved) = fixture("menu");
        let second = app.run("occurrence.copy", json!({"occurrence": occurrence, "translate": [90,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        let occurrences = app.session.doc.occurrences.clone();
        let item = menu(&app, Target::Component { id: component }).unwrap();
        assert!(item.label.contains("All Instances"));
        assert_eq!(menu(&app, Target::Occurrence { path: vec![second] }).unwrap().params, Some(json!({"component": component})));
        assert!(menu(&app, Target::Component { id: 0 }).is_none());
        answer(&mut app, Some(moved.to_string_lossy().into_owned()));
        let before = app.session.doc.clone();
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert!(app.file_picker_busy());
        assert!(Arc::ptr_eq(&before, &app.session.doc), "choosing is not an edit");
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(!app.file_picker_busy());
        assert!(app.session.doc.links[&component].path.ends_with("moved.solidcraft"));
        assert_eq!(app.session.doc.occurrences, occurrences);
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("all instances") && !error));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), serde_json::to_value(&*before).unwrap());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #12227: a placement's menu relinks that placement alone when the component has others.
    #[test]
    fn relink_menu_relinks_one_placement_of_several() {
        let (mut app, component, occurrence, folder, moved) = fixture("one");
        let rows = |app: &SolveApp, target: &Target| -> Vec<String> { context_menu::entries(app, target).into_iter().map(|i| i.id).collect() };
        assert!(
            !rows(&app, &Target::Occurrence { path: vec![occurrence] }).contains(&"ui.relinkPlacement".to_string()),
            "one placement: only the row for all"
        );
        let second = app.run("occurrence.copy", json!({"occurrence": occurrence, "translate": [90,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        assert!(!rows(&app, &Target::Component { id: component }).contains(&"ui.relinkPlacement".to_string()), "no placement to relink");
        let target = Target::Occurrence { path: vec![second] };
        let ids = rows(&app, &target);
        let at = ids.iter().position(|id| id == "ui.relinkPlacement").expect("a row for this placement");
        assert_eq!(ids[at + 1], "ui.relinkSource", "right above the row for all instances");
        let item = context_menu::entries(&app, &target).into_iter().find(|i| i.id == "ui.relinkPlacement").unwrap();
        assert_eq!(item.params, Some(json!({"component": component, "occurrence": second})));
        answer(&mut app, Some(moved.to_string_lossy().into_owned()));
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        let shows = |app: &SolveApp, o: u64| app.session.doc.occurrences.iter().find(|x| x.id == o).unwrap().component;
        assert_eq!(shows(&app, occurrence), component);
        assert_ne!(shows(&app, second), component);
        assert!(app.session.doc.links[&shows(&app, second)].path.ends_with("moved.solidcraft"));
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("this instance") && !error), "{:?}", app.status);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn change_configuration_keeps_the_other_placement_and_survives_reopening() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        let file = h.dir.join("family.sc");
        let mut source = Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "L", "expression": "25 mm"})),
            ("solid.box", json!({"length": "L", "width": 10, "height": 10})),
            ("config.configure", json!({"params": ["L"]})),
            ("config.row", json!({"name": "Default", "rename": "Short"})),
            ("config.row", json!({"name": "Long", "values": {"L": "30 mm"}})),
            ("config.activate", json!({"row": "Short"})),
            ("file.save", json!({"path": file})),
        ] {
            source.execute(command, &params).unwrap();
        }
        let short = source.doc.configs.active_row().unwrap().id;
        let long = source.doc.configs.rows.iter().find(|row| row.name == "Long").unwrap().id;
        let inserted = h.app.run("component.insert_design", json!({"path": file, "configuration": short})).unwrap();
        let component = inserted["component"].as_u64().unwrap();
        let first = inserted["occurrence"].as_u64().unwrap();
        let second = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        let target = Target::Occurrence { path: vec![second] };
        let item = context_menu::entries(&h.app, &target).into_iter().find(|i| i.id == "ui.changeConfiguration").unwrap();
        assert_eq!(item.params, Some(json!({"component": component, "occurrence": second})));
        assert!(!context_menu::entries(&h.app, &Target::Component { id: component }).iter().any(|i| i.id == "ui.changeConfiguration"));
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();

        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.settle();
        let ask = h.app.insert_design_options.as_ref().expect("the linked source has saved configurations");
        assert_eq!(ask.rows.rows[ask.selected - 1].id, short);
        let state = h.call("ui.inspect", json!({}));
        assert!(state["result"]["windows"].as_array().unwrap().iter().any(|window| window == "component.relink"));
        h.step(&json!({"click": {"handle": "insert_design:cancel"}})).unwrap();
        assert!(h.app.insert_design_options.is_none());
        assert!(Arc::ptr_eq(&h.app.session.doc, &before));
        assert_eq!(h.app.session.undo.len(), undo);

        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Occurrence { path: vec![first] }]})).unwrap();
        let selection = h.app.session.selection.clone();
        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.settle();
        h.step(&json!({"click": {"handle": "insert_design:configuration"}})).unwrap();
        h.step(&json!({"widget": "Long"})).unwrap();
        h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.selection, selection);
        assert_eq!(h.app.session.undo.len(), undo + 1);

        let assert_configurations = |s: &mut Session| {
            for (occurrence, configuration, expected_volume) in [(first, short, 2500.0), (second, long, 3000.0)] {
                let placed = s.doc.occurrences.iter().find(|placed| placed.id == occurrence).unwrap();
                assert_eq!(s.doc.links[&placed.component].configuration, Some(configuration));
                let measured = s.execute("occurrence.properties", &json!({"occurrence": occurrence})).unwrap();
                assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected_volume).abs() < 1e-6, "{measured}");
            }
        };
        assert_configurations(&mut h.app.session);
        let assembly = h.dir.join("assembly.sc");
        h.app.run("file.save", json!({"path": assembly})).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": assembly})).unwrap();
        assert_configurations(&mut reopened);
    }

    #[test]
    fn relink_picker_cancel_bad_file_and_changed_document_keep_the_link() {
        let (mut app, component, _, folder, moved) = fixture("cancel");
        let before = serde_json::to_value(&*app.session.doc).unwrap();
        let undo = app.session.undo.len();
        answer(&mut app, None);
        start(&mut app, component, None);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), before);
        assert_eq!(app.session.undo.len(), undo);
        answer(&mut app, Some(folder.join("missing.solidcraft").to_string_lossy().into_owned()));
        start(&mut app, component, None);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), before);
        assert_eq!(app.session.undo.len(), undo);
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| *error));
        answer(&mut app, Some(moved.to_string_lossy().into_owned()));
        start(&mut app, component, None);
        // The ordinary UI blocks edits while picking. Simulate a host replacing/editing the
        // session directly to exercise the continuation's independent stale-target guard.
        app.session.execute("component.rename", &json!({"component": component, "name": "Changed"})).unwrap();
        let changed = serde_json::to_value(&*app.session.doc).unwrap();
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), changed);
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("assembly changed") && *error));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn relink_start_requires_one_linked_selection_and_opens_its_picker() {
        let (mut app, component, occurrence, folder, moved) = fixture("start");
        answer(&mut app, Some(moved.to_string_lossy().into_owned()));
        app.start("component.relink");
        assert!(!app.file_picker_busy());
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("Select one linked") && *error));
        app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: vec![occurrence] }];
        app.start("component.relink");
        assert!(app.file_picker_busy());
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(app.session.doc.links[&component].path.ends_with("moved.solidcraft"));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn relink_picks_a_plain_json_design_as_insert_design_does() {
        let (mut app, component, _, folder, _) = fixture("json");
        let plain = folder.join("plain.json");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 45})).unwrap();
        part.execute("file.save", &json!({"path": plain})).unwrap();
        answer(&mut app, Some(plain.to_string_lossy().into_owned()));
        start(&mut app, component, None);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(app.session.doc.links[&component].path.ends_with("plain.json"));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn extract_menu_asks_where_to_save_and_links_the_component_there() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-extract-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let made = app.run("component.create", json!({"name": "Bracket", "grounded": false})).unwrap();
        let (component, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let find =
            |app: &SolveApp, id: u64| context_menu::entries(app, &Target::Component { id }).into_iter().find(|i| i.id == "ui.extractComponent");
        assert!(find(&app, 0).is_none());
        assert!(find(&app, component).is_some_and(|i| i.enabled && i.tip.is_none()));
        // Shown but off while the component can't go, saying why (#18623): here, moved without
        // Capture Position
        app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [5, 0, 0], "capture": false})).unwrap();
        let off = find(&app, component).unwrap();
        assert!(!off.enabled);
        assert_eq!(off.tip.as_deref(), Some("Capture or revert the moved components first"));
        context_menu::run_item(&mut app, &off, egui::Pos2::ZERO);
        assert!(!app.file_picker_busy(), "a disabled entry asks for no file");
        app.run("component.revert_position", json!({})).unwrap();
        // In Relink Source's place in the Component flyout, right below New Component
        let rows = context_menu::items(&app, &Target::Component { id: component });
        let ids: Vec<&str> = rows.iter().find(|i| i.label == "Component").unwrap().children.iter().map(|i| i.id.as_str()).collect();
        let create = ids.iter().position(|i| *i == "component.create").unwrap();
        assert_eq!(ids.get(create + 1), Some(&"ui.extractComponent"));
        let item = find(&app, component).unwrap();
        let chosen = folder.join("bracket").to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert_eq!((name, extensions), ("Bracket.sc", &["sc"][..]));
            let result = Some(chosen.clone());
            Box::pin(async move { result })
        }));
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        assert!(app.file_picker_busy());
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(folder.join("bracket.sc").is_file());
        assert!(app.session.doc.links[&component].path.ends_with("bracket.sc"));
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("its own design") && !error));
        assert!(find(&app, component).is_none(), "a linked component is not extracted again");
        assert!(menu(&app, Target::Component { id: component }).is_some());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #37056: A is a 40 x 40 x 10 box from z = 30, and B is extruded from a 10 x 10 rectangle
    /// on XY up to A's underside, so B reads A's history. Extract to File on A is off, saying
    /// what the command says, once the check beside the window has answered. With B a box of a
    /// given height instead, it stays on.
    #[test]
    fn extract_menu_is_off_when_a_later_feature_depends_on_the_component() {
        for (extent, why) in [(json!({"to": [0, 0, 30]}), Some("Extrude2 depends on the history of A")), (json!({"distance": 30}), None)] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            let a = app.run("component.create", json!({"name": "A"})).unwrap()["component"].as_u64().unwrap();
            app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            app.run("sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            app.run("solid.extrude", json!({"distance": 10, "start_offset": 30, "operation": "new"})).unwrap();
            app.run("component.activate", json!({"component": 0})).unwrap();
            app.run("component.create", json!({"name": "B"})).unwrap();
            app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            app.run("sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            let mut extrude = extent;
            extrude["operation"] = json!("new");
            app.run("solid.extrude", extrude).unwrap();
            let before = app.session.revision;
            let target = Target::Component { id: a };
            let find = |app: &SolveApp| context_menu::entries(app, &target).into_iter().find(|i| i.id == "ui.extractComponent").unwrap();
            // Building the entry runs no full check: it is on until the menu's own has answered.
            assert!(find(&app).enabled);
            app.menu.target = target.clone();
            app.viewport.context_menu = Some(egui::Pos2::ZERO);
            let ctx = egui::Context::default();
            context_menu::refresh_extract_trial(&mut app, &ctx);
            while app.menu.extract_trial.busy() {
                std::thread::yield_now();
                context_menu::refresh_extract_trial(&mut app, &ctx);
            }
            let item = find(&app);
            assert_eq!(item.enabled, why.is_none());
            assert_eq!(item.tip.as_deref(), why);
            // Asking changes nothing.
            assert_eq!(app.session.revision, before);
            assert!(!app.session.doc.links.contains_key(&a));
        }
    }

    #[test]
    fn extract_offers_to_link_identical_copies() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-extract-copies-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let made = app.run("component.create", json!({"name": "Bracket"})).unwrap();
        let (component, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        app.run("component.activate", json!({"component": 0})).unwrap();
        let copy = app.run("component.paste_new", json!({"component": component, "occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
        let (copy, copy_occurrence) = (copy["component"].as_u64().unwrap(), copy["occurrence"].as_u64().unwrap());
        let chosen = folder.join("bracket.solidcraft").to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |_, _| {
            let result = Some(chosen.clone());
            Box::pin(async move { result })
        }));
        extract(&mut app, component);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(app.session.doc.links.contains_key(&component));
        assert_eq!(app.menu.link_copies.as_ref().map(|c| c.copies.iter().map(|(id, _)| *id).collect::<Vec<_>>()), Some(vec![copy]));
        // Keep leaves the copy alone; Link makes its placement one of the linked component's
        let mut kept = app.menu.link_copies.clone();
        assert!(link_copies(&mut app, false));
        assert!(app.session.doc.components.iter().any(|c| c.id == copy));
        app.menu.link_copies = kept.take();
        assert!(link_copies(&mut app, true));
        assert!(app.session.doc.components.iter().all(|c| c.id != copy));
        assert_eq!(app.session.doc.occurrences.iter().find(|o| o.id == copy_occurrence).map(|o| o.component), Some(component));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #30404: a component with a component inside it can also be extracted with that one kept in
    /// this design. One without components has no such entry.
    #[test]
    fn extract_menu_offers_to_keep_the_components_of_a_component_that_has_some() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-extract-keep-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let outer = app.run("component.create", json!({"name": "Bracket"})).unwrap()["component"].as_u64().unwrap();
        app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let find =
            |app: &SolveApp, id: u64| context_menu::entries(app, &Target::Component { id }).into_iter().find(|i| i.id == "ui.extractComponentKeep");
        assert!(find(&app, outer).is_none(), "no components inside it");
        let inner = app.run("component.create", json!({"name": "Pin", "parent": outer})).unwrap()["component"].as_u64().unwrap();
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        app.run("component.activate", json!({"component": 0})).unwrap();
        assert!(find(&app, inner).is_none());
        let item = find(&app, outer).unwrap();
        assert!(item.enabled, "{:?}", item.tip);
        let chosen = folder.join("bracket.sc").to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |_, _| {
            let result = Some(chosen.clone());
            Box::pin(async move { result })
        }));
        context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(app.session.doc.links[&outer].tree.as_ref().is_some_and(|tree| tree.components.len() == 1));
        assert!(app.session.doc.components.iter().any(|c| c.name == "Pin" && app.session.doc.component_within(c.id, outer)));
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("its own design") && !error), "{:?}", app.status);
        assert!(find(&app, outer).is_none(), "linked already");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn changed_linked_designs_update_the_assembly_when_its_tab_returns() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-changed-link-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("plate.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        part.execute("file.save", &json!({"path": file})).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": file})).unwrap();
        let volume = |app: &SolveApp| {
            crate::open_meshing::session_world(&app.session)
                .bodies
                .iter()
                .map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume)
                .sum::<f64>()
        };
        let ctx = egui::Context::default();
        let settle = |app: &mut SolveApp| {
            let began = std::time::Instant::now();
            while !app.file_load.idle() {
                assert!(began.elapsed() < std::time::Duration::from_secs(120), "Update Links went on");
                crate::file_load::tick(app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        let saved_box = |app: &mut SolveApp| {
            crate::documents::switch(app, 1);
            app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
            app.run("file.save", json!({})).unwrap();
            crate::documents::switch(app, 0);
        };
        assert!((volume(&app) - 6000.0).abs() < 1e-6);
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": file})).unwrap();
        crate::documents::open_tab(&mut app, opened).unwrap();
        assert_eq!(app.docs.active, 1);
        // Back without saving: nothing to take up
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle());
        assert!((volume(&app) - 6000.0).abs() < 1e-6);
        // Changed and saved there: coming back updates the link, off the window thread
        saved_box(&mut app);
        assert!(app.file_load.busy(), "the update runs as Update Links does");
        settle(&mut app);
        assert!((volume(&app) - 7000.0).abs() < 1e-6, "{}", volume(&app));
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Update Links done"));
        // Changed outside the app (another window, a checkout) while the tab was away: the same.
        // The part's own tab now refuses to save over that change, so it stays out of the rest
        let saved_elsewhere = |app: &mut SolveApp| {
            crate::documents::switch(app, 1);
            let mut elsewhere = solidcraft_engine_app::session();
            elsewhere.execute("doc.open", &json!({"path": file})).unwrap();
            elsewhere.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
            elsewhere.execute("file.save", &json!({})).unwrap();
            crate::documents::switch(app, 0);
        };
        saved_elsewhere(&mut app);
        settle(&mut app);
        assert!((volume(&app) - 8000.0).abs() < 1e-6, "{}", volume(&app));
        // Turned off, the link waits for Update Links as before
        app.preferences.update_changed_links = false;
        saved_elsewhere(&mut app);
        assert!(app.file_load.idle());
        assert!((volume(&app) - 8000.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// An assembly saved in `folder` linking a 10x20x30 plate and a 10 mm cube, with a blank
    /// second tab to step away to; the helpers save a part, settle the background work and
    /// measure the assembly.
    fn two_links(name: &str) -> (SolveApp, std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-two-links-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (plate, cube) = (folder.join("plate.solidcraft"), folder.join("cube.solidcraft"));
        save_part(&plate, [10.0, 20.0, 30.0], false);
        save_part(&cube, [10.0, 10.0, 10.0], false);
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": plate})).unwrap();
        app.run("component.insert_design", json!({"path": cube, "translate": [100, 0, 0]})).unwrap();
        app.run("file.save", json!({"path": folder.join("case.solidcraft")})).unwrap();
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 0);
        (app, folder, plate, cube)
    }

    /// A box design at `path`; `extra` adds a 5x5x10 box on top (250 mm³).
    fn save_part(path: &std::path::Path, size: [f64; 3], extra: bool) {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2]})).unwrap();
        if extra {
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 10, "corner": [0, 0, size[2]], "operation": "join"})).unwrap();
        }
        s.execute("file.save", &json!({"path": path, "overwrite": true})).unwrap();
    }

    fn settle(app: &mut SolveApp) {
        let ctx = egui::Context::default();
        let began = std::time::Instant::now();
        while !app.file_load.idle() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "Update Links went on");
            crate::file_load::tick(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn volume(app: &SolveApp) -> f64 {
        crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).sum()
    }

    /// Away to the blank tab and back to the assembly.
    fn come_back(app: &mut SolveApp) {
        crate::documents::switch(app, 1);
        crate::documents::switch(app, 0);
        settle(app);
    }

    #[test]
    fn a_link_that_cannot_be_read_holds_up_no_other_and_is_read_again_next_time() {
        let (mut app, folder, plate, cube) = two_links("unreadable");
        assert!((volume(&app) - 7000.0).abs() < 1e-6);
        std::fs::write(&plate, b"not a design").unwrap();
        save_part(&cube, [10.0, 10.0, 10.0], true);
        come_back(&mut app);
        assert!((volume(&app) - 7250.0).abs() < 1e-6, "the cube is read, the plate keeps its bodies: {}", volume(&app));
        // Readable again (and changed): the next return takes it up
        save_part(&plate, [10.0, 20.0, 30.0], true);
        come_back(&mut app);
        assert!((volume(&app) - 7500.0).abs() < 1e-6, "{}", volume(&app));
        // Nothing changed since: nothing is read
        crate::documents::switch(&mut app, 1);
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #9743: the links that changed while the tab was away come back as one undo step.
    #[test]
    fn links_to_a_changed_design_come_back_together_and_one_undo_takes_them_back() {
        let (mut app, folder, plate, cube) = two_links("one-step");
        app.run("component.insert_design", json!({"path": plate, "translate": [0, 100, 0]})).unwrap();
        app.run("file.save", json!({})).unwrap();
        assert!((volume(&app) - 13000.0).abs() < 1e-6, "{}", volume(&app));
        crate::documents::switch(&mut app, 1);
        save_part(&plate, [10.0, 20.0, 30.0], true);
        save_part(&cube, [10.0, 10.0, 10.0], true);
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 13750.0).abs() < 1e-6, "{}", volume(&app));
        assert_eq!(app.run("edit.undo", json!({})).unwrap()["undone"], "Update Links");
        assert!((volume(&app) - 13000.0).abs() < 1e-6, "every copy of the part goes back together: {}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_change_made_while_the_assembly_is_shown_is_read_when_it_next_comes_back() {
        let (mut app, folder, plate, _) = two_links("shown");
        // Changed elsewhere while the assembly is the tab in front
        save_part(&plate, [10.0, 20.0, 30.0], true);
        come_back(&mut app);
        assert!((volume(&app) - 7250.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn closing_tabs_together_reads_nothing_on_the_way() {
        let (mut app, folder, plate, _) = two_links("batch");
        crate::documents::switch(&mut app, 1);
        save_part(&plate, [10.0, 20.0, 30.0], true);
        // Close All from the blank tab: the assembly is shown on the way, and closed
        crate::documents::close_many(&mut app, vec![0, 1]);
        assert!(app.file_load.idle(), "no Update Links for a tab that is closing");
        assert_eq!(app.docs.count(), 1);
        assert!(app.status.as_ref().is_none_or(|(_, _, error)| !error), "{:?}", app.status);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn saving_a_tab_from_its_save_changes_prompt_is_not_held_up_by_its_links() {
        let (mut app, folder, plate, _) = two_links("prompt");
        app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 300, 0], "operation": "new"})).unwrap();
        crate::documents::switch(&mut app, 1);
        save_part(&plate, [10.0, 20.0, 30.0], true);
        // Closing the unsaved assembly from the other tab asks; Save shows it, saves and closes it
        crate::documents::close(&mut app, 0, false);
        assert_eq!(app.docs.closing, Some(0));
        crate::documents::answer_prompt(&mut app, crate::documents::Answer::Save);
        assert!(app.file_load.idle(), "no link read before the save");
        crate::save_job::tick(&mut app, true);
        crate::documents::saved_for_close(&mut app);
        assert_eq!(app.docs.count(), 1, "saved and closed: {:?}", app.status);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_design_opened_in_place_of_the_blank_one_reads_what_changes_while_it_is_shown() {
        let (app, folder, plate, _) = two_links("adopted");
        drop(app);
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": folder.join("case.solidcraft")})).unwrap();
        crate::documents::adopt(&mut app, opened);
        assert_eq!(app.docs.count(), 1);
        save_part(&plate, [10.0, 20.0, 30.0], true);
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 7250.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #9739: a linked design changed while the assembly was closed is read when the assembly
    /// opens, in place of the blank design or in a tab of its own. Nothing changed, nothing is.
    #[test]
    fn a_design_changed_while_the_assembly_was_closed_is_read_when_it_opens() {
        let (app, folder, plate, _) = two_links("closed");
        drop(app);
        let case = folder.join("case.solidcraft");
        let open = |in_tab: bool| {
            let mut app = SolveApp::new(Session::default(), Default::default());
            if in_tab {
                app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
            }
            let mut opened = solidcraft_engine_app::session();
            opened.execute("doc.open", &json!({"path": case})).unwrap();
            crate::documents::adopt(&mut app, opened);
            assert_eq!(app.docs.count(), if in_tab { 2 } else { 1 });
            app
        };
        let app = open(false);
        assert!(app.file_load.idle(), "nothing changed: nothing to read");
        assert!((volume(&app) - 7000.0).abs() < 1e-6, "{}", volume(&app));
        save_part(&plate, [10.0, 20.0, 30.0], true);
        for in_tab in [false, true] {
            let mut app = open(in_tab);
            settle(&mut app);
            assert!((volume(&app) - 7250.0).abs() < 1e-6, "in a tab of its own: {in_tab}: {}", volume(&app));
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A design met for the first time reads unasked only the changed links inside its own folder:
    /// one that reaches out of it (`..`, an absolute path elsewhere) stays out of date for Update
    /// Links, so a received design can't copy another of the user's designs into itself.
    #[test]
    fn opening_a_design_reads_unasked_only_links_inside_its_folder() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("received")).unwrap();
        let outside = folder.join("housing.solidcraft");
        save_part(&outside, [10.0, 20.0, 30.0], false);
        let case = folder.join("received").join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": outside})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        drop(app);
        save_part(&outside, [10.0, 20.0, 30.0], true);
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": case})).unwrap();
        crate::documents::adopt(&mut app, opened);
        assert!(app.file_load.idle(), "a link out of the design's folder is not read unasked");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "{}", volume(&app));
        let links = app.session.execute("component.links", &json!({})).unwrap();
        assert_eq!(links["links"][0]["changed"], true, "it stays marked out of date");
        let base = folder.join("received").join("case.solidcraft").to_string_lossy().into_owned();
        assert!(inside_design_folder(Some(&base), "part.sc") && inside_design_folder(Some(&base), "sub/../parts/a.sc"));
        assert!(!inside_design_folder(Some(&base), "../housing.solidcraft") && !inside_design_folder(Some(&base), "parts/../../x.sc"));
        assert!(!inside_design_folder(Some(&base), &outside.to_string_lossy()) && !inside_design_folder(None, "part.sc"));
        // A design opened through a symlinked folder: its links, kept with symlinks resolved, are
        // still inside; one out of the real folder is still out.
        #[cfg(unix)]
        {
            let alias = folder.join("alias");
            std::os::unix::fs::symlink(folder.join("received"), &alias).unwrap();
            let through = alias.join("case.solidcraft").to_string_lossy().into_owned();
            let real = folder.join("received").canonicalize().unwrap();
            assert!(inside_design_folder(Some(&through), &real.join("part.sc").to_string_lossy()));
            assert!(!inside_design_folder(Some(&through), &real.join("../housing.solidcraft").to_string_lossy()));
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Relative links are judged by the file the reader opens for them, as `component.links`
    /// reports it: these two are outside the design's folder, so neither is read as it opens.
    #[cfg(unix)]
    #[test]
    fn resolves_like_the_reader_for_relative_links() {
        let top = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-reader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let real = top.join("a").join("r");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        std::fs::create_dir_all(top.join("a").join("view")).unwrap();
        let up = top.join("x.solidcraft");
        let beside = top.join("a").join("view").join("x.solidcraft");
        save_part(&up, [10.0, 20.0, 30.0], false);
        save_part(&beside, [10.0, 20.0, 30.0], false);
        let case = real.join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": up})).unwrap();
        app.run("component.insert_design", json!({"path": beside})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        drop(app);
        // How the design keeps the links.
        let (saved, _) = solidcraft_engine::io::read_design_file(&case.to_string_lossy(), None::<fn(solidcraft_engine::io::DesignPreview)>).unwrap();
        let mut kept: Vec<&str> = saved.links.values().map(|l| l.path.as_str()).collect();
        kept.sort_unstable();
        assert_eq!(kept, ["../../x.solidcraft", "../view/x.solidcraft"], "how the design keeps the links");
        save_part(&up, [10.0, 20.0, 30.0], true);
        save_part(&beside, [10.0, 20.0, 30.0], true);
        let view = real.join("sub").join("view");
        std::os::unix::fs::symlink(&real, &view).unwrap();
        let through = view.join("case.solidcraft");
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": through})).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        crate::documents::adopt(&mut app, opened);
        assert!(app.file_load.idle(), "neither link is read as the design opens");
        assert!((volume(&app) - 12000.0).abs() < 1e-6, "{}", volume(&app));
        let links = app.session.execute("component.links", &json!({})).unwrap();
        let files: Vec<std::path::PathBuf> =
            links["links"].as_array().unwrap().iter().map(|l| std::path::PathBuf::from(l["file"].as_str().unwrap())).collect();
        let (up, beside) = (up.canonicalize().unwrap(), beside.canonicalize().unwrap());
        assert!(files.contains(&up) && files.contains(&beside), "the reader opens the files outside the folder: {files:?}");
        assert!(links["links"].as_array().unwrap().iter().all(|l| l["changed"] == true), "both stay out of date: {links}");
        let design = through.to_string_lossy().into_owned();
        assert!(app.session.doc.links.values().all(|l| !inside_design_folder(Some(&design), &l.path)), "{:?}", app.session.doc.links);
        let _ = std::fs::remove_dir_all(top);
    }

    /// A received design in `<root>/received` linking `<root>/parts/housing.solidcraft`, whose file
    /// changed after the design last read it (6000 mm³ when read, 6250 now).
    fn outside_link(name: &str) -> (std::path::PathBuf, std::path::PathBuf, String) {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-link-folders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::create_dir_all(root.join("parts")).unwrap();
        let housing = root.join("parts").join("housing.solidcraft");
        save_part(&housing, [10.0, 20.0, 30.0], false);
        let case = root.join("received").join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": housing})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        drop(app);
        save_part(&housing, [10.0, 20.0, 30.0], true);
        let folder = engine_folder(&root.join("parts"));
        (root, case, folder)
    }

    /// `dir` as the engine names it in a question: symlinks in it resolved, without the `\\?\`
    /// that `canonicalize` adds on Windows.
    fn engine_folder(dir: &std::path::Path) -> String {
        solidcraft_engine::agent_setup::plain_path(&dir.canonicalize().unwrap())
    }

    /// Open `case` as File › Open does, or (`program`) as a control-channel caller does.
    fn open(app: &mut SolveApp, case: &std::path::Path, program: bool) {
        let mut request = crate::file_load::Request::new(&case.to_string_lossy(), crate::file_load::Kind::Open);
        if program {
            request.reply = Some(std::sync::mpsc::channel().0);
        }
        crate::file_load::begin_request(app, request).unwrap();
        settle(app);
    }

    fn out_of_date(app: &mut SolveApp) -> bool {
        app.session.execute("component.links", &json!({})).unwrap()["links"][0]["changed"] == true
    }

    /// Opening a design whose changed link is in another folder asks once, naming the folder, and
    /// reads nothing meanwhile; Load reads it and remembers the folder in the user's preferences.
    #[test]
    fn a_link_in_another_folder_asks_once_and_load_reads_it_and_remembers_the_folder() {
        let (root, case, folder) = outside_link("load");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        let prompt = app.link_folders_prompt.first().cloned().expect("asked");
        assert_eq!(prompt.folders, std::slice::from_ref(&folder));
        assert_eq!(prompt.session, app.session.uid);
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        assert!(out_of_date(&mut app));
        // Coming back to the tab doesn't ask again.
        app.link_folders_prompt.clear();
        update_changed(&mut app);
        assert!(app.link_folders_prompt.is_empty(), "asked once");
        app.link_folders_prompt = vec![prompt];
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!(app.link_folders_prompt.is_empty());
        assert!((volume(&app) - 6250.0).abs() < 1e-6, "Load reads the link: {}", volume(&app));
        assert!(!out_of_date(&mut app));
        assert_eq!(app.preferences.linked_file_folders, [folder]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A design saved without the bodies of its linked designs (`file.save`'s
    /// `linked_bodies: false`) reads none from another folder unasked as it opens: the link has
    /// no bodies until Load reads its file, which is the same question a changed file asks.
    #[test]
    fn a_design_saved_without_linked_bodies_asks_before_it_reads_a_link_in_another_folder() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-link-folders-left-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::create_dir_all(root.join("parts")).unwrap();
        let housing = root.join("parts").join("housing.solidcraft");
        save_part(&housing, [10.0, 20.0, 30.0], false);
        let case = root.join("received").join("case.solidcraft");
        let mut saved = SolveApp::new(Session::default(), Default::default());
        saved.run("component.insert_design", json!({"path": housing})).unwrap();
        saved.run("file.save", json!({"path": case, "linked_bodies": false})).unwrap();
        drop(saved);
        let folder = engine_folder(&root.join("parts"));

        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        let prompt = app.link_folders_prompt.first().cloned().expect("asked");
        assert_eq!(prompt.folders, std::slice::from_ref(&folder));
        assert!(volume(&app).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        assert!(out_of_date(&mut app));
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "Load reads the link: {}", volume(&app));
        assert!(!out_of_date(&mut app));
        assert_eq!(app.preferences.linked_file_folders, [folder]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Recovering a design saved without linked bodies asks as opening it does: a link in
    /// another folder that the autosaved copy has no bodies of is not read until Load.
    #[test]
    fn recovering_a_design_saved_without_linked_bodies_asks_before_it_reads_a_link_in_another_folder() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-link-folders-left-out-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::create_dir_all(root.join("parts")).unwrap();
        let housing = root.join("parts").join("housing.solidcraft");
        save_part(&housing, [10.0, 20.0, 30.0], false);
        let case = root.join("received").join("case.solidcraft");
        let mut saved = solidcraft_engine_app::session();
        saved.execute("component.insert_design", &json!({"path": housing})).unwrap();
        saved.execute("file.save", &json!({"path": case, "linked_bodies": false})).unwrap();
        // The design as the app had it when it stopped: the link not read yet, and a change.
        let mut stopped = solidcraft_engine_app::session();
        stopped.execute("doc.open", &json!({"path": case, "linked_bodies": "folder"})).unwrap();
        stopped.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]})).unwrap();
        let recovery = root.join("recovery");
        let mut autosaver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
        assert!(autosaver.save(&stopped).unwrap());
        drop(autosaver);
        let entry = solidcraft_engine::recovery::orphans(&recovery).pop().unwrap();
        let folder = engine_folder(&root.join("parts"));

        let mut app = SolveApp::new(Session::default(), Default::default());
        let kind = crate::file_load::Kind::Recover { id: entry.id.clone(), dir: Some(recovery.to_string_lossy().into_owned()) };
        crate::file_load::begin_request(&mut app, crate::file_load::Request::new(&entry.name, kind)).unwrap();
        settle(&mut app);
        // Only its own 5 x 5 x 5 box.
        assert!((volume(&app) - 125.0).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        let prompt = app.link_folders_prompt.first().cloned().expect("asked");
        assert_eq!(prompt.folders, std::slice::from_ref(&folder));
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 6125.0).abs() < 1e-6, "Load reads the link: {}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A KiCad board opened from `project/`, saved as a design in `design/`, then made 30 mm wide
    /// instead of 20 (10 x 1.6 mm): the folder of both, the design and the board's folder.
    fn board_elsewhere(tag: &str) -> (PathBuf, PathBuf, String) {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-board-folder-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::fs::create_dir_all(root.join("design")).unwrap();
        let write = |width: u32| {
            let board = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end {width} 10) (layer "Edge.Cuts")))"#);
            std::fs::write(root.join("project").join("board.kicad_pcb"), board).unwrap();
        };
        write(20);
        std::fs::write(root.join("project").join("board.kicad_pro"), "{}").unwrap();
        let case = root.join("design").join("case.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("doc.open", &json!({"path": root.join("project").join("board.kicad_pro")})).unwrap();
        part.execute("file.save_as", &json!({"path": case})).unwrap();
        write(30);
        let folder = engine_folder(&root.join("project"));
        (root, case, folder)
    }

    /// A design whose KiCad board is in another folder asks for that folder as it opens, before it
    /// looks at the board; Load remembers the folder and reads the board (#44131).
    #[test]
    fn a_design_asks_for_the_folder_of_its_board_and_load_reads_it() {
        let (root, case, folder) = board_elsewhere("load");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        assert!((volume(&app) - 320.0).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        assert!(app.preferences.linked_file_folders.is_empty(), "no folder is allowed before the answer");
        let prompt = app.link_folders_prompt.first().cloned().expect("asked");
        let asked: Vec<String> = prompt.folders.iter().map(|f| engine_folder(Path::new(f))).collect();
        assert_eq!(asked, std::slice::from_ref(&folder));
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 480.0).abs() < 1e-6, "Load reads the board: {}", volume(&app));
        assert_eq!(app.preferences.linked_file_folders, prompt.folders);
        // Opened again, its folder is allowed: no question.
        let preferences = app.preferences.clone();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences = preferences;
        open(&mut app, &case, false);
        assert!(app.link_folders_prompt.is_empty(), "no question for an allowed folder");
        // As the window's next frame does.
        crate::link_folders_prompt::allow_in_session(&mut app);
        assert_eq!(app.session.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true, "its board is followed");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Not now allows nothing and isn't asked again as the tab comes back; Update Links asks
    /// again, and reads the board only after Load (#44131).
    #[test]
    fn update_links_asks_again_for_the_folder_of_a_board_after_not_now() {
        let (root, case, _) = board_elsewhere("not-now");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::NotNow);
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle() && app.link_folders_prompt.is_empty(), "not read, not asked again");
        app.start("component.update_links");
        settle(&mut app);
        assert_eq!(app.link_folders_prompt.len(), 1, "Update Links asks");
        assert!((volume(&app) - 320.0).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        assert!(app.preferences.linked_file_folders.is_empty(), "nothing is allowed before the answer");
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 480.0).abs() < 1e-6, "Load reads the board: {}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Update Links reads the other links while it asks about a board, and says nothing of the
    /// board being refused.
    #[test]
    fn update_links_reads_the_other_links_while_it_asks_about_a_board() {
        let (root, case, _) = board_elsewhere("mixed");
        let near = root.join("design").join("near.solidcraft");
        save_part(&near, [10.0, 20.0, 30.0], false);
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.update_changed_links = false;
        open(&mut app, &case, false);
        app.run("component.insert_design", json!({"path": near})).unwrap();
        assert!((volume(&app) - 6320.0).abs() < 1e-6, "{}", volume(&app));
        save_part(&near, [10.0, 20.0, 30.0], true);
        assert!(app.link_folders_prompt.is_empty(), "this user's designs do not follow their files");
        app.start("component.update_links");
        settle(&mut app);
        assert_eq!(app.link_folders_prompt.len(), 1, "asked about the board");
        assert!((volume(&app) - 6570.0).abs() < 1e-6, "the part is read, the board is not: {}", volume(&app));
        assert!(!app.status.as_ref().is_some_and(|s| format!("{s:?}").contains("not allowed")), "no refusal beside the question");
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 6730.0).abs() < 1e-6, "Load reads the board: {}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// No question for a board that is not there, for a file a plugin reads, or in a design a
    /// program opened.
    #[test]
    fn only_a_board_that_is_there_is_asked_about() {
        let (root, case, _) = board_elsewhere("no-question");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, true);
        assert!(app.link_folders_prompt.is_empty(), "a program's open asks nothing");
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 0);
        assert!(app.link_folders_prompt.is_empty(), "nor does its tab coming back");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        app.link_folders_prompt.clear();
        let links = app.session.execute("component.links", &json!({})).unwrap();
        assert_eq!(refused_boards(&app, &links).len(), 1);
        let mut by_plugin = links.clone();
        by_plugin["links"][0]["importer"]["plugin"] = json!("someone.boards");
        assert!(refused_boards(&app, &by_plugin).is_empty(), "a plugin's file");
        std::fs::remove_file(root.join("project").join("board.kicad_pcb")).unwrap();
        assert!(refused_boards(&app, &links).is_empty(), "a board that is gone");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Not now leaves the link out of date and remembers nothing; Update Links still reads it.
    #[test]
    fn not_now_keeps_a_link_in_another_folder_out_of_date_until_update_links() {
        let (root, case, _) = outside_link("not-now");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &case, false);
        assert!(!app.link_folders_prompt.is_empty());
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::NotNow);
        settle(&mut app);
        assert!(app.link_folders_prompt.is_empty() && app.file_load.idle());
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "{}", volume(&app));
        assert!(out_of_date(&mut app));
        assert!(app.preferences.linked_file_folders.is_empty());
        // The file changes again while the design is open: coming back to its tab still reads
        // nothing, as the user hasn't allowed the folder.
        let housing = root.join("parts").join("housing.solidcraft");
        save_part(&housing, [10.0, 20.0, 40.0], false);
        update_changed(&mut app);
        assert!(app.file_load.idle() && app.link_folders_prompt.is_empty(), "not read, not asked again");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "{}", volume(&app));
        let mut request = crate::file_load::Request::new("", crate::file_load::Kind::UpdateLinks);
        request.design.clone_from(&app.session.path);
        crate::file_load::begin_request(&mut app, request).unwrap();
        settle(&mut app);
        assert!((volume(&app) - 8000.0).abs() < 1e-6, "Update Links reads it: {}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// On Windows a drive folder matches its `\\?\` spelling either way round, and a verbatim
    /// folder with no drive (a volume or a server share) still matches itself and what is below it.
    #[test]
    fn verbatim_windows_folders_match_their_own_spelling() {
        if !cfg!(windows) {
            return;
        }
        let within = |folder: &str, allowed: &str| folder_within(Path::new(folder), Path::new(allowed));
        assert!(within(r"C:\work\parts\gears", r"\\?\C:\work\parts"));
        assert!(within(r"\\?\C:\work\parts", r"c:\work"));
        assert!(within(r"\\?\Volume{0123}\parts\gears", r"\\?\Volume{0123}\parts"));
        assert!(within(r"\\?\UNC\server\share\parts", r"\\?\UNC\server\share"));
        assert!(!within(r"\\?\Volume{0123}\other", r"\\?\Volume{0123}\parts"));
        assert!(!within(r"C:\work\parts-old", r"\\?\C:\work\parts"));
        // Once the prefix is off, `/` separates names too, and a `..` written with it resolves.
        assert!(!within(r"\\?\C:\work\parts/../other", r"C:\work\parts"));
        assert!(!within(r"\\?\C:\work\parts/..", r"C:\work\parts"));
        assert!(within(r"\\?\C:\work\parts/gears", r"C:\work\parts"));
    }

    /// A folder the user allowed (or one below it) loads as it opens, with no question.
    #[test]
    fn a_link_in_an_allowed_folder_loads_without_asking() {
        let (root, case, folder) = outside_link("allowed");
        let mut allowed_folders = vec![folder.clone(), engine_folder(&root)];
        // The same folder as `canonicalize` spells it on Windows, `\\?\C:\…`, is the same folder.
        if cfg!(windows) {
            allowed_folders.push(format!(r"\\?\{folder}"));
        }
        for allowed in allowed_folders {
            let mut app = SolveApp::new(Session::default(), Default::default());
            app.preferences.linked_file_folders = vec![allowed];
            open(&mut app, &case, false);
            assert!(app.link_folders_prompt.is_empty(), "no question for an allowed folder");
            assert!((volume(&app) - 6250.0).abs() < 1e-6, "{}", volume(&app));
        }
        // A sibling folder that only starts with the same letters is not inside it.
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.linked_file_folders = vec![format!("{folder}-old"), "parts".into()];
        open(&mut app, &case, false);
        assert!(!app.link_folders_prompt.is_empty(), "a relative or neighbouring folder allows nothing");
        let _ = std::fs::remove_dir_all(root);
    }

    /// What a design holds never allows a folder: a design naming the folder list, or saved with
    /// keys of the preferences, still asks, and opening it changes no preference.
    #[test]
    fn a_design_cannot_allow_a_folder_itself() {
        let (root, case, folder) = outside_link("design");
        // The same design as plain JSON beside it, with the folder named in it.
        let mut read = solidcraft_engine_app::session();
        read.execute("doc.open", &json!({"path": case})).unwrap();
        let mut text = serde_json::to_value(&*read.doc).unwrap();
        text["linked_file_folders"] = json!([folder]);
        text["preferences"] = json!({"linked_file_folders": [folder]});
        let case = case.with_extension("json");
        std::fs::write(&case, serde_json::to_string(&text).unwrap()).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let before = serde_json::to_value(&app.preferences).unwrap();
        open(&mut app, &case, false);
        assert!(!app.link_folders_prompt.is_empty(), "still asks");
        assert_eq!(serde_json::to_value(&app.preferences).unwrap(), before, "the design changed no preference");
        assert!(out_of_date(&mut app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A link in an allowed folder follows its file while the design is open; once the folder is
    /// removed from the list, a later change is no longer read by itself: it asks again, and after
    /// Not now it neither reads nor asks.
    #[test]
    fn removing_an_allowed_folder_stops_reading_its_links_by_themselves() {
        let (root, case, folder) = outside_link("removed");
        let housing = root.join("parts").join("housing.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.linked_file_folders = vec![folder];
        open(&mut app, &case, false);
        assert!((volume(&app) - 6250.0).abs() < 1e-6, "{}", volume(&app));
        save_part(&housing, [10.0, 20.0, 40.0], false);
        update_changed(&mut app);
        settle(&mut app);
        assert!((volume(&app) - 8000.0).abs() < 1e-6, "an allowed folder's change is read: {}", volume(&app));
        app.preferences.linked_file_folders.clear();
        save_part(&housing, [10.0, 20.0, 30.0], true);
        update_changed(&mut app);
        assert!(app.file_load.idle(), "no longer read by itself");
        assert!((volume(&app) - 8000.0).abs() < 1e-6, "{}", volume(&app));
        assert_eq!(app.link_folders_prompt.len(), 1, "it asks again instead");
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::NotNow);
        save_part(&housing, [10.0, 20.0, 40.0], false);
        update_changed(&mut app);
        assert!(app.file_load.idle() && app.link_folders_prompt.is_empty(), "after Not now: not read, not asked");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Two designs opened one after the other each keep their question: the first is still asked
    /// when its tab comes back, and answering it reads that design's link only.
    #[test]
    fn each_design_keeps_its_own_question() {
        let (first_root, first, first_folder) = outside_link("first");
        let (second_root, second, _) = outside_link("second");
        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &first, false);
        let first_uid = app.session.uid;
        open(&mut app, &second, false);
        assert_ne!(app.session.uid, first_uid);
        let sessions: Vec<u64> = app.link_folders_prompt.iter().map(|p| p.session).collect();
        assert_eq!(sessions, [first_uid, app.session.uid], "both questions wait");
        crate::documents::switch(&mut app, 0);
        assert_eq!(app.session.uid, first_uid);
        crate::link_folders_prompt::answer(&mut app, crate::link_folders_prompt::Answer::Load);
        settle(&mut app);
        assert!((volume(&app) - 6250.0).abs() < 1e-6, "{}", volume(&app));
        assert_eq!(app.preferences.linked_file_folders, [first_folder]);
        assert_eq!(app.link_folders_prompt.len(), 1, "the second design's question still waits");
        let _ = std::fs::remove_dir_all(first_root);
        let _ = std::fs::remove_dir_all(second_root);
    }

    /// A design opened through the control channel never asks, and reads no link in another
    /// folder, even one the user allowed: it stays out of date.
    #[test]
    fn a_design_opened_by_a_program_never_asks() {
        let (root, case, folder) = outside_link("program");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.linked_file_folders = vec![folder];
        open(&mut app, &case, true);
        assert!(app.link_folders_prompt.is_empty() && app.file_load.idle());
        assert!(!app.docs.quiet_open, "only that open is quiet");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "{}", volume(&app));
        assert!(out_of_date(&mut app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// The folders the opener was limited to, then a link folder of the saved design `a/case`
    /// made a link to a folder outside them, where its part changed (`a/b` → `elsewhere`).
    #[cfg(unix)]
    fn design_whose_link_moved_outside(name: &str) -> (std::path::PathBuf, std::path::PathBuf, solidcraft_engine::io::vfs::PathScope) {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-scope-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        let part = root.join("a").join("b").join("part.solidcraft");
        save_part(&part, [10.0, 20.0, 30.0], false);
        let case = root.join("a").join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": part})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        drop(app);
        std::fs::rename(root.join("a").join("b"), root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("a").join("b")).unwrap();
        save_part(&part, [10.0, 20.0, 30.0], true);
        let scope = solidcraft_engine::io::vfs::PathScope::new([root.join("a").canonicalize().unwrap()]);
        (root, case, scope)
    }

    /// A design an MCP client (or an agent program) opened, which always sends its folders,
    /// updates its changed links by itself as one the user opened does: no folder limit, refusal
    /// or error status afterwards, since such a client has the machine already.
    #[cfg(unix)]
    #[test]
    fn a_design_an_mcp_client_opened_updates_its_links_quietly() {
        let (root, case, scope) = design_whose_link_moved_outside("mcp");
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut request = crate::file_load::Request::new(&case.to_string_lossy(), crate::file_load::Kind::Open);
        request.reply = Some(std::sync::mpsc::channel().0);
        request.scope = Some(scope);
        crate::file_load::begin_request(&mut app, request).unwrap();
        settle(&mut app);
        assert!(app.docs.link_scope.is_none(), "an MCP client's folders end with its open");
        assert!((volume(&app) - 6250.0).abs() < 1e-6, "the changed link is read: {}", volume(&app));
        assert!(!app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", app.status);
        // So does a design an MCP client puts in the tab with a command of its own.
        let _ = solidcraft_engine::io::vfs::scoped(Some(solidcraft_engine::io::vfs::PathScope::new([root.join("a")])), || {
            app.run("doc.open", json!({"path": case}))
        });
        assert!(app.docs.link_scope.is_none(), "an MCP client's command leaves no folders behind");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A design a model that reaches files only through the app (an endpoint's model in the agent
    /// chat) opened reads its links by itself within that model's folders: a link whose file now
    /// resolves outside them is left as it was.
    #[cfg(unix)]
    #[test]
    fn links_read_by_themselves_stay_within_an_endpoint_models_folders() {
        let (root, case, scope) = design_whose_link_moved_outside("endpoint");
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut request = crate::file_load::Request::new(&case.to_string_lossy(), crate::file_load::Kind::Open);
        request.reply = Some(std::sync::mpsc::channel().0);
        request.scope = Some(scope.clone());
        request.app_only = true;
        crate::file_load::begin_request(&mut app, request).unwrap();
        settle(&mut app);
        assert!(app.docs.link_scope.is_some(), "the design keeps the model's folders");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "the file outside the folders is not read: {}", volume(&app));
        // The same model putting a design in the tab with a command of its own keeps them too.
        app.docs.app_only_caller = true;
        let _ = solidcraft_engine::io::vfs::scoped(Some(scope), || app.run("doc.open", json!({"path": case})));
        app.docs.app_only_caller = false;
        assert!(app.docs.link_scope.is_some(), "the model's own command keeps its folders");
        // A design the user opens in that tab (the Browser runs `doc.open` in it) reads its links
        // as the user's: the model's folders went with the design it opened.
        app.run("doc.open", json!({"path": case})).unwrap();
        assert!(app.docs.link_scope.is_none(), "the folders of the caller that opened the last design stay with it");
        // The same design opened by the user reads it.
        let mut app = SolveApp::new(Session::default(), Default::default());
        crate::file_load::begin_request(&mut app, crate::file_load::Request::new(&case.to_string_lossy(), crate::file_load::Kind::Open)).unwrap();
        settle(&mut app);
        assert!(app.docs.link_scope.is_none());
        assert!((volume(&app) - 6250.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    /// The same for a design such a model recovers behind the one in front ("follow tabs" off, over
    /// unsaved work): shown later, it reads its links within the model's folders.
    #[cfg(unix)]
    #[test]
    fn links_of_a_design_recovered_behind_stay_within_the_models_folders() {
        for app_only in [true, false] {
            let (root, case, scope) = design_whose_link_moved_outside(&format!("behind-{app_only}"));
            let recovery = root.join("a").join("recovery");
            let mut lost = solidcraft_engine_app::session();
            solidcraft_engine::io::vfs::scoped(Some(scope.clone()), || lost.execute("doc.open", &json!({"path": case}))).unwrap();
            lost.execute("parameters.change", &json!({"name": "changed", "expression": "1", "unit": ""})).unwrap();
            let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
            assert!(saver.save(&lost).unwrap());
            drop(saver);
            let id = solidcraft_engine::recovery::orphans(&recovery).pop().unwrap().id;
            let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
            app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
            app.preferences.agent_follow_opened_tabs = false;
            app.agent_chat.following_document = true;
            app.docs.app_only_caller = app_only;
            let recover = json!({"dir": recovery, "id": id});
            let reply = solidcraft_engine::io::vfs::scoped(Some(scope), || crate::documents::run_beside(&mut app, "doc.recover", recover));
            app.agent_chat.following_document = false;
            app.docs.app_only_caller = false;
            assert!(reply.as_ref().is_ok_and(|r| r["kept_open"].is_object()), "{reply:?}");
            assert_eq!((app.docs.count(), app.docs.active), (2, 0), "it opened behind");
            crate::documents::switch(&mut app, 1);
            settle(&mut app);
            assert_eq!(app.docs.link_scope.is_some(), app_only, "only such a model's folders stay with it");
            let read = if app_only { 6000.0 } else { 6250.0 };
            assert!((volume(&app) - read).abs() < 1e-6, "app only: {app_only}: {}", volume(&app));
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// A link a plugin inserted is read by itself later within the folders that plugin could read:
    /// once its file resolves outside them, the design the user opened leaves it as it was.
    #[cfg(unix)]
    #[test]
    fn links_a_plugin_inserted_are_read_within_its_folders() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-plugin-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        let part = root.join("a").join("b").join("part.solidcraft");
        save_part(&part, [10.0, 20.0, 30.0], false);
        let case = root.join("a").join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("component.insert_design", json!({"path": part})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        drop(app);
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": case})).unwrap();
        let link = opened.doc.links.values().next().unwrap().path.clone();
        // As the plugin host records it when a plugin inserts the link, reading only `a/b`.
        solidcraft_engine::plugin::remember_link_scope(
            &link,
            solidcraft_engine::io::vfs::PathScope::new([root.join("a").join("b").canonicalize().unwrap()]),
        );
        std::fs::rename(root.join("a").join("b"), root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("a").join("b")).unwrap();
        save_part(&part, [10.0, 20.0, 30.0], true);
        let mut app = SolveApp::new(Session::default(), Default::default());
        crate::file_load::begin_request(&mut app, crate::file_load::Request::new(&case.to_string_lossy(), crate::file_load::Kind::Open)).unwrap();
        settle(&mut app);
        assert!(app.docs.link_scope.is_none(), "the user opened it");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "the file outside the plugin's folders is not read: {}", volume(&app));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cancelling_a_close_all_reads_what_the_tab_left_in_front_missed() {
        let (assembly, folder, plate, _) = two_links("cancelled");
        drop(assembly);
        // An unsaved design, a blank tab (shown) and the assembly after it
        let mut unsaved = solidcraft_engine_app::session();
        unsaved.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let mut app = SolveApp::new(unsaved, Default::default());
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": folder.join("case.solidcraft")})).unwrap();
        crate::documents::open_tab(&mut app, opened).unwrap();
        settle(&mut app);
        crate::documents::switch(&mut app, 1);
        save_part(&plate, [10.0, 20.0, 30.0], true);
        // Closing the first two shows the assembly on the way, then asks about the unsaved one
        crate::documents::close_many(&mut app, vec![0, 1]);
        assert_eq!(app.docs.closing, Some(0));
        assert!(app.file_load.idle());
        crate::documents::answer_prompt(&mut app, crate::documents::Answer::Cancel);
        settle(&mut app);
        assert!(app.session.path.as_deref().is_some_and(|p| p.ends_with("case.solidcraft")));
        assert!((volume(&app) - 7250.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_link_whose_file_comes_back_is_read() {
        let (app, folder, plate, _) = two_links("returns");
        drop(app);
        std::fs::remove_file(&plate).unwrap();
        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": folder.join("case.solidcraft")})).unwrap();
        crate::documents::adopt(&mut app, opened);
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle(), "a missing file is not read");
        save_part(&plate, [10.0, 20.0, 30.0], true);
        come_back(&mut app);
        assert!((volume(&app) - 7250.0).abs() < 1e-6, "{}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn reads_waiting_for_a_design_no_longer_shown_are_dropped_and_done_on_its_return() {
        let (mut app, folder, plate, cube) = two_links("dropped");
        save_part(&plate, [10.0, 20.0, 30.0], true);
        save_part(&cube, [10.0, 10.0, 10.0], true);
        crate::documents::switch(&mut app, 1);
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.busy());
        // Another design is shown before the two reads are done (the control channel can)
        crate::documents::switch(&mut app, 1);
        settle(&mut app);
        assert!(app.session.doc.links.is_empty() && app.session.path.is_none(), "the blank design is left alone");
        assert!(!app.status.as_ref().is_some_and(|(s, _, _)| s.contains("not linked")), "{:?}", app.status);
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 7500.0).abs() < 1e-6, "both are read on the return: {}", volume(&app));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn relink_displays_the_warning_when_changed_geometry_has_joints() {
        let (mut app, component, occurrence, folder, moved) = fixture("warning");
        app.run(
            "joint.create",
            json!({"name": "Seat", "type": "rigid", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": occurrence, "point": [0,0,0]}}),
        )
        .unwrap();
        let mut changed = solidcraft_engine_app::session();
        changed.execute("solid.box", &json!({"length": 10, "width": 20, "height": 45})).unwrap();
        changed.execute("file.save", &json!({"path": moved})).unwrap();
        answer(&mut app, Some(moved.to_string_lossy().into_owned()));
        start(&mut app, component, None);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert!(app.status.as_ref().is_some_and(|(s, _, error)| s.contains("check this component's joints") && *error));
        assert!(app.session.log.iter().any(|s| s.contains("check this component's joints")));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #16711: Relink Source and Use Its Names takes the new source's body names; Relink Source keeps them.
    #[test]
    fn relink_source_and_use_its_names_takes_the_new_sources_body_names() {
        let (mut app, component, _, folder, _) = fixture("names");
        let named = folder.join("named.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Plate"})).unwrap();
        part.execute("file.save", &json!({"path": named})).unwrap();
        let names = |app: &SolveApp| -> Vec<String> {
            app.session.model.state().bodies.iter().filter(|b| b.component == component).map(|b| b.name.clone()).collect()
        };
        let before = names(&app);
        assert!(!before.contains(&"Plate".to_string()));
        let rows = context_menu::entries(&app, &Target::Component { id: component });
        fn find<'a>(rows: &'a [crate::ui_kit::Item], id: &str) -> Option<&'a crate::ui_kit::Item> {
            rows.iter().find_map(|i| if i.id == id { Some(i) } else { find(&i.children, id) })
        }
        let item = find(&rows, "ui.relinkSourceNames").expect("the row");
        assert_eq!(item.params, Some(json!({"component": component})));
        answer(&mut app, Some(named.to_string_lossy().into_owned()));
        start(&mut app, component, None);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert_eq!(names(&app), before, "Relink Source keeps the names");
        app.run("edit.undo", json!({})).unwrap();
        answer(&mut app, Some(named.to_string_lossy().into_owned()));
        context_menu::run_item(&mut app, item, egui::Pos2::ZERO);
        crate::file_picker::tick(&mut app, &egui::Context::default());
        assert_eq!(names(&app), ["Plate"]);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The component menu is a fixed 250 pt column that cuts a long label with an ellipsis, so in
    /// German "Relink Source (All Instances)…" and "Relink Source and Use Its Names…" must tell
    /// themselves apart at the start of the label and the new row must fit whole.
    #[test]
    fn the_two_relink_rows_differ_at_the_start_in_german() {
        crate::i18n::install();
        let _de = solidcraft_ui_text::scope("de");
        let all = solidcraft_ui_text::tr_command("ui.relinkSource", "Relink Source (All Instances)…");
        let names = solidcraft_ui_text::tr_command("ui.relinkSourceNames", "Relink Source and Use Its Names…");
        assert_eq!(names, "Mit Quellnamen neu verknüpfen…");
        let start = |s: &str| s.chars().take(8).collect::<String>();
        assert_ne!(start(all), start(names), "{all:?} and {names:?} read alike when cut");
        assert!(names.chars().count() <= 30, "{names:?} fits the menu column without an ellipsis");
    }

    /// A saved design's STEP link to a file outside the design's own folder is asked about when
    /// the tab comes back, and the file is not read meanwhile (the other test uses an unsaved
    /// design, which has no folder).
    #[test]
    fn a_saved_designs_step_link_outside_its_folder_asks_on_tab_return_and_reads_nothing() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-step-link-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::create_dir_all(root.join("parts")).unwrap();
        let source = root.join("parts").join("bracket.step");
        let export = |length: u32| {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": length, "width": 10, "height": 10})).unwrap();
            part.execute("file.export", &json!({"path": source})).unwrap();
        };
        export(10);
        let case = root.join("received").join("case.solidcraft");
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("file.insert_step", json!({"path": source})).unwrap();
        app.run("file.save", json!({"path": case})).unwrap();
        assert!(app.session.path.is_some(), "the design is saved");
        assert!((volume(&app) - 1000.0).abs() < 1e-6, "{}", volume(&app));
        let folder = engine_folder(&root.join("parts"));
        // Away to another tab; the source is replaced there by a longer part.
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        export(30);
        crate::documents::switch(&mut app, 0);
        let prompt = app.link_folders_prompt.first().cloned().expect("asked about the folder on tab return");
        // The prompt names the folder as the link spells it. On macOS the temporary folder is
        // reached through a link (`/var` is `/private/var`), so the same folder is compared.
        let asked: Vec<String> = prompt.folders.iter().map(|f| engine_folder(std::path::Path::new(f))).collect();
        assert_eq!(asked, std::slice::from_ref(&folder));
        assert!(app.file_load.idle(), "the file is not read while the question is open");
        assert!((volume(&app) - 1000.0).abs() < 1e-6, "nothing is read before the answer: {}", volume(&app));
        assert_eq!(app.session.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_link_read_by_an_importer_plugin_waits_for_update_links_on_tab_return() {
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-importer-links-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("bracket.step");
        let export = |length| {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": length, "width": 10, "height": 10})).unwrap();
            part.execute("file.export", &json!({"path": source})).unwrap();
        };
        export(10);
        let mut app = SolveApp::new(Session::default(), Default::default());
        let linked = app.run("file.insert_step", json!({"path": source})).unwrap()["component"].as_u64().unwrap();
        let named = solidcraft_engine::doc::LinkImporter { format: "smp.convert".into(), ..Default::default() };
        app.session.doc_mut().links.get_mut(&linked).unwrap().importer = Some(named);
        // Its folder is allowed, so that only the plugin's turn is left to wait for.
        app.session.plugin_state.link_folders.push(folder.clone());
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        export(20);
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle(), "no plugin runs on its own when the tab comes back");
        assert_eq!(app.session.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn step_links_refresh_on_tab_return_obey_preferences_and_offer_link_actions() {
        let shot = |app: &mut SolveApp, name: &str| {
            if let Some(folder) = solidcraft_engine::geom::env::var("SCENARIO_SHOTS") {
                #[cfg(not(target_arch = "wasm32"))]
                if solidcraft_engine::capture::installed().is_none() {
                    solidcraft_engine::capture::install(Arc::new(|scene, cam, width, height| {
                        let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, width, height)?;
                        Ok(solidcraft_engine::capture::Picture { rgba, renderer })
                    }));
                }
                std::fs::create_dir_all(&folder).unwrap();
                app.run("view.fit", json!({})).unwrap();
                if let Some(animation) = app.cam_anim.take() {
                    app.cam = animation.to;
                }
                let path = PathBuf::from(folder).join(format!("{name}.png"));
                let (request, _reply) = crate::control::ControlRequest::new("ui.render", json!({"path": path, "width": 1000, "height": 700}));
                match crate::control::handle(app, &crate::fonts::test_context(), &request) {
                    crate::control::Outcome::Done(reply) => assert_eq!(reply["ok"], true, "{reply}"),
                    _ => panic!("ui.render must finish without a window"),
                }
            }
        };
        let folder = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-step-links-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("bracket.step");
        let export = |length| {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": length, "width": 10, "height": 10})).unwrap();
            part.execute("file.export", &json!({"path": source})).unwrap();
        };
        export(10);
        let mut app = SolveApp::new(Session::default(), Default::default());
        let linked = app.run("file.insert_step", json!({"path": source})).unwrap()["component"].as_u64().unwrap();
        for target in [Target::Component { id: linked }, Target::Occurrence { path: app.session.doc.first_path(linked) }] {
            let items = context_menu::items(&app, &target);
            // Main's component menu no longer lists Update Links or Break Link; a STEP link still
            // offers none of the linked-design actions.
            assert!(!items.iter().any(|item| matches!(item.id.as_str(), "ui.editInPlace" | "ui.openLinkedDesign" | "ui.relinkSource")));
        }
        app.start("component.update_links");
        assert!(app.file_load.busy(), "Update Links runs as a background update");
        settle(&mut app);
        shot(&mut app, "step-link-before");
        app.run("file.insert_step", json!({"path": source, "link": false})).unwrap();
        assert_eq!(app.session.doc.links.len(), 1, "link: false inserts an independent copy");
        // A request from the file picker or control channel passes the same option on.
        let mut request = crate::file_load::Request::new(source.to_str().unwrap(), crate::file_load::Kind::Insert);
        request.options.insert("link".into(), json!(false));
        crate::file_load::begin_request(&mut app, request).unwrap();
        settle(&mut app);
        assert_eq!(app.session.doc.links.len(), 1);
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        export(20);
        app.preferences.update_changed_links = false;
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.idle());
        let feature = app.session.doc.links[&linked].feature;
        let volume = |app: &SolveApp| {
            solidcraft_engine::kernel::measure(&app.session.model.state().bodies.iter().find(|b| b.feature == feature).unwrap().body).unwrap().volume
        };
        assert!((volume(&app) - 1000.0).abs() < 1e-6);
        app.preferences.update_changed_links = true;
        crate::documents::switch(&mut app, 1);
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 2000.0).abs() < 1e-6);
        shot(&mut app, "step-link-after");
        // Corrupt source on tab return keeps the import and remains retryable.
        crate::documents::switch(&mut app, 1);
        std::fs::write(&source, b"corrupt STEP").unwrap();
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 2000.0).abs() < 1e-6);
        assert_eq!(app.session.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        crate::documents::switch(&mut app, 1);
        crate::documents::switch(&mut app, 0);
        assert!(app.file_load.busy(), "the same corrupt source is retried next time");
        settle(&mut app);
        assert!((volume(&app) - 2000.0).abs() < 1e-6);
        crate::documents::switch(&mut app, 1);
        export(30);
        crate::documents::switch(&mut app, 0);
        settle(&mut app);
        assert!((volume(&app) - 3000.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn note_unread_and_update_changed_query_component_links_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (root, case, folder) = outside_link("single-query");
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": &case})).unwrap();
        let mut app = SolveApp::new(opened, Default::default());
        let link_queries = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&link_queries);
        app.session.set_command_check(Some(Arc::new(move |id, _, _| {
            if id == "component.links" {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        })));
        app.docs.link_stamps.clear();

        note_unread(&mut app);
        assert_eq!(link_queries.swap(0, Ordering::Relaxed), 1, "note_unread must execute component.links at most once");
        assert_eq!(app.docs.link_stamps.len(), 1);
        assert_eq!(app.docs.link_stamps[0].1, None, "stale link recorded as unread");

        app.docs.link_stamps.clear();
        update_changed(&mut app);
        assert_eq!(
            link_queries.swap(0, Ordering::Relaxed),
            1,
            "update_changed must execute component.links at most once even with first-seen outside links"
        );
        let prompt = app.link_folders_prompt.first().cloned().expect("outside stale link asks once");
        assert_eq!(prompt.folders, std::slice::from_ref(&folder));

        let _ = std::fs::remove_dir_all(root);
    }

    /// A design opened with `read_only: true` does not auto-refresh changed linked components on
    /// open or `document.activate`, so it stays clean and closes cleanly via `document.close` (#30071).
    #[test]
    fn a_read_only_design_never_updates_changed_links_on_open_or_activate_and_closes_cleanly() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let part = root.join("part.solidcraft");
        let assy = root.join("assembly.solidcraft");
        save_part(&part, [10.0, 20.0, 30.0], false);
        let mut maker = SolveApp::new(Session::default(), Default::default());
        maker.run("component.insert_design", json!({"path": part})).unwrap();
        maker.run("file.save", json!({"path": assy})).unwrap();
        drop(maker);
        // Modify the linked part on disk so the saved assembly has a stale same-folder link.
        save_part(&part, [10.0, 20.0, 30.0], true);

        let mut app = SolveApp::new(Session::default(), Default::default());
        let mut request = crate::file_load::Request::new(&assy.to_string_lossy(), crate::file_load::Kind::Open);
        request.options.insert("read_only".into(), json!(true));
        request.reply = Some(std::sync::mpsc::channel().0);
        crate::file_load::begin_request(&mut app, request).unwrap();
        settle(&mut app);

        assert!(app.session.read_only, "opened read-only");
        assert!(app.file_load.idle(), "read-only open must not start unasked link updates");
        assert!(!app.session.is_dirty(), "read-only open must stay clean");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "saved assembly geometry kept: {}", volume(&app));
        assert!(out_of_date(&mut app), "link stays out of date without unasked reload");

        // Switch to another tab and come back via `document.activate`: still no unasked update.
        let assy_id = app.session.document_id.clone();
        crate::documents::open_tab(&mut app, Session::default()).unwrap();
        crate::documents::command(&mut app, "document.activate", &json!({"document_id": assy_id})).unwrap();
        assert!(app.file_load.idle(), "document.activate on read-only tab must not start unasked link updates");
        assert!(!app.session.is_dirty(), "read-only tab stays clean after document.activate");
        let listed = crate::documents::command(&mut app, "document.list", &json!({})).unwrap();
        let entry = listed["documents"].as_array().unwrap().iter().find(|d| d["document_id"] == assy_id).unwrap();
        assert_eq!(entry["dirty"], json!(false), "{listed}");

        let closed = crate::documents::close_clean(&mut app, &json!({"document_id": assy_id})).unwrap();
        assert_eq!(closed["closed_document_id"], json!(assy_id));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Reusing a clean already-open tab via `doc.open {read_only: true}` marks the tab read-only
    /// before switching to it, so `update_changed` does not fire and dirty the tab (#30071).
    #[test]
    fn reusing_a_clean_open_tab_as_read_only_does_not_auto_update_changed_links() {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-links-ro-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let part = root.join("part.solidcraft");
        let assy = root.join("assembly.solidcraft");
        save_part(&part, [10.0, 20.0, 30.0], false);
        let mut maker = SolveApp::new(Session::default(), Default::default());
        maker.run("component.insert_design", json!({"path": part})).unwrap();
        maker.run("file.save", json!({"path": assy})).unwrap();
        drop(maker);

        let mut app = SolveApp::new(Session::default(), Default::default());
        open(&mut app, &assy, true);
        let assy_id = app.session.document_id.clone();
        assert!(!app.session.is_dirty());
        crate::documents::open_tab(&mut app, Session::default()).unwrap();
        // Part changes while the assembly tab is in the background.
        save_part(&part, [10.0, 20.0, 30.0], true);

        let reply = crate::documents::run_in_new_tab(&mut app, "doc.open", json!({"path": assy, "read_only": true})).unwrap();
        assert_eq!(reply["read_only"], json!(true));
        assert!(app.session.read_only);
        assert!(app.file_load.idle(), "switching into reused tab as read-only must not start unasked link updates");
        assert!(!app.session.is_dirty(), "reused read-only tab must stay clean");
        assert!((volume(&app) - 6000.0).abs() < 1e-6, "saved assembly geometry kept: {}", volume(&app));

        let closed = crate::documents::close_clean(&mut app, &json!({"document_id": assy_id})).unwrap();
        assert_eq!(closed["closed_document_id"], json!(assy_id));
        let _ = std::fs::remove_dir_all(root);
    }
}
